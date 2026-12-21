import { useEffect, useRef, useState } from "react";
import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { Check, QrCode } from "lucide-react";
import { LighthouseLoader } from "./LighthouseLoader";
import { useI18n } from "../I18nContext";
import type { Credential, Host } from "../types";
import type { MessageKey } from "../i18n";
import type { DataDirectoryInfo } from "./StorageSettings";
import { detectPlatform } from "../platform";
import { ChoiceField } from "./ChoiceField";
import { Modal } from "./Modal";
import "./DeviceTransferDialog.css";

interface TransferAddress {
  name: string;
  address: string;
}
type TransferTransport = "applePeer" | "lan";
interface TransferSession {
  id: string;
  qrDataUrl: string;
  expiresAt: number;
  hostCount: number;
  credentialCount: number;
}
interface TransferStatus {
  id?: string;
  state:
    | "waitingForPhone"
    | "awaitingConfirmation"
    | "sending"
    | "awaitingImport"
    | "imported"
    | "cancelled"
    | "expired"
    | "failed";
  confirmationCode?: string;
  error?: string;
}

const statusLabels = {
  waitingForPhone: "请用手机 Termfaro 扫描二维码。",
  awaitingConfirmation: "请核对电脑和手机上的验证码。",
  sending: "正在加密传输…",
  awaitingImport: "已发送，等待手机确认导入。",
  imported: "手机已确认导入。",
  cancelled: "本次传输已取消。",
  expired: "二维码已过期，请重新发起。",
  failed: "本次传输未完成。",
} as const satisfies Record<TransferStatus["state"], MessageKey>;

function finished(state: TransferStatus["state"]) {
  return (
    state === "imported" ||
    state === "cancelled" ||
    state === "expired" ||
    state === "failed"
  );
}

interface Props {
  hosts: Host[];
  initialHostIds: readonly string[];
  credentials: Credential[];
  credentialError: string;
  onLoadCredentials(): Promise<Credential[]>;
  onClose(): void;
  onError(error: unknown): void;
}

export function DeviceTransferDialog({
  hosts,
  initialHostIds,
  credentials,
  credentialError,
  onLoadCredentials,
  onClose,
  onError,
}: Props) {
  const { t } = useI18n();
  const mac = detectPlatform(import.meta.env.TAURI_ENV_PLATFORM, isTauri(), navigator) === "macos";
  const [transport, setTransport] = useState<TransferTransport>(mac ? "applePeer" : "lan");
  const [addresses, setAddresses] = useState<TransferAddress[]>([]);
  const [address, setAddress] = useState("");
  const [loading, setLoading] = useState(!mac);
  const [credentialsVisible, setCredentialsVisible] = useState(false);
  const [credentialsLoading, setCredentialsLoading] = useState(false);
  const [hostIds, setHostIds] = useState(() => new Set(initialHostIds));
  const [credentialIds, setCredentialIds] = useState(() => new Set<string>());
  const [omitAssociatedCredentials, setOmitAssociatedCredentials] = useState(false);
  const [session, setSession] = useState<TransferSession | null>(null);
  const [status, setStatus] = useState<TransferStatus>({
    state: "waitingForPhone",
  });
  const [busy, setBusy] = useState(false);
  const [preparingUntil, setPreparingUntil] = useState<number | null>(null);
  const [error, setError] = useState("");
  const [now, setNow] = useState(Date.now);
  const mounted = useRef(false);
  const attempt = useRef(0);
  const addressAttempt = useRef(0);
  const submitting = useRef(false);
  const selectionRevision = useRef(0);
  const credentialRead = useRef(false);
  const activeId = useRef<string | null>(null);
  const cancellations = useRef(new Map<string, Promise<void>>());
  const reportError = useRef(onError);
  reportError.current = onError;

  function selectionChanged() {
    selectionRevision.current++;
    setOmitAssociatedCredentials(false);
  }

  function cancelTransfer(id: string) {
    let pending = cancellations.current.get(id);
    if (pending === undefined) {
      pending = invoke<void>("cancel_device_transfer", { id });
      cancellations.current.set(id, pending);
    }
    return pending;
  }

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      attempt.current++;
      const id = activeId.current;
      activeId.current = null;
      if (id !== null)
        void cancelTransfer(id).catch((cause) =>
          reportError.current(cause),
        );
    };
  }, []);

  useEffect(() => {
    selectionChanged();
  }, [hosts]);

  useEffect(() => {
    if (transport !== "lan") return;
    let current = true;
    const revision = ++addressAttempt.current;
    setLoading(true);
    setAddresses([]);
    setAddress("");
    void invoke<TransferAddress[]>("get_transfer_addresses")
      .then((values) => {
        if (!current || addressAttempt.current !== revision) return;
        setAddresses(values);
        if (values.length === 1) setAddress(values[0].address);
      })
      .catch((cause) => {
        if (current && addressAttempt.current === revision) setError(String(cause));
      })
      .finally(() => {
        if (current && addressAttempt.current === revision) setLoading(false);
      });
    return () => { current = false; };
  }, [transport]);

  useEffect(() => {
    if ((session === null && preparingUntil === null) || finished(status.state)) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, [session, preparingUntil, status.state]);

  useEffect(() => {
    if (preparingUntil !== null && now >= preparingUntil)
      void cancelPreparation(t("二维码准备超时，请重新发起。"));
  }, [now, preparingUntil]);

  async function cancelPreparation(message = "") {
    const revision = ++attempt.current;
    const id = activeId.current;
    activeId.current = null;
    submitting.current = false;
    setBusy(false);
    setPreparingUntil(null);
    setStatus({ state: message === "" ? "cancelled" : "expired" });
    setError(message);
    if (id !== null) {
      try {
        await cancelTransfer(id);
      } catch (cause) {
        if (mounted.current && attempt.current === revision) setError(String(cause));
        else reportError.current(cause);
      }
    }
  }

  async function openNetworkSettings() {
    try {
      await invoke("open_local_network_settings");
    } catch (cause) {
      if (mounted.current) setError(String(cause));
      else reportError.current(cause);
    }
  }

  async function showCredentials(selectAssociated = false) {
    if (credentialRead.current || submitting.current) return;
    const revision = selectionRevision.current;
    credentialRead.current = true;
    setCredentialsLoading(true);
    setError("");
    try {
      const records = await onLoadCredentials();
      if (!mounted.current) return;
      setCredentialsVisible(true);
      if (selectAssociated) {
        if (selectionRevision.current !== revision) {
          setError(t("选择已改变，请重新勾选关联凭据。"));
          return;
        }
        const recordsById = new Map(records.map((credential) => [credential.id, credential]));
        const available = new Set<string>();
        const unavailable: string[] = [];
        for (const host of selectedHosts) {
          if (host.credentialId === undefined) continue;
          const credential = recordsById.get(host.credentialId);
          if (credential !== undefined && (credential.kind !== "sshKey" || credential.storedPrivateKey))
            available.add(credential.id);
          else
            unavailable.push(credential === undefined ? host.name : `${host.name}（${credential.name}）`);
        }
        setCredentialIds((previous) => new Set([...previous, ...available]));
        selectionChanged();
        if (unavailable.length > 0) {
          setError(t("以下主机的关联凭据缺失或仅引用文件，无法传输：{hosts}", {
            hosts: unavailable.join("、"),
          }));
        }
      }
    } catch (cause) {
      if (mounted.current) setError(String(cause));
    } finally {
      credentialRead.current = false;
      if (mounted.current) setCredentialsLoading(false);
    }
  }

  async function start() {
    if (submitting.current || credentialRead.current) return;
    if (hostIds.size + credentialIds.size === 0) {
      setError(t("请选择要传输的主机或凭据。"));
      return;
    }
    if (transport === "lan" && address === "") {
      setError(t("请选择局域网地址。"));
      return;
    }
    if (unselectedLinkedHosts.length > 0 && !omitAssociatedCredentials) {
      setError(t("请勾选关联凭据，或明确选择不传未勾选的关联凭据。"));
      return;
    }
    const revision = ++attempt.current;
    submitting.current = true;
    setBusy(true);
    setPreparingUntil(Date.now() + 180_000);
    setError("");
    setStatus({ state: "waitingForPhone" });
    try {
      const { directory } =
        await invoke<DataDirectoryInfo>("get_data_directory");
      if (!mounted.current || attempt.current !== revision) return;
      const channel = new Channel<TransferStatus>();
      let terminal = false;
      let awaitingStart = true;
      channel.onmessage = (next) => {
        if (!mounted.current || attempt.current !== revision) {
          if (next.id !== undefined && !finished(next.state) && !cancellations.current.has(next.id))
            void cancelTransfer(next.id).catch((cause) => reportError.current(cause));
          return;
        }
        terminal = finished(next.state);
        if (terminal) {
          activeId.current = null;
          if (awaitingStart) {
            attempt.current++;
            submitting.current = false;
            setBusy(false);
            setPreparingUntil(null);
          }
        }
        else if (next.id !== undefined) activeId.current = next.id;
        setStatus(next);
      };
      const result = await invoke<TransferSession>("start_device_transfer", {
        hostIds: Array.from(hostIds),
        credentialIds: Array.from(credentialIds),
        transport,
        address: transport === "lan" ? address : "",
        expectedDirectory: directory,
        status: channel,
      });
      awaitingStart = false;
      if (!mounted.current || attempt.current !== revision) {
        if (!cancellations.current.has(result.id)) await cancelTransfer(result.id);
        return;
      }
      if (!terminal) activeId.current = result.id;
      setSession(result);
    } catch (cause) {
      if (mounted.current && attempt.current === revision)
        setError(String(cause));
    } finally {
      if (attempt.current === revision) {
        submitting.current = false;
        if (mounted.current) {
          setBusy(false);
          setPreparingUntil(null);
        }
      }
    }
  }

  async function approve() {
    if (session === null || submitting.current) return;
    submitting.current = true;
    setBusy(true);
    setError("");
    try {
      await invoke("approve_device_transfer", { id: session.id });
    } catch (cause) {
      if (mounted.current) setError(String(cause));
    } finally {
      submitting.current = false;
      if (mounted.current) setBusy(false);
    }
  }

  const selectedHosts = hosts.filter((host) => hostIds.has(host.id));
  const unselectedLinkedHosts = selectedHosts.filter((host) =>
    host.credentialId !== undefined && !credentialIds.has(host.credentialId));
  const allHostsSelected = hosts.length > 0 && hosts.every((host) => hostIds.has(host.id));
  const transferableCredentials = credentials.filter(
    (credential) => credential.kind !== "sshKey" || credential.storedPrivateKey,
  );
  const allCredentialsSelected = transferableCredentials.length > 0 &&
    transferableCredentials.every((credential) => credentialIds.has(credential.id));
  const seconds =
    session === null
      ? 0
      : Math.max(0, Math.ceil((session.expiresAt - now) / 1000));
  const showQr =
    session !== null &&
    (status.state === "waitingForPhone" ||
      status.state === "awaitingConfirmation");

  return (
    <Modal onClose={onClose} labelledBy="device-transfer-title">
      <section className="modal device-transfer">
        <span className="modal-icon">
          <QrCode size={24} />
        </span>
        <h2 id="device-transfer-title">{t("扫码传到手机")}</h2>
        <p className="muted">
          {t(transport === "applePeer"
            ? "附近的 iPhone/iPad 可扫码直连，无需同一 Wi-Fi；请开启 Wi-Fi 并允许本地网络访问。"
            : "一次性加密导入；请让电脑和手机连接同一局域网。")}
        </p>
        {session === null ? (
          <>
            {mac && (
              <ChoiceField
                className="device-transfer-transport"
                label={t("传输方式")}
                value={transport}
                disabled={busy}
                options={[
                  { value: "applePeer", label: t("附近的 iPhone/iPad") },
                  { value: "lan", label: t("同一局域网") },
                ]}
                onChange={(value) => {
                  if (submitting.current) return;
                  addressAttempt.current++;
                  setTransport(value);
                  setError("");
                }}
              />
            )}
            {transport === "lan" && (
              <>
                <ChoiceField
                  label={t("局域网地址")}
                  placeholder={t("请选择局域网地址。")}
                  value={address}
                  disabled={loading || busy}
                  options={addresses.map((entry) => ({
                    value: entry.address,
                    label: `${entry.name} · ${entry.address}`,
                  }))}
                  onChange={setAddress}
                />
                {!loading && addresses.length === 0 && (
                  <p className="form-error">{t("未找到可用的局域网地址。")}</p>
                )}
              </>
            )}
            <fieldset className="device-transfer-records" disabled={busy}>
              <legend>{t("主机")}</legend>
              <div className="device-transfer-selection-actions">
                <button
                  type="button"
                  className="button secondary"
                  disabled={busy || hosts.length === 0}
                  aria-label={`${t("主机")}：${t(allHostsSelected ? "取消全选" : "全选")}`}
                  onClick={() => {
                    if (submitting.current) return;
                    selectionChanged();
                    setHostIds(new Set(allHostsSelected ? [] : hosts.map((host) => host.id)));
                  }}
                >
                  {t(allHostsSelected ? "取消全选" : "全选")}
                </button>
              </div>
              {hosts.map((host) => (
                <label key={host.id}>
                  <input
                    type="checkbox"
                    checked={hostIds.has(host.id)}
                    onChange={(event) => {
                      if (submitting.current) return;
                      selectionChanged();
                      setHostIds((previous) => {
                        const next = new Set(previous);
                        if (event.target.checked) next.add(host.id);
                        else next.delete(host.id);
                        return next;
                      });
                    }}
                  />
                  <span>
                    <strong>{host.name}</strong>
                    <small>
                      {host.username}@{host.hostname}:{host.port}
                    </small>
                  </span>
                </label>
              ))}
              {hosts.length === 0 && <p className="muted">{t("还没有主机")}</p>}
            </fieldset>
            {selectedHosts.some((host) => host.credentialId !== undefined) && (
              <div className="device-transfer-associated">
                {unselectedLinkedHosts.length > 0 && (
                  <p role="status">{t("有 {count} 台主机的关联凭据未勾选，导入后可能无法连接。", {
                    count: unselectedLinkedHosts.length,
                  })}</p>
                )}
                <button
                  className="button secondary"
                  disabled={busy || credentialsLoading}
                  onClick={() => void showCredentials(true)}
                >
                  {credentialsLoading && <LighthouseLoader size={14} />}
                  {t("勾选关联凭据")}
                </button>
                {unselectedLinkedHosts.length > 0 && (
                  <label>
                    <input
                      type="checkbox"
                      checked={omitAssociatedCredentials}
                      disabled={busy || credentialsLoading}
                      onChange={(event) => {
                        if (submitting.current || credentialRead.current) return;
                        setOmitAssociatedCredentials(event.target.checked);
                      }}
                    />
                    <span>{t("不传未勾选的关联凭据")}</span>
                  </label>
                )}
              </div>
            )}
            {!credentialsVisible ? (
              <button
                className="button secondary"
                disabled={busy || credentialsLoading}
                onClick={() => void showCredentials()}
              >
                {credentialsLoading && (
                  <LighthouseLoader size={14} />
                )}
                {t("选择要传输的凭据")}
              </button>
            ) : (
              <fieldset className="device-transfer-records" disabled={busy}>
                <legend>{t("凭据库")}</legend>
                <div className="device-transfer-selection-actions">
                  <button
                    type="button"
                    className="button secondary"
                    disabled={busy || transferableCredentials.length === 0}
                    aria-label={`${t("凭据库")}：${t(allCredentialsSelected ? "取消全选" : "全选")}`}
                    onClick={() => {
                      if (submitting.current) return;
                      selectionChanged();
                      setCredentialIds(new Set(allCredentialsSelected ? [] : transferableCredentials.map((credential) => credential.id)));
                    }}
                  >
                    {t(allCredentialsSelected ? "取消全选" : "全选")}
                  </button>
                </div>
                {credentials.map((credential) => {
                  const fileOnly =
                    credential.kind === "sshKey" &&
                    !credential.storedPrivateKey;
                  return (
                    <label key={credential.id}>
                      <input
                        type="checkbox"
                        disabled={fileOnly}
                        checked={credentialIds.has(credential.id)}
                        onChange={(event) => {
                          if (submitting.current) return;
                          selectionChanged();
                          setCredentialIds((previous) => {
                            const next = new Set(previous);
                            if (event.target.checked) next.add(credential.id);
                            else next.delete(credential.id);
                            return next;
                          });
                        }}
                      />
                      <span>
                        <strong>{credential.name}</strong>
                        <small>
                          {fileOnly
                            ? t("文件引用：请先在凭据库导入私钥。")
                            : credential.kind === "password"
                              ? credential.username
                              : t("SSH 私钥")}
                        </small>
                      </span>
                    </label>
                  );
                })}
                {credentials.length === 0 && (
                  <p className="muted">{t("还没有凭据")}</p>
                )}
              </fieldset>
            )}
            <p>
              {t("已选 {hosts} 台主机、{credentials} 个凭据", {
                hosts: hostIds.size,
                credentials: credentialIds.size,
              })}
            </p>
            {credentialError !== "" && (
              <p className="form-error" role="alert">
                {credentialError}
              </p>
            )}
          </>
        ) : (
          <div className="device-transfer-session">
            {showQr && (
              <img
                className="device-transfer-qr"
                src={session.qrDataUrl}
                alt={t("手机配对二维码")}
              />
            )}
            <p role="status">{t(statusLabels[status.state])}</p>
            {status.state === "awaitingConfirmation" && (
              <output className="device-transfer-code">
                {status.confirmationCode}
              </output>
            )}
            {status.state === "imported" && (
              <Check size={30} className="device-transfer-complete" />
            )}
            {(status.state === "sending" ||
              status.state === "awaitingImport") && (
              <LighthouseLoader size={24} />
            )}
            {!finished(status.state) && (
              <p className="footnote">
                {t("本次会话将在 {seconds} 秒后关闭。", { seconds })}
              </p>
            )}
            <p className="footnote">
              {t("已选 {hosts} 台主机、{credentials} 个凭据", {
                hosts: session.hostCount,
                credentials: session.credentialCount,
              })}
            </p>
            {status.error !== undefined && (
              <p className="form-error" role="alert">
                {status.error}
              </p>
            )}
          </div>
        )}
        {error !== "" && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
        {session === null && preparingUntil !== null && (
          <div className="device-transfer-preparing" role="status">
            <LighthouseLoader size={18} />
            <div>
              <strong>{t("正在准备配对二维码…")}</strong>
              <p className="footnote">{t("准备将在 {seconds} 秒后停止。", {
                seconds: Math.max(0, Math.ceil((preparingUntil - now) / 1000)),
              })}</p>
            </div>
            <button className="button secondary" onClick={() => void cancelPreparation()}>
              {t("取消准备")}
            </button>
          </div>
        )}
        {session === null && finished(status.state) && (
          <p role="status">{t(statusLabels[status.state])}</p>
        )}
        {session === null && status.error !== undefined && (
          <p className="form-error" role="alert">{status.error}</p>
        )}
        {mac && transport === "applePeer" && preparingUntil === null &&
          (error !== "" || status.state === "failed") && (
            <div className="device-transfer-recovery">
              <p className="footnote">{t("若已拒绝本地网络访问，macOS 可能不会再次提示。请在系统设置 → 隐私与安全性 → 本地网络中开启 Termfaro，然后重新生成二维码。")}</p>
              <button className="button secondary" onClick={() => void openNetworkSettings()}>
                {t("打开 macOS 系统设置")}
              </button>
            </div>
          )}
        <footer className="modal-actions">
          <button className="button secondary" onClick={onClose}>
            {t(session !== null && finished(status.state) ? "关闭" : "取消")}
          </button>
          {session !== null &&
            finished(status.state) &&
            status.state !== "imported" && (
              <button
                className="button primary"
                onClick={() => {
                  setSession(null);
                  setError("");
                  setStatus({ state: "waitingForPhone" });
                }}
              >
                {t("重试")}
              </button>
            )}
          {session === null && preparingUntil === null && (
            <button
              className="button primary"
              disabled={(transport === "lan" && loading) || busy || credentialsLoading}
              onClick={() => void start()}
            >
              {busy && <LighthouseLoader size={14} />}
              {t("生成配对二维码")}
            </button>
          )}
          {session !== null && status.state === "awaitingConfirmation" && (
            <button
              className="button primary"
              disabled={busy}
              onClick={() => void approve()}
            >
              {t("验证码一致，允许传输")}
            </button>
          )}
        </footer>
      </section>
    </Modal>
  );
}

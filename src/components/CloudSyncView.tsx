import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type FormEvent,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  ArrowDownToLine,
  ArrowUpFromLine,
  Cloud,
  FolderOpen,
  LockKeyhole,
  RefreshCw,
  ShieldCheck,
  X,
} from "lucide-react";
import { useI18n } from "../I18nContext";
import { formatFileSize } from "../fileTransfer";
import type { CloudProvider, CloudSnapshot, CloudSyncFolders } from "../cloudSync";
import type { VaultConfig, Workspace } from "../types";
import { Modal } from "./Modal";
import type { DataDirectoryInfo } from "./StorageSettings";
import { VaultView } from "./VaultView";
import "./CloudSyncView.css";

interface Props {
  workspace: Workspace;
  desktop: boolean;
  available: boolean;
  active: boolean;
  onSaveConfig(config: VaultConfig, expectedDirectory: string): Promise<void>;
  onImport(workspace: Workspace, source: string, onAccepted?: () => void): void;
  onOpenSettings(): void;
  onEnabledChange(enabled: boolean): void;
  notify(message: string): void;
}

const providers = [
  ["icloud", "iCloud Drive"],
  ["google", "Google Drive"],
  ["onedrive", "OneDrive"],
  ["openbao", "OpenBao"],
] as const;

interface Scope {
  revision: number;
  provider: CloudProvider | "openbao";
  directory: string;
}

export function CloudSyncView(props: Props) {
  const { t, language } = useI18n();
  const [provider, setProvider] = useState<CloudProvider | "openbao">("icloud");
  const [info, setInfo] = useState<DataDirectoryInfo | null>(null);
  const [syncEnabled, setSyncEnabled] = useState<boolean | null>(null);
  const [switching, setSwitching] = useState(false);
  const [folders, setFolders] = useState<CloudSyncFolders>({
    icloud: "",
    google: "",
    onedrive: "",
  });
  const [snapshots, setSnapshots] = useState<CloudSnapshot[]>([]);
  const [selected, setSelected] = useState("");
  const [loading, setLoading] = useState(false);
  const [reload, setReload] = useState(0);
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const [passwordOpen, setPasswordOpen] = useState(false);
  const [passwordReady, setPasswordReady] = useState(false);
  const [draftPassword, setDraftPassword] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const [draftUseAppPassword, setDraftUseAppPassword] = useState(false);
  const [passwordError, setPasswordError] = useState("");
  const secret = useRef<{ password: string; useAppPassword: boolean } | null>(null);
  const current = useRef({ props, provider, syncEnabled, switching });
  current.current = { props, provider, syncEnabled, switching };
  const revision = useRef(0);
  const inFlight = useRef(false);
  const toggling = useRef(false);
  const mounted = useRef(true);
  const enabled = props.desktop && props.active && props.available;
  const cloud = provider === "openbao" ? null : provider;
  const folder = cloud === null ? "" : folders[cloud];

  function clearPassword() {
    secret.current = null;
    setPasswordReady(false);
    closePassword();
  }

  function closePassword() {
    setDraftPassword("");
    setConfirmation("");
    setPasswordError("");
    setPasswordOpen(false);
  }

  function isCurrent(scope: Scope) {
    return (
      mounted.current && revision.current === scope.revision &&
      current.current.provider === scope.provider &&
      current.current.props.active &&
      current.current.props.available &&
      current.current.props.desktop
    );
  }

  useLayoutEffect(() => {
    revision.current++;
    clearPassword();
    setInfo(null);
    setSyncEnabled(null);
    setSwitching(false);
    setSnapshots([]);
    setSelected("");
    setError("");
  }, [provider, props.active, props.available, props.desktop]);

  useLayoutEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      revision.current++;
      secret.current = null;
    };
  }, []);

  useEffect(() => {
    if (!enabled) {
      setLoading(false);
      return;
    }
    let cancelled = false;
    const expectedRevision = revision.current;
    setLoading(true);
    setError("");
    void (async () => {
      const directory = await invoke<DataDirectoryInfo>("get_data_directory");
      if (cancelled || expectedRevision !== revision.current) return;
      const scope: Scope = {
        revision: expectedRevision,
        provider,
        directory: directory.directory,
      };
      const nextEnabled = await invoke<boolean>("load_cloud_sync_enabled", {
        expectedDirectory: scope.directory,
      });
      if (cancelled || !isCurrent(scope)) return;
      setInfo(directory);
      setSyncEnabled(nextEnabled);
      props.onEnabledChange(nextEnabled);
      if (!nextEnabled || cloud === null) return;
      const nextFolders = await invoke<CloudSyncFolders>("load_cloud_sync_folders", {
        expectedDirectory: scope.directory,
      });
      if (cancelled || !isCurrent(scope)) return;
      if (nextFolders[cloud] !== folder) clearPassword();
      setFolders(nextFolders);
      setDraftUseAppPassword(directory.protection === "password");
      if (nextFolders[cloud] === "") {
        setSnapshots([]);
        setSelected("");
        return;
      }
      const nextSnapshots = await invoke<CloudSnapshot[]>("list_cloud_sync_snapshots", {
        provider: cloud,
        expectedDirectory: scope.directory,
      });
      if (cancelled || !isCurrent(scope)) return;
      setSnapshots(nextSnapshots);
      setSelected((previous) =>
        nextSnapshots.some((item) => item.id === previous) ? previous : "",
      );
    })().catch((cause) => {
      if (!cancelled && expectedRevision === revision.current) setError(String(cause));
    }).finally(() => {
      if (!cancelled && expectedRevision === revision.current) setLoading(false);
    });
    return () => {
      cancelled = true;
    };
  }, [enabled, provider, reload]);

  async function changeEnabled(next: boolean) {
    if (!enabled || info === null || toggling.current) return;
    const scope: Scope = {
      revision: revision.current,
      provider,
      directory: info.directory,
    };
    if (!isCurrent(scope)) return;
    scope.revision = ++revision.current;
    toggling.current = true;
    setSwitching(true);
    clearPassword();
    setError("");
    try {
      await invoke("set_cloud_sync_enabled", {
        enabled: next,
        expectedDirectory: scope.directory,
      });
      props.onEnabledChange(next);
      if (!isCurrent(scope)) return;
      setSyncEnabled(next);
      setSnapshots([]);
      setSelected("");
      if (next) setReload((value) => value + 1);
    } catch (cause) {
      if (isCurrent(scope)) setError(String(cause));
    } finally {
      toggling.current = false;
      if (isCurrent(scope)) {
        setSwitching(false);
        setLoading(false);
      }
    }
  }

  async function act(name: string, action: (scope: Scope) => Promise<void>) {
    if (!enabled || cloud === null || info === null || loading || inFlight.current) return;
    const scope: Scope = {
      revision: revision.current,
      provider: cloud,
      directory: info.directory,
    };
    if (!isCurrent(scope)) return;
    if (!current.current.syncEnabled || current.current.switching) return;
    inFlight.current = true;
    setBusy(name);
    setError("");
    try {
      await action(scope);
    } catch (cause) {
      if (isCurrent(scope)) setError(String(cause));
    } finally {
      inFlight.current = false;
      if (mounted.current) setBusy("");
    }
  }

  async function chooseFolder() {
    await act("folder", async (scope) => {
      const path = await invoke<string | null>("pick_cloud_sync_folder", {
        provider: scope.provider,
        expectedDirectory: scope.directory,
      });
      if (!isCurrent(scope) || path === null) return;
      clearPassword();
      setFolders((previous) => ({ ...previous, [scope.provider]: path }));
      setSnapshots([]);
      setSelected("");
      setReload((value) => value + 1);
    });
  }

  function openPassword() {
    if (!enabled || !syncEnabled || switching || cloud === null || info === null || inFlight.current) return;
    if (!isCurrent({
      revision: revision.current,
      provider: cloud,
      directory: info.directory,
    })) return;
    setDraftPassword("");
    setConfirmation("");
    setPasswordError("");
    setDraftUseAppPassword(
      secret.current === null
        ? info.protection === "password"
        : secret.current.useAppPassword,
    );
    setPasswordOpen(true);
  }

  async function acceptPassword(event: FormEvent) {
    event.preventDefault();
    const length = Array.from(draftPassword).length;
    if (length < 8 || length > 32) {
      setPasswordError(t("同步口令需为 8–32 个字符。"));
      return;
    }
    if (draftPassword !== confirmation) {
      setPasswordError(t("两次输入的同步口令不一致。"));
      return;
    }
    const password = draftPassword;
    const useAppPassword = draftUseAppPassword;
    await act("password", async (scope) => {
      try {
        await invoke("check_cloud_sync_password", {
          password,
          useAppPassword,
          expectedDirectory: scope.directory,
        });
      } catch (cause) {
        if (isCurrent(scope)) setPasswordError(String(cause));
        return;
      }
      if (!isCurrent(scope)) return;
      secret.current = { password, useAppPassword };
      setPasswordReady(true);
      setDraftPassword("");
      setConfirmation("");
      setPasswordOpen(false);
    });
  }

  async function saveSnapshot() {
    const encryption = secret.current;
    if (encryption === null) {
      openPassword();
      return;
    }
    await act("save", async (scope) => {
      const saved = await invoke<CloudSnapshot>("save_cloud_sync_snapshot", {
        provider: scope.provider,
        expectedDirectory: scope.directory,
        password: encryption.password,
        useAppPassword: encryption.useAppPassword,
      });
      if (!isCurrent(scope)) return;
      setSnapshots((previous) => [saved, ...previous]);
      setSelected(saved.id);
      props.notify(t("已保存到同步文件夹；云端同步由网盘客户端完成。"));
    });
  }

  async function readSnapshot() {
    const encryption = secret.current;
    if (encryption === null) {
      openPassword();
      return;
    }
    if (selected === "") return;
    const id = selected;
    await act("read", async (scope) => {
      const next = await invoke<Workspace>("read_cloud_sync_snapshot", {
        provider: scope.provider,
        id,
        password: encryption.password,
        expectedDirectory: scope.directory,
      });
      if (!isCurrent(scope)) return;
      const name = providers.find(([value]) => value === scope.provider)![1];
      props.onImport(next, t("{provider} · 快照 {name}", { provider: name, name: id }));
    });
  }

  const blocked = !enabled || !syncEnabled || switching || loading || busy !== "" || info === null;
  if (!syncEnabled || switching || !enabled || info === null) {
    return (
      <div className="cloud-sync-page">
        <div className="cloud-sync-toolbar">
          <h2>
            <Cloud size={17} />
            {t("云端同步")}
          </h2>
        </div>
        <section className="panel cloud-sync-gate">
          <p>
            {syncEnabled === null
              ? t("尚未读取云端同步设置。")
              : t("云端同步默认关闭，开启后可使用 OpenBao、iCloud Drive、Google Drive 或 OneDrive。")}
          </p>
          {!props.desktop && (
            <p className="form-error">{t("请在桌面应用中使用文件同步。")}</p>
          )}
          {props.desktop && !props.available && (
            <p className="form-error">{t("请先解锁本地工作区，再使用云端同步。")}</p>
          )}
          {error !== "" && (
            <p className="form-error" role="alert">{error}</p>
          )}
          <div className="cloud-sync-actions">
            {syncEnabled !== null && (
              <button
                type="button"
                className="button primary"
                disabled={!enabled || info === null || loading || switching}
                onClick={() => changeEnabled(true)}
              >
                {loading || switching ? t("处理中…") : t("开启云端同步")}
              </button>
            )}
            {syncEnabled === null && (
              <button
                type="button"
                className="icon-button"
                disabled={!enabled || loading || switching}
                title={t("刷新")}
                aria-label={t("刷新")}
                onClick={() => setReload((value) => value + 1)}
              >
                <RefreshCw size={15} />
              </button>
            )}
          </div>
        </section>
      </div>
    );
  }
  const vaultScope: Scope = {
    revision: revision.current,
    provider: "openbao",
    directory: info.directory,
  };
  function vaultActive() {
    return isCurrent(vaultScope) &&
      current.current.syncEnabled === true && !current.current.switching;
  }
  return (
    <div className="cloud-sync-page">
      <div className="cloud-sync-toolbar">
        <h2>
          <Cloud size={17} />
          {t("云端同步")}
        </h2>
        <button
          type="button"
          className="button secondary cloud-sync-disable"
          disabled={switching}
          onClick={() => changeEnabled(false)}
        >
          {t("关闭云端同步")}
        </button>
      </div>
      {error !== "" && (
        <p className="form-error" role="alert">{error}</p>
      )}
      <div
        className="cloud-sync-providers"
        role="group"
        aria-label={t("云端同步")}
      >
        {providers.map(([value, name]) => (
          <button
            key={value}
            type="button"
            className="button secondary"
            aria-pressed={provider === value}
            disabled={busy !== ""}
            onClick={() => setProvider(value)}
          >
            {name}
          </button>
        ))}
      </div>
      {provider === "openbao" ? (
        <VaultView
          {...props}
          expectedDirectory={info.directory}
          isActive={vaultActive}
          onImport={(next, source, onAccepted) => {
            if (!vaultActive()) return;
            props.onImport(next, source, onAccepted);
          }}
          notify={(message) => {
            if (vaultActive()) props.notify(message);
          }}
        />
      ) : (
        <>
          <p className="cloud-sync-policy">
            <ShieldCheck size={15} />
            {t("同步文件不包含 SSH 密码、私钥或网盘登录信息；同步口令不会保存。")}
          </p>
          {!props.desktop && (
            <p className="form-error">{t("请在桌面应用中使用文件同步。")}</p>
          )}
          {props.desktop && !props.available && (
            <p className="form-error">
              {t("请先解锁本地工作区，再使用云端同步。")}
            </p>
          )}
          <section className="panel cloud-sync-config">
            <div className="cloud-sync-folder">
              <div>
                <span className="cloud-sync-label">{t("同步目录")}</span>
                <code title={folder}>
                  {folder === "" ? t("尚未选择同步文件夹。") : folder}
                </code>
              </div>
              <button
                type="button"
                className="button secondary"
                disabled={blocked}
                onClick={chooseFolder}
              >
                <FolderOpen size={14} />
                {t("选择同步文件夹")}
              </button>
            </div>
            <div className="cloud-sync-password">
              <span>
                <LockKeyhole size={14} />
                {t("加密口令")}
              </span>
              <span className="muted">
                {passwordReady
                  ? t("已设置，仅当前页面有效")
                  : t("请先设置同步加密口令。")}
              </span>
              <button
                type="button"
                className="button secondary"
                disabled={blocked}
                onClick={openPassword}
              >
                {passwordReady ? t("更换口令") : t("设置口令")}
              </button>
            </div>
            <p className="cloud-sync-help">
              {t("先启用对应网盘客户端，再选择它的同步文件夹。")}
            </p>
          </section>
          <section className="panel cloud-sync-snapshot-panel">
            <div className="cloud-sync-actions">
              <h3>
                {t("快照列表")} <span>{snapshots.length}</span>
              </h3>
              <button
                type="button"
                className="icon-button"
                disabled={blocked || folder === ""}
                title={t("刷新")}
                aria-label={t("刷新")}
                onClick={() => {
                  if (!inFlight.current) setReload((value) => value + 1);
                }}
              >
                <RefreshCw size={15} />
              </button>
              <div className="cloud-sync-actions-end">
                <button
                  type="button"
                  className="button secondary"
                  disabled={blocked || folder === "" || selected === ""}
                  onClick={readSnapshot}
                >
                  <ArrowDownToLine size={14} />
                  {busy === "read" ? t("正在读取快照…") : t("读取并预览")}
                </button>
                <button
                  type="button"
                  className="button primary"
                  disabled={blocked || folder === ""}
                  onClick={saveSnapshot}
                >
                  <ArrowUpFromLine size={14} />
                  {busy === "save" ? t("保存中…") : t("保存快照")}
                </button>
              </div>
            </div>
            <div className="cloud-sync-snapshots">
              {loading ? (
                <p className="cloud-sync-empty">{t("正在读取快照…")}</p>
              ) : snapshots.length === 0 ? (
                <p className="cloud-sync-empty">{t("未找到同步快照。")}</p>
              ) : (
                <table>
                  <thead>
                    <tr>
                      <th aria-label={t("选择快照")} />
                      <th>{t("快照文件")}</th>
                      <th>{t("修改时间")}</th>
                      <th>{t("大小")}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {snapshots.map((snapshot) => (
                      <tr
                        key={snapshot.id}
                        data-selected={selected === snapshot.id}
                        onClick={() => {
                          if (!blocked) setSelected(snapshot.id);
                        }}
                      >
                        <td>
                          <input
                            type="radio"
                            name="cloud-sync-snapshot"
                            checked={selected === snapshot.id}
                            aria-label={snapshot.name}
                            disabled={blocked}
                            onChange={() => setSelected(snapshot.id)}
                          />
                        </td>
                        <td><code>{snapshot.name}</code></td>
                        <td>
                          {new Date(snapshot.modifiedAt).toLocaleString(language)}
                        </td>
                        <td>{formatFileSize(snapshot.size)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </div>
            <p className="cloud-sync-help">
              {t("读取快照只会打开导入预览，确认后才合并到当前空间。")}
            </p>
          </section>
          {passwordOpen && enabled && (
            <Modal
              labelledBy="cloud-sync-password-title"
              onClose={closePassword}
              preventClose={busy === "password"}
            >
              <section className="modal cloud-sync-password-modal">
                <header className="modal-title">
                  <h2 id="cloud-sync-password-title">{t("设置同步加密口令")}</h2>
                  <button
                    type="button"
                    className="icon-button"
                    disabled={busy === "password"}
                    title={t("关闭")}
                    aria-label={t("关闭")}
                    onClick={closePassword}
                  >
                    <X size={17} />
                  </button>
                </header>
                <form onSubmit={acceptPassword}>
                  <p className="cloud-sync-help">{t("8–32 个字符，区分大小写。")}</p>
                  <label className="cloud-sync-master-choice">
                    <input
                      type="checkbox"
                      checked={draftUseAppPassword}
                      disabled={busy === "password" || info?.protection !== "password"}
                      onChange={(event) => {
                        setDraftUseAppPassword(event.target.checked);
                        setPasswordError("");
                      }}
                    />
                    {t("使用应用主密码")}
                  </label>
                  {info?.protection !== "password" && (
                    <p className="cloud-sync-help">
                      {t("尚未设置应用主密码，可使用独立口令，或前往系统设置。")}
                      <button
                        type="button"
                        className="button secondary"
                        onClick={() => {
                          clearPassword();
                          props.onOpenSettings();
                        }}
                      >
                        {t("打开系统设置")}
                      </button>
                    </p>
                  )}
                  <label>
                    {draftUseAppPassword ? t("应用主密码") : t("加密口令")}
                    <input
                      type="password"
                      value={draftPassword}
                      disabled={busy === "password"}
                      autoComplete="off"
                      autoCapitalize="none"
                      spellCheck={false}
                      onChange={(event) => {
                        setDraftPassword(event.target.value);
                        setPasswordError("");
                      }}
                    />
                  </label>
                  <label>
                    {t("再次输入口令")}
                    <input
                      type="password"
                      value={confirmation}
                      disabled={busy === "password"}
                      autoComplete="off"
                      autoCapitalize="none"
                      spellCheck={false}
                      onChange={(event) => {
                        setConfirmation(event.target.value);
                        setPasswordError("");
                      }}
                    />
                  </label>
                  <p className="cloud-sync-help">
                    {t("更改应用主密码不会重新加密已有快照，旧快照仍需原口令。")}
                  </p>
                  {passwordError !== "" && (
                    <p className="form-error" role="alert">{passwordError}</p>
                  )}
                  <footer className="modal-actions">
                    <button
                      type="button"
                      className="button secondary"
                      disabled={busy === "password"}
                      onClick={closePassword}
                    >
                      {t("取消")}
                    </button>
                    <button
                      type="submit"
                      className="button primary"
                      disabled={busy === "password"}
                    >
                      {busy === "password" ? t("处理中…") : t("设置口令")}
                    </button>
                  </footer>
                </form>
              </section>
            </Modal>
          )}
        </>
      )}
    </div>
  );
}

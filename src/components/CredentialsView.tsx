import { useI18n } from "../I18nContext";
import { useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  ChevronDown,
  FileKey2,
  FolderOpen,
  KeyRound,
  Link2,
  Pencil,
  Plus,
  Trash2,
} from "lucide-react";
import type { Credential, Host } from "../types";
import { RightDrawer } from "./RightDrawer";
import "./LibraryViews.css";
import "./CredentialsView.css";
interface Props {
  active: boolean;
  credentials: Credential[];
  loading: boolean;
  loadError: string;
  onRetry(): void;
  hosts: Host[];
  onSave(
    credential: Credential,
    password?: string,
    privateKey?: string,
  ): Promise<void>;
  onDelete(id: string): Promise<void>;
  onEditHost(host: Host): void;
  onBeginEdit(): void;
}
const credentialLabels = {
  sshKey: "SSH 公私钥",
  password: "用户名与密码",
} as const satisfies Record<Credential["kind"], string>;
export function CredentialsView({
  active,
  credentials,
  loading,
  loadError,
  onRetry,
  hosts,
  onSave,
  onDelete,
  onEditHost,
  onBeginEdit,
}: Props) {
  const { t } = useI18n();
  const [draft, setDraft] = useState<Credential | null>(null);
  const [editingExisting, setEditingExisting] = useState(false);
  const [password, setPassword] = useState("");
  const [privateKey, setPrivateKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [picking, setPicking] = useState(false);
  const [error, setError] = useState("");
  const [actionError, setActionError] = useState("");
  const [deleting, setDeleting] = useState<string | null>(null);
  const [menuOpen, setMenuOpen] = useState(false);
  const newMenu = useRef<HTMLDivElement>(null);
  const newButton = useRef<HTMLButtonElement>(null);
  const blocked = busy || picking || loading;
  const savedCredential =
    draft === null
      ? undefined
      : credentials.find((credential) => credential.id === draft.id);
  const hasStoredPrivateKey =
    savedCredential?.kind === "sshKey" &&
    savedCredential.storedPrivateKey === true;
  const directKeys = new Map<string, Host[]>();
  for (const host of hosts) {
    if (!host.identityFile || host.credentialId) continue;
    const references = directKeys.get(host.identityFile);
    if (references === undefined) directKeys.set(host.identityFile, [host]);
    else references.push(host);
  }
  useLayoutEffect(() => {
    if (!menuOpen) return;
    const element = newMenu.current!;
    element.querySelector<HTMLButtonElement>('[role="menuitem"]')!.focus();
    function dismiss(event: PointerEvent) {
      if (!element.contains(event.target as Node)) setMenuOpen(false);
    }
    document.addEventListener("pointerdown", dismiss);
    return () => document.removeEventListener("pointerdown", dismiss);
  }, [menuOpen]);
  function edit(credential: Credential, existing: boolean) {
    onBeginEdit();
    setDraft({ ...credential });
    setEditingExisting(existing);
    setPassword("");
    setPrivateKey("");
    setError("");
    setDeleting(null);
    setMenuOpen(false);
  }
  function create(kind: Credential["kind"]) {
    const common = { id: crypto.randomUUID(), name: "", username: "" };
    edit(
      kind === "sshKey"
        ? { ...common, kind, identityFile: "", storedPrivateKey: true }
        : { ...common, kind },
      false,
    );
  }
  function close() {
    setDraft(null);
    setPassword("");
    setPrivateKey("");
    setError("");
  }
  function editHost(host: Host) {
    close();
    onEditHost(host);
  }
  async function pickKeyReference() {
    if (draft === null || draft.kind !== "sshKey") return;
    setPicking(true);
    setError("");
    try {
      const path = await invoke<string | null>("pick_identity_file");
      if (path !== null) {
        setDraft({ ...draft, identityFile: path, storedPrivateKey: undefined });
        setPrivateKey("");
      }
    } catch (cause) {
      setError(String(cause));
    } finally {
      setPicking(false);
    }
  }
  async function pickPrivateKey() {
    if (draft === null || draft.kind !== "sshKey") return;
    setPicking(true);
    setError("");
    try {
      const privateKey = await invoke<string | null>("read_private_key_file");
      if (privateKey !== null) {
        setPrivateKey(privateKey);
        setDraft({ ...draft, storedPrivateKey: true, identityFile: "" });
      }
    } catch (cause) {
      setError(String(cause));
    } finally {
      setPicking(false);
    }
  }
  async function pickPublicKey() {
    if (draft === null || draft.kind !== "sshKey") return;
    setPicking(true);
    setError("");
    try {
      const publicKey = await invoke<string | null>("read_public_key_file");
      if (publicKey !== null) setDraft({ ...draft, publicKey });
    } catch (cause) {
      setError(String(cause));
    } finally {
      setPicking(false);
    }
  }
  async function save(event: FormEvent) {
    event.preventDefault();
    if (draft === null) return;
    if (editingExisting && !credentials.some((item) => item.id === draft.id)) {
      setError(t("这个凭据已被删除，请关闭编辑面板后重新创建。"));
      return;
    }
    if (!draft.name.trim()) {
      setError(t("请填写凭据名称。"));
      return;
    }
    if (draft.kind === "password" && !draft.username) {
      setError(t("请填写用户名。"));
      return;
    }
    if (draft.kind === "sshKey") {
      if (
        draft.storedPrivateKey === true &&
        !hasStoredPrivateKey &&
        !privateKey.trim()
      ) {
        setError(t("请选择文件或粘贴 SSH 私钥。"));
        return;
      }
      if (draft.storedPrivateKey !== true && !draft.identityFile.trim()) {
        setError(t("请选择本地私钥文件。"));
        return;
      }
      if (
        draft.publicKey !== undefined &&
        /-----BEGIN [^-]*PRIVATE KEY-----/.test(draft.publicKey)
      ) {
        setError(t("公钥文本不能包含私钥，请在私钥区域粘贴。"));
        return;
      }
    }
    setBusy(true);
    setError("");
    try {
      await onSave(
        draft,
        draft.kind === "password" && password !== "" ? password : undefined,
        draft.kind === "sshKey" &&
          draft.storedPrivateKey === true &&
          privateKey !== ""
          ? privateKey
          : undefined,
      );
      setDraft((current) => (current?.id === draft.id ? null : current));
      setPassword("");
      setPrivateKey("");
    } catch (cause) {
      setError(String(cause));
    } finally {
      setBusy(false);
    }
  }
  async function remove(id: string) {
    setBusy(true);
    setActionError("");
    try {
      await onDelete(id);
      if (draft?.id === id) close();
      setDeleting(null);
    } catch (cause) {
      setActionError(String(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="library-workspace credentials-view">
      <div className="library-content">
        <div className="library-page">
          <div className="page-intro">
            <h2 className="library-heading">
              {t("凭据库")}
              {!loading && loadError === "" && (
                <span>{credentials.length}</span>
              )}
            </h2>
            <div className="credentials-new" ref={newMenu}>
              <button
                ref={newButton}
                type="button"
                className="button primary"
                aria-haspopup="menu"
                aria-expanded={menuOpen}
                disabled={blocked}
                onClick={() => setMenuOpen((current) => !current)}
                onKeyDown={(event) => {
                  if (event.key !== "ArrowDown") return;
                  event.preventDefault();
                  setMenuOpen(true);
                }}
              >
                <Plus size={15} />
                {t("新建凭据")}
                <ChevronDown size={13} />
              </button>
              {menuOpen && (
                <div
                  className="credentials-new-menu"
                  role="menu"
                  aria-label={t("新建凭据类型")}
                  onKeyDown={(event) => {
                    event.stopPropagation();
                    if (event.key === "Escape") {
                      event.preventDefault();
                      setMenuOpen(false);
                      newButton.current!.focus();
                      return;
                    }
                    if (event.key === "Tab") {
                      setMenuOpen(false);
                      newButton.current!.focus();
                      return;
                    }
                    if (
                      !["ArrowDown", "ArrowUp", "Home", "End"].includes(
                        event.key,
                      )
                    )
                      return;
                    event.preventDefault();
                    const items = [
                      ...event.currentTarget.querySelectorAll<HTMLButtonElement>(
                        "button",
                      ),
                    ];
                    const current = items.indexOf(
                      document.activeElement as HTMLButtonElement,
                    );
                    const next =
                      event.key === "Home"
                        ? 0
                        : event.key === "End"
                          ? items.length - 1
                          : (current +
                              (event.key === "ArrowDown" ? 1 : -1) +
                              items.length) %
                            items.length;
                    items[next].focus();
                  }}
                >
                  <button
                    type="button"
                    role="menuitem"
                    onClick={() => create("sshKey")}
                  >
                    <FileKey2 size={15} />
                    {t("SSH 公私钥")}
                  </button>
                  <button
                    type="button"
                    role="menuitem"
                    onClick={() => create("password")}
                  >
                    <KeyRound size={15} />
                    {t("用户名与密码")}
                  </button>
                </div>
              )}
            </div>
          </div>
          {loadError !== "" && (
            <div className="storage-error">
              <p className="form-error" role="alert">
                {loadError}
              </p>
              <button
                className="button secondary small"
                type="button"
                disabled={loading}
                onClick={onRetry}
              >
                {t("重新读取凭据")}
              </button>
            </div>
          )}
          {loading && (
            <p className="small muted" role="status">
              {t("正在读取凭据…")}
            </p>
          )}
          {actionError && (
            <p className="lv-error" role="alert">
              {actionError}
            </p>
          )}
          {!loading &&
            loadError === "" &&
            (credentials.length === 0 ? (
              <div className="credentials-empty">
                <KeyRound size={22} />
                <h2>{t("尚无凭据")}</h2>
                <p>
                  {t("新建 SSH 密钥引用或用户名与密码，然后在主机中选择。")}
                </p>
              </div>
            ) : (
              <div className="credentials-grid">
                {credentials.map((credential) => {
                  const referenced = hosts.some(
                    (host) => host.credentialId === credential.id,
                  );
                  return (
                    <article
                      className={`panel credential-card${draft?.id === credential.id ? " is-editing" : ""}`}
                      key={credential.id}
                    >
                      <button
                        type="button"
                        className="credential-card-main"
                        disabled={blocked}
                        onClick={() => edit(credential, true)}
                      >
                        {credential.kind === "sshKey" ? (
                          <FileKey2 size={21} />
                        ) : (
                          <KeyRound size={21} />
                        )}
                        <span className="credential-card-info">
                          <span
                            className="credential-card-name"
                            title={credential.name}
                          >
                            {credential.name}
                          </span>
                          <span className="tag">
                            {t(credentialLabels[credential.kind])}
                          </span>
                        </span>
                      </button>
                      <div className="credential-card-actions">
                        <button
                          type="button"
                          className="lv-icon-button"
                          aria-label={t("编辑 {value0}", {
                            value0: credential.name,
                          })}
                          disabled={blocked}
                          onClick={() => edit(credential, true)}
                        >
                          <Pencil size={14} />
                        </button>
                        <button
                          type="button"
                          className="lv-icon-button"
                          aria-label={t("删除 {value0}", {
                            value0: credential.name,
                          })}
                          disabled={blocked || referenced}
                          title={
                            referenced
                              ? t(
                                  "仍有主机引用此凭据，请先修改这些主机的认证配置。",
                                )
                              : t("删除 {value0}", {
                                  value0: credential.name,
                                })
                          }
                          onClick={() => {
                            setDeleting(credential.id);
                            setActionError("");
                          }}
                        >
                          <Trash2 size={14} />
                        </button>
                      </div>
                      {deleting === credential.id && (
                        <div className="credential-delete">
                          <span>{t("删除这个凭据？")}</span>
                          <button
                            type="button"
                            className="button danger"
                            disabled={blocked || referenced}
                            onClick={() => void remove(credential.id)}
                          >
                            {t("删除")}
                          </button>
                          <button
                            type="button"
                            className="button secondary"
                            disabled={blocked}
                            onClick={() => setDeleting(null)}
                          >
                            {t("取消")}
                          </button>
                        </div>
                      )}
                    </article>
                  );
                })}
              </div>
            ))}
          {directKeys.size > 0 && (
            <section className="credentials-direct">
              <div className="lv-section-title">
                <h2>{t("主机直接引用")}</h2>
                <span className="small muted">
                  {directKeys.size}
                  {t("个私钥文件")}
                </span>
              </div>
              <div className="credentials-grid">
                {Array.from(directKeys, ([path, references]) => (
                  <article
                    className="panel credential-card credential-direct-card"
                    key={path}
                  >
                    <div className="credential-card-main">
                      <Link2 size={21} aria-hidden="true" />
                      <div className="credential-card-info">
                        <span className="credential-card-name" title={path}>
                          {path}
                        </span>
                        <div className="credential-references">
                          {references.map((host) => (
                            <button
                              type="button"
                              className="tag credential-host"
                              key={host.id}
                              disabled={blocked}
                              title={host.name}
                              onClick={() => editHost(host)}
                            >
                              <span className="truncate">{host.name}</span>
                              <Pencil size={10} aria-hidden="true" />
                            </button>
                          ))}
                        </div>
                      </div>
                    </div>
                  </article>
                ))}
              </div>
            </section>
          )}
        </div>
      </div>
      {draft !== null && (
        <RightDrawer
          active={active}
          key={draft.id}
          title={editingExisting ? t("编辑凭据") : t("新建凭据")}
          description={t(credentialLabels[draft.kind])}
          onClose={close}
          preventClose={blocked}
        >
          <form
            className="drawer-form credentials-editor"
            onSubmit={(event) => void save(event)}
          >
            <div className="drawer-fields">
              <fieldset className="drawer-fieldset" disabled={blocked}>
                <label>
                  {t("名称")}
                  <input
                    required
                    value={draft.name}
                    maxLength={160}
                    onChange={(event) =>
                      setDraft({ ...draft, name: event.target.value })
                    }
                    placeholder={
                      draft.kind === "sshKey"
                        ? t("例如：服务器密钥")
                        : t("例如：部署账号")
                    }
                  />
                </label>
                {draft.kind === "password" && (
                  <label>
                    {t("用户名")}
                    <input
                      required
                      value={draft.username}
                      onChange={(event) =>
                        setDraft({ ...draft, username: event.target.value })
                      }
                      autoCapitalize="none"
                      autoComplete="off"
                      spellCheck={false}
                      placeholder="deploy"
                    />
                  </label>
                )}
                {draft.kind === "sshKey" ? (
                  <>
                    <label>
                      <span className="credential-field-heading">
                        <span>{t("私钥文本")}</span>
                        <button
                          type="button"
                          className="button secondary credential-key-picker"
                          onClick={() => void pickPrivateKey()}
                          aria-label={t("从文件选择私钥")}
                        >
                          <FolderOpen size={13} />
                          {t("从文件选择")}
                        </button>
                      </span>
                      <textarea
                        required={
                          draft.storedPrivateKey === true &&
                          !hasStoredPrivateKey
                        }
                        rows={6}
                        value={privateKey}
                        maxLength={65536}
                        onChange={(event) => {
                          setPrivateKey(event.target.value);
                          if (
                            event.target.value !== "" &&
                            draft.storedPrivateKey !== true
                          )
                            setDraft({
                              ...draft,
                              storedPrivateKey: true,
                              identityFile: "",
                            });
                        }}
                        autoComplete="off"
                        autoCapitalize="none"
                        spellCheck={false}
                        placeholder={
                          draft.storedPrivateKey !== true
                            ? t(
                                "当前引用本地文件；输入或导入文本将改为本机加密保存",
                              )
                            : hasStoredPrivateKey
                              ? t("留空保留已保存的私钥")
                              : "-----BEGIN OPENSSH PRIVATE KEY-----"
                        }
                        className="credential-private-key"
                      />
                      <span className="field-hint">
                        {draft.storedPrivateKey !== true
                          ? t("当前只保存下方文件路径，不读取或复制私钥内容。")
                          : t(
                              "{value0}私钥仅加密保存在本机，不进入导出或 Vault。",
                              {
                                value0: hasStoredPrivateKey
                                  ? t("已有私钥不会回显。")
                                  : t("选择文件导入或直接粘贴。"),
                              },
                            )}
                      </span>
                    </label>
                    <div className="credential-key-reference">
                      {draft.storedPrivateKey !== true ? (
                        <span className="field-hint">
                          {t("仅引用本地文件：")}
                          <code>{draft.identityFile}</code>
                        </span>
                      ) : (
                        <span className="field-hint">
                          {t(
                            "OpenSSH／未加密 PEM 可导入；加密 PEM 使用文件引用。",
                          )}
                        </span>
                      )}
                      <button
                        type="button"
                        className="button secondary credential-key-picker"
                        onClick={() => void pickKeyReference()}
                      >
                        {draft.storedPrivateKey !== true
                          ? t("更换文件引用")
                          : t("仅引用本地文件")}
                      </button>
                    </div>
                    <label>
                      <span className="credential-field-heading">
                        <span>
                          {t("公钥文本")}
                          <span className="field-hint">{t("可选")}</span>
                        </span>
                        <button
                          type="button"
                          className="button secondary credential-key-picker"
                          onClick={() => void pickPublicKey()}
                          aria-label={t("从文件选择公钥")}
                        >
                          <FolderOpen size={13} />
                          {t("从文件选择")}
                        </button>
                      </span>
                      <textarea
                        rows={4}
                        maxLength={16384}
                        value={
                          draft.publicKey === undefined ? "" : draft.publicKey
                        }
                        onChange={(event) =>
                          setDraft({
                            ...draft,
                            publicKey:
                              event.target.value === ""
                                ? undefined
                                : event.target.value,
                          })
                        }
                        spellCheck={false}
                        placeholder="ssh-ed25519 AAAA…"
                        className="credential-public-key"
                      />
                    </label>
                  </>
                ) : (
                  <label>
                    {editingExisting ? t("更新密码") : t("密码")}
                    <input
                      type="password"
                      value={password}
                      required={!editingExisting}
                      maxLength={1022}
                      onChange={(event) => setPassword(event.target.value)}
                      autoComplete="new-password"
                      placeholder={
                        editingExisting ? t("留空保留原密码") : t("输入密码")
                      }
                    />
                    <span className="field-hint">
                      {editingExisting
                        ? t("已保存的密码不会回显；留空保持不变。")
                        : t("保存后不会回显，连接时按需使用。")}
                    </span>
                  </label>
                )}
                <p className="small muted">{t("由应用统一加密保存。")}</p>
                {error && (
                  <p className="lv-error" role="alert">
                    {error}
                  </p>
                )}
              </fieldset>
            </div>
            <footer className="drawer-actions">
              <button
                type="button"
                className="button secondary"
                disabled={blocked}
                onClick={close}
              >
                {t("取消")}
              </button>
              <button
                type="submit"
                className="button primary"
                disabled={blocked}
              >
                {busy
                  ? t("保存中…")
                  : picking
                    ? t("选择文件中…")
                    : t("保存凭据")}
              </button>
            </footer>
          </form>
        </RightDrawer>
      )}
    </div>
  );
}

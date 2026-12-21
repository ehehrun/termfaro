import { useI18n } from "../I18nContext";
import {
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type FormEvent,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  ChevronDown,
  Eye,
  EyeOff,
  FileKey2,
  FolderOpen,
  KeyRound,
  LockKeyhole,
  Plus,
  Search,
  Server,
  Settings2,
  UserRound,
  X,
} from "lucide-react";
import type { Credential, Host, HostProtocol } from "../types";
import type { CustomTheme } from "../appTheme";
import { hostIcons, type HostIconId } from "../hostIcons";
import { HostIcon } from "./HostIcon";
import { connectionIconColor } from "../connectionIconColor";
import { isDirectSsh, sameHostConnection } from "../hostIdentity";
import { ChoiceField } from "./ChoiceField";
import { ThemeSelect } from "./ThemeSelect";
import { RightDrawer } from "./RightDrawer";
import "./HostEditor.css";
interface Props {
  active: boolean;
  editingExisting: boolean;
  host: Host;
  credentials: Credential[];
  groups: readonly string[];
  customThemes?: readonly CustomTheme[];
  onSave(host: Host): Promise<void>;
  onSaveCredential(
    credential: Credential,
    password?: string,
    privateKey?: string,
  ): Promise<void>;
  onClose(): void;
}
export function HostEditor({
  active,
  editingExisting,
  host,
  credentials,
  groups,
  customThemes = [],
  onSave,
  onSaveCredential,
  onClose,
}: Props) {
  const { t } = useI18n();
  const [draft, setDraft] = useState(host);
  const [tagsText, setTagsText] = useState(host.tags.join(", "));
  const [password, setPassword] = useState("");
  const [privateKey, setPrivateKey] = useState("");
  const [showPassword, setShowPassword] = useState(false);
  const [keySource, setKeySource] = useState<"file" | "paste" | null>(
    host.credentialId === undefined && host.identityFile !== "" ? "file" : null,
  );
  const [picker, setPicker] = useState<"all" | "sshKey" | "addKey" | null>(
    null,
  );
  const [credentialQuery, setCredentialQuery] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [picking, setPicking] = useState(false);
  const [advanced, setAdvanced] = useState(!!(host.proxyJump || host.note));
  const [idleTimeoutChoice, setIdleTimeoutChoice] = useState(() =>
    host.idleTimeoutMinutes === undefined ? "default"
      : host.idleTimeoutMinutes === 0 ? "off"
      : [5, 15, 30, 60].includes(host.idleTimeoutMinutes)
        ? String(host.idleTimeoutMinutes) : "custom",
  );
  const pickerPanel = useRef<HTMLDivElement>(null);
  const pickerTrigger = useRef<HTMLButtonElement | null>(null);
  const credentialRemove = useRef<HTMLButtonElement>(null);
  const usernameInput = useRef<HTMLInputElement>(null);
  const actionInFlight = useRef(false);
  const newCredentialId = useRef<string | null>(null);
  const authId = useId();
  const groupListId = useId();
  const blocked = busy || picking;
  const protocol = draft.protocol ?? "ssh";
  const gateway = draft.jumpserver !== undefined || draft.jumpserverMenu === true;
  const detectIcon = isDirectSsh(draft);
  const icon =
    draft.icon ??
    (sameHostConnection(draft, host) ? host.detectedIcon : undefined);
  const field = <K extends keyof Host>(key: K, value: Host[K]) =>
    setDraft((previous) => ({ ...previous, [key]: value }));
  const selectedCredential = credentials.find(
    (credential) => credential.id === draft.credentialId,
  );
  const filteredCredentials = credentials.filter(
    (credential) =>
      (picker !== "sshKey" || credential.kind === "sshKey") &&
      (credential.kind === "password"
        ? `${credential.name} ${credential.username}`
        : credential.name
      )
        .toLocaleLowerCase()
        .includes(credentialQuery.toLocaleLowerCase()),
  );
  useLayoutEffect(() => {
    if (picker === null) return;
    pickerPanel.current!.querySelector<HTMLElement>("input, button")!.focus();
    function dismiss(event: PointerEvent) {
      const target = event.target as Node;
      if (
        !pickerPanel.current!.contains(target) &&
        !pickerTrigger.current!.contains(target)
      )
        setPicker(null);
    }
    document.addEventListener("pointerdown", dismiss);
    return () => document.removeEventListener("pointerdown", dismiss);
  }, [picker]);
  useLayoutEffect(() => {
    if (!active) setPicker(null);
  }, [active]);
  useLayoutEffect(() => {
    if (draft.credentialId !== undefined && pickerTrigger.current !== null)
      credentialRemove.current!.focus();
  }, [draft.credentialId]);
  function openPicker(
    next: "all" | "sshKey" | "addKey",
    trigger: HTMLButtonElement,
  ) {
    pickerTrigger.current = trigger;
    setCredentialQuery("");
    setPicker((current) => (current === next ? null : next));
  }
  function clearAuthentication() {
    setDraft((previous) => ({
      ...previous,
      credentialId: undefined,
      identityFile: "",
    }));
    setPassword("");
    setPrivateKey("");
    setShowPassword(false);
    setKeySource(null);
    newCredentialId.current = null;
    setError("");
  }
  function selectConnection(kind: HostProtocol | "jumpserver" | "jumpserverMenu") {
    const next = kind === "jumpserver" || kind === "jumpserverMenu" ? "ssh" : kind;
    if (next !== protocol) clearAuthentication();
    const ports = { ssh: 22, jumpserver: 2222, jumpserverMenu: 2222, telnet: 23, vnc: 5900 };
    setDraft((previous) => {
      const previousKind =
        previous.jumpserverMenu === true
          ? "jumpserverMenu"
          : previous.jumpserver === undefined
            ? (previous.protocol ?? "ssh")
            : "jumpserver";
      return {
        ...previous,
        protocol: next === "ssh" ? undefined : next,
        jumpserver:
          kind === "jumpserver" ? { asset: "", username: "" } : undefined,
        jumpserverMenu: kind === "jumpserverMenu" ? true : undefined,
        username: next === "ssh" ? previous.username : "",
        proxyJump: next === "ssh" ? previous.proxyJump : "",
        startupCommand:
          next === "ssh" && kind !== "jumpserverMenu" ? previous.startupCommand : undefined,
        idleTimeoutMinutes: next === "ssh" ? previous.idleTimeoutMinutes : undefined,
        port:
          !editingExisting && previous.port === ports[previousKind]
            ? ports[kind]
            : previous.port,
      };
    });
    if (next !== "ssh") setIdleTimeoutChoice("default");
  }
  function selectCredential(credential: Credential) {
    clearAuthentication();
    setDraft((previous) => ({
      ...previous,
      credentialId: credential.id,
      username:
        credential.kind === "password"
          ? credential.username
          : previous.username,
    }));
    setPicker(null);
  }
  async function pickKey() {
    if (actionInFlight.current) return;
    actionInFlight.current = true;
    setPicking(true);
    setPicker(null);
    setError("");
    try {
      const path = await invoke<string | null>("pick_identity_file");
      if (path !== null) {
        clearAuthentication();
        field("identityFile", path);
        setKeySource("file");
      }
    } catch (cause) {
      setError(String(cause));
    } finally {
      actionInFlight.current = false;
      setPicking(false);
    }
  }
  function pasteKey() {
    if (keySource !== "paste") {
      clearAuthentication();
      setKeySource("paste");
    }
    setPicker(null);
  }
  async function save(event: FormEvent) {
    event.preventDefault();
    if (actionInFlight.current) return;
    actionInFlight.current = true;
    setBusy(true);
    setPicker(null);
    setError("");
    let credentialSaved = false;
    try {
      if (draft.idleTimeoutMinutes !== undefined &&
        (!Number.isInteger(draft.idleTimeoutMinutes) ||
          draft.idleTimeoutMinutes < (idleTimeoutChoice === "custom" ? 1 : 0) ||
          draft.idleTimeoutMinutes > 1440))
        throw new Error(t("空闲时间需为 1–1440 分钟的整数，或选择不自动断开。"));
      if (draft.credentialId !== undefined && selectedCredential === undefined)
        throw new Error(t("所选凭据已不存在，请重新选择身份验证方式。"));
      let savedHost = {
        ...draft,
        detectedIcon: sameHostConnection(draft, host)
          ? draft.detectedIcon
          : undefined,
        username:
          selectedCredential?.kind === "password"
            ? selectedCredential.username
            : draft.username,
        tags:
          tagsText === host.tags.join(", ")
            ? host.tags
            : tagsText
                .split(",")
                .map((tag) => tag.trim())
                .filter(Boolean),
      };
      if (
        draft.credentialId === undefined &&
        (password !== "" || keySource === "paste")
      ) {
        if (newCredentialId.current === null)
          newCredentialId.current = crypto.randomUUID();
        const common = {
          id: newCredentialId.current,
          name: draft.name,
        };
        const credential: Credential =
          keySource === "paste"
            ? {
                ...common,
                kind: "sshKey",
                username: "",
                identityFile: "",
                storedPrivateKey: true,
              }
            : { ...common, kind: "password", username: draft.username };
        await onSaveCredential(
          credential,
          credential.kind === "password" ? password : undefined,
          credential.kind === "sshKey" ? privateKey : undefined,
        );
        credentialSaved = true;
        savedHost = {
          ...savedHost,
          credentialId: credential.id,
          identityFile: "",
        };
        setDraft(savedHost);
        setPassword("");
        setPrivateKey("");
        setShowPassword(false);
        setKeySource(null);
        newCredentialId.current = null;
      }
      await onSave(savedHost);
      onClose();
    } catch (cause) {
      setError(
        credentialSaved
          ? t(
              "凭据已保存到本机，主机保存失败：{value0}。可直接重试保存主机。",
              { value0: String(cause) },
            )
          : String(cause),
      );
    } finally {
      actionInFlight.current = false;
      setBusy(false);
    }
  }
  return (
    <RightDrawer
      active={active}
      title={host.name ? t("编辑主机") : t("添加主机")}
      description={t("连接信息在本机加密保存。")}
      onClose={onClose}
      preventClose={blocked}
    >
      <form
        className="drawer-form host-editor-form"
        onSubmit={(event) => void save(event)}
        onKeyDown={(event) => {
          if (picker === null) return;
          if (
            event.nativeEvent.isComposing ||
            event.nativeEvent.keyCode === 229
          )
            return;
          if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            setPicker(null);
            pickerTrigger.current!.focus();
          } else if (event.key === "Tab") {
            setPicker(null);
            pickerTrigger.current!.focus();
          }
        }}
      >
        <div className="drawer-fields">
          <fieldset
            className="drawer-fieldset host-editor-fields"
            disabled={blocked}
          >
            <label>
              {t("名称")}
              <input
                required
                autoFocus
                value={draft.name}
                onChange={(e) => field("name", e.target.value)}
                placeholder={t("例如：Production API")}
                maxLength={120}
              />
            </label>
            <label>
              {t("主机图标")}
              <span className="host-icon-select">
                <span
                  className="server-avatar"
                  style={{ backgroundColor: connectionIconColor(draft.id) }}
                >
                  {icon === undefined ? (
                    <Server size={19} />
                  ) : (
                    <HostIcon icon={icon} />
                  )}
                </span>
                <select
                  value={draft.icon === undefined ? "auto" : draft.icon}
                  onChange={(event) =>
                    field(
                      "icon",
                      event.target.value === "auto"
                        ? undefined
                        : (event.target.value as HostIconId),
                    )
                  }
                >
                  <option value="auto">
                    {detectIcon ? t("自动识别") : t("默认图标")}
                  </option>
                  {hostIcons.map((item) => (
                    <option key={item.id} value={item.id}>
                      {item.name}
                    </option>
                  ))}
                </select>
              </span>
              {detectIcon && draft.icon === undefined && (
                <span className="field-hint">{t("打开文件传输时自动识别。")}</span>
              )}
            </label>
            <div className="host-connection-method">
              <ChoiceField
                label={t("连接方式")}
                value={gateway ? "jumpserver" : protocol}
                options={[
                  {
                    value: "ssh",
                    label: t("SSH 直连"),
                    disabled: editingExisting && protocol !== "ssh",
                  },
                  {
                    value: "jumpserver",
                    label: "JumpServer",
                    disabled: editingExisting && protocol !== "ssh",
                  },
                  {
                    value: "telnet",
                    label: "Telnet",
                    disabled: editingExisting && protocol !== "telnet",
                  },
                  {
                    value: "vnc",
                    label: "VNC",
                    disabled: editingExisting && protocol !== "vnc",
                  },
                ]}
                onChange={(kind) =>
                  selectConnection(kind === "jumpserver" ? "jumpserverMenu" : kind)
                }
              />
              {gateway && (
                <ChoiceField
                  label={t("JumpServer 模式")}
                  hideLabel
                  value={draft.jumpserverMenu === true ? "jumpserverMenu" : "jumpserver"}
                  options={[
                    { value: "jumpserverMenu", label: t("交互菜单") },
                    { value: "jumpserver", label: t("资产直连") },
                  ]}
                  onChange={selectConnection}
                />
              )}
              {protocol !== "ssh" && (
                <span className="field-hint">{t("此连接不加密，请在可信网络中使用。")}</span>
              )}
              {draft.jumpserverMenu === true && (
                <span className="field-hint">
                  {t("先登录网关，再手动输入目标 IP。新建连接将自动复用相同配置的已认证网关，原有连接需重新打开后生效。")}
                </span>
              )}
            </div>
            <div className="form-row hostname-row">
              <label>
                {!gateway
                  ? t("主机地址")
                  : t("堡垒机地址")}
                <input
                  required
                  value={draft.hostname}
                  onChange={(e) => field("hostname", e.target.value)}
                  placeholder="192.168.1.10 / server.example.com"
                  autoCapitalize="none"
                  spellCheck={false}
                />
              </label>
              <label>
                {!gateway ? t("端口") : t("SSH 接入端口")}
                <input
                  required
                  type="number"
                  min="1"
                  max="65535"
                  value={draft.port}
                  onChange={(e) => field("port", Number(e.target.value))}
                />
              </label>
            </div>
            {draft.jumpserver !== undefined && (
              <>
                <div className="form-row">
                  <label>
                    {t("资产地址或 ID")}
                    <input
                      required
                      value={draft.jumpserver.asset}
                      onChange={(event) =>
                        field("jumpserver", {
                          ...draft.jumpserver!,
                          asset: event.target.value,
                        })
                      }
                      placeholder="10.0.0.12"
                      maxLength={253}
                      autoCapitalize="none"
                      autoComplete="off"
                      spellCheck={false}
                    />
                  </label>
                  <label>
                    {t("资产账号")}
                    <input
                      required
                      value={draft.jumpserver.username}
                      onChange={(event) =>
                        field("jumpserver", {
                          ...draft.jumpserver!,
                          username: event.target.value,
                        })
                      }
                      placeholder="root"
                      maxLength={256}
                      autoCapitalize="none"
                      autoComplete="off"
                      spellCheck={false}
                    />
                  </label>
                </div>
                <span className="field-hint">
                  {t("多台资产可共用同一个堡垒机凭据，无需重复保存密码。")}
                </span>
              </>
            )}
            {protocol === "ssh" && <section className="host-auth" aria-labelledby={authId}>
              <div className="host-auth-heading">
                <h3 id={authId}>{t("身份验证")}</h3>
                {draft.credentialId === undefined && (
                  <button
                    type="button"
                    className="button secondary small"
                    aria-expanded={picker === "all" || picker === "sshKey"}
                    aria-controls={`${authId}-picker`}
                    onClick={(event) => openPicker("all", event.currentTarget)}
                  >
                    <KeyRound size={13} />
                    {t("从凭据库选择")}
                  </button>
                )}
              </div>
              {draft.credentialId !== undefined && (
                <div
                  className={`host-auth-selection ${selectedCredential === undefined ? "is-missing" : ""}`}
                >
                  {selectedCredential?.kind === "password" ? (
                    <LockKeyhole size={16} />
                  ) : (
                    <FileKey2 size={16} />
                  )}
                  <strong>
                    {selectedCredential === undefined
                      ? t("所选凭据已不存在")
                      : selectedCredential.name}
                  </strong>
                  {selectedCredential !== undefined && (
                    <span className="tag">
                      {selectedCredential.kind === "password"
                        ? t("密码")
                        : t("SSH 密钥")}
                    </span>
                  )}
                  <button
                    ref={credentialRemove}
                    type="button"
                    className="icon-button"
                    onClick={() => {
                      clearAuthentication();
                      requestAnimationFrame(() =>
                        usernameInput.current?.focus(),
                      );
                    }}
                    aria-label={t("移除所选凭据")}
                    title={t("移除凭据")}
                  >
                    <X size={14} />
                  </button>
                </div>
              )}
              {(picker === "all" || picker === "sshKey") && (
                <div
                  className="host-credential-picker"
                  id={`${authId}-picker`}
                  ref={pickerPanel}
                >
                  <label className="host-credential-search">
                    <Search size={14} />
                    <input
                      type="search"
                      aria-label={t("搜索凭据")}
                      placeholder={
                        picker === "sshKey"
                          ? t("搜索 SSH 密钥")
                          : t("搜索名称或用户名")
                      }
                      value={credentialQuery}
                      onChange={(event) =>
                        setCredentialQuery(event.target.value)
                      }
                      onKeyDown={(event) => {
                        if (
                          event.nativeEvent.isComposing ||
                          event.nativeEvent.keyCode === 229
                        )
                          return;
                        if (event.key === "Enter") {
                          event.preventDefault();
                        } else if (event.key === "ArrowDown") {
                          event.preventDefault();
                          pickerPanel
                            .current!.querySelector<HTMLButtonElement>(
                              '[role="option"]',
                            )
                            ?.focus();
                        }
                      }}
                    />
                  </label>
                  <div
                    className="host-credential-options"
                    role="listbox"
                    aria-label={
                      picker === "sshKey" ? t("SSH 密钥") : t("凭据库")
                    }
                    onKeyDown={(event) => {
                      if (
                        !["ArrowDown", "ArrowUp", "Home", "End"].includes(
                          event.key,
                        )
                      )
                        return;
                      const options = Array.from(
                        event.currentTarget.querySelectorAll<HTMLButtonElement>(
                          '[role="option"]',
                        ),
                      );
                      if (options.length === 0) return;
                      event.preventDefault();
                      const index = options.indexOf(
                        document.activeElement as HTMLButtonElement,
                      );
                      const next =
                        event.key === "Home"
                          ? 0
                          : event.key === "End"
                            ? options.length - 1
                            : (index +
                                (event.key === "ArrowDown" ? 1 : -1) +
                                options.length) %
                              options.length;
                      options[next].focus();
                    }}
                  >
                    {filteredCredentials.map((credential) => (
                      <button
                        type="button"
                        role="option"
                        aria-selected={credential.id === draft.credentialId}
                        key={credential.id}
                        onClick={() => selectCredential(credential)}
                      >
                        {credential.kind === "password" ? (
                          <LockKeyhole size={15} />
                        ) : (
                          <FileKey2 size={15} />
                        )}
                        <span>
                          <strong>{credential.name}</strong>
                          <small>
                            {credential.kind === "password"
                              ? credential.username
                              : t("用户名在主机中填写")}
                          </small>
                        </span>
                        <span className="tag">
                          {credential.kind === "password"
                            ? t("密码")
                            : t("SSH 密钥")}
                        </span>
                      </button>
                    ))}
                    {filteredCredentials.length === 0 && (
                      <p className="small muted">
                        {credentials.length === 0
                          ? t("凭据库为空，可以直接在下方填写。")
                          : t("没有匹配的凭据。")}
                      </p>
                    )}
                  </div>
                </div>
              )}
              {(draft.credentialId === undefined ||
                selectedCredential?.kind === "sshKey") && (
                <label>
                  {gateway
                    ? t("堡垒机登录用户名")
                    : draft.credentialId === undefined
                      ? t("用户名")
                      : t("连接用户名")}
                  <span className="host-auth-input">
                    <UserRound size={14} />
                    <input
                      ref={usernameInput}
                      required
                      value={draft.username}
                      onChange={(e) => field("username", e.target.value)}
                      placeholder="deploy"
                      autoCapitalize="none"
                      autoComplete="off"
                      spellCheck={false}
                    />
                  </span>
                  {selectedCredential?.kind === "sshKey" && (
                    <span className="field-hint">
                      {t("SSH 密钥不包含用户名，请填写此主机的连接用户名。")}
                    </span>
                  )}
                </label>
              )}
              {draft.credentialId === undefined && keySource === null && (
                <label>
                  {t("密码")}
                  <span className="field-hint">{t("可选")}</span>
                  <span className="host-auth-input has-action">
                    <LockKeyhole size={14} />
                    <input
                      type={showPassword ? "text" : "password"}
                      value={password}
                      onChange={(event) => setPassword(event.target.value)}
                      maxLength={1022}
                      autoComplete="new-password"
                      placeholder={t("留空则连接时输入")}
                    />
                    <button
                      type="button"
                      className="icon-button"
                      onClick={() => setShowPassword(!showPassword)}
                      aria-label={showPassword ? t("隐藏密码") : t("显示密码")}
                      title={showPassword ? t("隐藏密码") : t("显示密码")}
                    >
                      {showPassword ? <EyeOff size={15} /> : <Eye size={15} />}
                    </button>
                  </span>
                </label>
              )}
              {draft.credentialId === undefined && keySource !== null && (
                <div className="host-direct-key">
                  <div className="host-auth-heading">
                    <span>
                      <FileKey2 size={14} />
                      {t("SSH 私钥")}
                    </span>
                    <button
                      type="button"
                      className="icon-button"
                      onClick={clearAuthentication}
                      aria-label={t("移除直接输入的密钥")}
                      title={t("移除密钥")}
                    >
                      <X size={14} />
                    </button>
                  </div>
                  {keySource === "file" ? (
                    <label>
                      {t("本地密钥文件")}
                      <div className="input-with-button">
                        <input
                          required
                          value={draft.identityFile}
                          onChange={(event) =>
                            field("identityFile", event.target.value)
                          }
                          placeholder="~/.ssh/id_ed25519"
                          spellCheck={false}
                        />
                        <button
                          type="button"
                          className="icon-button"
                          onClick={() => void pickKey()}
                          aria-label={t("选择私钥文件")}
                        >
                          <FolderOpen size={16} />
                        </button>
                      </div>
                    </label>
                  ) : (
                    <label>
                      {t("私钥文本")}
                      <textarea
                        required
                        autoFocus
                        rows={6}
                        value={privateKey}
                        onChange={(event) => setPrivateKey(event.target.value)}
                        maxLength={65536}
                        autoComplete="off"
                        autoCapitalize="none"
                        spellCheck={false}
                        placeholder="-----BEGIN OPENSSH PRIVATE KEY-----"
                      />
                    </label>
                  )}
                </div>
              )}
              {draft.credentialId === undefined && (
                <div className="host-auth-add">
                  <button
                    type="button"
                    className="button secondary small"
                    aria-expanded={picker === "addKey"}
                    aria-controls={`${authId}-key-menu`}
                    onClick={(event) =>
                      openPicker("addKey", event.currentTarget)
                    }
                  >
                    <Plus size={14} />
                    {t("SSH 密钥")}
                    <ChevronDown size={12} />
                  </button>
                  {picker === "addKey" && (
                    <div
                      className="host-key-menu"
                      role="menu"
                      aria-label={t("添加 SSH 密钥")}
                      id={`${authId}-key-menu`}
                      ref={pickerPanel}
                      onKeyDown={(event) => {
                        if (
                          event.key !== "ArrowDown" &&
                          event.key !== "ArrowUp"
                        )
                          return;
                        const options = Array.from(
                          event.currentTarget.querySelectorAll<HTMLButtonElement>(
                            '[role="menuitem"]',
                          ),
                        );
                        event.preventDefault();
                        const index = options.indexOf(
                          document.activeElement as HTMLButtonElement,
                        );
                        options[
                          (index +
                            (event.key === "ArrowDown" ? 1 : -1) +
                            options.length) %
                            options.length
                        ].focus();
                      }}
                    >
                      <button
                        type="button"
                        role="menuitem"
                        onClick={() => {
                          setPicker("sshKey");
                          setCredentialQuery("");
                        }}
                      >
                        <KeyRound size={14} />
                        {t("从凭据库选择密钥")}
                      </button>
                      <button
                        type="button"
                        role="menuitem"
                        onClick={() => void pickKey()}
                      >
                        <FolderOpen size={14} />
                        {t("选择密钥文件")}
                      </button>
                      <button type="button" role="menuitem" onClick={pasteKey}>
                        <FileKey2 size={14} />
                        {t("粘贴私钥")}
                      </button>
                    </div>
                  )}
                </div>
              )}
              <p className="host-auth-hint">
                {draft.jumpserver !== undefined &&
                selectedCredential !== undefined
                  ? t("连接时直接进入目标资产，验证码仍按提示输入。")
                  : draft.credentialId !== undefined
                    ? selectedCredential === undefined
                      ? t("请先移除无效引用，再选择或填写身份验证信息。")
                      : selectedCredential.kind === "password"
                        ? t("连接时自动使用已保存密码；验证码仍手动输入。")
                        : t("密钥口令按连接提示输入，不会保存。")
                    : keySource === "paste"
                      ? t(
                          "私钥将随主机保存为同名本机加密凭据，不进入导出或 Vault。支持 OpenSSH／未加密 PEM；加密 PEM 请使用文件。",
                        )
                      : keySource === "file"
                        ? t("只保存文件路径，由本机 OpenSSH 读取密钥。")
                        : password !== ""
                          ? t(
                              "密码将随主机保存为同名本机加密凭据，不进入导出或 Vault。",
                            )
                          : t(
                              "留空密码时使用 SSH Agent／默认密钥，或按连接提示输入密码与验证码。",
                            )}
              </p>
            </section>}
            <label>
              {t("分组")}
              <input
                value={draft.group}
                onChange={(event) => field("group", event.target.value)}
                list={groups.length === 0 ? undefined : groupListId}
                placeholder={t("例如：Production")}
                autoComplete="off"
                maxLength={120}
              />
              {groups.length > 0 && (
                <datalist id={groupListId}>
                  {groups.map((name) => (
                    <option key={name} value={name} />
                  ))}
                </datalist>
              )}
            </label>
            <label>
              {t("标签")}
              <span className="field-hint">{t("用逗号分隔")}</span>
              <input
                value={tagsText}
                onChange={(e) => setTagsText(e.target.value)}
                placeholder="linux, api, personal"
              />
            </label>
            {protocol !== "vnc" && <label>
              {t("主机主题")}
              <ThemeSelect
                value={draft.theme}
                customThemes={customThemes}
                onChange={(theme) => field("theme", theme)}
              />
              <span className="field-hint">
                {t("用于此主机的终端与标签页，会话主题优先。")}
              </span>
            </label>}
            {protocol === "ssh" && <>
              <ChoiceField
                label={t("空闲自动断开")}
                value={idleTimeoutChoice}
                options={[
                  { value: "default", label: t("使用默认（不自动断开）") },
                  ...[5, 15, 30, 60].map((minutes) => ({
                    value: String(minutes), label: t("{minutes} 分钟", { minutes }),
                  })),
                  { value: "off", label: t("不自动断开") },
                  { value: "custom", label: t("自定义时长") },
                ]}
                onChange={(value) => {
                  setIdleTimeoutChoice(value);
                  field("idleTimeoutMinutes", value === "default" ? undefined
                    : value === "off" ? 0
                    : value === "custom" ? 30 : Number(value));
                }}
              />
              {idleTimeoutChoice === "custom" && <label>
                {t("空闲时长（分钟）")}
                <input type="number" min={1} max={1440} step={1} required
                  value={Number.isNaN(draft.idleTimeoutMinutes) ? "" : draft.idleTimeoutMinutes}
                  onChange={(event) => field("idleTimeoutMinutes", event.target.valueAsNumber)}
                />
              </label>}
              <p className="field-hint">
                {t("按终端操作计时，输出不计入操作。对之后新建的 SSH 会话生效。")}
              </p>
            </>}
            {protocol === "ssh" && draft.jumpserverMenu !== true && (
              <label>
                {t("启动命令")}
                <textarea
                  rows={4}
                  value={draft.startupCommand ?? ""}
                  onChange={(event) =>
                    field("startupCommand", event.target.value)
                  }
                  placeholder={t("可选，打开终端后执行")}
                  autoCapitalize="none"
                  autoComplete="off"
                  spellCheck={false}
                />
                <span className="field-hint">
                  {t("SSH 认证成功后执行，支持多行。高风险命令无法保存。")}
                </span>
              </label>
            )}
            <button
              type="button"
              className="disclosure"
              aria-expanded={advanced}
              onClick={() => setAdvanced(!advanced)}
            >
              <Settings2 size={15} />
              {t("高级设置")}
              <ChevronDown size={15} className={advanced ? "rotated" : ""} />
            </button>
            {advanced && (
              <div className="advanced-fields">
                {protocol === "ssh" && <label>
                  {t("跳板机 ProxyJump")}
                  <input
                    value={draft.proxyJump}
                    onChange={(e) => field("proxyJump", e.target.value)}
                    placeholder="user@bastion.example.com:22"
                    autoCapitalize="none"
                    spellCheck={false}
                  />
                </label>}
                <label>
                  {t("备注")}
                  <textarea
                    value={draft.note}
                    onChange={(e) => field("note", e.target.value)}
                    placeholder={t("这台主机的用途…")}
                    rows={2}
                    maxLength={4000}
                  />
                </label>
              </div>
            )}
            {error && (
              <p className="form-error" role="alert">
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
            onClick={onClose}
          >
            {t("取消")}
          </button>
          <button className="button primary" disabled={blocked}>
            {busy ? t("保存中…") : t("保存主机")}
          </button>
        </footer>
      </form>
    </RightDrawer>
  );
}

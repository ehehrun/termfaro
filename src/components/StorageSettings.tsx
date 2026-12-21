import { useEffect, useState, type FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { FolderOpen, LockKeyhole, ShieldCheck } from "lucide-react";
import { useI18n } from "../I18nContext";
import { SessionLockSettings } from "./SessionLockSettings";
import { MouseHighlightSettings } from "./MouseHighlightSettings";
import type { MouseHighlightSettings as MouseHighlightPreferences } from "../mouseHighlight";
import "./StorageSettings.css";

export interface DataDirectoryInfo {
  directory: string;
  defaultDirectory: string;
  protection: "unconfigured" | "local" | "keychain" | "password";
  legacyDirectory?: string;
  warning?: string;
}

export interface StorageSettingsInput {
  directory: string;
  protection: "local" | "password";
  password?: string;
}

interface Props {
  desktop: boolean;
  workspaceLocked: boolean;
  unlocking: boolean;
  unlockError: string;
  saving: boolean;
  mouseHighlight: MouseHighlightPreferences;
  mouseHighlightSaving: boolean;
  mouseHighlightSupported: boolean;
  profileName?: string;
  credentialStorage: "file" | "keychain";
  legacyDirectory?: string;
  onRecoverLegacy(): Promise<void>;
  onCredentialStorageChange(storage: "file" | "keychain"): Promise<void>;
  onUnlock(): void;
  onOpenDirectory(directory: string): Promise<DataDirectoryInfo>;
  onSave(settings: StorageSettingsInput): Promise<DataDirectoryInfo>;
  onMouseHighlightChange(settings: MouseHighlightPreferences): Promise<void>;
  onMouseHighlightError(error: unknown): void;
}

export function StorageSettings({
  desktop,
  workspaceLocked,
  unlocking,
  unlockError,
  saving,
  mouseHighlight,
  mouseHighlightSaving,
  mouseHighlightSupported,
  profileName,
  credentialStorage: currentCredentialStorage,
  legacyDirectory,
  onRecoverLegacy,
  onCredentialStorageChange,
  onUnlock,
  onOpenDirectory,
  onSave,
  onMouseHighlightChange,
  onMouseHighlightError,
}: Props) {
  const { t } = useI18n();
  const [info, setInfo] = useState<DataDirectoryInfo | null>(null);
  const [directory, setDirectory] = useState("");
  const [protection, setProtection] =
    useState<StorageSettingsInput["protection"]>("local");
  const [password, setPassword] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const [loading, setLoading] = useState(desktop && profileName === undefined);
  const [picking, setPicking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [applied, setApplied] = useState(false);
  const [reload, setReload] = useState(0);
  const blocked = loading || picking || busy;
  const requiresUnlock = info !== null && info.protection === "password";
  const directoryChanged = info !== null && directory !== info.directory;
  const changed =
    info !== null &&
    (directoryChanged ||
      protection !== info.protection ||
      (protection === "password" && (password !== "" || confirmation !== "")));
  const needsPassword =
    protection === "password" &&
    info !== null &&
    info.protection !== "password";

  useEffect(() => {
    if (!desktop || profileName !== undefined) return;
    let cancelled = false;
    setLoading(true);
    setError("");
    void invoke<DataDirectoryInfo>("get_data_directory")
      .then((result) => {
        if (cancelled) return;
        setInfo(result);
        setDirectory(result.directory);
        setProtection(result.protection === "password" ? "password" : "local");
        setPassword("");
        setConfirmation("");
      })
      .catch((cause) => {
        if (!cancelled) setError(String(cause));
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [desktop, profileName, reload]);

  async function changeCredentialStorage(storage: "file" | "keychain") {
    setBusy(true);
    setError("");
    try {
      await onCredentialStorageChange(storage);
    } catch (cause) {
      setError(String(cause));
    } finally {
      setBusy(false);
    }
  }

  async function recoverLegacy() {
    setBusy(true);
    setError("");
    try {
      await onRecoverLegacy();
    } catch (cause) {
      setError(String(cause));
    } finally {
      setBusy(false);
    }
  }

  function selectProtection(next: StorageSettingsInput["protection"]) {
    setProtection(next);
    if (next !== "password") {
      setPassword("");
      setConfirmation("");
    }
    setApplied(false);
    setError("");
  }

  async function pickDirectory() {
    setPicking(true);
    setError("");
    try {
      const selected = await invoke<string | null>("pick_data_directory");
      if (selected !== null) {
        setDirectory(selected);
        setApplied(false);
      }
    } catch (cause) {
      setError(String(cause));
    } finally {
      setPicking(false);
    }
  }

  async function openDirectory() {
    setPicking(true);
    setError("");
    try {
      const selected = await invoke<string | null>("pick_data_directory");
      if (selected === null) return;
      const result = await onOpenDirectory(selected);
      setInfo(result);
      setDirectory(result.directory);
      setProtection(result.protection === "password" ? "password" : "local");
      setPassword("");
      setConfirmation("");
      setApplied(false);
    } catch (cause) {
      setError(String(cause));
    } finally {
      setPicking(false);
    }
  }

  async function save(event: FormEvent) {
    event.preventDefault();
    if (!changed || workspaceLocked || blocked || saving || unlocking) return;
    const settings: StorageSettingsInput = {
      directory,
      protection,
    };
    if (
      protection === "password" &&
      (needsPassword || password !== "" || confirmation !== "")
    ) {
      const length = Array.from(password).length;
      if (length < 8 || length > 32) {
        setError(t("应用主密码需为 8–32 个字符。"));
        return;
      }
      if (password !== confirmation) {
        setError(t("两次输入的应用主密码不一致。"));
        return;
      }
      settings.password = password;
    }
    setBusy(true);
    setError("");
    try {
      const result = await onSave(settings);
      setInfo(result);
      setDirectory(result.directory);
      setProtection(result.protection === "password" ? "password" : "local");
      setPassword("");
      setConfirmation("");
      setApplied(true);
    } catch (cause) {
      setError(String(cause));
    } finally {
      setBusy(false);
    }
  }

  const sessionLock = desktop && (
    <SessionLockSettings
      disabled={workspaceLocked || blocked || saving || unlocking}
      workspaceUnlocked={!workspaceLocked}
    />
  );
  const mouseHighlightSettings = (
    <MouseHighlightSettings
      value={mouseHighlight}
      supported={mouseHighlightSupported}
      disabled={
        !desktop || workspaceLocked || blocked ||
        (saving && !mouseHighlightSaving) || unlocking
      }
      onSave={onMouseHighlightChange}
      onError={onMouseHighlightError}
    />
  );
  if (profileName !== undefined) {
    return (
      <section className="storage-settings" aria-label={t("系统设置")}>
        {sessionLock}
        {mouseHighlightSettings}
        <div className="storage-settings-fields">
          <div className="storage-encryption-note">
            <ShieldCheck size={15} />
            <p>
              {t("「{name}」使用独立目录、空间密码和加密文件凭据。", {
                name: profileName,
              })}
            </p>
          </div>
          {workspaceLocked && (
            <button
              className="button secondary"
              type="button"
              disabled={unlocking || saving}
              onClick={onUnlock}
            >
              {t("解锁")}
            </button>
          )}
        </div>
      </section>
    );
  }

  return (
    <section className="storage-settings" aria-label={t("系统设置")}>
      {sessionLock}
      {mouseHighlightSettings}
      <form
        className="storage-settings-form"
        onSubmit={(event) => void save(event)}
      >
        <div className="storage-settings-fields">
          <section
            className="storage-section"
            aria-labelledby="storage-security-title"
          >
            <h3 id="storage-security-title" className="sr-only">
              {t("存储与安全")}
            </h3>
            <div className="storage-encryption-note">
              <ShieldCheck size={15} />
              <p>
                {t(
                  "凭据保存位置和应用访问保护分别设置，凭据库直接使用当前选定的存储。",
                )}
              </p>
            </div>
          </section>
          {!desktop && (
            <p className="small muted">
              {t("请在 Termfaro 桌面应用中设置存储与安全。")}
            </p>
          )}
          {loading && <p className="small muted">{t("正在读取存储设置…")}</p>}
          {desktop && workspaceLocked && (
            <div className="storage-locked-note">
              {requiresUnlock ? (
                <LockKeyhole size={17} />
              ) : (
                <FolderOpen size={17} />
              )}
              <div>
                <strong>
                  {requiresUnlock ? t("应用已锁定") : t("本地数据暂不可用")}
                </strong>
                <p>
                  {requiresUnlock
                    ? t("请在应用层解锁后修改安全设置。凭据库不另设解锁步骤。")
                    : t(
                        "请重新检查本地数据，或查看保存目录。此状态不需要输入解锁密码。",
                      )}
                </p>
                {unlockError && (
                  <p className="form-error" role="alert">
                    {unlockError}
                  </p>
                )}
                <button
                  className="button secondary small"
                  type="button"
                  disabled={unlocking || blocked || saving}
                  onClick={onUnlock}
                >
                  {requiresUnlock
                    ? unlocking
                      ? t("正在解锁…")
                      : t("解锁 Termfaro")
                    : t("重新检查")}
                </button>
              </div>
            </div>
          )}
          {info !== null && (
            <fieldset
              className="storage-settings-fieldset"
              disabled={blocked || saving || unlocking || workspaceLocked}
            >
              <fieldset className="storage-protection-options">
                <legend>{t("凭据存储位置")}</legend>
                <label
                  className={`storage-protection-option ${currentCredentialStorage === "file" ? "is-selected" : ""}`}
                >
                  <input
                    type="radio"
                    name="credential-storage"
                    value="file"
                    checked={currentCredentialStorage === "file"}
                    onChange={() => void changeCredentialStorage("file")}
                  />
                  <span>
                    <strong>{t("配置目录（默认，加密保存）")}</strong>
                    <small>
                      {t(
                        "凭据从配置目录中的加密文件保存和读取，不访问系统钥匙串。",
                      )}
                    </small>
                  </span>
                </label>
                <label
                  className={`storage-protection-option ${currentCredentialStorage === "keychain" ? "is-selected" : ""}`}
                >
                  <input
                    type="radio"
                    name="credential-storage"
                    value="keychain"
                    checked={currentCredentialStorage === "keychain"}
                    onChange={() => void changeCredentialStorage("keychain")}
                  />
                  <span>
                    <strong>{t("系统钥匙串 / 凭据库")}</strong>
                    <small>
                      {t(
                        "凭据存入系统钥匙串并从中读取，仅选择此项后访问系统凭据库。",
                      )}
                    </small>
                  </span>
                </label>
                <p className="small muted">
                  {t("选择后立即迁移现有凭据，不改变应用访问保护。")}
                </p>
              </fieldset>
              <fieldset className="storage-protection-options">
                <legend>{t("应用访问保护")}</legend>
                <label
                  className={`storage-protection-option ${protection === "local" ? "is-selected" : ""}`}
                >
                  <input
                    type="radio"
                    name="storage-protection"
                    value="local"
                    checked={protection === "local"}
                    onChange={() => selectProtection("local")}
                  />
                  <span>
                    <strong>{t("不设置应用锁（默认）")}</strong>
                    <small>
                      {t("无需应用主密码。配置目录中的数据仍保持加密。")}
                    </small>
                  </span>
                </label>
                <label
                  className={`storage-protection-option ${protection === "password" ? "is-selected" : ""}`}
                >
                  <input
                    type="radio"
                    name="storage-protection"
                    value="password"
                    checked={protection === "password"}
                    onChange={() => selectProtection("password")}
                  />
                  <span>
                    <strong>{t("应用主密码")}</strong>
                    <small>
                      {t("启动时统一校验应用主密码，凭据存储位置保持独立。")}
                    </small>
                  </span>
                </label>
              </fieldset>
              {protection === "local" && (
                <p className="small muted">
                  {t(
                    "此模式不设置应用访问锁。需要限制本机访问时，可启用应用主密码。",
                  )}
                </p>
              )}
              {protection === "password" && (
                <>
                  <label>
                    {info.protection === "password"
                      ? t("新应用主密码")
                      : t("应用主密码")}
                    <input
                      type="password"
                      value={password}
                      required={needsPassword}
                      maxLength={1024}
                      autoComplete="off"
                      placeholder={
                        needsPassword
                          ? t("输入应用主密码")
                          : t("留空保留当前应用主密码")
                      }
                      onChange={(event) => {
                        setPassword(event.target.value);
                        setApplied(false);
                        setError("");
                      }}
                    />
                  </label>
                  <label>
                    {t("确认应用主密码")}
                    <input
                      type="password"
                      value={confirmation}
                      required={needsPassword}
                      maxLength={1024}
                      autoComplete="off"
                      placeholder={
                        needsPassword
                          ? t("再次输入应用主密码")
                          : t("更换应用主密码时再次输入")
                      }
                      onChange={(event) => {
                        setConfirmation(event.target.value);
                        setApplied(false);
                        setError("");
                      }}
                    />
                  </label>
                  <p className="small muted">
                    {info.protection === "password"
                      ? t("两栏留空保留当前应用主密码；填写后将更换密码。")
                      : t("应用主密码不保存，请自行保管；遗失后无法解锁。")}
                  </p>
                </>
              )}
              <section className="storage-section">
                <h3>{t("数据保存位置")}</h3>
                <label>
                  <span className="sr-only">{t("保存目录")}</span>
                  <input
                    className="storage-directory-input"
                    value={directory}
                    readOnly
                    spellCheck={false}
                    aria-label={t("数据保存目录")}
                  />
                </label>
                <div className="storage-directory-actions">
                  <button
                    className="button secondary"
                    type="button"
                    onClick={() => void pickDirectory()}
                  >
                    <FolderOpen size={14} />
                    {t("迁移当前数据")}
                  </button>
                  <button
                    className="button secondary"
                    type="button"
                    disabled={directory === info.defaultDirectory}
                    onClick={() => {
                      setDirectory(info.defaultDirectory);
                      setApplied(false);
                      setError("");
                    }}
                  >
                    {t("恢复默认")}
                  </button>
                  {!directoryChanged && (
                    <span className="tag">
                      {info.directory === info.defaultDirectory
                        ? t("默认目录")
                        : t("自定义目录")}
                    </span>
                  )}
                </div>
                {directoryChanged && (
                  <p className="storage-current-directory">
                    {t("当前目录：")}
                    <code>{info.directory}</code>
                  </p>
                )}
              </section>
              {directoryChanged && info.protection !== "unconfigured" && (
                <p className="small muted">
                  {t(
                    "变更目录时，现有加密数据会迁移并立即切换。目标目录已有 Termfaro 数据时会停止，不覆盖已有文件。",
                  )}
                </p>
              )}
              <p className="small muted">
                {t("连接使用的临时私钥仍留在本机，不进入所选目录。")}
              </p>
            </fieldset>
          )}
          {desktop && !loading && (
            <section className="storage-section">
              <h3>{t("打开其他数据目录")}</h3>
              <p className="small muted">
                {t(
                  "打开已有目录或使用新的空目录。原目录的数据会保留，应用按目标目录的安全设置运行。",
                )}
              </p>
              <div className="storage-directory-actions">
                <button
                  className="button secondary"
                  type="button"
                  disabled={blocked || saving || unlocking}
                  onClick={() => void openDirectory()}
                >
                  <FolderOpen size={14} />
                  {picking ? t("选择目录中…") : t("打开数据目录")}
                </button>
              </div>
            </section>
          )}
          {legacyDirectory !== undefined && (
            <section className="storage-section">
              <h3>{t("旧版数据")}</h3>
              <p className="small muted">
                {t(
                  "旧文件完整保留在原目录。可按需导入旧主机、命令片段、端口转发与凭据；当前记录不会被覆盖。",
                )}
              </p>
              <code className="storage-current-directory">
                {legacyDirectory}
              </code>
              <div className="storage-directory-actions">
                <button
                  className="button secondary"
                  type="button"
                  disabled={workspaceLocked || blocked || saving || unlocking}
                  onClick={() => void recoverLegacy()}
                >
                  <FolderOpen size={14} />
                  {busy ? t("正在导入…") : t("导入旧连接与凭据")}
                </button>
              </div>
              <p className="small muted">
                {t("仅在导入时请求旧钥匙串密钥；取消或失败不影响当前使用。")}
              </p>
            </section>
          )}
          {applied && (
            <p className="storage-save-status" role="status">
              {t("存储与安全设置已应用。")}
            </p>
          )}
          {info?.warning && (
            <p className="storage-warning" role="alert">
              {info.warning}
            </p>
          )}
          {error && (
            <div className="storage-error">
              <p className="form-error" role="alert">
                {error}
              </p>
              {info === null && desktop && (
                <button
                  className="button secondary small"
                  type="button"
                  disabled={loading}
                  onClick={() => setReload((value) => value + 1)}
                >
                  {t("重新读取")}
                </button>
              )}
            </div>
          )}
        </div>
        <footer className="storage-settings-actions">
          <button
            className="button primary"
            type="submit"
            disabled={
              !desktop || !changed || workspaceLocked || blocked || saving
            }
          >
            {busy ? t("应用中…") : t("应用设置")}
          </button>
        </footer>
      </form>
    </section>
  );
}

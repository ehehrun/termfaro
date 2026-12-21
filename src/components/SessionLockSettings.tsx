import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { LockKeyhole } from "lucide-react";
import { useI18n } from "../I18nContext";
import { Modal } from "./Modal";

type SessionLockMode = "pin" | "biometrics";

interface Settings {
  mode: SessionLockMode | null;
  pin: boolean;
  biometrics: boolean;
}

export function SessionLockSettings({
  disabled,
  workspaceUnlocked,
}: {
  disabled: boolean;
  workspaceUnlocked: boolean;
}) {
  const { t } = useI18n();
  const headingId = useId();
  const [settings, setSettings] = useState<Settings | null>(null);
  const [reload, setReload] = useState(0);
  const [error, setError] = useState("");
  const [changing, setChanging] = useState(false);
  const [pinDialogOpen, setPinDialogOpen] = useState(false);
  const [pinSaved, setPinSaved] = useState(false);
  const changingRef = useRef(false);

  useEffect(() => {
    if (!workspaceUnlocked) {
      setSettings(null);
      setError("");
      setPinDialogOpen(false);
      setPinSaved(false);
      return;
    }
    let cancelled = false;
    void invoke<Settings>("session_lock_settings")
      .then((result) => {
        if (!cancelled) setSettings(result);
      })
      .catch((cause) => {
        if (!cancelled) setError(String(cause));
      });
    return () => {
      cancelled = true;
    };
  }, [reload, workspaceUnlocked]);

  async function changeMode(mode: SessionLockMode) {
    if (disabled || changingRef.current) return;
    changingRef.current = true;
    setChanging(true);
    setError("");
    setPinSaved(false);
    try {
      setSettings(
        await invoke<Settings>("set_session_lock_mode", {
          mode,
          reason: t("启用会话 Touch ID 解锁"),
        }),
      );
    } catch (cause) {
      setError(String(cause));
    } finally {
      changingRef.current = false;
      setChanging(false);
    }
  }

  async function refreshAfterPinSave() {
    setError("");
    try {
      setSettings(await invoke<Settings>("session_lock_settings"));
    } catch (cause) {
      setSettings(null);
      setError(String(cause));
    } finally {
      setPinDialogOpen(false);
      setPinSaved(true);
    }
  }

  const options: {
    mode: SessionLockMode;
    title: string;
    available: boolean;
    hint: string;
  }[] =
    settings === null
      ? []
      : [
          {
            mode: "pin",
            title: t("会话 PIN"),
            available: settings.pin,
            hint: settings.pin ? "" : t("请先设置 PIN。"),
          },
          {
            mode: "biometrics",
            title: t("生物识别"),
            available: settings.biometrics,
            hint: settings.biometrics
              ? t("使用当前系统账号录入的指纹，仅用于当前空间。")
              : t("Touch ID 当前不可用。"),
          },
        ];

  return (
    <section
      className="storage-section storage-session-lock"
      aria-labelledby={headingId}
      aria-busy={changing}
    >
      <div className="storage-session-lock-heading">
        <h3 id={headingId}>{t("会话锁")}</h3>
        {settings !== null && (
          <button
            className="button secondary small"
            type="button"
            disabled={disabled || changing}
            onClick={() => {
              setPinSaved(false);
              setPinDialogOpen(true);
            }}
          >
            {settings.pin ? t("更改 PIN") : t("设置 PIN")}
          </button>
        )}
      </div>
      {settings !== null ? (
        <fieldset
          className="storage-protection-options"
          aria-label={t("解锁方式")}
          disabled={disabled || changing}
        >
          {options.map(({ mode, title, available, hint }) => (
            <label
              className={`storage-protection-option ${settings.mode === mode ? "is-selected" : ""}`}
              key={mode}
            >
              <input
                type="radio"
                name={headingId}
                value={mode}
                checked={settings.mode === mode}
                disabled={!available}
                onChange={() => void changeMode(mode)}
              />
              <span>
                <strong>{title}</strong>
                {hint !== "" && <small>{hint}</small>}
              </span>
            </label>
          ))}
        </fieldset>
      ) : (
        workspaceUnlocked &&
        error === "" && (
          <p className="small muted" role="status">
            {t("正在读取会话锁设置…")}
          </p>
        )
      )}
      {error !== "" && (
        <div className="storage-error">
          <p className="form-error" role="alert">
            {error}
          </p>
          {settings === null && (
            <button
              className="button secondary small"
              type="button"
              disabled={disabled}
              onClick={() => {
                setError("");
                setReload((value) => value + 1);
              }}
            >
              {t("重新读取")}
            </button>
          )}
        </div>
      )}
      {pinSaved && (
        <p className="storage-save-status" role="status">
          {t("会话锁 PIN 已保存。")}
        </p>
      )}
      {pinDialogOpen && settings !== null && workspaceUnlocked && (
        <SessionPinDialog
          configured={settings.pin}
          disabled={disabled}
          onClose={() => setPinDialogOpen(false)}
          onSaved={refreshAfterPinSave}
        />
      )}
    </section>
  );
}

function SessionPinDialog({
  configured,
  disabled,
  onClose,
  onSaved,
}: {
  configured: boolean;
  disabled: boolean;
  onClose(): void;
  onSaved(): Promise<void>;
}) {
  const { t } = useI18n();
  const headingId = useId();
  const [currentPin, setCurrentPin] = useState("");
  const [pin, setPin] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const savingRef = useRef(false);
  const title = configured ? t("更改 PIN") : t("设置 PIN");

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (disabled || savingRef.current) return;
    const pinPattern = /^[0-9A-Za-z]{4,6}$/;
    if (!pinPattern.test(pin) || (configured && !pinPattern.test(currentPin))) {
      setError(t("PIN 需为 4–6 位英文字母或数字，区分大小写。"));
      return;
    }
    if (pin !== confirmation) {
      setError(t("两次输入的 PIN 不一致。"));
      return;
    }
    savingRef.current = true;
    setSaving(true);
    setError("");
    try {
      await invoke("save_session_pin", {
        pin,
        currentPin: configured ? currentPin : null,
      });
      await onSaved();
    } catch (cause) {
      setError(String(cause));
    } finally {
      savingRef.current = false;
      setSaving(false);
    }
  }

  return (
    <Modal labelledBy={headingId} preventClose={saving} onClose={onClose}>
      <form
        className="modal compact-modal"
        onSubmit={(event) => void save(event)}
        onChange={() => setError("")}
      >
        <span className="modal-icon">
          <LockKeyhole size={23} aria-hidden />
        </span>
        <h2 id={headingId}>{title}</h2>
        <p className="muted">
          {t("PIN 需为 4–6 位英文字母或数字，区分大小写。")}
        </p>
        <fieldset
          className="storage-settings-fieldset"
          disabled={disabled || saving}
        >
          {configured && (
            <label>
              {t("当前 PIN")}
              <input
                type="password"
                autoComplete="off"
                autoCapitalize="none"
                spellCheck={false}
                value={currentPin}
                onChange={(event) => setCurrentPin(event.currentTarget.value)}
              />
            </label>
          )}
          <label>
            {t("新 PIN")}
            <input
              type="password"
              autoComplete="off"
              autoCapitalize="none"
              spellCheck={false}
              value={pin}
              onChange={(event) => setPin(event.currentTarget.value)}
            />
          </label>
          <label>
            {t("确认 PIN")}
            <input
              type="password"
              autoComplete="off"
              autoCapitalize="none"
              spellCheck={false}
              value={confirmation}
              onChange={(event) => setConfirmation(event.currentTarget.value)}
            />
          </label>
        </fieldset>
        {error !== "" && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
        <footer className="modal-actions">
          <button
            className="button secondary"
            type="button"
            disabled={saving}
            onClick={onClose}
          >
            {t("取消")}
          </button>
          <button
            className="button primary"
            type="submit"
            disabled={
              disabled ||
              saving ||
              pin === "" ||
              confirmation === "" ||
              (configured && currentPin === "")
            }
          >
            {saving ? t("保存中…") : title}
          </button>
        </footer>
      </form>
    </Modal>
  );
}

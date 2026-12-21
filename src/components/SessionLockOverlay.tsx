import { invoke } from "@tauri-apps/api/core";
import { Fingerprint, LockKeyhole } from "lucide-react";
import { useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { useI18n } from "../I18nContext";
import type { SessionUnlockMethods } from "../sessionTypes";
import { isImeKeyEvent } from "../terminalKeyboard";

export function SessionLockOverlay({
  active,
  methods,
  onUnlock,
}: {
  active: boolean;
  methods: SessionUnlockMethods;
  onUnlock(): void;
}) {
  const { t } = useI18n();
  const [secret, setSecret] = useState("");
  const [caret, setCaret] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const form = useRef<HTMLFormElement>(null);
  const field = useRef<HTMLInputElement>(null);
  const biometricButton = useRef<HTMLButtonElement>(null);
  const submitting = useRef(false);

  useLayoutEffect(() => {
    if (active && !busy) (field.current ?? biometricButton.current)?.focus();
  }, [active, busy, methods.pin]);

  async function authenticate(verify: () => Promise<void>) {
    if (submitting.current) return;
    submitting.current = true;
    setBusy(true);
    setError("");
    setSecret("");
    setCaret(0);
    try {
      await verify();
      if (form.current !== null) onUnlock();
    } catch (cause) {
      if (form.current !== null) setError(String(cause));
    } finally {
      submitting.current = false;
      if (form.current !== null) setBusy(false);
    }
  }

  function unlock(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!methods.pin) return;
    if (!/^[0-9A-Za-z]{4,6}$/.test(secret)) {
      setError(t("PIN 需为 4–6 位英文字母或数字，区分大小写。"));
      return;
    }
    void authenticate(() => invoke("verify_session_pin", { pin: secret }));
  }

  const caretPosition = Math.min(caret, secret.length);

  return (
    <div className="terminal-session-lock">
      <form
        ref={form}
        className="terminal-session-unlock"
        aria-label={t("会话已锁定")}
        aria-busy={busy}
        onSubmit={unlock}
        onKeyDown={(event) => {
          event.stopPropagation();
          if (
            event.key === "Enter" &&
            (event.repeat || isImeKeyEvent(event.nativeEvent))
          )
            event.preventDefault();
        }}
      >
        <LockKeyhole size={24} aria-hidden />
        <strong>{t("会话已锁定")}</strong>
        {methods.pin && (
          <label className="terminal-session-pin">
            {Array.from({ length: 6 }, (_, index) => (
              <span
                key={index}
                data-current={index === Math.min(caretPosition, 5)}
                data-filled={index < secret.length}
                data-after={caretPosition === 6}
                aria-hidden
              >
                {index < secret.length ? "•" : ""}
              </span>
            ))}
            <input
              ref={field}
              type="password"
              inputMode="text"
              autoComplete="off"
              autoCapitalize="none"
              spellCheck={false}
              aria-label={t("输入会话 PIN")}
              value={secret}
              disabled={busy}
              onSelect={(event) =>
                setCaret(event.currentTarget.selectionStart ?? 0)
              }
              onChange={(event) => {
                const value = event.currentTarget.value;
                if (!/^[0-9A-Za-z]{0,6}$/.test(value)) {
                  setError(t("PIN 需为 4–6 位英文字母或数字，区分大小写。"));
                  return;
                }
                setSecret(value);
                setCaret(event.currentTarget.selectionStart ?? value.length);
                setError("");
              }}
            />
          </label>
        )}
        {error !== "" && (
          <span className="form-error" role="alert">
            {error}
          </span>
        )}
        <div className="terminal-session-unlock-actions">
          {methods.pin && (
            <button type="submit" className="button primary" disabled={busy}>
              {busy ? t("处理中…") : t("解锁会话")}
            </button>
          )}
          {methods.biometrics && (
            <button
              ref={biometricButton}
              type="button"
              className="button primary"
              aria-label={t("使用 Touch ID 解锁")}
              disabled={busy}
              onClick={() =>
                void authenticate(() =>
                  invoke("authenticate_session_biometrics", {
                    reason: t("解锁此终端会话"),
                  }),
                )
              }
            >
              <Fingerprint size={14} aria-hidden />
              {busy ? t("处理中…") : "Touch ID"}
            </button>
          )}
        </div>
      </form>
    </div>
  );
}

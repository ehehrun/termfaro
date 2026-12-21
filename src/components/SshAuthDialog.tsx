import { useI18n } from "../I18nContext";
import { useId, useLayoutEffect, useRef, useState } from "react";
import { Modal } from "./Modal";
import { isOtpPrompt } from "../sshAuthPrompt";
import "./SshAuthDialog.css";
export interface SshAuthChallenge {
  promptId: string;
  prompt: string;
  kind: "confirm" | "secret" | "text";
  canUseCredential: boolean;
  error?: string;
}
interface Props {
  challenge: SshAuthChallenge;
  hostName: string;
  onAnswer(answer: string | null, useCredential: boolean): Promise<void>;
}
export function SshAuthDialog({ challenge, hostName, onAnswer }: Props) {
  const { t } = useI18n();
  const titleId = useId();
  const otp = isOtpPrompt(challenge.prompt, challenge.kind);
  const [answer, setAnswer] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const inFlight = useRef(false);
  const mounted = useRef(true);
  useLayoutEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  async function submit(value: string | null, useCredential: boolean) {
    if (!mounted.current || inFlight.current) return;
    inFlight.current = true;
    setBusy(true);
    setError("");
    try {
      await onAnswer(value, useCredential);
      if (mounted.current) setAnswer("");
    } catch (cause) {
      if (mounted.current) setError(String(cause));
    } finally {
      inFlight.current = false;
      if (mounted.current) setBusy(false);
    }
  }
  return (
    <Modal
      labelledBy={titleId}
      preventClose={busy}
      onClose={() => void submit(null, false)}
    >
      <form
        className="modal ssh-auth-modal"
        onSubmit={(event) => {
          event.preventDefault();
          void submit(challenge.kind === "confirm" ? "yes" : answer, false);
        }}
      >
        <h2 id={titleId}>
          {otp
            ? t("请输入 OTP Code：")
            : challenge.kind === "confirm"
              ? t("确认服务器身份")
              : t("SSH 身份验证")}
        </h2>
        {!otp && (
          <>
            <p>{hostName}</p>
            <pre className="ssh-auth-prompt">{challenge.prompt}</pre>
          </>
        )}
        {challenge.kind !== "confirm" && (
          <label>
            <span className={otp ? "sr-only" : undefined}>
              {otp
                ? t("OTP Code")
                : challenge.kind === "secret"
                  ? t("密码、口令或验证码")
                  : t("验证信息")}
            </span>
            <input
              autoFocus
              type={challenge.kind === "secret" ? "password" : "text"}
              value={answer}
              disabled={busy}
              maxLength={1022}
              onChange={(event) => setAnswer(event.target.value)}
              autoComplete="off"
              autoCapitalize="none"
              spellCheck={false}
            />
          </label>
        )}
        {!otp && challenge.kind === "secret" && (
          <p className="ssh-auth-hint">{t("验证码请在上方手动输入。")}</p>
        )}
        {challenge.error !== undefined && (
          <p className="ssh-auth-error" role="alert">
            {challenge.error}
          </p>
        )}
        {error && (
          <p className="ssh-auth-error" role="alert">
            {error}
          </p>
        )}
        <footer className="modal-actions">
          <button
            className="button secondary"
            type="button"
            disabled={busy}
            onClick={() => void submit(null, false)}
          >
            {t("取消连接")}
          </button>
          <button className="button primary" disabled={busy} type="submit">
            {busy
              ? t("提交中…")
              : challenge.kind === "confirm"
                ? t("信任并继续")
                : t("继续")}
          </button>
        </footer>
      </form>
    </Modal>
  );
}

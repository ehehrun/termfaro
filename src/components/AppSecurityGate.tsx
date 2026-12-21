import { useId } from "react";
import { LockKeyhole, RefreshCw } from "lucide-react";
import { LighthouseLoader } from "./LighthouseLoader";
import { useI18n } from "../I18nContext";
import { Modal } from "./Modal";

interface Props {
  checked: boolean;
  busy: boolean;
  protection: "unconfigured" | "local" | "keychain" | "password";
  error: string;
  onUnlock(): void;
  onCheck(): void;
  onSettings?(): void;
  onProfiles?(): void;
}

export function AppSecurityGate({
  checked,
  busy,
  protection,
  error,
  onUnlock,
  onCheck,
  onSettings,
  onProfiles,
}: Props) {
  const { t } = useI18n();
  const titleId = useId();
  const descriptionId = useId();
  const requiresUnlock = checked && protection === "password";

  return (
    <Modal
      preventClose
      onClose={() => undefined}
      labelledBy={titleId}
      describedBy={descriptionId}
    >
      <section className="modal compact-modal" aria-busy={busy}>
        <span className="modal-icon">
          <LockKeyhole size={23} />
        </span>
        <h2 id={titleId}>
          {requiresUnlock && error === ""
            ? t("解锁 Termfaro")
            : t("无法打开本地数据")}
        </h2>
        <p className="muted" id={descriptionId}>
          {requiresUnlock
            ? t(
                "Termfaro 已启用应用主密码。解锁一次后即可使用主机、凭据与配置。",
              )
            : t(
                "本地数据暂时无法打开。请重新检查，或在系统设置中查看保存目录与应用安全。",
              )}
        </p>
        {error !== "" && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
        <footer className="modal-actions">
          {onSettings !== undefined && (
            <button
              className="button secondary"
              type="button"
              disabled={busy}
              onClick={onSettings}
            >
              {t("系统设置")}
            </button>
          )}
          {onProfiles !== undefined && (
            <button
              className="button secondary"
              type="button"
              disabled={busy}
              onClick={onProfiles}
            >
              {t("选择用户空间")}
            </button>
          )}
          <button
            className="button primary"
            type="button"
            autoFocus
            disabled={busy}
            onClick={requiresUnlock ? onUnlock : onCheck}
          >
            {busy ? (
              <LighthouseLoader size={14} />
            ) : requiresUnlock ? (
              <LockKeyhole size={14} />
            ) : (
              <RefreshCw size={14} />
            )}
            {busy
              ? requiresUnlock
                ? t("正在解锁…")
                : t("正在检查…")
              : requiresUnlock
                ? t("输入应用主密码")
                : t("重新检查")}
          </button>
        </footer>
      </section>
    </Modal>
  );
}

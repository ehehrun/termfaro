import { useI18n } from "../I18nContext";
import { useState } from "react";
import { LockKeyhole } from "lucide-react";
import { Modal } from "./Modal";
interface Props {
  busy: boolean;
  error: string;
  profileName?: string;
  onUnlock(password: string): Promise<void>;
  onClose(): void;
}
export function WorkspaceUnlockDialog({
  busy,
  error,
  profileName,
  onUnlock,
  onClose,
}: Props) {
  const { t } = useI18n();
  const [password, setPassword] = useState("");
  return (
    <Modal
      onClose={onClose}
      preventClose={busy}
      labelledBy="workspace-unlock-title"
    >
      <form
        className="modal compact-modal"
        onSubmit={(event) => {
          event.preventDefault();
          void onUnlock(password);
        }}
      >
        <span className="modal-icon">
          <LockKeyhole size={23} />
        </span>
        <h2 id="workspace-unlock-title">
          {profileName === undefined
            ? t("解锁 Termfaro")
            : t("解锁「{name}」", { name: profileName })}
        </h2>
        {profileName === undefined && (
          <p className="muted">
            {t("输入应用主密码后进入 Termfaro，主机、凭据与配置统一解锁。")}
          </p>
        )}
        <label>
          {profileName === undefined ? t("应用主密码") : t("空间密码")}
          <input
            type="password"
            required
            disabled={busy}
            value={password}
            onChange={(event) => setPassword(event.target.value)}
            autoComplete="off"
            autoCapitalize="none"
            spellCheck={false}
          />
        </label>
        {error && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
        <footer className="modal-actions">
          <button
            className="button secondary"
            type="button"
            disabled={busy}
            onClick={onClose}
          >
            {profileName === undefined ? t("取消") : t("选择用户空间")}
          </button>
          <button
            className="button primary"
            type="submit"
            disabled={busy || password === ""}
          >
            {busy ? t("解锁中…") : t("解锁")}
          </button>
        </footer>
      </form>
    </Modal>
  );
}

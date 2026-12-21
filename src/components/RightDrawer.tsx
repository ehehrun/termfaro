import { useI18n } from "../I18nContext";
import { useId, type ReactNode } from "react";
import { X } from "lucide-react";
import { Modal } from "./Modal";
import "./RightDrawer.css";
interface Props {
  title: string;
  description?: string;
  className?: string;
  active: boolean;
  onClose(): void;
  preventClose?: boolean;
  children: ReactNode;
}
export function RightDrawer({
  title,
  description,
  className = "",
  active,
  onClose,
  preventClose = false,
  children,
}: Props) {
  const { t } = useI18n();
  const headingId = useId();
  const descriptionId = useId();
  return (
    <Modal
      className={`right-drawer ${className}`}
      open={active}
      onClose={onClose}
      preventClose={preventClose}
      labelledBy={headingId}
      describedBy={description === undefined ? undefined : descriptionId}
    >
      <header className="drawer-header">
        <div>
          <h2 id={headingId}>{title}</h2>
          {description && <p id={descriptionId}>{description}</p>}
        </div>
        <button
          className="icon-button"
          type="button"
          onClick={onClose}
          disabled={preventClose}
          aria-label={t("关闭{value0}", { value0: title })}
          title={t("关闭")}
        >
          <X size={16} />
        </button>
      </header>
      <div className="drawer-content">{children}</div>
    </Modal>
  );
}

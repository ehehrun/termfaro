import { CardMenu } from "./CardMenu";
import { useId, useRef, useState } from "react";
import { Cable, Copy, Ellipsis, Settings2, Trash2 } from "lucide-react";
import { useI18n } from "../I18nContext";
import { connectionIconColor } from "../connectionIconColor";
import type { SerialConnection } from "../types";
import "./SerialConnectionCard.css";

interface Props {
  profile: SerialConnection;
  selected: boolean;
  marked: boolean;
  disabled?: boolean;
  onOpen(): void;
  onEdit(): void;
  onDuplicate(): void;
  onDelete(): void;
}

export function SerialConnectionCard({
  profile,
  selected,
  marked,
  disabled = false,
  onOpen,
  onEdit,
  onDuplicate,
  onDelete,
}: Props) {
  const { t } = useI18n();
  const [menu, setMenu] = useState(false);
  const menuTrigger = useRef<HTMLButtonElement>(null);
  const menuId = useId();
  const details = `${profile.port} · ${profile.baudRate} baud`;
  return (
    <article
      data-host-id={profile.id}
      className={`host-card serial-connection-card ${selected ? "is-editing" : ""} ${marked ? "is-selected" : ""}`}
      onContextMenu={(event) => {
        event.preventDefault();
        if (!disabled) setMenu(true);
      }}
    >
      <button
        className="host-open"
        type="button"
        disabled={disabled}
        onClick={onOpen}
        aria-pressed={marked}
        aria-label={t("打开串口连接 {name}", { name: profile.name })}
        title={details}
      >
        <span
          className="server-avatar"
          style={{ backgroundColor: connectionIconColor(profile.id) }}
        >
          <Cable size={19} />
        </span>
        <span className="host-card-copy">
          <strong>{profile.name}</strong>
          <span className="host-card-meta">
            <span className="serial-connection-badge">{t("串口")}</span>
            <span>{details}</span>
            {profile.group !== "" && (
              <span className="host-card-group">{profile.group}</span>
            )}
          </span>
        </span>
      </button>
      <div className="card-menu-wrap">
        <button
          ref={menuTrigger}
          className="icon-button"
          type="button"
          disabled={disabled}
          aria-label={t("{name} 更多操作", { name: profile.name })}
          aria-haspopup="menu"
          aria-expanded={menu}
          aria-controls={menu ? menuId : undefined}
          onClick={() => setMenu(!menu)}
        >
          <Ellipsis size={18} />
        </button>
        {menu && (
          <CardMenu
            anchor={menuTrigger}
            id={menuId}
            label={t("{name} 更多操作", { name: profile.name })}
            onClose={() => setMenu(false)}
          >
            <button
              type="button"
              role="menuitem"
              disabled={disabled}
              onClick={() => {
                setMenu(false);
                onEdit();
              }}
            >
              <Settings2 size={14} />
              {t("编辑串口连接")}
            </button>
            <button
              type="button"
              role="menuitem"
              disabled={disabled}
              onClick={() => {
                setMenu(false);
                onDuplicate();
              }}
            >
              <Copy size={14} />
              {t("复制创建")}
            </button>
            <button
              type="button"
              role="menuitem"
              className="danger-text"
              disabled={disabled}
              onClick={() => {
                setMenu(false);
                onDelete();
              }}
            >
              <Trash2 size={14} />
              {t("移除串口连接")}
            </button>
          </CardMenu>
        )}
      </div>
    </article>
  );
}

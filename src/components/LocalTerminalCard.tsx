import { CardMenu } from "./CardMenu";
import { useId, useRef, useState } from "react";
import { Ellipsis, Settings2, Terminal, Trash2 } from "lucide-react";
import { useI18n } from "../I18nContext";
import { connectionIconColor } from "../connectionIconColor";
import type { LocalTerminal } from "../types";
import "./LocalTerminalCard.css";

interface Props {
  profile: LocalTerminal;
  selected: boolean;
  marked: boolean;
  onOpen(): void;
  onEdit(): void;
  onDelete(): void;
}

export function LocalTerminalCard({
  profile,
  selected,
  marked,
  onOpen,
  onEdit,
  onDelete,
}: Props) {
  const { t } = useI18n();
  const [menu, setMenu] = useState(false);
  const menuTrigger = useRef<HTMLButtonElement>(null);
  const menuId = useId();
  const directory =
    profile.workingDirectory === ""
      ? t("用户主目录")
      : profile.workingDirectory;
  return (
    <article
      data-host-id={profile.id}
      className={`host-card local-terminal-card ${selected ? "is-editing" : ""} ${marked ? "is-selected" : ""}`}
      onContextMenu={(event) => {
        event.preventDefault();
        setMenu(true);
      }}
    >
      <button
        className="host-open"
        type="button"
        onClick={onOpen}
        aria-pressed={marked}
        aria-label={t("打开本地终端 {name}", { name: profile.name })}
        title={directory}
      >
        <span
          className="server-avatar"
          style={{ backgroundColor: connectionIconColor(profile.id) }}
        >
          <Terminal size={19} />
        </span>
        <span className="host-card-copy">
          <strong>{profile.name}</strong>
          <span className="host-card-meta">
            <span className="local-terminal-badge">{t("本地")}</span>
            <span>{directory}</span>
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
              onClick={() => {
                setMenu(false);
                onEdit();
              }}
            >
              <Settings2 size={14} />
              {t("编辑本地终端")}
            </button>
            <button
              type="button"
              role="menuitem"
              className="danger-text"
              onClick={() => {
                setMenu(false);
                onDelete();
              }}
            >
              <Trash2 size={14} />
              {t("移除本地终端")}
            </button>
          </CardMenu>
        )}
      </div>
    </article>
  );
}

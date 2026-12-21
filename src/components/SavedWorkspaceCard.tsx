import { CardMenu } from "./CardMenu";
import { useId, useRef, useState } from "react";
import { Copy, Ellipsis, PanelsTopLeft, Settings2, Trash2 } from "lucide-react";
import { useI18n } from "../I18nContext";
import { connectionIconColor } from "../connectionIconColor";
import { savedWorkspaceLeaves } from "../savedWorkspace";
import type { SavedWorkspace } from "../types";
import "./SavedWorkspaceCard.css";

interface Props {
  profile: SavedWorkspace;
  selected: boolean;
  marked: boolean;
  disabled?: boolean;
  onOpen(): void;
  onEdit(): void;
  onDuplicate(): void;
  onDelete(): void;
}

export function SavedWorkspaceCard({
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
  return (
    <article
      data-host-id={profile.id}
      className={`host-card saved-workspace-card ${selected ? "is-editing" : ""} ${marked ? "is-selected" : ""}`}
      onContextMenu={(event) => {
        event.preventDefault();
        if (!disabled) setMenu(true);
      }}
    >
      <button
        className="host-open"
        type="button"
        disabled={disabled}
        aria-pressed={marked}
        onClick={(event) => {
          if (event.detail <= 1) onOpen();
        }}
        aria-label={t("打开工作区 {name}", { name: profile.name })}
      >
        <span
          className="server-avatar"
          style={{ backgroundColor: connectionIconColor(profile.id) }}
        >
          <PanelsTopLeft size={19} />
        </span>
        <span className="host-card-copy">
          <strong>{profile.name}</strong>
          <span className="host-card-meta">
            <span className="saved-workspace-badge">{t("分屏工作区")}</span>
            <span>
              {t("{count} 个面板", {
                count: savedWorkspaceLeaves(profile.root).length,
              })}
            </span>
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
              {t("编辑工作区")}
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
              {t("移除工作区")}
            </button>
          </CardMenu>
        )}
      </div>
    </article>
  );
}

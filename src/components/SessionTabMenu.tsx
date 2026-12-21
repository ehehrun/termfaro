import { useI18n } from "../I18nContext";
import { useLayoutEffect, useRef, useState } from "react";
import {
  Columns2,
  Copy,
  ExternalLink,
  LockKeyhole,
  Palette,
  Pencil,
  RotateCw,
  Rows2,
  Save,
  X,
} from "lucide-react";
import "./SessionTabMenu.css";
interface Props {
  x: number;
  y: number;
  title: string;
  canDuplicate: boolean;
  canReconnect: boolean;
  canOpenWindow?: boolean;
  grouped: boolean;
  closeLabel: string;
  onDuplicate(): void;
  onReconnect?(): void;
  onOpenWindow?(): void;
  onLock?(): void;
  onSave?(): void;
  onSaveWorkspace?(): void;
  onRename(): void;
  onTheme?(): void;
  onSplit(edge: "right" | "bottom"): void;
  onDetach(): void;
  onCloseSessions(): void;
  onDismiss(): void;
}
export function SessionTabMenu(props: Props) {
  const { t } = useI18n();
  const menu = useRef<HTMLDivElement>(null);
  const restoreFocus = useRef(false);
  const [position, setPosition] = useState({ x: props.x, y: props.y });
  useLayoutEffect(() => {
    const element = menu.current!;
    const previousFocus = document.activeElement;
    const bounds = element.getBoundingClientRect();
    setPosition({
      x: Math.max(8, Math.min(props.x, window.innerWidth - bounds.width - 8)),
      y: Math.max(8, Math.min(props.y, window.innerHeight - bounds.height - 8)),
    });
    element.querySelector<HTMLButtonElement>("button:not(:disabled)")!.focus();
    return () => {
      if (
        restoreFocus.current &&
        element.contains(document.activeElement) &&
        previousFocus instanceof HTMLElement &&
        previousFocus.isConnected
      )
        previousFocus.focus({ preventScroll: true });
    };
  }, [props.x, props.y]);
  function dismiss() {
    restoreFocus.current = true;
    props.onDismiss();
  }
  return (
    <>
      <div
        className="session-menu-dismiss"
        onPointerDown={dismiss}
        onContextMenu={(event) => {
          event.preventDefault();
          dismiss();
        }}
      />
      <div
        ref={menu}
        className="session-tab-menu"
        role="menu"
        aria-label={t("会话操作 · ") + props.title}
        style={{ left: position.x, top: position.y }}
        onKeyDown={(event) => {
          event.stopPropagation();
          if (event.key === "Escape") {
            event.preventDefault();
            dismiss();
            return;
          }
          if (event.key === "Tab") {
            event.preventDefault();
            dismiss();
            return;
          }
          if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key))
            return;
          event.preventDefault();
          const items = [
            ...event.currentTarget.querySelectorAll<HTMLButtonElement>(
              "button:not(:disabled)",
            ),
          ];
          const current = items.indexOf(
            document.activeElement as HTMLButtonElement,
          );
          const next =
            event.key === "Home"
              ? 0
              : event.key === "End"
                ? items.length - 1
                : (current +
                    (event.key === "ArrowDown" ? 1 : -1) +
                    items.length) %
                  items.length;
          items[next].focus();
        }}
      >
        {props.onReconnect !== undefined && (
          <button
            role="menuitem"
            disabled={!props.canReconnect}
            onClick={props.onReconnect}
          >
            <RotateCw size={14} />
            {t("重新连接")}
          </button>
        )}
        <button
          role="menuitem"
          disabled={!props.canDuplicate}
          onClick={props.onDuplicate}
        >
          <Copy size={14} />
          {t("复制会话")}
        </button>
        {props.onOpenWindow !== undefined && (
          <button
            role="menuitem"
            disabled={!props.canOpenWindow}
            onClick={props.onOpenWindow}
          >
            <ExternalLink size={14} />
            {t("在独立窗口中打开")}
          </button>
        )}
        {props.onLock !== undefined && (
          <button role="menuitem" onClick={props.onLock}>
            <LockKeyhole size={14} />
            {t("锁定会话")}
          </button>
        )}
        {props.onSave !== undefined && (
          <button role="menuitem" onClick={props.onSave}>
            <Save size={14} />
            {t("保存为本地终端…")}
          </button>
        )}
        {props.onSaveWorkspace !== undefined && (
          <button role="menuitem" onClick={props.onSaveWorkspace}>
            <Columns2 size={14} />
            {t("保存为分屏工作区…")}
          </button>
        )}
        <button role="menuitem" onClick={props.onRename}>
          <Pencil size={14} />
          {t("重命名会话")}
        </button>
        {props.onTheme !== undefined && <button role="menuitem" onClick={props.onTheme}>
          <Palette size={14} />
          {t("会话主题…")}
        </button>}
        <div role="separator" />
        <button
          role="menuitem"
          disabled={!props.canDuplicate}
          onClick={() => props.onSplit("right")}
        >
          <Columns2 size={14} />
          {t("左右分屏")}
        </button>
        <button
          role="menuitem"
          disabled={!props.canDuplicate}
          onClick={() => props.onSplit("bottom")}
        >
          <Rows2 size={14} />
          {t("上下分屏")}
        </button>
        {props.grouped && (
          <button role="menuitem" onClick={props.onDetach}>
            <ExternalLink size={14} />
            {t("移为独立标签")}
          </button>
        )}
        <div role="separator" />
        <button
          role="menuitem"
          className="danger-text"
          onClick={props.onCloseSessions}
        >
          <X size={14} />
          {props.closeLabel}
        </button>
      </div>
    </>
  );
}

import {
  useLayoutEffect,
  useRef,
  useState,
  type HTMLAttributes,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { Activity, Plug, Send, Trash2 } from "lucide-react";
import type { MessageKey, TranslationValues } from "./i18n";
import { selectHostIds } from "./hostSelection";
import "./HostSelection.css";

interface Options {
  entries: readonly { id: string }[];
  scope: string;
  active: boolean;
  isMac: boolean;
  t(message: MessageKey, values?: TranslationValues): string;
  onConnect(ids: string[]): void;
  onDelete(ids: string[]): void;
  onMove(ids: string[], group: string): void;
  onScan(ids: string[]): void;
  canScan(ids: string[]): boolean;
  onSend?(ids: string[]): void;
  canSend(ids: string[]): boolean;
}

interface Gesture {
  pointerId: number;
  source: DOMRect | null;
  scope: string;
  owner: HTMLDivElement;
  capture: HTMLElement;
  scrollport: HTMLElement;
  startX: number;
  startY: number;
  clientX: number;
  clientY: number;
  initial: Set<string>;
  ids: string[];
  collapseId: string | null;
  additive: boolean;
  moved: boolean;
}

interface Menu {
  x: number;
  y: number;
  ids: string[];
}

function ignoredTarget(target: Element) {
  return (
    target.closest(
      ".card-menu-wrap, .card-delete-confirm, .host-selection-menu, button:not(.host-open), a, input, textarea, select, [contenteditable=true]",
    ) !== null
  );
}

function cardAt(target: EventTarget | null, area: HTMLElement) {
  if (!(target instanceof Element) || ignoredTarget(target)) return null;
  const card = target.closest<HTMLElement>("[data-host-id]");
  return card !== null && area.contains(card) ? card : null;
}

function orderedIds(
  entries: Options["entries"],
  selection: ReadonlySet<string>,
) {
  return entries
    .filter((entry) => selection.has(entry.id))
    .map((entry) => entry.id);
}

export function useHostSelection(options: Options) {
  const latest = useRef(options);
  latest.current = options;
  const areaRef = useRef<HTMLDivElement>(null);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const selected = useRef(selectedIds);
  const anchor = useRef<string | null>(null);
  const gesture = useRef<Gesture | null>(null);
  const detachGesture = useRef<(() => void) | null>(null);
  const frame = useRef<number | null>(null);
  const dropTarget = useRef<HTMLElement | null>(null);
  const marqueeRef = useRef<HTMLDivElement>(null);
  const dragRef = useRef<HTMLDivElement>(null);
  const suppressClick = useRef(false);
  const clickReset = useRef<number | null>(null);
  const [menu, setMenu] = useState<Menu | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const menuOrigin = useRef<HTMLElement | null>(null);
  const signature = JSON.stringify(options.entries.map((entry) => entry.id));

  function choose(next: Set<string>) {
    if (
      next.size === selected.current.size &&
      [...next].every((id) => selected.current.has(id))
    )
      return;
    selected.current = next;
    setSelectedIds(next);
  }

  function markDrop(target: HTMLElement | null) {
    if (dropTarget.current === target) return;
    if (dropTarget.current !== null)
      delete dropTarget.current.dataset.hostDropTarget;
    dropTarget.current = target;
    if (target !== null) target.dataset.hostDropTarget = "true";
  }

  function endGesture(restore: boolean) {
    const current = gesture.current;
    gesture.current = null;
    detachGesture.current?.();
    detachGesture.current = null;
    if (frame.current !== null) cancelAnimationFrame(frame.current);
    frame.current = null;
    if (
      current !== null &&
      current.capture.hasPointerCapture(current.pointerId)
    )
      current.capture.releasePointerCapture(current.pointerId);
    if (current !== null && restore) choose(current.initial);
    markDrop(null);
    if (marqueeRef.current !== null) marqueeRef.current.hidden = true;
    const preview = dragRef.current;
    if (preview !== null && !preview.hidden) {
      preview.hidden = true;
      preview.replaceChildren();
      delete preview.dataset.count;
    }
  }

  function clearClickSuppression() {
    if (clickReset.current !== null) cancelAnimationFrame(clickReset.current);
    clickReset.current = null;
    suppressClick.current = false;
  }

  function clear() {
    endGesture(false);
    choose(new Set());
    anchor.current = null;
    clearClickSuppression();
    setMenu(null);
  }

  useLayoutEffect(() => {
    clear();
    return () => {
      endGesture(false);
      clearClickSuppression();
    };
  }, [options.scope, options.active, signature]);

  useLayoutEffect(() => {
    if (menu === null) return;
    const element = menuRef.current!;
    const bounds = element.getBoundingClientRect();
    element.style.left = `${Math.max(8, Math.min(menu.x, innerWidth - bounds.width - 8))}px`;
    element.style.top = `${Math.max(8, Math.min(menu.y, innerHeight - bounds.height - 8))}px`;
    element.querySelector<HTMLButtonElement>("button")!.focus();
    const dismiss = () => setMenu(null);
    const outside = (event: PointerEvent) => {
      if (!element.contains(event.target as Node)) dismiss();
    };
    window.addEventListener("pointerdown", outside, true);
    window.addEventListener("scroll", dismiss, true);
    window.addEventListener("resize", dismiss);
    window.addEventListener("blur", dismiss);
    return () => {
      window.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("scroll", dismiss, true);
      window.removeEventListener("resize", dismiss);
      window.removeEventListener("blur", dismiss);
    };
  }, [menu]);

  function paint(current: Gesture) {
    if (current.source !== null) {
      const preview = dragRef.current!;
      if (preview.hidden) {
        // Copy only the grabbed face, excluding the host ID and menu controls.
        preview.replaceChildren(current.capture.cloneNode(true));
        preview.style.width = `${current.source.width}px`;
        if (current.ids.length > 1)
          preview.dataset.count = String(current.ids.length);
        preview.hidden = false;
      }
      const x = current.source.left + current.clientX - current.startX;
      const y = current.source.top + current.clientY - current.startY;
      preview.style.transform = `translate(${x}px, ${y}px)`;
      const target = document
        .elementFromPoint(current.clientX, current.clientY)
        ?.closest<HTMLElement>("[data-host-group]");
      markDrop(
        target !== null &&
          target !== undefined &&
          current.owner.contains(target)
          ? target
          : null,
      );
      return;
    }
    const port = current.scrollport.getBoundingClientRect();
    const x = current.clientX - port.left + current.scrollport.scrollLeft;
    const y = current.clientY - port.top + current.scrollport.scrollTop;
    const left = Math.min(current.startX, x);
    const top = Math.min(current.startY, y);
    const right = Math.max(current.startX, x);
    const bottom = Math.max(current.startY, y);
    const next = current.additive
      ? new Set(current.initial)
      : new Set<string>();
    const available = new Set(latest.current.entries.map((entry) => entry.id));
    for (const card of current.owner.querySelectorAll<HTMLElement>(
      "[data-host-id]",
    )) {
      const id = card.dataset.hostId!;
      if (!available.has(id)) continue;
      const bounds = card.getBoundingClientRect();
      const cardLeft = bounds.left - port.left + current.scrollport.scrollLeft;
      const cardTop = bounds.top - port.top + current.scrollport.scrollTop;
      if (
        cardLeft < right &&
        cardLeft + bounds.width > left &&
        cardTop < bottom &&
        cardTop + bounds.height > top
      )
        next.add(id);
    }
    choose(next);
    const box = marqueeRef.current!;
    const clippedLeft = Math.max(
      port.left,
      left + port.left - current.scrollport.scrollLeft,
    );
    const clippedTop = Math.max(
      port.top,
      top + port.top - current.scrollport.scrollTop,
    );
    const clippedRight = Math.min(
      port.right,
      right + port.left - current.scrollport.scrollLeft,
    );
    const clippedBottom = Math.min(
      port.bottom,
      bottom + port.top - current.scrollport.scrollTop,
    );
    box.hidden = false;
    box.style.left = `${clippedLeft}px`;
    box.style.top = `${clippedTop}px`;
    box.style.width = `${Math.max(0, clippedRight - clippedLeft)}px`;
    box.style.height = `${Math.max(0, clippedBottom - clippedTop)}px`;
  }

  function schedulePaint() {
    if (frame.current !== null) return;
    frame.current = requestAnimationFrame(() => {
      frame.current = null;
      const current = gesture.current;
      if (current === null || !current.moved) return;
      const bounds = current.scrollport.getBoundingClientRect();
      const distance =
        current.clientY < bounds.top + 28
          ? current.clientY - bounds.top - 28
          : current.clientY > bounds.bottom - 28
            ? current.clientY - bounds.bottom + 28
            : 0;
      const before = current.scrollport.scrollTop;
      current.scrollport.scrollTop += Math.max(
        -18,
        Math.min(18, distance * 0.5),
      );
      paint(current);
      if (current.scrollport.scrollTop !== before) schedulePaint();
    });
  }

  function begin(event: ReactPointerEvent<HTMLDivElement>) {
    if (!latest.current.active || event.button !== 0) return;
    if (latest.current.isMac && event.ctrlKey) return;
    if (gesture.current !== null) {
      event.preventDefault();
      return;
    }
    const area = event.currentTarget;
    const card = cardAt(event.target, area);
    const source = card === null ? null : card.getBoundingClientRect();
    const target = event.target as Element;
    if (ignoredTarget(target)) return;
    const blank = card === null && target.closest(".hosts-container") !== null;
    if (card === null && !blank) return;
    clearClickSuppression();
    setMenu(null);
    const initial = new Set(selected.current);
    const additive = latest.current.isMac ? event.metaKey : event.ctrlKey;
    let collapseId: string | null = null;
    if (card !== null) {
      const id = card.dataset.hostId!;
      const keep = !additive && !event.shiftKey && selected.current.has(id);
      if (!keep)
        choose(
          selectHostIds(
            latest.current.entries,
            selected.current,
            id,
            anchor.current,
            event.shiftKey,
            additive,
          ),
        );
      else collapseId = id;
      if (!event.shiftKey || anchor.current === null) anchor.current = id;
      card
        .querySelector<HTMLButtonElement>(".host-open")!
        .focus({ preventScroll: true });
    } else {
      event.preventDefault();
      area.focus({ preventScroll: true });
      if (!additive && !event.shiftKey) choose(new Set());
    }
    const scrollport = area.closest<HTMLElement>(".main-content")!;
    // A fixed drag preview follows viewport deltas. Only the marquee tracks scrolled content.
    const { clientX, clientY } = event;
    let startX = clientX;
    let startY = clientY;
    if (source === null) {
      const bounds = scrollport.getBoundingClientRect();
      startX += scrollport.scrollLeft - bounds.left;
      startY += scrollport.scrollTop - bounds.top;
    }
    const current: Gesture = {
      pointerId: event.pointerId,
      source,
      scope: latest.current.scope,
      owner: area,
      capture:
        card === null ? area : card.querySelector<HTMLElement>(".host-open")!,
      scrollport,
      startX,
      startY,
      clientX,
      clientY,
      initial,
      ids: orderedIds(latest.current.entries, selected.current),
      collapseId,
      additive: additive || event.shiftKey,
      moved: false,
    };
    gesture.current = current;
    current.capture.setPointerCapture(current.pointerId);
    const move = (next: PointerEvent) => {
      if (next.pointerId !== current.pointerId) return;
      if ((next.buttons & 1) === 0) {
        endGesture(true);
        return;
      }
      current.clientX = next.clientX;
      current.clientY = next.clientY;
      if (!current.moved) {
        if (Math.hypot(next.clientX - clientX, next.clientY - clientY) < 6) return;
        if (card !== null && !selected.current.has(card.dataset.hostId!)) return;
        current.moved = true;
      }
      next.preventDefault();
      schedulePaint();
    };
    const finish = (next: PointerEvent) => {
      if (next.pointerId !== current.pointerId) return;
      current.clientX = next.clientX;
      current.clientY = next.clientY;
      if (current.moved) paint(current);
      const destination = dropTarget.current?.getAttribute("data-host-group");
      const valid =
        latest.current.active && latest.current.scope === current.scope;
      if (!current.moved && current.collapseId !== null)
        choose(new Set([current.collapseId]));
      endGesture(false);
      if (current.moved) {
        suppressClick.current = true;
        clickReset.current = requestAnimationFrame(() => {
          clickReset.current = null;
          suppressClick.current = false;
        });
      }
      if (
        valid &&
        current.source !== null &&
        current.moved &&
        destination !== null &&
        destination !== undefined
      )
        latest.current.onMove(current.ids, destination);
    };
    const cancel = (next: PointerEvent) => {
      if (next.pointerId === current.pointerId) endGesture(true);
    };
    const lostCapture = (next: PointerEvent) => {
      if (next.pointerId === current.pointerId) endGesture(true);
    };
    const blur = () => endGesture(true);
    const escape = (next: KeyboardEvent) => {
      if (next.key !== "Escape") return;
      next.preventDefault();
      next.stopPropagation();
      endGesture(true);
    };
    window.addEventListener("pointermove", move, { passive: false });
    window.addEventListener("pointerup", finish);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("blur", blur);
    window.addEventListener("keydown", escape, true);
    scrollport.addEventListener("scroll", schedulePaint);
    current.capture.addEventListener("lostpointercapture", lostCapture);
    detachGesture.current = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", finish);
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("blur", blur);
      window.removeEventListener("keydown", escape, true);
      scrollport.removeEventListener("scroll", schedulePaint);
      current.capture.removeEventListener("lostpointercapture", lostCapture);
    };
  }

  function showMenu(x: number, y: number, origin: HTMLElement) {
    const ids = orderedIds(latest.current.entries, selected.current);
    if (ids.length === 0) return;
    menuOrigin.current = origin;
    setMenu({ x, y, ids });
  }

  const areaProps: HTMLAttributes<HTMLDivElement> = {
    className: "host-selection-area",
    role: "group",
    "aria-label": options.t("主机选择区域"),
    tabIndex: 0,
    onPointerDownCapture: begin,
    onDragStartCapture: (event) => {
      if (cardAt(event.target, event.currentTarget) !== null)
        event.preventDefault();
    },
    onClickCapture: (event) => {
      if (ignoredTarget(event.target as Element)) return;
      if (suppressClick.current) {
        event.preventDefault();
        event.stopPropagation();
        clearClickSuppression();
        return;
      }
      const card = cardAt(event.target, event.currentTarget);
      if (card === null) return;
      event.preventDefault();
      event.stopPropagation();
      if (event.detail === 0 && latest.current.active)
        latest.current.onConnect([card.dataset.hostId!]);
    },
    onDoubleClickCapture: (event) => {
      const card = cardAt(event.target, event.currentTarget);
      if (card === null) return;
      event.preventDefault();
      event.stopPropagation();
      if (
        latest.current.active &&
        !event.shiftKey &&
        !event.ctrlKey &&
        !event.metaKey
      )
        latest.current.onConnect([card.dataset.hostId!]);
    },
    onContextMenuCapture: (event) => {
      if (ignoredTarget(event.target as Element)) return;
      const area = event.currentTarget;
      const card = cardAt(event.target, area);
      if (
        card === null &&
        !(event.target as Element).closest(".hosts-container")
      )
        return;
      event.preventDefault();
      event.stopPropagation();
      if (!latest.current.active) return;
      if (card !== null && !selected.current.has(card.dataset.hostId!)) {
        const id = card.dataset.hostId!;
        choose(new Set([id]));
        anchor.current = id;
      }
      showMenu(
        event.clientX,
        event.clientY,
        card?.querySelector<HTMLElement>(".host-open") ?? area,
      );
    },
    onKeyDownCapture: (event) => {
      if (event.nativeEvent.isComposing || event.keyCode === 229) return;
      if (ignoredTarget(event.target as Element)) return;
      const card = cardAt(event.target, event.currentTarget);
      if (card === null && event.target !== event.currentTarget) return;
      if (event.key === "Escape") {
        if (selected.current.size === 0 && menu === null) return;
        event.preventDefault();
        event.stopPropagation();
        clear();
        return;
      }
      if (!latest.current.active) return;
      if (
        (latest.current.isMac ? event.metaKey : event.ctrlKey) &&
        event.key.toLowerCase() === "a"
      ) {
        event.preventDefault();
        event.stopPropagation();
        choose(new Set(latest.current.entries.map((entry) => entry.id)));
      } else if (event.key === "Enter") {
        event.preventDefault();
        event.stopPropagation();
        if (event.repeat) return;
        const ids = orderedIds(latest.current.entries, selected.current);
        if (ids.length > 0) latest.current.onConnect(ids);
        else if (card !== null)
          latest.current.onConnect([card.dataset.hostId!]);
      } else if (event.key === " " && card !== null) {
        event.preventDefault();
        event.stopPropagation();
        const id = card.dataset.hostId!;
        choose(
          selectHostIds(
            latest.current.entries,
            selected.current,
            id,
            anchor.current,
            event.shiftKey,
            true,
          ),
        );
        if (!event.shiftKey || anchor.current === null) anchor.current = id;
      } else if (
        event.key === "ContextMenu" ||
        (event.shiftKey && event.key === "F10")
      ) {
        event.preventDefault();
        event.stopPropagation();
        if (card !== null && !selected.current.has(card.dataset.hostId!))
          choose(new Set([card.dataset.hostId!]));
        const origin =
          card?.querySelector<HTMLElement>(".host-open") ?? event.currentTarget;
        const bounds = origin.getBoundingClientRect();
        showMenu(bounds.left + 12, bounds.bottom, origin);
      }
    },
  };

  const dragPreview = (
    <div
      ref={dragRef}
      className="host-card host-selection-drag"
      inert
      hidden
      aria-hidden="true"
    />
  );
  const overlay = (
    <>
      <div
        ref={marqueeRef}
        className="host-selection-marquee"
        hidden
        aria-hidden="true"
      />
      {selectedIds.size > 0 && (
        <span className="sr-only" role="status">
          {options.t("已选择 {count} 个连接", { count: selectedIds.size })}
        </span>
      )}
      {menu !== null && (
        <div
          ref={menuRef}
          className="host-selection-menu dropdown-menu"
          role="menu"
          aria-label={options.t("已选择 {count} 个连接", {
            count: menu.ids.length,
          })}
          style={{ left: menu.x, top: menu.y }}
          onContextMenu={(event) => event.preventDefault()}
          onKeyDown={(event) => {
            event.stopPropagation();
            if (event.key === "Escape" || event.key === "Tab") {
              if (event.key === "Escape") event.preventDefault();
              setMenu(null);
              if (event.key === "Escape") menuOrigin.current!.focus();
              return;
            }
            if (!["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key))
              return;
            event.preventDefault();
            const items = [
              ...event.currentTarget.querySelectorAll<HTMLButtonElement>(
                "button",
              ),
            ].filter((button) => !button.disabled);
            const index = items.indexOf(
              document.activeElement as HTMLButtonElement,
            );
            const next =
              event.key === "Home"
                ? 0
                : event.key === "End"
                  ? items.length - 1
                  : (index +
                      (event.key === "ArrowDown" ? 1 : -1) +
                      items.length) %
                    items.length;
            items[next].focus();
          }}
        >
          <div className="host-selection-menu-count">
            {options.t("已选择 {count} 个连接", { count: menu.ids.length })}
          </div>
          <button
            type="button"
            role="menuitem"
            onClick={() => {
              setMenu(null);
              latest.current.onConnect(menu.ids);
            }}
          >
            <Plug size={14} />
            {options.t("连接")}
          </button>
          <button
            type="button"
            role="menuitem"
            disabled={!options.canScan(menu.ids)}
            onClick={() => {
              setMenu(null);
              latest.current.onScan(menu.ids);
            }}
          >
            <Activity size={14} />
            {options.t("加入扫描任务")}
          </button>
          {options.onSend !== undefined && (
            <button
              type="button"
              role="menuitem"
              disabled={!options.canSend(menu.ids)}
              onClick={() => {
                setMenu(null);
                latest.current.onSend?.(menu.ids);
              }}
            >
              <Send size={14} />
              {options.t("发送到用户空间")}
            </button>
          )}
          <button
            type="button"
            role="menuitem"
            className="danger-text"
            onClick={() => {
              setMenu(null);
              latest.current.onDelete(menu.ids);
            }}
          >
            <Trash2 size={14} />
            {options.t("批量删除")}
          </button>
        </div>
      )}
    </>
  );

  return { selectedIds, areaRef, areaProps, dragPreview, overlay, clear };
}

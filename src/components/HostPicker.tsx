import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { ChevronDown, Search, Server } from "lucide-react";
import { useI18n } from "../I18nContext";
import type { Host } from "../types";
import { connectionIconColor } from "../connectionIconColor";
import { HostIcon } from "./HostIcon";
import "./HostPicker.css";

export function HostPicker({
  hosts,
  value,
  active,
  onChange,
  autoFocus = false,
}: {
  hosts: Host[];
  value: string;
  active: boolean;
  onChange(id: string): void;
  autoFocus?: boolean;
}) {
  const { t } = useI18n();
  const id = useId();
  const control = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [activeId, setActiveId] = useState<string | null>(null);
  const [placement, setPlacement] = useState({ above: false, maxHeight: 240 });
  const selected = hosts.find((host) => host.id === value);
  const search = query.toLocaleLowerCase();
  const choices = hosts.filter((host) =>
    host.name.toLocaleLowerCase().includes(search),
  );
  const highlightedIndex = choices.findIndex((host) => host.id === activeId);
  const highlighted = choices[highlightedIndex];

  function close() {
    setOpen(false);
    setQuery("");
    setActiveId(null);
  }
  function measure() {
    const rect = control.current!.getBoundingClientRect();
    const pane = control
      .current!.closest(".ft-pane-empty, .ft-pane")!
      .getBoundingClientRect();
    const below = Math.max(0, pane.bottom - rect.bottom - 6);
    const above = Math.max(0, rect.top - pane.top - 6);
    const next = { above: below < Math.min(200, above), maxHeight: 0 };
    next.maxHeight = Math.min(240, next.above ? above : below);
    setPlacement((previous) =>
      previous.above === next.above && previous.maxHeight === next.maxHeight
        ? previous
        : next,
    );
  }
  function openChoices(last = false) {
    if (!active || open) return;
    measure();
    setQuery("");
    setActiveId(
      selected === undefined
        ? ((last ? hosts.at(-1)?.id : hosts[0]?.id) ?? null)
        : selected.id,
    );
    setOpen(true);
  }
  function choose(host: Host) {
    if (!active) return;
    onChange(host.id);
    close();
    input.current!.focus();
  }
  function keyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (
      event.nativeEvent.isComposing ||
      event.nativeEvent.keyCode === 229 ||
      !active
    )
      return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (!open) openChoices(event.key === "ArrowUp");
      else {
        const index = choices.findIndex((host) => host.id === activeId);
        const next =
          index < 0
            ? event.key === "ArrowDown"
              ? 0
              : choices.length - 1
            : Math.max(
                0,
                Math.min(
                  choices.length - 1,
                  index + (event.key === "ArrowDown" ? 1 : -1),
                ),
              );
        setActiveId(choices[next]?.id ?? null);
      }
    } else if (!open && (event.key === "Enter" || event.key === " ")) {
      event.preventDefault();
      openChoices();
    } else if (open && event.key === "Enter") {
      event.preventDefault();
      if (highlighted !== undefined) choose(highlighted);
    } else if (open && event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      close();
    } else if (event.key === "Tab") close();
  }
  useEffect(() => {
    if (autoFocus && active) input.current!.focus();
  }, [autoFocus, active]);
  useEffect(() => {
    if (!active) {
      close();
      return;
    }
    if (!open) return;
    input.current!.focus();
    const pane = control.current!.closest(".ft-pane-empty, .ft-pane")!;
    const observer = new ResizeObserver(measure);
    observer.observe(pane);
    pane.addEventListener("scroll", measure, { passive: true });
    function dismiss(event: PointerEvent) {
      if (!control.current!.contains(event.target as Node)) close();
    }
    document.addEventListener("pointerdown", dismiss);
    return () => {
      observer.disconnect();
      pane.removeEventListener("scroll", measure);
      document.removeEventListener("pointerdown", dismiss);
    };
  }, [active, open]);
  useEffect(() => {
    if (open && active && highlighted !== undefined)
      list
        .current!.querySelector<HTMLElement>('[data-active="true"]')!
        .scrollIntoView({ block: "nearest" });
  }, [active, open, activeId, query, hosts]);

  function icon(host: Host) {
    const system = host.icon ?? host.detectedIcon;
    return (
      <span
        className="host-picker-avatar"
        style={{ backgroundColor: connectionIconColor(host.id) }}
        aria-hidden="true"
      >
        {system === undefined ? (
          <Server size={15} />
        ) : (
          <HostIcon icon={system} size={18} />
        )}
      </span>
    );
  }
  return (
    <div
      className="host-picker"
      ref={control}
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget)) close();
      }}
    >
      <div className="host-picker-control">
        {open || selected === undefined ? (
          <Search size={15} aria-hidden="true" />
        ) : (
          icon(selected)
        )}
        <input
          ref={input}
          id={id}
          role="combobox"
          aria-label={t("远程主机")}
          aria-autocomplete="list"
          aria-expanded={open && active}
          aria-controls={open && active ? `${id}-list` : undefined}
          aria-activedescendant={
            open && active && highlighted !== undefined
              ? `${id}-option-${highlightedIndex}`
              : undefined
          }
          value={open ? query : selected === undefined ? "" : selected.name}
          placeholder={open ? t("搜索主机名称") : t("选择主机")}
          readOnly={!open}
          disabled={!active}
          autoComplete="off"
          spellCheck={false}
          onFocus={() => openChoices()}
          onClick={() => openChoices()}
          onChange={(event) => {
            const next = event.target.value;
            const search = next.toLocaleLowerCase();
            setQuery(next);
            setActiveId(
              hosts.find((host) =>
                host.name.toLocaleLowerCase().includes(search),
              )?.id ?? null,
            );
          }}
          onKeyDown={keyDown}
        />
        <button
          type="button"
          className="host-picker-toggle"
          disabled={!active}
          tabIndex={-1}
          aria-label={t("选择主机")}
          aria-haspopup="listbox"
          aria-expanded={open && active}
          onPointerDown={(event) => event.preventDefault()}
          onClick={() => {
            if (open) close();
            else openChoices();
          }}
        >
          <ChevronDown size={14} />
        </button>
      </div>
      {open && active && (
        <div
          ref={list}
          id={`${id}-list`}
          role="listbox"
          aria-label={t("远程主机")}
          className={`host-picker-options${placement.above ? " above" : ""}`}
          style={{ maxHeight: placement.maxHeight }}
        >
          {choices.map((host, index) => (
            <button
              type="button"
              role="option"
              key={host.id}
              id={`${id}-option-${index}`}
              tabIndex={-1}
              aria-selected={host.id === value}
              data-active={host.id === activeId}
              onPointerDown={(event) => event.preventDefault()}
              onPointerMove={() => setActiveId(host.id)}
              onClick={() => choose(host)}
            >
              {icon(host)}
              <span className="host-picker-name">{host.name}</span>
            </button>
          ))}
          {choices.length === 0 && (
            <p className="host-picker-empty">{t("没有匹配的主机。")}</p>
          )}
        </div>
      )}
    </div>
  );
}

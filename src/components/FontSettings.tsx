import { useI18n } from "../I18nContext";
import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Check,
  ChevronDown,
  FolderOpen,
  RefreshCw,
  Search,
} from "lucide-react";
import {
  fontFamily,
  type FontInfo,
  type FontSelection,
  type ImportedFont,
} from "../fonts";
import "./FontSettings.css";

interface Props {
  desktop: boolean;
  busy: boolean;
  appFont?: FontSelection;
  terminalFont?: FontSelection;
  restoreError: string;
  onRetry(): Promise<void>;
  onChange(
    target: "appFont" | "terminalFont",
    selection: FontSelection | undefined,
  ): Promise<void>;
}

function FontSelector({
  app,
  fonts,
  importedFonts,
  selection,
  disabled,
  loading,
  onChange,
}: {
  app: boolean;
  fonts: FontInfo[];
  importedFonts: ImportedFont[];
  selection: FontSelection | undefined;
  disabled: boolean;
  loading: boolean;
  onChange(selection: FontSelection | undefined): void;
}) {
  const { t } = useI18n();
  const id = useId();
  const control = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(-1);
  const search = query.trim().toLocaleLowerCase();
  const matchingSystem = fonts.filter(
    (font) =>
      (app ? font.cjk : font.monospace) &&
      font.family.toLocaleLowerCase().includes(search),
  );
  const matchingImported = importedFonts.filter(
    (font) =>
      (app ? font.cjk : font.monospace) &&
      font.family.toLocaleLowerCase().includes(search),
  );
  const showDefault = t("系统默认").toLocaleLowerCase().includes(search);
  const choices: (FontInfo | ImportedFont | undefined)[] = [
    ...(showDefault ? [undefined] : []),
    ...matchingSystem,
    ...matchingImported,
  ];
  const selectedFont =
    selection === undefined
      ? undefined
      : selection.kind === "system"
        ? fonts.find((font) => font.family === selection.family)
        : importedFonts.find((font) => font.id === selection.id);
  let currentLabel = t("系统默认");
  if (selection !== undefined) {
    if (selectedFont !== undefined)
      currentLabel =
        !app && !selectedFont.monospace
          ? t("{value0}（非等宽）", { value0: selectedFont.family })
          : app && !selectedFont.cjk
            ? t("{value0}（字符覆盖不足）", { value0: selectedFont.family })
            : `${selectedFont.family}${selectedFont.monospace ? " · " + t("等宽") : ""}`;
    else if (loading)
      currentLabel =
        selection.kind === "system" ? selection.family : t("导入字体");
    else
      currentLabel =
        selection.kind === "system"
          ? t("{value0}（不在当前字体列表中）", { value0: selection.family })
          : t("已导入字体（当前不可用）");
  }

  function close() {
    setOpen(false);
    setQuery("");
    setActiveIndex(-1);
  }
  function openChoices(direction = 1) {
    if (disabled) return;
    const selectedIndex =
      selection === undefined
        ? choices.indexOf(undefined)
        : selectedFont === undefined
          ? -1
          : choices.indexOf(selectedFont);
    setActiveIndex(
      selectedIndex >= 0
        ? selectedIndex
        : direction === 1
          ? 0
          : choices.length - 1,
    );
    setOpen(true);
  }
  function choose(font: FontInfo | ImportedFont | undefined) {
    if (disabled) return;
    close();
    onChange(
      font === undefined
        ? undefined
        : "id" in font
          ? { kind: "imported", id: font.id }
          : { kind: "system", family: font.family },
    );
  }
  useEffect(() => {
    if (disabled) {
      close();
      return;
    }
    if (!open) return;
    function dismiss(event: PointerEvent) {
      if (!control.current!.contains(event.target as Node)) close();
    }
    document.addEventListener("pointerdown", dismiss);
    return () => document.removeEventListener("pointerdown", dismiss);
  }, [disabled, open]);
  useEffect(() => {
    if (!open || disabled || activeIndex < 0) return;
    const active =
      list.current!.querySelector<HTMLElement>("[data-active=true]");
    if (active !== null) active.scrollIntoView({ block: "nearest" });
  }, [open, disabled, activeIndex, query]);

  function keyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.nativeEvent.isComposing || event.nativeEvent.keyCode === 229)
      return;
    if (disabled) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const direction = event.key === "ArrowDown" ? 1 : -1;
      if (!open) openChoices(direction);
      else
        setActiveIndex((index) =>
          Math.max(0, Math.min(choices.length - 1, index + direction)),
        );
      return;
    }
    if (!open) {
      if (event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        openChoices();
      }
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      if (activeIndex >= 0 && activeIndex < choices.length)
        choose(choices[activeIndex]);
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      close();
    } else if (event.key === "Tab") close();
  }
  function option(font: FontInfo | ImportedFont | undefined, index: number) {
    const selected =
      font === undefined
        ? selection === undefined
        : selection?.kind === "imported"
          ? "id" in font && font.id === selection.id
          : selection?.kind === "system" &&
            !("id" in font) &&
            font.family === selection.family;
    const label = font === undefined ? t("系统默认") : font.family;
    return (
      <button
        key={
          font === undefined ? "default" : "id" in font ? font.id : font.family
        }
        id={`${id}-option-${index}`}
        type="button"
        role="option"
        tabIndex={-1}
        aria-selected={selected}
        data-active={activeIndex === index}
        title={label}
        onPointerDown={(event) => event.preventDefault()}
        onPointerMove={() => setActiveIndex(index)}
        onClick={() => choose(font)}
      >
        <span>{label}</span>
        {font !== undefined && font.monospace && <small>{t("等宽")}</small>}
        {selected && <Check size={13} />}
      </button>
    );
  }
  return (
    <div className="font-setting">
      <label htmlFor={`${id}-input`}>
        {app ? t("应用字体") : t("终端字体")}
      </label>
      <div
        ref={control}
        className="font-picker"
        onBlur={(event) => {
          if (!event.currentTarget.contains(event.relatedTarget)) close();
        }}
      >
        <div className="font-picker-control">
          {open && <Search size={14} aria-hidden />}
          <input
            ref={input}
            id={`${id}-input`}
            role="combobox"
            aria-autocomplete="list"
            aria-expanded={open && !disabled}
            aria-controls={open && !disabled ? `${id}-list` : undefined}
            aria-activedescendant={
              open &&
              !disabled &&
              activeIndex >= 0 &&
              activeIndex < choices.length
                ? `${id}-option-${activeIndex}`
                : undefined
            }
            value={open ? query : currentLabel}
            title={currentLabel}
            readOnly={!open}
            disabled={disabled}
            placeholder={t("搜索字体名称")}
            autoComplete="off"
            spellCheck={false}
            onClick={() => {
              if (!open) openChoices();
            }}
            onChange={(event) => {
              setQuery(event.target.value);
              setActiveIndex(0);
            }}
            onKeyDown={keyDown}
          />
          <button
            type="button"
            className="font-picker-toggle"
            aria-label={app ? t("应用字体") : t("终端字体")}
            aria-haspopup="listbox"
            aria-expanded={open && !disabled}
            disabled={disabled}
            tabIndex={-1}
            onPointerDown={(event) => event.preventDefault()}
            onClick={() => {
              input.current!.focus();
              if (open) close();
              else openChoices();
            }}
          >
            <ChevronDown size={14} />
          </button>
        </div>
        {open && !disabled && (
          <div
            ref={list}
            id={`${id}-list`}
            className="font-picker-options"
            role="listbox"
            aria-label={app ? t("应用字体") : t("终端字体")}
          >
            {showDefault && option(undefined, 0)}
            {matchingSystem.length > 0 && (
              <div role="group" aria-label={t("系统字体")}>
                <div className="font-picker-group" aria-hidden>
                  {t("系统字体")}
                </div>
                {matchingSystem.map((font, index) =>
                  option(font, index + Number(showDefault)),
                )}
              </div>
            )}
            {matchingImported.length > 0 && (
              <div role="group" aria-label={t("导入字体")}>
                <div className="font-picker-group" aria-hidden>
                  {t("导入字体")}
                </div>
                {matchingImported.map((font, index) =>
                  option(
                    font,
                    index + Number(showDefault) + matchingSystem.length,
                  ),
                )}
              </div>
            )}
            {matchingSystem.length === 0 && matchingImported.length === 0 && (
              <p className="font-picker-empty">{t("没有符合条件的字体")}</p>
            )}
          </div>
        )}
      </div>
      <span
        className={`font-preview ${app ? "" : "terminal-font-preview"}`}
        style={{ fontFamily: fontFamily(selection, app ? "app" : "terminal") }}
        aria-label={app ? t("应用字体预览") : t("终端字体预览")}
      >
        <span lang="en">Hello!</span>
        <span lang="zh">你好！</span>
        <span lang="ja">こんにちは！</span>
        <span lang="ko">안녕하세요!</span>
        <span lang="bo">བཀྲ་ཤིས་བདེ་ལེགས།</span>
      </span>
    </div>
  );
}

export function FontSettings({
  desktop,
  busy,
  appFont,
  terminalFont,
  restoreError,
  onRetry,
  onChange,
}: Props) {
  const { t } = useI18n();
  const [fonts, setFonts] = useState<FontInfo[]>([]);
  const [importedFonts, setImportedFonts] = useState<ImportedFont[]>([]);
  const [loading, setLoading] = useState(desktop);
  const [importing, setImporting] = useState(false);
  const [changing, setChanging] = useState(false);
  const [reload, setReload] = useState(0);
  const [error, setError] = useState("");
  const [status, setStatus] = useState("");
  const actionInFlight = useRef(false);
  const mounted = useRef(true);
  const blocked = busy || loading || importing || changing;
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  useEffect(() => {
    if (!desktop) return;
    let cancelled = false;
    setLoading(true);
    setError("");
    void Promise.all([
      invoke<FontInfo[]>("list_system_fonts"),
      invoke<ImportedFont[]>("list_imported_fonts"),
    ])
      .then(([system, imported]) => {
        if (cancelled) return;
        setFonts(system);
        setImportedFonts(imported);
      })
      .catch((cause) => {
        if (!cancelled) setError(String(cause));
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [desktop, reload]);
  async function importFont() {
    if (!desktop || blocked || actionInFlight.current) return;
    actionInFlight.current = true;
    setImporting(true);
    setError("");
    setStatus("");
    try {
      const font = await invoke<ImportedFont | null>("import_font");
      if (font === null || !mounted.current) return;
      setImportedFonts((current) => [
        ...current.filter((item) => item.id !== font.id),
        font,
      ]);
      setStatus(
        font.cjk && font.monospace
          ? t("已导入 {value0}，可在下方选择应用或终端字体。", {
              value0: font.family,
            })
          : font.cjk
            ? t("已导入 {value0}，可用作应用字体。", { value0: font.family })
            : font.monospace
              ? t("已导入 {value0}，可用作终端字体，缺字由系统补齐。", {
                  value0: font.family,
                })
              : t(
                  "{value0} 已导入，但不符合应用或终端字体条件，未加入可选列表。",
                  {
                    value0: font.family,
                  },
                ),
      );
    } catch (cause) {
      if (mounted.current) setError(String(cause));
    } finally {
      actionInFlight.current = false;
      if (mounted.current) setImporting(false);
    }
  }
  async function changeFont(
    target: "appFont" | "terminalFont",
    selection: FontSelection | undefined,
  ) {
    if (!desktop || blocked || actionInFlight.current) return;
    actionInFlight.current = true;
    setChanging(true);
    setError("");
    setStatus("");
    try {
      await onChange(target, selection);
    } catch (cause) {
      if (mounted.current) setError(String(cause));
    } finally {
      actionInFlight.current = false;
      if (mounted.current) setChanging(false);
    }
  }
  return (
    <section className="font-settings" aria-labelledby="font-settings-title">
      <div className="font-settings-heading">
        <h3 id="font-settings-title">{t("字体")}</h3>
        <div className="font-actions">
          <button
            type="button"
            className="button secondary small"
            disabled={!desktop || blocked}
            onClick={() => setReload((current) => current + 1)}
            title={t("重新读取已安装字体")}
          >
            <RefreshCw size={13} />
            {t("刷新")}
          </button>
          <button
            type="button"
            className="button secondary small"
            disabled={!desktop || blocked}
            onClick={() => void importFont()}
          >
            <FolderOpen size={13} />
            {importing ? t("导入中…") : t("导入字体")}
          </button>
        </div>
      </div>
      <p className="small muted">
        {t(
          "应用字体通过中、日、英文与常用标点样本检查；终端仅显示等宽字体，缺字由系统补齐。",
        )}
      </p>
      {loading && <p className="small muted">{t("正在读取本机字体…")}</p>}
      <fieldset className="font-selectors" disabled={!desktop || blocked}>
        <legend className="sr-only">{t("应用与终端字体")}</legend>
        <FontSelector
          app
          fonts={fonts}
          importedFonts={importedFonts}
          selection={appFont}
          disabled={!desktop || blocked}
          loading={loading}
          onChange={(selection) => void changeFont("appFont", selection)}
        />
        <FontSelector
          app={false}
          fonts={fonts}
          importedFonts={importedFonts}
          selection={terminalFont}
          disabled={!desktop || blocked}
          loading={loading}
          onChange={(selection) => void changeFont("terminalFont", selection)}
        />
      </fieldset>
      <p className="small muted">
        {t("字符覆盖按样本检查，不代表覆盖全部 Unicode 字符。")}
      </p>
      {!desktop && (
        <p className="small muted">
          {t("请在 Termfaro 桌面应用中选择或导入字体。")}
        </p>
      )}
      {status && (
        <p className="font-status small" role="status">
          {status}
        </p>
      )}
      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
      {restoreError && (
        <div className="storage-error">
          <p className="form-error" role="alert">
            {restoreError}
          </p>
          <button
            type="button"
            className="button secondary small"
            disabled={blocked}
            onClick={() => void onRetry()}
          >
            {t("重试加载字体")}
          </button>
        </div>
      )}
    </section>
  );
}

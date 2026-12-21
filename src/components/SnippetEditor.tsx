import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { ChevronDown, Save, Server, X } from "lucide-react";
import { useI18n } from "../I18nContext";
import { snippetCommandError } from "../snippets";
import { isImeKeyEvent } from "../terminalKeyboard";
import type { Host, Snippet } from "../types";
import { HostIcon } from "./HostIcon";
import { RightDrawer } from "./RightDrawer";
import { SnippetIcon, snippetIcons } from "./SnippetIcon";
import "./SnippetEditor.css";

interface Props {
  active: boolean;
  snippet: Snippet;
  editing: boolean;
  hosts: readonly Host[];
  groups: readonly string[];
  onSave(snippet: Snippet): Promise<void>;
  onClose(): void;
}

const iconControls = /[\p{Cc}\u2028\u2029]/u;
const iconEncoder = new TextEncoder();

export function SnippetEditor({
  active,
  snippet,
  editing,
  hosts,
  groups,
  onSave,
  onClose,
}: Props) {
  const { t } = useI18n();
  const [draft, setDraft] = useState(snippet);
  const [hostQuery, setHostQuery] = useState("");
  const [iconPickerOpen, setIconPickerOpen] = useState(false);
  const [customIcon, setCustomIcon] = useState(
    snippet.icon === undefined ||
      snippetIcons.some((choice) => choice.id === snippet.icon)
      ? ""
      : snippet.icon,
  );
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const inFlight = useRef(false);
  const iconPicker = useRef<HTMLDivElement>(null);
  const iconTrigger = useRef<HTMLButtonElement>(null);
  const groupListId = useId();
  const hostHeadingId = useId();
  const hostHintId = useId();
  const iconPickerId = useId();
  const selectedIds = draft.hostIds ?? [];
  const selectedHostIds = new Set(selectedIds);
  const hostIds = new Set(hosts.map((host) => host.id));
  const missingIds = selectedIds.filter((id) => !hostIds.has(id));
  const hostSearch = hostQuery.toLocaleLowerCase();
  const visibleHosts = hosts.filter((host) =>
    host.name.toLocaleLowerCase().includes(hostSearch),
  );

  useEffect(() => {
    if (!active || busy) {
      setIconPickerOpen(false);
      return;
    }
    if (!iconPickerOpen) return;
    const picker = iconPicker.current!;
    function dismissOutside(event: PointerEvent) {
      if (event.target instanceof Node && !picker.contains(event.target)) {
        setIconPickerOpen(false);
      }
    }
    document.addEventListener("pointerdown", dismissOutside, true);
    return () => document.removeEventListener("pointerdown", dismissOutside, true);
  }, [active, busy, iconPickerOpen]);

  function closeIconPicker() {
    setIconPickerOpen(false);
    iconTrigger.current!.focus();
  }

  function selectHost(id: string, checked: boolean) {
    setDraft((current) => ({
      ...current,
      hostIds: checked
        ? [...(current.hostIds ?? []), id]
        : (current.hostIds ?? []).filter((hostId) => hostId !== id),
    }));
  }

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!active || inFlight.current) return;
    setError("");
    if (!draft.name.trim()) {
      setError(t("请填写名称与命令。"));
      return;
    }
    const commandError = snippetCommandError(draft.command);
    if (commandError !== null) {
      setError(t(commandError));
      return;
    }
    if (draft.icon !== undefined && rejectIcon(draft.icon)) return;
    inFlight.current = true;
    setBusy(true);
    try {
      await onSave(draft);
      onClose();
    } catch (cause) {
      setError(String(cause));
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  }

  function rejectIcon(value: string): boolean {
    if (!iconControls.test(value) && iconEncoder.encode(value).length <= 64)
      return false;
    setError(t("图标不能超过 64 字节或包含换行、控制字符。"));
    return true;
  }

  return (
    <RightDrawer
      active={active}
      title={editing ? t("编辑片段") : t("新建片段")}
      preventClose={busy}
      onClose={onClose}
    >
      <form
        className="drawer-form snippet-editor"
        onSubmit={(event) => void submit(event)}
        onFocus={(event) => {
          // WebKit may focus the enclosing dialog during a button press.
          // Only focus moving to another editor control should dismiss the picker.
          if (iconPickerOpen && !iconPicker.current!.contains(event.target))
            setIconPickerOpen(false);
        }}
      >
        <div className="drawer-fields">
          <fieldset className="drawer-fieldset" disabled={busy}>
            <div className="snippet-name-row">
              <label>
                {t("名称")}
                <input
                  autoFocus
                  value={draft.name}
                  onChange={(event) =>
                    setDraft({ ...draft, name: event.target.value })
                  }
                  placeholder={t("例如：磁盘使用情况")}
                  required
                  maxLength={160}
                />
              </label>
              <div
                ref={iconPicker}
                onKeyDown={(event) => {
                  if (
                    event.key !== "Escape" ||
                    !iconPickerOpen ||
                    isImeKeyEvent(event.nativeEvent)
                  ) return;
                  event.preventDefault();
                  event.stopPropagation();
                  closeIconPicker();
                }}
              >
                <button
                  ref={iconTrigger}
                  type="button"
                  className="button secondary snippet-icon-trigger"
                  aria-label={t("片段图标")}
                  title={t("片段图标")}
                  aria-expanded={iconPickerOpen}
                  aria-controls={iconPickerOpen ? iconPickerId : undefined}
                  onClick={(event) => {
                    event.currentTarget.focus();
                    setIconPickerOpen(!iconPickerOpen);
                  }}
                >
                  <SnippetIcon icon={draft.icon} size={18} />
                  <ChevronDown size={13} aria-hidden="true" />
                </button>
                {iconPickerOpen && (
                  <div id={iconPickerId} className="snippet-icon-picker">
                    <div
                      className="snippet-icon-choices"
                      role="group"
                      aria-label={t("片段图标")}
                    >
                      {snippetIcons.map((choice) => (
                        <button
                          key={choice.id}
                          type="button"
                          aria-label={t(choice.label)}
                          title={t(choice.label)}
                          aria-pressed={(draft.icon ?? "code") === choice.id}
                          onClick={() => {
                            setDraft({
                              ...draft,
                              icon: choice.id === "code" ? undefined : choice.id,
                            });
                            setCustomIcon("");
                            closeIconPicker();
                          }}
                        >
                          <SnippetIcon icon={choice.id} size={18} />
                        </button>
                      ))}
                    </div>
                    <label>
                      {t("自定义图标")}
                      <input
                        value={customIcon}
                        onChange={(event) => {
                          const value = event.target.value;
                          setCustomIcon(value);
                          setDraft({
                            ...draft,
                            icon: value === "" ? undefined : value,
                          });
                        }}
                        onPaste={(event) => {
                          if (rejectIcon(event.clipboardData.getData("text/plain")))
                            event.preventDefault();
                        }}
                        onDrop={(event) => {
                          if (rejectIcon(event.dataTransfer.getData("text/plain")))
                            event.preventDefault();
                        }}
                        onKeyDown={(event) => {
                          if (event.key !== "Enter" || isImeKeyEvent(event.nativeEvent))
                            return;
                          event.preventDefault();
                          if (!rejectIcon(customIcon)) closeIconPicker();
                        }}
                        placeholder={t("可输入 Emoji 或符号。")}
                        autoComplete="off"
                        spellCheck={false}
                      />
                    </label>
                  </div>
                )}
              </div>
            </div>
            <label>
              {t("分组")}
              <input
                value={draft.group}
                onChange={(event) =>
                  setDraft({ ...draft, group: event.target.value })
                }
                placeholder={t("例如：日常维护")}
                list={groups.length === 0 ? undefined : groupListId}
                maxLength={160}
              />
              {groups.length > 0 && (
                <datalist id={groupListId}>
                  {groups.map((name) => (
                    <option key={name} value={name} />
                  ))}
                </datalist>
              )}
            </label>
            <label>
              {t("命令")}
              <textarea
                className="snippet-command-input"
                value={draft.command}
                onChange={(event) =>
                  setDraft({ ...draft, command: event.target.value })
                }
                placeholder="df -h"
                rows={4}
                required
                autoCapitalize="none"
                autoComplete="off"
                autoCorrect="off"
                spellCheck={false}
              />
            </label>
            <section
              className="snippet-hosts"
              aria-labelledby={hostHeadingId}
              aria-describedby={hostHintId}
            >
              <header>
                <span id={hostHeadingId}>{t("适用主机")}</span>
                <button
                  type="button"
                  className="snippet-all-hosts"
                  onClick={() => setDraft({ ...draft, hostIds: [] })}
                  disabled={selectedIds.length === 0}
                >
                  {t("全部主机")}
                </button>
              </header>
              <p id={hostHintId} className="small muted">
                {t("未选择时适用于全部主机。")}
              </p>
              <input
                value={hostQuery}
                onChange={(event) => setHostQuery(event.target.value)}
                placeholder={t("搜索主机名称")}
                aria-label={t("搜索主机名称")}
                autoComplete="off"
              />
              <div className="snippet-host-list">
                {missingIds.map((id) => (
                  <div className="snippet-missing-host" key={id}>
                    <span>{t("不可用主机 {id}", { id })}</span>
                    <button
                      type="button"
                      className="icon-button"
                      onClick={() => selectHost(id, false)}
                      aria-label={t("移除主机绑定 {id}", { id })}
                      title={t("移除主机绑定 {id}", { id })}
                    >
                      <X size={14} />
                    </button>
                  </div>
                ))}
                {visibleHosts.map((host) => {
                  const icon = host.icon ?? host.detectedIcon;
                  return (
                    <label className="snippet-host-row" key={host.id}>
                      <input
                        type="checkbox"
                        checked={selectedHostIds.has(host.id)}
                        onChange={(event) =>
                          selectHost(host.id, event.target.checked)
                        }
                      />
                      {icon === undefined ? (
                        <Server size={16} aria-hidden="true" />
                      ) : (
                        <span aria-hidden="true">
                          <HostIcon icon={icon} size={16} />
                        </span>
                      )}
                      <span>{host.name}</span>
                    </label>
                  );
                })}
                {visibleHosts.length === 0 && (
                  <p className="small muted snippet-host-empty">
                    {t("没有匹配的主机。")}
                  </p>
                )}
              </div>
            </section>
            <p className="small muted">{t("保存不会执行命令。")}</p>
            {error !== "" && (
              <p className="form-error" role="alert">
                {error}
              </p>
            )}
          </fieldset>
        </div>
        <footer className="drawer-actions">
          <button
            className="button secondary"
            type="button"
            disabled={busy}
            onClick={onClose}
          >
            {t("取消")}
          </button>
          <button className="button primary" type="submit" disabled={busy}>
            <Save size={14} />
            {busy ? t("保存中…") : t("保存片段")}
          </button>
        </footer>
      </form>
    </RightDrawer>
  );
}

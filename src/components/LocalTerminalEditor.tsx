import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { FolderOpen, Terminal } from "lucide-react";
import { useI18n } from "../I18nContext";
import type { CustomTheme } from "../appTheme";
import { ThemeSelect } from "./ThemeSelect";
import type { LocalTerminal } from "../types";
import { RightDrawer } from "./RightDrawer";
import "./LocalTerminalEditor.css";

interface Props {
  active: boolean;
  profile: LocalTerminal;
  editing: boolean;
  groups?: string[];
  customThemes?: readonly CustomTheme[];
  readWorkingDirectory?(): Promise<string>;
  onSave(profile: LocalTerminal): Promise<void>;
  onOpen?(profile: LocalTerminal): Promise<void>;
  onClose(): void;
}

export function LocalTerminalEditor({
  active,
  profile,
  editing,
  groups = [],
  customThemes = [],
  readWorkingDirectory,
  onSave,
  onOpen,
  onClose,
}: Props) {
  const { t } = useI18n();
  const [draft, setDraft] = useState(profile);
  const [saving, setSaving] = useState(false);
  const [picking, setPicking] = useState(false);
  const [error, setError] = useState("");
  const [readingDirectory, setReadingDirectory] = useState(
    readWorkingDirectory !== undefined,
  );
  const [directoryError, setDirectoryError] = useState("");
  const actionInFlight = useRef(false);
  const groupListId = useId();
  const busy = saving || picking || readingDirectory;
  const primaryOpen = !editing && onOpen !== undefined;
  const field = <K extends keyof LocalTerminal>(
    key: K,
    value: LocalTerminal[K],
  ) => setDraft((current) => ({ ...current, [key]: value }));

  useEffect(() => {
    if (readWorkingDirectory === undefined) return;
    let active = true;
    setReadingDirectory(true);
    void readWorkingDirectory()
      .then((directory) => {
        if (active)
          setDraft((current) => ({ ...current, workingDirectory: directory }));
      })
      .catch((cause) => {
        if (active)
          setDirectoryError(
            t("无法自动读取当前目录，请手动填写或选择文件夹：{error}", {
              error: String(cause),
            }),
          );
      })
      .finally(() => {
        if (active) setReadingDirectory(false);
      });
    return () => {
      active = false;
    };
  }, [readWorkingDirectory, t]);

  async function pickDirectory() {
    if (actionInFlight.current) return;
    actionInFlight.current = true;
    setPicking(true);
    setError("");
    try {
      const directory = await invoke<string | null>("pick_terminal_directory");
      if (directory !== null) {
        field("workingDirectory", directory);
        setDirectoryError("");
      }
    } catch (cause) {
      setError(String(cause));
    } finally {
      actionInFlight.current = false;
      setPicking(false);
    }
  }

  async function save(open: boolean) {
    if (actionInFlight.current || readingDirectory) return;
    setError("");
    if (draft.name.trim() === "") {
      setError(t("请填写终端名称。"));
      return;
    }
    actionInFlight.current = true;
    setSaving(true);
    let saved = false;
    try {
      await onSave(draft);
      saved = true;
      if (open && onOpen !== undefined) await onOpen(draft);
      onClose();
    } catch (cause) {
      setError(
        saved
          ? t("配置已保存，打开终端失败：{error}", { error: String(cause) })
          : String(cause),
      );
    } finally {
      actionInFlight.current = false;
      setSaving(false);
    }
  }

  function submit(event: FormEvent) {
    event.preventDefault();
    void save(primaryOpen);
  }

  return (
    <RightDrawer
      title={editing ? t("编辑本地终端") : t("保存本地终端")}
      active={active}
      onClose={onClose}
      preventClose={busy}
    >
      <form className="drawer-form local-terminal-editor" onSubmit={submit}>
        <div className="drawer-fields">
          <fieldset className="drawer-fieldset" disabled={saving || picking}>
            <label>
              {t("名称")}
              <input
                required
                autoFocus
                value={draft.name}
                onChange={(event) => field("name", event.target.value)}
                placeholder={t("例如：项目终端")}
                autoComplete="off"
              />
            </label>
            <label>
              {t("工作目录")}
              <span className="input-with-button local-terminal-directory">
                <input
                  value={draft.workingDirectory}
                  disabled={readingDirectory}
                  aria-busy={readingDirectory}
                  onChange={(event) => {
                    field("workingDirectory", event.target.value);
                    setDirectoryError("");
                  }}
                  placeholder={t("留空使用用户主目录")}
                  autoCapitalize="none"
                  autoComplete="off"
                  spellCheck={false}
                />
                <button
                  type="button"
                  className="icon-button"
                  disabled={readingDirectory}
                  onClick={() => void pickDirectory()}
                  aria-label={t("选择工作目录")}
                  title={t("选择工作目录")}
                >
                  <FolderOpen size={15} />
                </button>
              </span>
              {readingDirectory && (
                <span className="field-hint" role="status">
                  {t("正在读取终端当前目录…")}
                </span>
              )}
              {directoryError !== "" && (
                <span className="form-error" role="alert">
                  {directoryError}
                </span>
              )}
              <span className="field-hint">
                {t("支持 ~、~/ 开头的路径或绝对路径。")}
              </span>
            </label>
            <label>
              {t("分组")}
              <input
                value={draft.group}
                onChange={(event) => field("group", event.target.value)}
                list={groups.length === 0 ? undefined : groupListId}
                placeholder={t("例如：Production")}
                autoComplete="off"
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
              {t("终端主题")}
              <ThemeSelect
                value={draft.theme}
                customThemes={customThemes}
                onChange={(theme) => field("theme", theme)}
              />
              <span className="field-hint">
                {t("用于此终端的默认配色，会话主题优先。")}
              </span>
            </label>
            <label>
              {t("启动命令")}
              <textarea
                rows={6}
                value={draft.startupCommand}
                onChange={(event) =>
                  field("startupCommand", event.target.value)
                }
                placeholder={t("可选，打开终端后执行")}
                autoCapitalize="none"
                autoComplete="off"
                spellCheck={false}
              />
              <span className="field-hint">
                {t("打开终端后执行，支持多行。仅保存配置不会执行命令。")}
              </span>
            </label>
            {error !== "" && (
              <p className="form-error" role="alert">
                {error}
              </p>
            )}
          </fieldset>
        </div>
        <footer className="drawer-actions">
          <button
            type="button"
            className="button secondary"
            disabled={busy}
            onClick={onClose}
          >
            {t("取消")}
          </button>
          <button
            type={primaryOpen ? "button" : "submit"}
            className={`button ${primaryOpen ? "secondary" : "primary"}`}
            disabled={busy}
            onClick={primaryOpen ? () => void save(false) : undefined}
          >
            {saving && !primaryOpen ? t("处理中…") : t("保存终端")}
          </button>
          {onOpen !== undefined && (
            <button
              type={primaryOpen ? "submit" : "button"}
              className={`button ${primaryOpen ? "primary" : "secondary"}`}
              disabled={busy}
              onClick={primaryOpen ? undefined : () => void save(true)}
            >
              <Terminal size={14} />
              {saving && primaryOpen ? t("处理中…") : t("保存并打开")}
            </button>
          )}
        </footer>
      </form>
    </RightDrawer>
  );
}

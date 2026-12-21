import { useId, useRef, useState, type FormEvent } from "react";
import { Cable, Folder, Monitor, Save, Server, Terminal } from "lucide-react";
import { useI18n } from "../I18nContext";
import { savedWorkspaceLeaves } from "../savedWorkspace";
import type { SavedWorkspace } from "../types";
import { RightDrawer } from "./RightDrawer";
import "./SavedWorkspaceEditor.css";

const paneIcons = {
  ssh: Server,
  telnet: Terminal,
  vnc: Monitor,
  sftp: Folder,
  local: Terminal,
  serial: Cable,
};

interface Props {
  active: boolean;
  profile: SavedWorkspace;
  editing: boolean;
  groups: string[];
  temporaryCount?: number;
  onSave(profile: SavedWorkspace): Promise<void>;
  onClose(): void;
}

export function SavedWorkspaceEditor({
  active,
  profile,
  editing,
  groups,
  temporaryCount = 0,
  onSave,
  onClose,
}: Props) {
  const { t } = useI18n();
  const [draft, setDraft] = useState(profile);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const inFlight = useRef(false);
  const groupListId = useId();
  const panes = savedWorkspaceLeaves(draft.root);

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (inFlight.current) return;
    setError("");
    if (draft.name.trim() === "") {
      setError(t("请填写工作区名称。"));
      return;
    }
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

  return (
    <RightDrawer
      title={editing ? t("编辑工作区") : t("保存工作区")}
      description={t("再次打开时，将使用各连接的最新配置恢复分屏。")}
      active={active}
      onClose={onClose}
      preventClose={busy}
    >
      <form
        className="drawer-form saved-workspace-editor"
        onSubmit={(event) => void submit(event)}
      >
        <div className="drawer-fields">
          <fieldset className="drawer-fieldset" disabled={busy}>
            <label>
              {t("名称")}
              <input
                required
                autoFocus
                value={draft.name}
                onChange={(event) =>
                  setDraft({ ...draft, name: event.target.value })
                }
                autoComplete="off"
              />
            </label>
            <label>
              {t("分组")}
              <input
                value={draft.group}
                onChange={(event) =>
                  setDraft({ ...draft, group: event.target.value })
                }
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
          </fieldset>
          {temporaryCount > 0 && (
            <p className="small muted">
              {t("{count} 个临时连接将一并保存为连接配置。", {
                count: temporaryCount,
              })}
            </p>
          )}
          <section
            className="saved-workspace-panes"
            aria-label={t("工作区中的会话")}
          >
            <header>
              <span>{t("工作区中的会话")}</span>
              <span>{t("{count} 个面板", { count: panes.length })}</span>
            </header>
            <ol>
              {panes.map((pane, index) => {
                const Icon = paneIcons[pane.kind];
                return (
                  <li key={index}>
                    <Icon size={15} aria-hidden="true" />
                    <span>{pane.title}</span>
                  </li>
                );
              })}
            </ol>
          </section>
          {error !== "" && (
            <p className="form-error" role="alert">
              {error}
            </p>
          )}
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
            {busy ? t("保存中…") : t("保存工作区")}
          </button>
        </footer>
      </form>
    </RightDrawer>
  );
}

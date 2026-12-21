import { useId, useRef, useState, type FormEvent } from "react";
import { Check, Palette, Trash2 } from "lucide-react";
import { useI18n } from "../I18nContext";
import { HostGroupIcon } from "../groupIcons";
import type { HostGroup } from "../types";
import { RightDrawer } from "./RightDrawer";
import "./GroupEditor.css";

interface Props {
  group: HostGroup;
  editing: boolean;
  active: boolean;
  onSave(group: HostGroup): Promise<void>;
  onDelete?(): Promise<void>;
  onClose(): void;
}

const iconChoices = [
  { icon: "folder", label: "文件夹" },
  { icon: "server", label: "服务器" },
  { icon: "database", label: "数据库" },
  { icon: "cloud", label: "云端" },
  { icon: "code", label: "代码" },
  { icon: "bookmark", label: "书签" },
] as const;

const colorChoices = [
  { color: "#c0525c", label: "红色" },
  { color: "#c06841", label: "橙色" },
  { color: "#9f862f", label: "黄色" },
  { color: "#4c966c", label: "绿色" },
  { color: "#4c86c6", label: "蓝色" },
  { color: "#9970bd", label: "紫色" },
] as const;

export function GroupEditor({
  group,
  editing,
  active,
  onSave,
  onDelete,
  onClose,
}: Props) {
  const { t } = useI18n();
  const [draft, setDraft] = useState(group);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const actionInFlight = useRef(false);
  const nameId = useId();

  async function save(event: FormEvent) {
    event.preventDefault();
    if (actionInFlight.current) return;
    setError("");
    if (draft.name.trim() === "") {
      setError(t("请填写分组名称。"));
      return;
    }
    actionInFlight.current = true;
    setBusy(true);
    try {
      await onSave(draft);
      onClose();
    } catch (cause) {
      setError(String(cause));
    } finally {
      actionInFlight.current = false;
      setBusy(false);
    }
  }

  async function remove() {
    if (onDelete === undefined || actionInFlight.current) return;
    actionInFlight.current = true;
    setBusy(true);
    setError("");
    try {
      await onDelete();
      onClose();
    } catch (cause) {
      setError(String(cause));
    } finally {
      actionInFlight.current = false;
      setBusy(false);
    }
  }

  return (
    <RightDrawer
      title={editing ? t("编辑分组") : t("创建分组")}
      active={active}
      onClose={onClose}
      preventClose={busy}
    >
      <form
        className="drawer-form group-editor-form"
        onSubmit={(event) => void save(event)}
      >
        <div className="drawer-fields">
          <fieldset className="drawer-fieldset" disabled={busy}>
            <label htmlFor={nameId}>
              {t("分组名称")}
              <input
                id={nameId}
                required
                autoFocus
                value={draft.name}
                onChange={(event) =>
                  setDraft({ ...draft, name: event.target.value })
                }
                placeholder={t("例如：Production")}
                autoComplete="off"
              />
            </label>
            <fieldset className="group-options">
              <legend>{t("分组图标")}</legend>
              <div className="group-icon-options">
                {iconChoices.map((choice) => (
                  <button
                    type="button"
                    key={choice.icon}
                    className={`group-icon-choice ${draft.icon === choice.icon ? "is-selected" : ""}`}
                    aria-pressed={draft.icon === choice.icon}
                    onClick={() => setDraft({ ...draft, icon: choice.icon })}
                  >
                    <HostGroupIcon
                      name={choice.icon}
                      size={16}
                      color={draft.color}
                    />
                    <span>{t(choice.label)}</span>
                  </button>
                ))}
              </div>
            </fieldset>
            <fieldset className="group-options">
              <legend>{t("图标颜色")}</legend>
              <div className="group-color-options">
                <button
                  type="button"
                  className={`group-color-choice ${draft.color === undefined ? "is-selected" : ""}`}
                  aria-label={t("跟随主题")}
                  title={t("跟随主题")}
                  aria-pressed={draft.color === undefined}
                  onClick={() => setDraft({ ...draft, color: undefined })}
                >
                  <Palette size={16} />
                </button>
                {colorChoices.map((choice) => (
                  <button
                    type="button"
                    key={choice.color}
                    className={`group-color-choice ${draft.color === choice.color ? "is-selected" : ""}`}
                    aria-label={t(choice.label)}
                    title={t(choice.label)}
                    aria-pressed={draft.color === choice.color}
                    onClick={() => setDraft({ ...draft, color: choice.color })}
                  >
                    <span style={{ background: choice.color }}>
                      {draft.color === choice.color && <Check size={13} />}
                    </span>
                  </button>
                ))}
                <input
                  type="color"
                  className="group-color-custom"
                  aria-label={t("自定义颜色")}
                  title={t("自定义颜色")}
                  value={draft.color === undefined ? "#4c86c6" : draft.color}
                  onChange={(event) =>
                    setDraft({ ...draft, color: event.target.value })
                  }
                />
              </div>
            </fieldset>
            <div className="group-editor-preview" aria-label={t("分组预览")}>
              <HostGroupIcon name={draft.icon} size={18} color={draft.color} />
              <span>{draft.name === "" ? t("分组名称") : draft.name}</span>
            </div>
            {editing && onDelete !== undefined && (
              <p className="small muted">
                {t("删除分组后，主机保留并移至未分组。")}
              </p>
            )}
          </fieldset>
          {error !== "" && (
            <p className="form-error" role="alert">
              {error}
            </p>
          )}
        </div>
        <footer className="drawer-actions">
          {editing && onDelete !== undefined && (
            <button
              className="button secondary group-delete"
              type="button"
              disabled={busy}
              onClick={() => void remove()}
            >
              <Trash2 size={14} />
              {t("删除分组")}
            </button>
          )}
          <button
            className="button secondary"
            type="button"
            disabled={busy}
            onClick={onClose}
          >
            {t("取消")}
          </button>
          <button className="button primary" type="submit" disabled={busy}>
            {busy ? t("处理中…") : editing ? t("保存分组") : t("创建分组")}
          </button>
        </footer>
      </form>
    </RightDrawer>
  );
}

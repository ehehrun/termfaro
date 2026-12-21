import { useId, useRef, useState, type FormEvent } from "react";
import { ArrowLeft, Save } from "lucide-react";
import type { CustomTheme, ResolvedAppTheme, ThemeStyle } from "../appTheme";
import type { MessageKey } from "../i18n";
import { useI18n } from "../I18nContext";
import { isImeKeyEvent } from "../terminalKeyboard";
import { ChoiceField } from "./ChoiceField";
import "./CustomThemeEditor.css";

interface Props {
  base: ResolvedAppTheme;
  name: string;
  busy: boolean;
  onSave(theme: CustomTheme): Promise<void>;
  onCancel(): void;
}

type ColorKey = Extract<keyof ThemeStyle, `--${string}`>;
const groups = [
  {
    label: "基础颜色",
    fields: [
      ["--background", "页面与终端背景"],
      ["--foreground", "主要文字"],
      ["--accent", "操作强调色"],
      ["--on-accent", "强调色文字"],
      ["--terminal-selection", "终端选区"],
      ["--focus", "焦点边框"],
    ],
  },
  {
    label: "界面颜色",
    fields: [
      ["--sidebar", "侧边栏背景"],
      ["--surface", "面板背景"],
      ["--surface-raised", "浮层背景"],
      ["--canvas", "输入区域背景"],
      ["--secondary", "次要文字"],
      ["--tertiary", "辅助文字"],
      ["--line", "分割与边框"],
      ["--accent-soft", "选中背景"],
      ["--hover", "悬停背景"],
      ["--success", "成功状态"],
      ["--warning", "警告状态"],
      ["--danger", "危险状态"],
      ["--danger-soft", "危险状态背景"],
      ["--modal-backdrop", "遮罩颜色"],
    ],
  },
  {
    label: "ANSI 颜色",
    fields: [
      ["--ansi-black", "黑色"],
      ["--ansi-red", "红色"],
      ["--ansi-green", "绿色"],
      ["--ansi-yellow", "黄色"],
      ["--ansi-blue", "蓝色"],
      ["--ansi-magenta", "品红色"],
      ["--ansi-cyan", "青色"],
      ["--ansi-white", "白色"],
      ["--ansi-bright-black", "亮黑色"],
      ["--ansi-bright-red", "亮红色"],
      ["--ansi-bright-green", "亮绿色"],
      ["--ansi-bright-yellow", "亮黄色"],
      ["--ansi-bright-blue", "亮蓝色"],
      ["--ansi-bright-magenta", "亮品红色"],
      ["--ansi-bright-cyan", "亮青色"],
      ["--ansi-bright-white", "亮白色"],
    ],
  },
] as const satisfies readonly {
  label: MessageKey;
  fields: readonly (readonly [ColorKey, MessageKey])[];
}[];

const hexColor = /^#[\da-f]{6}$/i;

function validBackdrop(value: string): boolean {
  if (/^#[\da-f]{6}(?:[\da-f]{2})?$/i.test(value)) return true;
  const rgb = /^rgb\((\d{1,3}) (\d{1,3}) (\d{1,3}) \/ (\d{1,3})%\)$/.exec(
    value,
  );
  return (
    rgb !== null &&
    rgb.slice(1, 4).every((channel) => Number(channel) <= 255) &&
    Number(rgb[4]) <= 100
  );
}

export function CustomThemeEditor({
  base,
  name,
  busy,
  onSave,
  onCancel,
}: Props) {
  const { t } = useI18n();
  const id = useId();
  const [themeId] = useState<CustomTheme["id"]>(
    () => `custom:${crypto.randomUUID()}`,
  );
  const [draftName, setDraftName] = useState(name);
  const [colorScheme, setColorScheme] = useState(base.colorScheme);
  const [style, setStyle] = useState<ThemeStyle>(() => ({ ...base.style }));
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const saveInFlight = useRef(false);
  const composing = useRef(false);
  const imeSubmit = useRef(false);
  const blocked = busy || saving;
  const canPreview = groups.every((group) =>
    group.fields.every(([key]) =>
      key === "--modal-backdrop"
        ? validBackdrop(style[key])
        : hexColor.test(style[key]),
    ),
  );

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy || saveInFlight.current || composing.current || imeSubmit.current)
      return;
    setError("");
    if (
      draftName.trim().length === 0 ||
      new TextEncoder().encode(draftName).length > 160 ||
      /[\u0000-\u001f\u007f-\u009f]/.test(draftName)
    ) {
      setError(t("主题名称不能为空、超过 160 字节或包含控制字符。"));
      return;
    }
    for (const group of groups) {
      for (const [key, label] of group.fields) {
        if (key === "--modal-backdrop") {
          if (!validBackdrop(style[key])) {
            setError(
              t("遮罩颜色需要 #RRGGBB、#RRGGBBAA 或 rgb(R G B / N%) 格式。"),
            );
            return;
          }
        } else if (!hexColor.test(style[key])) {
          setError(t("{name}需要 #RRGGBB 格式。", { name: t(label) }));
          return;
        }
      }
    }
    saveInFlight.current = true;
    setSaving(true);
    try {
      await onSave({
        id: themeId,
        name: draftName,
        colorScheme,
        style: { ...style },
      });
    } catch (cause) {
      setError(String(cause));
    } finally {
      saveInFlight.current = false;
      setSaving(false);
    }
  }

  return (
    <form
      className="custom-theme-editor"
      onSubmit={(event) => void save(event)}
      onCompositionStart={() => {
        composing.current = true;
      }}
      onCompositionEnd={() => {
        composing.current = false;
      }}
      onKeyDown={(event) => {
        imeSubmit.current =
          composing.current || isImeKeyEvent(event.nativeEvent);
      }}
      noValidate
    >
      <div className="drawer-fields custom-theme-fields">
        <fieldset disabled={blocked} className="custom-theme-name-fields">
          <label>
            {t("主题名称")}
            <input
              value={draftName}
              onChange={(event) => setDraftName(event.target.value)}
              autoFocus
            />
          </label>
          <ChoiceField<CustomTheme["colorScheme"]>
            label={t("主题明暗")}
            value={colorScheme}
            options={[
              { value: "dark", label: t("深色") },
              { value: "light", label: t("浅色") },
            ] as const}
            onChange={setColorScheme}
          />
        </fieldset>
        <p className="small muted">
          {t("编辑草稿仅影响下方预览，保存后应用。")}
        </p>
        {canPreview ? (
          <div
            className="custom-theme-preview"
            style={{ ...style, colorScheme }}
            role="img"
            aria-label={t("主题预览")}
          >
            <div className="custom-theme-preview-header">
              <span>Home</span>
              <span className="custom-theme-preview-active">SSH</span>
              <span className="custom-theme-preview-add">+</span>
            </div>
            <div className="custom-theme-preview-controls">
              <span className="custom-theme-preview-field">user@host</span>
              <span className="custom-theme-preview-action">SSH</span>
            </div>
            <div className="custom-theme-preview-terminal">
              <span className="custom-theme-preview-prompt">❯</span>{" "}
              <span className="custom-theme-preview-program">ssh</span>{" "}
              user@host
              <span className="custom-theme-preview-cursor" />
              <div className="custom-theme-preview-palette">
                {groups[2].fields.map(([key]) => (
                  <i key={key} style={{ background: style[key] }} />
                ))}
              </div>
            </div>
          </div>
        ) : (
          <p className="small muted" role="status">
            {t("修正颜色值后可预览。")}
          </p>
        )}
        <fieldset className="custom-theme-groups" disabled={blocked}>
          <legend className="sr-only">{t("自定义主题")}</legend>
          {groups.map((group, index) => (
            <details key={group.label} open={index === 0}>
              <summary>{t(group.label)}</summary>
              <div className="custom-theme-colors">
                {group.fields.map(([key, label]) => (
                  <div
                    className={`custom-theme-color ${key === "--modal-backdrop" ? "custom-theme-backdrop" : ""}`}
                    key={key}
                  >
                    <label htmlFor={`${id}-${key}`}>{t(label)}</label>
                    <div className="custom-theme-color-inputs">
                      {key !== "--modal-backdrop" &&
                        hexColor.test(style[key]) && (
                          <input
                            type="color"
                            value={style[key]}
                            aria-label={t("{name}颜色", { name: t(label) })}
                            onChange={(event) =>
                              setStyle((current) => ({
                                ...current,
                                [key]: event.target.value,
                              }))
                            }
                          />
                        )}
                      <input
                        id={`${id}-${key}`}
                        type="text"
                        spellCheck={false}
                        autoCapitalize="off"
                        autoComplete="off"
                        value={style[key]}
                        onChange={(event) =>
                          setStyle((current) => ({
                            ...current,
                            [key]: event.target.value,
                          }))
                        }
                      />
                    </div>
                  </div>
                ))}
              </div>
            </details>
          ))}
        </fieldset>
        {error !== "" && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
      </div>
      <footer className="drawer-actions">
        <button
          type="button"
          className="button secondary"
          disabled={blocked}
          onClick={onCancel}
        >
          <ArrowLeft size={14} />
          {t("返回外观设置")}
        </button>
        <button
          type="submit"
          className="button primary"
          disabled={blocked}
          onClick={(event) => {
            if (event.detail > 0) imeSubmit.current = false;
          }}
        >
          <Save size={14} />
          {t("保存并应用")}
        </button>
      </footer>
    </form>
  );
}

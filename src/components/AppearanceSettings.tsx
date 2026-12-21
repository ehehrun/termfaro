import { RightDrawer } from "./RightDrawer";
import { useId, useState } from "react";
import { Copy, Monitor, Moon, Sun } from "lucide-react";
import { CustomThemeEditor } from "./CustomThemeEditor";
import { ThemeSettings } from "./ThemeSettings";
import { FontSettings } from "./FontSettings";
import {
  appThemes,
  resolveAppTheme,
  themeKey,
  type AppAppearance,
  type CustomTheme,
  type ResolvedAppTheme,
  type ThemeId,
} from "../appTheme";
import type { FontSelection } from "../fonts";
import { languageOptions, type Language } from "../i18n";
import { useI18n } from "../I18nContext";
import "./AppearanceSettings.css";

interface Props {
  desktop: boolean;
  busy: boolean;
  workspaceLocked: boolean;
  appearance: AppAppearance;
  terminalTheme: ThemeId;
  customThemes: readonly CustomTheme[];
  language: Language;
  systemDark: boolean;
  error: string;
  appFont?: FontSelection;
  terminalFont?: FontSelection;
  fontRestoreError: string;
  onRetryFonts(): Promise<void>;
  onFontChange(
    target: "appFont" | "terminalFont",
    selection: FontSelection | undefined,
  ): Promise<void>;
  onAppearanceChange(appearance: AppAppearance): void;
  onTerminalThemeChange(theme: ThemeId): void;
  onSaveCustomTheme(theme: CustomTheme): Promise<void>;
  onLanguageChange(language: Language): void;
  onRetrySave(): void;
  onClose(): void;
}

const appearanceOptions = [
  { value: "system", label: "跟随系统", icon: Monitor },
  { value: "day", label: "日间", icon: Sun },
  { value: "night", label: "夜间", icon: Moon },
] as const satisfies readonly { value: AppAppearance; label: string; icon: typeof Monitor }[];

export function AppearanceSettings(props: Props) {
  const { t } = useI18n();
  const appearanceName = useId();
  const terminalThemeTitle = useId();
  const [editor, setEditor] = useState<{
    base: ResolvedAppTheme;
    name: string;
  } | null>(null);
  if (editor !== null)
    return (
      <RightDrawer
        title={t("另存为新主题")}
        className="settings-drawer appearance-settings"
        active
        preventClose={props.busy}
        onClose={() => setEditor(null)}
      >
        <CustomThemeEditor
          base={editor.base}
          name={editor.name}
          busy={props.busy}
          onSave={async (theme) => {
            await props.onSaveCustomTheme(theme);
            setEditor(null);
          }}
          onCancel={() => setEditor(null)}
        />
      </RightDrawer>
    );
  return (
    <RightDrawer
      title={t("外观与语言")}
      className="settings-drawer appearance-settings"
      active
      preventClose={props.busy}
      onClose={props.onClose}
    >
      <div className="drawer-fields">
        <label className="appearance-language">
          <span>{t("应用语言")}</span>
          <select
            value={props.language}
            disabled={props.busy}
            onChange={(event) =>
              props.onLanguageChange(event.target.value as Language)
            }
          >
            {languageOptions.map((choice) => (
              <option key={choice.id} value={choice.id}>
                {choice.id === "system" ? t(choice.label) : choice.label}
              </option>
            ))}
          </select>
        </label>
        <fieldset className="appearance-app" disabled={props.busy}>
          <legend className="appearance-section-title">{t("应用外观")}</legend>
          <div className="appearance-modes">
            {appearanceOptions.map(({ value, label, icon: Icon }) => (
              <label className="appearance-mode" key={value}>
                <input
                  className="sr-only"
                  type="radio"
                  name={appearanceName}
                  value={value}
                  checked={props.appearance === value}
                  onChange={() => props.onAppearanceChange(value)}
                />
                <span>
                  <Icon size={14} aria-hidden="true" />
                  <span>{t(label)}</span>
                </span>
              </label>
            ))}
          </div>
        </fieldset>
        <section className="appearance-terminal" aria-labelledby={terminalThemeTitle}>
          <h3 className="appearance-section-title" id={terminalThemeTitle}>
            {t("终端主题")}
          </h3>
          <ThemeSettings
            customThemes={props.customThemes}
            theme={props.terminalTheme}
            systemDark={props.systemDark}
            saving={props.busy}
            onThemeChange={props.onTerminalThemeChange}
          />
          <button
            type="button"
            className="button secondary small appearance-new-theme"
            disabled={
              !props.desktop ||
              props.busy ||
              props.workspaceLocked ||
              props.customThemes.length >= 100
            }
            title={
              props.workspaceLocked
                ? t("解锁应用后可保存自定义主题。")
                : props.customThemes.length >= 100
                  ? t("主题库最多保存 100 个自定义主题。")
                  : undefined
            }
            onClick={() => {
              const selected = props.terminalTheme;
              const name =
                typeof selected === "string"
                  ? t(appThemes.find((theme) => theme.id === themeKey(selected))!.name)
                  : selected.name;
              setEditor({
                base: resolveAppTheme(selected, props.systemDark),
                name: t("{name} 副本", { name }),
              });
            }}
          >
            <Copy size={15} />
            {t("基于当前主题新建")}
          </button>
        </section>
        <FontSettings
          desktop={props.desktop}
          busy={props.busy}
          appFont={props.appFont}
          terminalFont={props.terminalFont}
          restoreError={props.fontRestoreError}
          onRetry={props.onRetryFonts}
          onChange={props.onFontChange}
        />
        {props.desktop && props.workspaceLocked && (
          <p className="small muted">
            {t("当前外观设置立即生效，应用解锁后自动加密保存。")}
          </p>
        )}
        {props.error && (
          <div className="storage-error">
            <p className="form-error" role="alert">
              {props.error}
            </p>
            <button
              type="button"
              className="button secondary small"
              disabled={props.busy || props.workspaceLocked}
              onClick={props.onRetrySave}
            >
              {t("重试保存外观设置")}
            </button>
          </div>
        )}
      </div>
      <footer className="drawer-actions">
        <button
          type="button"
          className="button secondary"
          disabled={props.busy}
          onClick={props.onClose}
        >
          {t("关闭")}
        </button>
      </footer>
    </RightDrawer>
  );
}

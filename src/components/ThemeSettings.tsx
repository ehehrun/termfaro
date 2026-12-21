import { useI18n } from "../I18nContext";
import { useState } from "react";
import { Check } from "lucide-react";
import {
  featuredThemes,
  customThemeOptions,
  resolveAppTheme,
  selectableBuiltinThemes,
  themeKey,
  type CustomTheme,
  type ThemeId,
} from "../appTheme";
import "./ThemeSettings.css";
interface Props {
  scope?: "terminal" | "session";
  inherited?: boolean;
  theme: ThemeId;
  systemDark: boolean;
  saving?: boolean;
  customThemes?: readonly CustomTheme[];
  onThemeChange(theme: ThemeId): void;
}
export function ThemeSettings({
  scope = "terminal",
  inherited = false,
  theme,
  systemDark,
  saving = false,
  customThemes = [],
  onThemeChange,
}: Props) {
  const { t } = useI18n();
  const label = scope === "session" ? t("会话主题") : t("终端主题");
  const [filter, setFilter] = useState<"popular" | "custom">(
    typeof theme === "string" ? "popular" : "custom",
  );
  const themes =
    filter === "custom"
      ? customThemeOptions(customThemes, theme)
      : selectableBuiltinThemes(theme);
  return (
    <section
      className="theme-settings"
      aria-label={label}
    >
      <div className="theme-filters" role="group" aria-label={t("主题分类")}>
        {(["popular", "custom"] as const).map((value) => (
          <button
            type="button"
            key={value}
            aria-pressed={filter === value}
            onClick={() => setFilter(value)}
          >
            {value === "custom" ? t("我的主题") : t("精选")}
          </button>
        ))}
      </div>
      <fieldset className="theme-options" disabled={saving}>
        <legend className="sr-only">{label}</legend>
        {themes.map((item) => {
          const custom = "style" in item;
          const value = custom ? item : item.id;
          const resolved = resolveAppTheme(value, systemDark);
          const name = custom ? item.name : t(item.name);
          const description = custom ? t("自定义主题") : t(item.description);
          const category = featuredThemes.find(
            (theme) => theme.id === item.id,
          )?.category;
          return (
            <label className="theme-choice" key={item.id}>
              <input
                className="theme-choice-radio"
                type="radio"
                name={scope === "session" ? "session-theme" : "terminal-theme"}
                value={item.id}
                checked={!inherited && themeKey(theme) === item.id}
                onChange={() => onThemeChange(value)}
                aria-label={`${name}, ${description}`}
              />
              <span className="theme-choice-body">
                <span
                  className="theme-preview"
                  style={resolved.style}
                  aria-hidden="true"
                >
                  <span className="theme-preview-bar">
                    <span className="theme-preview-tab">SSH</span>
                    <span className="theme-preview-action">+</span>
                  </span>
                  <span className="theme-preview-field">user@host</span>
                  <span className="theme-preview-command">
                    <span className="theme-preview-prompt">❯</span>
                    <span className="theme-preview-program">ssh</span>
                    <span className="theme-preview-cursor" />
                  </span>
                  <span className="theme-preview-colors">
                    <i />
                    <i />
                    <i />
                    <i />
                    <i />
                    <i />
                  </span>
                </span>
                <span className="theme-choice-caption">
                  <strong>{name}</strong>
                  <span className="theme-choice-description">
                    {description}
                  </span>
                  <span className="theme-choice-mode">
                    {category !== undefined && `${t(category)} · `}
                    {item.id === "system"
                      ? t("跟随系统")
                      : resolved.colorScheme === "dark"
                        ? t("深色")
                        : t("浅色")}
                  </span>
                </span>
                <Check className="theme-choice-check" size={14} aria-hidden />
              </span>
            </label>
          );
        })}
      </fieldset>
    </section>
  );
}

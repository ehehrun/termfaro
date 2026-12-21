import { useI18n } from "../I18nContext";
import {
  selectableBuiltinThemes,
  customThemeOptions,
  themeKey,
  type BuiltinThemeId,
  type CustomTheme,
  type ThemeId,
} from "../appTheme";

interface Props {
  value: ThemeId | undefined;
  customThemes: readonly CustomTheme[];
  onChange(theme: ThemeId | undefined): void;
}

export function ThemeSelect({ value, customThemes, onChange }: Props) {
  const { t } = useI18n();
  const custom = customThemeOptions(customThemes, value);
  return (
    <select
      value={value === undefined ? "" : themeKey(value)}
      onChange={(event) => {
        const key = event.target.value;
        if (key === "") onChange(undefined);
        else if (key.startsWith("custom:"))
          onChange(custom.find((theme) => theme.id === key)!);
        else onChange(key as BuiltinThemeId);
      }}
    >
      <option value="">{t("跟随默认终端主题")}</option>
      {selectableBuiltinThemes(value).map((theme) => (
        <option key={theme.id} value={theme.id}>
          {t(theme.name)}
        </option>
      ))}
      {custom.map((theme) => (
        <option key={theme.id} value={theme.id}>
          {theme.name}
        </option>
      ))}
    </select>
  );
}

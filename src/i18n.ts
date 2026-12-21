import { appEnglish } from "./locales/app.ts";
import { componentEnglish } from "./locales/components.ts";
import { settingsEnglish } from "./locales/settings.ts";
import { validationEnglish } from "./locales/validation.ts";
import { securityEnglish } from "./locales/security.ts";
import { terminalSidebarEnglish } from "./locales/terminalSidebar.ts";
import { serialEnglish } from "./locales/serial.ts";
import { customThemeEnglish } from "./locales/customThemes.ts";
import { deviceTransferEnglish } from "./locales/deviceTransfer.ts";

export type ResolvedLanguage = "en" | "zh-CN" | "zh-Hant" | "ja" | "ko" | "bo";
export type Language = "system" | ResolvedLanguage;

export const languageOptions = [
  { id: "system", label: "跟随系统" },
  { id: "en", label: "English" },
  { id: "zh-CN", label: "简体中文" },
  { id: "zh-Hant", label: "繁體中文" },
  { id: "ja", label: "日本語" },
  { id: "ko", label: "한국어" },
  { id: "bo", label: "བོད་ཡིག" },
] as const satisfies readonly { id: Language; label: string }[];
export const english = {
  ...appEnglish,
  ...componentEnglish,
  ...settingsEnglish,
  ...validationEnglish,
  ...securityEnglish,
  ...terminalSidebarEnglish,
  ...serialEnglish,
  ...customThemeEnglish,
  ...deviceTransferEnglish,
};
export type MessageKey = keyof typeof english;
export type TranslationValues = Record<string, string | number>;

const loadedCatalogs: Partial<
  Record<ResolvedLanguage, Record<MessageKey, string>>
> = {
  en: english,
};
const localeLoaders = {
  "zh-Hant": () =>
    import("./locales/zh-Hant.ts").then((module) => module.traditionalChinese),
  ja: () => import("./locales/ja.ts").then((module) => module.japanese),
  ko: () => import("./locales/ko.ts").then((module) => module.korean),
  bo: () => import("./locales/bo.ts").then((module) => module.tibetan),
};

export function resolveLanguage(
  language: Language,
  preferredLanguages: readonly string[],
): ResolvedLanguage {
  if (language !== "system") return language;
  for (const identifier of preferredLanguages) {
    const locale = new Intl.Locale(identifier).maximize();
    switch (locale.language) {
      case "zh":
        return locale.script === "Hant" ? "zh-Hant" : "zh-CN";
      case "en":
        return "en";
      case "ja":
        return "ja";
      case "ko":
        return "ko";
      case "bo":
        return "bo";
    }
  }
  return "en";
}

export async function loadLanguage(language: ResolvedLanguage): Promise<void> {
  if (
    language === "zh-CN" ||
    language === "en" ||
    loadedCatalogs[language] !== undefined
  )
    return;
  loadedCatalogs[language] = await localeLoaders[language]();
}

export function translate(
  language: ResolvedLanguage,
  key: MessageKey,
  values?: TranslationValues,
): string {
  let message: string;
  if (language === "zh-CN") message = key;
  else {
    const catalog = loadedCatalogs[language];
    if (catalog === undefined)
      throw new Error(`Language catalog has not been loaded: ${language}`);
    message = catalog[key];
  }
  if (values === undefined) return message;
  return message.replace(/\{([a-zA-Z][a-zA-Z0-9_]*)\}/g, (_, name: string) =>
    String(values[name]),
  );
}

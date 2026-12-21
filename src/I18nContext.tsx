import { createContext, useContext } from "react";
import type { ResolvedLanguage, MessageKey, TranslationValues } from "./i18n";

interface I18nValue {
  language: ResolvedLanguage;
  t(key: MessageKey, values?: TranslationValues): string;
}

const I18nContext = createContext<I18nValue | null>(null);
export const I18nProvider = I18nContext.Provider;

export function useI18n(): I18nValue {
  const value = useContext(I18nContext);
  if (value === null) throw new Error("I18nProvider is required.");
  return value;
}

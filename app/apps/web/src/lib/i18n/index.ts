import type { UiLanguage } from "@codeden/contracts";
import { useCallback } from "react";
import { useLocaleStore } from "@/stores/locale";
import { enPages } from "./messages/en-pages";
import { enSettings } from "./messages/en-settings";
import { enShell } from "./messages/en-shell";
import { enWork } from "./messages/en-work";
import { koPages } from "./messages/ko-pages";
import { koSettings } from "./messages/ko-settings";
import { koShell } from "./messages/ko-shell";
import { koWork } from "./messages/ko-work";

const enMessages = {
  ...enShell,
  ...enSettings,
  ...enPages,
  ...enWork,
} as const;

export type MessageKey = keyof typeof enMessages;
export type MessageParams = Record<string, string | number>;

const koMessages: Record<MessageKey, string> = {
  ...koShell,
  ...koSettings,
  ...koPages,
  ...koWork,
};

export const MESSAGES: Record<UiLanguage, Record<MessageKey, string>> = {
  en: enMessages,
  ko: koMessages,
};

function interpolate(template: string, params?: MessageParams): string {
  if (!params) return template;
  return template.replace(/\{([a-zA-Z0-9_]+)\}/g, (match, name: string) =>
    Object.hasOwn(params, name) ? String(params[name]) : match,
  );
}

export function translate(lang: UiLanguage, key: MessageKey, params?: MessageParams): string {
  const catalog = MESSAGES[lang] ?? MESSAGES.en;
  return interpolate(catalog[key], params);
}

export function t(key: MessageKey, params?: MessageParams): string {
  return translate(useLocaleStore.getState().language, key, params);
}

export function useI18n() {
  const lang = useLocaleStore((s) => s.language);
  const setLanguage = useLocaleStore((s) => s.setLanguage);
  const toggleLanguage = useLocaleStore((s) => s.toggleLanguage);
  const translateCurrent = useCallback(
    (key: MessageKey, params?: MessageParams) => translate(lang, key, params),
    [lang],
  );
  return { lang, setLanguage, toggleLanguage, t: translateCurrent };
}

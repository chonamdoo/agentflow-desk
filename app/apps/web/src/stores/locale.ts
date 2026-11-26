import type { UiLanguage } from "@codeden/contracts";
import { create } from "zustand";
import { persist } from "zustand/middleware";

interface LocaleState {
  language: UiLanguage;
  setLanguage: (language: UiLanguage) => void;
  toggleLanguage: () => void;
}

export function applyLocale(language: UiLanguage): void {
  if (typeof document !== "undefined") {
    document.documentElement.lang = language;
  }
}

export const useLocaleStore = create<LocaleState>()(
  persist(
    (set, get) => ({
      language: "en",
      setLanguage: (language) => {
        applyLocale(language);
        set({ language });
      },
      toggleLanguage: () => {
        const next: UiLanguage = get().language === "en" ? "ko" : "en";
        applyLocale(next);
        set({ language: next });
      },
    }),
    {
      name: "agentflow.locale",
      onRehydrateStorage: () => (state) => {
        if (state) applyLocale(state.language);
      },
    },
  ),
);

import { create } from "zustand";
import { persist } from "zustand/middleware";

export type ThemePreference = "dark" | "light" | "system";
export type ThemeSource = "default" | "persisted" | "server" | "user";

interface ThemeRuntimeMeta {
  systemScheme: "dark" | "light";
  source: ThemeSource;
  choiceGeneration: number;
  pendingUserPreference: ThemePreference | null;
}

function readSystemScheme(): "dark" | "light" {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return "dark";
  }
  return window.matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";
}

const runtimeMeta: ThemeRuntimeMeta = {
  systemScheme: readSystemScheme(),
  source: "default",
  choiceGeneration: 0,
  pendingUserPreference: null,
};

const useSystemSchemeStore = create<{ scheme: "dark" | "light" }>(() => ({
  scheme: runtimeMeta.systemScheme,
}));

function setSystemScheme(scheme: "dark" | "light"): void {
  runtimeMeta.systemScheme = scheme;
  if (useSystemSchemeStore.getState().scheme !== scheme) {
    useSystemSchemeStore.setState({ scheme });
  }
}

interface ThemeState {
  preference: ThemePreference;
  setPreference: (preference: ThemePreference) => void;
  toggle: () => void;
}

/** Resolve `system` against the OS setting. */
export function resolveTheme(
  preference: ThemePreference,
  systemScheme: "dark" | "light" = runtimeMeta.systemScheme,
): "dark" | "light" {
  if (preference !== "system") return preference;
  return systemScheme;
}

/** Apply the theme class to `<html>`. */
export function applyTheme(
  preference: ThemePreference,
  systemScheme: "dark" | "light" = runtimeMeta.systemScheme,
): void {
  if (typeof document === "undefined") return;
  const resolved = resolveTheme(preference, systemScheme);
  document.documentElement.classList.toggle("dark", resolved === "dark");
  document.documentElement.style.colorScheme = resolved;
}

export function getThemeRuntimeMeta(): Readonly<ThemeRuntimeMeta> {
  return runtimeMeta;
}

export function resetThemeRuntimeMetaForTest(source: ThemeSource = "default"): void {
  setSystemScheme(readSystemScheme());
  runtimeMeta.source = source;
  runtimeMeta.choiceGeneration = 0;
  runtimeMeta.pendingUserPreference = null;
}

export function hydrateThemeFromServer(
  preference: ThemePreference,
  expectedGeneration?: number,
): void {
  if (expectedGeneration !== undefined && runtimeMeta.choiceGeneration !== expectedGeneration) {
    return;
  }
  if (runtimeMeta.pendingUserPreference !== null) {
    if (runtimeMeta.pendingUserPreference === preference) {
      runtimeMeta.source = "server";
      runtimeMeta.pendingUserPreference = null;
      if (useThemeStore.getState().preference !== preference) {
        useThemeStore.setState({ preference });
      }
    }
    return;
  }
  if (useThemeStore.getState().preference === preference && runtimeMeta.source === "server") {
    return;
  }
  runtimeMeta.source = "server";
  useThemeStore.setState({ preference });
  applyTheme(preference);
}

/** The theme actually applied right now (`system` resolved). */
export function useResolvedTheme(): "dark" | "light" {
  const preference = useThemeStore((s) => s.preference);
  const systemScheme = useSystemSchemeStore((s) => s.scheme);
  return resolveTheme(preference, systemScheme);
}

/** Theme preference, persisted per browser (dark-first). */
export const useThemeStore = create<ThemeState>()(
  persist(
    (set, get) => ({
      preference: "dark",
      setPreference: (preference) => {
        runtimeMeta.source = "user";
        runtimeMeta.choiceGeneration += 1;
        runtimeMeta.pendingUserPreference = preference;
        set({ preference });
      },
      toggle: () => {
        const next: ThemePreference = resolveTheme(get().preference) === "dark" ? "light" : "dark";
        runtimeMeta.source = "user";
        runtimeMeta.choiceGeneration += 1;
        runtimeMeta.pendingUserPreference = next;
        set({ preference: next });
      },
    }),
    { name: "codeden.theme" },
  ),
);

if (typeof window !== "undefined") {
  const storageName = useThemeStore.persist.getOptions().name;
  try {
    if (storageName && window.localStorage.getItem(storageName) !== null) {
      runtimeMeta.source = "persisted";
    }
  } catch {
    runtimeMeta.source = "default";
  }
  if (typeof window.matchMedia === "function") {
    const media = window.matchMedia("(prefers-color-scheme: light)");
    const onChange = (event: MediaQueryListEvent) => {
      const nextScheme = event.matches ? "light" : "dark";
      setSystemScheme(nextScheme);
      applyTheme(useThemeStore.getState().preference, nextScheme);
    };
    if (typeof media.addEventListener === "function") {
      media.addEventListener("change", onChange);
    }
  }
}

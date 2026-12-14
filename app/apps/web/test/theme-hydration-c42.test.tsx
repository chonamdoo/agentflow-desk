import { defaultSettings, type Settings, type Snapshot } from "@codeden/contracts";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useSettings } from "@/components/settings/settings-ui";
import { LiveEffects } from "@/components/shell/live-effects";
import { createMockClient } from "@/lib/api/mock";
import { snapshotKey } from "@/lib/queries";
import {
  applyTheme,
  getThemeRuntimeMeta,
  hydrateThemeFromServer,
  resetThemeRuntimeMetaForTest,
  resolveTheme,
  type ThemePreference,
  useThemeStore,
} from "@/stores/theme";
import { renderWithClient } from "./utils";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function ResolvedSubscriber({ useResolved }: { useResolved: () => "dark" | "light" }) {
  const resolved = useResolved();
  return <span data-testid="resolved-theme">{resolved}</span>;
}

function SettingsAndLiveEffectsHarness() {
  const { update } = useSettings();
  const selectTheme = (theme: ThemePreference) => {
    useThemeStore.getState().setPreference(theme);
    applyTheme(theme);
    update({ appearance: { theme } });
  };
  return (
    <div>
      <LiveEffects />
      <button type="button" onClick={() => selectTheme("light")}>
        pick-light
      </button>
      <button type="button" onClick={() => selectTheme("dark")}>
        pick-dark
      </button>
    </div>
  );
}

describe("Theme store hydration & race guard (#797 C42)", () => {
  beforeEach(() => {
    window.localStorage.clear();
    useThemeStore.setState({ preference: "dark" });
    resetThemeRuntimeMetaForTest("default");
    applyTheme("dark", "dark");
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    window.localStorage.clear();
  });

  it("hydrates light, dark, and system from server when local storage is at default", () => {
    hydrateThemeFromServer("light");
    expect(useThemeStore.getState().preference).toBe("light");
    expect(getThemeRuntimeMeta().source).toBe("server");
    applyTheme(useThemeStore.getState().preference, "dark");
    expect(document.documentElement.classList.contains("dark")).toBe(false);
    expect(document.documentElement.style.colorScheme).toBe("light");

    hydrateThemeFromServer("system");
    expect(useThemeStore.getState().preference).toBe("system");
    expect(resolveTheme("system", "light")).toBe("light");
    expect(resolveTheme("system", "dark")).toBe("dark");
    applyTheme("system", "light");
    expect(document.documentElement.classList.contains("dark")).toBe(false);
    applyTheme("system", "dark");
    expect(document.documentElement.classList.contains("dark")).toBe(true);
  });

  it("prevents a slow stale server response from overwriting a newer explicit user choice", () => {
    const genBefore = getThemeRuntimeMeta().choiceGeneration;
    useThemeStore.getState().setPreference("light");
    const genLight = getThemeRuntimeMeta().choiceGeneration;
    expect(genLight).toBe(genBefore + 1);
    expect(getThemeRuntimeMeta().source).toBe("user");
    expect(getThemeRuntimeMeta().pendingUserPreference).toBe("light");

    hydrateThemeFromServer("dark", genBefore);
    expect(useThemeStore.getState().preference).toBe("light");
    expect(getThemeRuntimeMeta().pendingUserPreference).toBe("light");

    hydrateThemeFromServer("dark");
    expect(useThemeStore.getState().preference).toBe("light");
    expect(getThemeRuntimeMeta().pendingUserPreference).toBe("light");

    hydrateThemeFromServer("light", genLight);
    expect(useThemeStore.getState().preference).toBe("light");
    expect(getThemeRuntimeMeta().source).toBe("server");
    expect(getThemeRuntimeMeta().pendingUserPreference).toBeNull();
  });

  it("blocks out-of-order older mutation confirmation after rapid user switch", () => {
    useThemeStore.getState().setPreference("light");
    const gen1 = getThemeRuntimeMeta().choiceGeneration;
    useThemeStore.getState().setPreference("dark");
    const gen2 = getThemeRuntimeMeta().choiceGeneration;

    hydrateThemeFromServer("light", gen1);
    expect(useThemeStore.getState().preference).toBe("dark");
    expect(getThemeRuntimeMeta().pendingUserPreference).toBe("dark");

    hydrateThemeFromServer("dark", gen2);
    expect(useThemeStore.getState().preference).toBe("dark");
    expect(getThemeRuntimeMeta().source).toBe("server");
    expect(getThemeRuntimeMeta().pendingUserPreference).toBeNull();
  });

  it("keeps snapshot cache and LiveEffects on dark when an earlier light mutation settles after dark", async () => {
    const baseClient = createMockClient();
    const initialSnap = await baseClient.getSnapshot();
    const darkSettings: Settings = {
      ...defaultSettings(),
      appearance: { ...defaultSettings().appearance, theme: "dark" },
    };
    const lightSettings: Settings = {
      ...defaultSettings(),
      appearance: { ...defaultSettings().appearance, theme: "light" },
    };
    const seededSnap: Snapshot = { ...initialSnap, settings: darkSettings };

    const slowLight = deferred<Settings>();
    const fastDark = deferred<Settings>();
    let callCount = 0;

    const client = {
      ...baseClient,
      getSnapshot: vi.fn(async () => seededSnap),
      updateSettings: vi.fn((patch: { appearance?: { theme?: ThemePreference } }) => {
        callCount += 1;
        if (patch.appearance?.theme === "light") return slowLight.promise;
        return fastDark.promise;
      }),
    };

    const { queryClient } = renderWithClient(<SettingsAndLiveEffectsHarness />, client, {
      withRouter: true,
    });
    queryClient.setQueryData<Snapshot>(snapshotKey, seededSnap);

    const pickLight = await screen.findByRole("button", { name: "pick-light" });
    const pickDark = await screen.findByRole("button", { name: "pick-dark" });

    fireEvent.click(pickLight);
    fireEvent.click(pickDark);
    await waitFor(() => {
      expect(callCount).toBe(2);
    });
    expect(useThemeStore.getState().preference).toBe("dark");

    await act(async () => {
      fastDark.resolve(darkSettings);
      await fastDark.promise;
    });
    await waitFor(() => {
      expect(getThemeRuntimeMeta().pendingUserPreference).toBeNull();
    });
    expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.settings.appearance.theme).toBe("dark");

    await act(async () => {
      slowLight.resolve(lightSettings);
      await slowLight.promise;
    });
    await waitFor(() => {
      expect(useThemeStore.getState().preference).toBe("dark");
      expect(queryClient.getQueryData<Snapshot>(snapshotKey)?.settings.appearance.theme).toBe(
        "dark",
      );
      expect(document.documentElement.classList.contains("dark")).toBe(true);
    });
  });

  it("re-renders useResolvedTheme subscribers when OS prefers-color-scheme changes in system mode", async () => {
    const originalMatchMedia = window.matchMedia;
    let matches = false;
    const listeners = new Set<(event: MediaQueryListEvent) => void>();

    Object.defineProperty(window, "matchMedia", {
      configurable: true,
      writable: true,
      value: vi.fn((query: string) => ({
        get matches() {
          return matches;
        },
        media: query,
        onchange: null,
        addEventListener: (_event: string, listener: (event: MediaQueryListEvent) => void) => {
          listeners.add(listener);
        },
        removeEventListener: (_event: string, listener: (event: MediaQueryListEvent) => void) => {
          listeners.delete(listener);
        },
        addListener: () => {},
        removeListener: () => {},
        dispatchEvent: () => true,
      })),
    });

    try {
      vi.resetModules();
      const freshTheme = await import("@/stores/theme");
      freshTheme.useThemeStore.setState({ preference: "system" });
      freshTheme.applyTheme("system", "dark");

      render(<ResolvedSubscriber useResolved={freshTheme.useResolvedTheme} />);
      expect(screen.getByTestId("resolved-theme").textContent).toBe("dark");
      expect(listeners.size).toBeGreaterThan(0);

      await act(async () => {
        matches = true;
        for (const listener of listeners) {
          listener({ matches: true } as MediaQueryListEvent);
        }
      });
      await waitFor(() => {
        expect(screen.getByTestId("resolved-theme").textContent).toBe("light");
        expect(document.documentElement.classList.contains("dark")).toBe(false);
      });

      await act(async () => {
        matches = false;
        for (const listener of listeners) {
          listener({ matches: false } as MediaQueryListEvent);
        }
      });
      await waitFor(() => {
        expect(screen.getByTestId("resolved-theme").textContent).toBe("dark");
        expect(document.documentElement.classList.contains("dark")).toBe(true);
      });
    } finally {
      Object.defineProperty(window, "matchMedia", {
        configurable: true,
        writable: true,
        value: originalMatchMedia,
      });
      vi.resetModules();
    }
  });

  it("updates SidebarFooter aria-label and toggles to the opposite theme when OS scheme changes in system mode", async () => {
    const originalMatchMedia = window.matchMedia;
    let matches = false;
    const listeners = new Set<(event: MediaQueryListEvent) => void>();

    Object.defineProperty(window, "matchMedia", {
      configurable: true,
      writable: true,
      value: vi.fn((query: string) => ({
        get matches() {
          return matches;
        },
        media: query,
        onchange: null,
        addEventListener: (_event: string, listener: (event: MediaQueryListEvent) => void) => {
          listeners.add(listener);
        },
        removeEventListener: (_event: string, listener: (event: MediaQueryListEvent) => void) => {
          listeners.delete(listener);
        },
        addListener: () => {},
        removeListener: () => {},
        dispatchEvent: () => true,
      })),
    });

    try {
      vi.resetModules();
      const freshTheme = await import("@/stores/theme");
      const freshI18n = await import("@/lib/i18n");
      const { SidebarFooter } = await import("@/components/shell/sidebar/sidebar-footer");
      const { createMockClient: makeMockClient } = await import("@/lib/api/mock");
      const { renderWithClient: renderFresh } = await import("./utils");

      freshTheme.useThemeStore.setState({ preference: "system" });
      freshTheme.applyTheme("system", "dark");

      const base = makeMockClient();
      const updateSettingsSpy = vi.fn(base.updateSettings.bind(base));
      const freshClient = { ...base, updateSettings: updateSettingsSpy };

      renderFresh(<SidebarFooter />, freshClient, { withRouter: true });

      const lightLabel = freshI18n.t("footer.lightTheme");
      const darkLabel = freshI18n.t("footer.darkTheme");

      await screen.findByRole("button", { name: lightLabel });
      expect(screen.queryByRole("button", { name: darkLabel })).toBeNull();

      await act(async () => {
        matches = true;
        for (const listener of listeners) {
          listener({ matches: true } as MediaQueryListEvent);
        }
      });

      const switchToDarkBtn = await screen.findByRole("button", { name: darkLabel });
      expect(screen.queryByRole("button", { name: lightLabel })).toBeNull();

      fireEvent.click(switchToDarkBtn);
      await waitFor(() => {
        expect(freshTheme.useThemeStore.getState().preference).toBe("dark");
        expect(updateSettingsSpy).toHaveBeenCalledWith({ appearance: { theme: "dark" } });
      });
    } finally {
      Object.defineProperty(window, "matchMedia", {
        configurable: true,
        writable: true,
        value: originalMatchMedia,
      });
      vi.resetModules();
    }
  });
});

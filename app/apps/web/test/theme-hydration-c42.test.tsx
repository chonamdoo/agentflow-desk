import { afterEach, beforeEach, describe, expect, it } from "vitest";
import {
  applyTheme,
  getThemeRuntimeMeta,
  hydrateThemeFromServer,
  resetThemeRuntimeMetaForTest,
  resolveTheme,
  useThemeStore,
} from "@/stores/theme";

describe("Theme store hydration & race guard (#797 C42)", () => {
  beforeEach(() => {
    window.localStorage.clear();
    useThemeStore.setState({ preference: "dark" });
    resetThemeRuntimeMetaForTest("default");
    applyTheme("dark", "dark");
  });

  afterEach(() => {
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
});

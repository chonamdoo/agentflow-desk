import { createMemoryHistory } from "@tanstack/react-router";
import { afterEach, describe, expect, it, vi } from "vitest";

const MARK = { key: "session:a", path: "/sessions/a" };

async function freshModules(navigationType: string, path: string) {
  vi.resetModules();
  window.history.replaceState(null, "", path);
  window.sessionStorage.setItem("agentflow.composer-focus", JSON.stringify(MARK));
  vi.spyOn(performance, "getEntriesByType").mockReturnValue([
    { type: navigationType } as unknown as PerformanceEntry,
  ]);
  const focus = await import("@/stores/composer-reload-focus");
  const { createAppRouter } = await import("@/router");
  return { focus, createAppRouter };
}

afterEach(() => {
  vi.restoreAllMocks();
  window.sessionStorage.clear();
  window.history.replaceState(null, "", "/");
});

describe("composer reload focus", () => {
  it("offers the mark once after a reload on the same route and clears storage", async () => {
    const { focus } = await freshModules("reload", MARK.path);
    expect(window.sessionStorage.getItem("agentflow.composer-focus")).toBeNull();
    expect(focus.reloadFocusPending("session:b")).toBe(false);
    expect(focus.reloadFocusPending(MARK.key)).toBe(true);
    focus.consumeReloadFocus();
    expect(focus.reloadFocusPending(MARK.key)).toBe(false);
  });

  it("ignores the mark when the page was not reloaded or was reloaded elsewhere", async () => {
    const navigated = await freshModules("navigate", MARK.path);
    expect(navigated.focus.reloadFocusPending(MARK.key)).toBe(false);
    const elsewhere = await freshModules("reload", "/inbox");
    expect(elsewhere.focus.reloadFocusPending(MARK.key)).toBe(false);
  });

  it("drops the mark on a route round trip before any composer mounts", async () => {
    const { focus, createAppRouter } = await freshModules("reload", MARK.path);
    const history = createMemoryHistory({ initialEntries: [MARK.path] });
    const router = createAppRouter(history);
    await router.load();
    expect(focus.reloadFocusPending(MARK.key)).toBe(true);
    history.push("/inbox");
    await router.load();
    history.push(MARK.path);
    await router.load();
    expect(window.location.pathname).toBe(MARK.path);
    expect(focus.reloadFocusPending(MARK.key)).toBe(false);
  });

  it("drops the mark when draft scope storage is cleared", async () => {
    const { focus } = await freshModules("reload", MARK.path);
    const { clearScopedComposerDraftStorage } = await import("@/stores/composer-draft-storage");
    clearScopedComposerDraftStorage();
    expect(focus.reloadFocusPending(MARK.key)).toBe(false);
  });
});

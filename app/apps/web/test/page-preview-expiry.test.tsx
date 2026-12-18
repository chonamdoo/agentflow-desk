import { type CompiledPageBundle, PAGE_COMPILER_VERSION } from "@codeden/contracts/bots";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  createExpiryMonitor,
  createExpiryStore,
  type ExpiryMonitorEnv,
} from "@/components/bots/p45-pages/expiry-monitor";
import {
  MAX_EXPIRY_RECHECK_MS,
  readPagePreview,
  remainingPreviewMs,
} from "@/components/bots/p45-pages/page-preview";
import { usePagePreview } from "@/components/bots/p45-pages/use-page-preview";

const HEX = "a".repeat(64);

function makeBundle(overrides?: Partial<CompiledPageBundle>): CompiledPageBundle {
  return {
    pageId: "page-exp-1",
    botId: "bot-chief",
    version: 1,
    compilerVersion: PAGE_COMPILER_VERSION,
    sourceKind: "page_blocks_v1",
    title: "Expiry Report",
    html: "<!DOCTYPE html><html><body><p>Report</p></body></html>",
    css: "body{margin:0}",
    cspHeader: "default-src 'none'",
    sandboxAttr: "",
    sourceSha256: HEX,
    dataSnapshotSha256: HEX,
    compiledSha256: HEX,
    assetsSha256: HEX,
    styleSha256: "abc",
    inertLinks: [],
    dataSnapshot: { columns: [], rows: [], declaredKpis: [] },
    assets: [],
    ...overrides,
  };
}

function makePageResponse(
  bundle: CompiledPageBundle,
  serverTimeMs: number,
  expiresAtMs: number | null,
) {
  const response = new Response(
    JSON.stringify({
      page: {
        ...bundle,
        currentVersion: bundle.version,
        ownerId: "local-human",
        approvedVersion: null,
        visibility: "private",
        allowedReaders: [],
        shareApprovalId: null,
        shareApprovalDigest: null,
        bundlePath: `pages/${bundle.pageId}`,
        expiresAt: expiresAtMs,
        revokedAt: null,
        createdAt: 1,
        updatedAt: 1,
      },
      bundle,
    }),
    { status: 200, headers: { "content-type": "application/json" } },
  );
  response.headers.set("date", new Date(serverTimeMs).toUTCString());
  return response;
}

function makeHarness(initialVisible = true) {
  let monotonic = 1_000;
  let wall = 1_700_000_000_000;
  let visible = initialVisible;
  let nextTimerId = 1;
  const timers = new Map<number, { cb: () => void; ms: number }>();
  const windowListeners = new Map<string, Set<() => void>>();
  const docListeners = new Map<string, Set<() => void>>();

  const env: ExpiryMonitorEnv = {
    nowMonotonic: () => monotonic,
    nowWall: () => wall,
    isVisible: () => visible,
    setTimeout: (cb, ms) => {
      const id = nextTimerId++;
      timers.set(id, { cb, ms });
      return id;
    },
    clearTimeout: (id) => {
      timers.delete(id);
    },
    addWindowListener: (type, cb) => {
      const set = windowListeners.get(type) ?? new Set();
      set.add(cb);
      windowListeners.set(type, set);
    },
    removeWindowListener: (type, cb) => {
      windowListeners.get(type)?.delete(cb);
    },
    addDocumentListener: (type, cb) => {
      const set = docListeners.get(type) ?? new Set();
      set.add(cb);
      docListeners.set(type, set);
    },
    removeDocumentListener: (type, cb) => {
      docListeners.get(type)?.delete(cb);
    },
  };

  return {
    env,
    get monotonic() {
      return monotonic;
    },
    set monotonic(v: number) {
      monotonic = v;
    },
    get wall() {
      return wall;
    },
    set wall(v: number) {
      wall = v;
    },
    setVisible(v: boolean) {
      visible = v;
    },
    activeTimerCount: () => timers.size,
    scheduledDelays: () => Array.from(timers.values(), (t) => t.ms),
    activeListenerCount: () => {
      let total = 0;
      for (const s of windowListeners.values()) total += s.size;
      for (const s of docListeners.values()) total += s.size;
      return total;
    },
    fireNextTimer: () => {
      const entry = timers.entries().next().value as
        | [number, { cb: () => void; ms: number }]
        | undefined;
      if (!entry) return false;
      const [id, timer] = entry;
      timers.delete(id);
      timer.cb();
      return true;
    },
    dispatchWindow: (type: "focus" | "pageshow") => {
      for (const cb of [...(windowListeners.get(type) ?? [])]) cb();
    },
    dispatchDocument: (type: "visibilitychange" | "resume") => {
      for (const cb of [...(docListeners.get(type) ?? [])]) cb();
    },
  };
}

function setDocumentVisibility(state: "visible" | "hidden") {
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    get: () => state,
  });
}

describe("page preview dual-clock expiry monitor and hook", () => {
  afterEach(() => {
    vi.restoreAllMocks();
    vi.useRealTimers();
    setDocumentVisibility("visible");
  });

  it("caps local re-evaluation at 15s and expires immediately on first local tick after sleep without focus change", () => {
    const h = makeHarness(true);
    let expiredCalls = 0;
    const deadline = { monotonic: h.monotonic, wall: h.wall, lifetime: 120_000 };
    const monitor = createExpiryMonitor(
      deadline,
      () => {
        expiredCalls += 1;
      },
      h.env,
    );

    expect(monitor.isExpired()).toBe(false);
    expect(h.activeTimerCount()).toBe(1);
    expect(h.scheduledDelays()).toEqual([MAX_EXPIRY_RECHECK_MS]);

    h.wall += 180_000;
    expect(h.fireNextTimer()).toBe(true);

    expect(expiredCalls).toBe(1);
    expect(monitor.isExpired()).toBe(true);
    expect(h.activeTimerCount()).toBe(0);
    expect(h.activeListenerCount()).toBe(0);

    monitor.dispose();
    expect(h.activeListenerCount()).toBe(0);
  });

  it("latches expiry fail-closed in createExpiryStore even if NTP jumps wall clock backward before snapshot read", () => {
    const h = makeHarness(true);
    const deadline = { monotonic: h.monotonic, wall: h.wall, lifetime: 60_000 };
    const store = createExpiryStore(deadline, h.env);

    expect(store.getSnapshot()).toBe(false);
    let notified = 0;
    const unsubscribe = store.subscribe(() => {
      notified += 1;
      h.wall -= 120_000;
    });

    expect(h.activeTimerCount()).toBe(1);
    expect(h.activeListenerCount()).toBe(4);

    h.wall += 120_000;
    expect(h.fireNextTimer()).toBe(true);

    expect(notified).toBe(1);
    expect(h.activeTimerCount()).toBe(0);
    expect(h.activeListenerCount()).toBe(0);
    expect(remainingPreviewMs(deadline, { monotonic: h.monotonic, wall: h.wall })).toBe(60_000);
    expect(store.getSnapshot()).toBe(true);

    unsubscribe();
    expect(h.activeTimerCount()).toBe(0);
    expect(h.activeListenerCount()).toBe(0);
  });

  it("usePagePreview works without a QueryClientProvider using its isolated fallback client", async () => {
    const bundle = makeBundle();
    vi.spyOn(globalThis, "fetch").mockResolvedValueOnce(
      makePageResponse(bundle, 1_700_000_000_000, null),
    );
    const { result, unmount } = renderHook(() => usePagePreview("bot:bot-chief"));

    act(() => {
      result.current.open("bot-chief", "page-exp-1");
    });
    await vi.waitFor(() => {
      expect(result.current.bundle?.pageId).toBe("page-exp-1");
    });
    unmount();
  });

  it("releases idle timers immediately when hidden or empty and re-evaluates immediately on visibility/focus return", () => {
    const h = makeHarness(true);
    let expiredCalls = 0;
    const deadline = { monotonic: h.monotonic, wall: h.wall, lifetime: 60_000 };
    const monitor = createExpiryMonitor(
      deadline,
      () => {
        expiredCalls += 1;
      },
      h.env,
    );

    expect(h.activeTimerCount()).toBe(1);

    h.setVisible(false);
    h.dispatchDocument("visibilitychange");
    expect(h.activeTimerCount()).toBe(0);
    expect(expiredCalls).toBe(0);

    h.wall += 20_000;
    h.setVisible(true);
    h.dispatchDocument("visibilitychange");
    expect(expiredCalls).toBe(0);
    expect(h.activeTimerCount()).toBe(1);
    expect(h.scheduledDelays()).toEqual([MAX_EXPIRY_RECHECK_MS]);

    h.setVisible(false);
    h.dispatchDocument("visibilitychange");
    expect(h.activeTimerCount()).toBe(0);

    h.wall += 50_000;
    h.setVisible(true);
    h.dispatchDocument("visibilitychange");
    expect(expiredCalls).toBe(1);
    expect(monitor.isExpired()).toBe(true);
    expect(h.activeTimerCount()).toBe(0);

    monitor.dispose();
    expect(h.activeListenerCount()).toBe(0);

    const idle = makeHarness(true);
    const nonExpiring = createExpiryMonitor(null, () => {}, idle.env);
    expect(idle.activeTimerCount()).toBe(0);
    expect(idle.activeListenerCount()).toBe(0);
    expect(nonExpiring.isExpired()).toBe(false);
    nonExpiring.dispose();
  });

  it("re-evaluates immediately on focus return after wall-clock jump and resists backward wall-clock changes", () => {
    const h = makeHarness(false);
    let expiredCalls = 0;
    const deadline = { monotonic: h.monotonic, wall: h.wall, lifetime: 30_000 };
    const monitor = createExpiryMonitor(
      deadline,
      () => {
        expiredCalls += 1;
      },
      h.env,
    );

    expect(h.activeTimerCount()).toBe(0);

    h.wall -= 120_000;
    h.monotonic += 10_000;
    expect(remainingPreviewMs(deadline, { monotonic: h.monotonic, wall: h.wall })).toBe(20_000);

    h.monotonic += 20_000;
    h.dispatchWindow("focus");
    expect(expiredCalls).toBe(1);
    expect(monitor.isExpired()).toBe(true);
    expect(h.activeTimerCount()).toBe(0);
    monitor.dispose();
    expect(h.activeListenerCount()).toBe(0);
  });

  it("rejects missing Date header or lifetime within HTTP Date precision margin fail-closed", () => {
    const bundle = makeBundle();
    const page = {
      ...bundle,
      currentVersion: bundle.version,
      ownerId: "local-human",
      approvedVersion: null,
      visibility: "private",
      allowedReaders: [],
      shareApprovalId: null,
      shareApprovalDigest: null,
      bundlePath: `pages/${bundle.pageId}`,
      revokedAt: null,
      createdAt: 1,
      updatedAt: 1,
    };

    expect(
      readPagePreview(
        { page: { ...page, expiresAt: 133_000 }, bundle },
        bundle.botId,
        bundle.pageId,
        Number.NaN,
        { monotonic: 10, wall: 1000 },
      ),
    ).toBeNull();

    expect(
      readPagePreview(
        { page: { ...page, expiresAt: 123_999 }, bundle },
        bundle.botId,
        bundle.pageId,
        123_000,
        { monotonic: 10, wall: 1000 },
      ),
    ).toBeNull();

    const ok = readPagePreview(
      { page: { ...page, expiresAt: 124_000 }, bundle },
      bundle.botId,
      bundle.pageId,
      123_000,
      { monotonic: 10, wall: 1000 },
    );
    expect(ok?.displayDeadline?.lifetime).toBe(1);
  });

  it("usePagePreview performs zero network polling, hides on first 15s tick after sleep without focus change, and releases all timers on hide/close/non-expiring", async () => {
    vi.useFakeTimers({ toFake: ["Date", "performance", "setTimeout", "clearTimeout"] });
    vi.setSystemTime(1_700_000_000_000);
    setDocumentVisibility("visible");

    const bundle = makeBundle();
    let expiresAt: number | null = 1_700_000_120_000;
    let fetchCount = 0;

    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      fetchCount += 1;
      return makePageResponse(bundle, 1_700_000_000_000, expiresAt);
    });

    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    );

    const { result, unmount } = renderHook(() => usePagePreview("bot:bot-chief"), { wrapper });

    expect(vi.getTimerCount()).toBe(0);

    act(() => {
      result.current.open("bot-chief", "page-exp-1");
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });

    expect(result.current.bundle?.pageId).toBe("page-exp-1");
    expect(fetchCount).toBe(1);
    expect(vi.getTimerCount()).toBe(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(15_000);
    });
    expect(result.current.bundle?.pageId).toBe("page-exp-1");
    expect(fetchCount).toBe(1);
    expect(vi.getTimerCount()).toBe(1);

    const monoBeforeSleep = performance.now();
    await act(async () => {
      vi.setSystemTime(Date.now() + 200_000);
      await vi.advanceTimersByTimeAsync(15_000);
    });
    expect(performance.now() - monoBeforeSleep).toBe(15_000);
    expect(result.current.blocked).toBe("expired");
    act(() => result.current.changed({ botId: "bot-chief", pageId: "page-exp-1" }, false));
    expect(result.current.bundle).toBeNull();
    expect(fetchCount).toBe(1);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(vi.getTimerCount()).toBe(0);

    act(() => {
      result.current.open("bot-chief", "page-exp-1");
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });
    expect(result.current.bundle?.pageId).toBe("page-exp-1");
    expect(fetchCount).toBe(2);
    expect(vi.getTimerCount()).toBe(1);

    await act(async () => {
      setDocumentVisibility("hidden");
      document.dispatchEvent(new Event("visibilitychange"));
    });
    expect(result.current.bundle?.pageId).toBe("page-exp-1");
    expect(vi.getTimerCount()).toBe(0);

    await act(async () => {
      vi.setSystemTime(Date.now() + 200_000);
      setDocumentVisibility("visible");
      document.dispatchEvent(new Event("visibilitychange"));
    });
    expect(result.current.bundle).toBeNull();
    expect(result.current.blocked).toBe("expired");
    expect(fetchCount).toBe(2);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(vi.getTimerCount()).toBe(0);

    expiresAt = null;
    act(() => {
      result.current.retry();
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(10);
    });
    expect(result.current.bundle?.pageId).toBe("page-exp-1");
    expect(fetchCount).toBe(3);
    expect(vi.getTimerCount()).toBe(0);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(fetchCount).toBe(3);
    expect(vi.getTimerCount()).toBe(0);

    act(() => {
      result.current.close();
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(result.current.bundle).toBeNull();
    expect(vi.getTimerCount()).toBe(0);

    unmount();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(vi.getTimerCount()).toBe(0);
  });

  it("exposes loading=true while pending and transitions cleanly to resolved", async () => {
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    );

    let resolveFetch!: (res: Response) => void;
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(
      () =>
        new Promise<Response>((resolve) => {
          resolveFetch = resolve;
        }),
    );

    const { result, unmount } = renderHook(() => usePagePreview("bot:bot-chief"), { wrapper });
    expect(result.current.loading).toBe(false);
    expect(result.current.bundle).toBeNull();

    act(() => {
      result.current.open("bot-chief", "page-exp-1");
    });
    expect(result.current.loading).toBe(true);
    expect(result.current.bundle).toBeNull();
    expect(result.current.error).toBeUndefined();
    expect(fetchSpy).toHaveBeenCalledTimes(1);

    await act(async () => {
      resolveFetch(makePageResponse(makeBundle(), 1_700_000_000_000, null));
    });

    await waitFor(() => {
      expect(result.current.loading).toBe(false);
    });
    expect(result.current.bundle?.pageId).toBe("page-exp-1");
    expect(result.current.error).toBeUndefined();
    unmount();
  });

  it("clears loading immediately when close() is called while fetch is pending", async () => {
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    );

    let resolveFetch!: (res: Response) => void;
    vi.spyOn(globalThis, "fetch").mockImplementation(
      () =>
        new Promise<Response>((resolve) => {
          resolveFetch = resolve;
        }),
    );

    const { result, unmount } = renderHook(() => usePagePreview("bot:bot-chief"), { wrapper });

    act(() => {
      result.current.open("bot-chief", "page-exp-1");
    });
    expect(result.current.loading).toBe(true);

    act(() => {
      result.current.close();
    });
    expect(result.current.loading).toBe(false);
    expect(result.current.bundle).toBeNull();

    await act(async () => {
      resolveFetch(makePageResponse(makeBundle(), 1_700_000_000_000, null));
      await new Promise((r) => setTimeout(r, 10));
    });
    expect(result.current.loading).toBe(false);
    expect(result.current.bundle).toBeNull();
    unmount();
  });

  it("clears loading and exposes error when bundle fetch fails, and close() resets error", async () => {
    const queryClient = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    );

    let resolveFetch!: (res: Response) => void;
    vi.spyOn(globalThis, "fetch").mockImplementation(
      () =>
        new Promise<Response>((resolve) => {
          resolveFetch = resolve;
        }),
    );

    const { result, unmount } = renderHook(() => usePagePreview("bot:bot-chief"), { wrapper });

    act(() => {
      result.current.open("bot-chief", "page-missing");
    });
    expect(result.current.loading).toBe(true);
    expect(result.current.error).toBeUndefined();

    await act(async () => {
      resolveFetch(
        new Response(JSON.stringify({ error: "Page not found" }), {
          status: 404,
          headers: { "content-type": "application/json" },
        }),
      );
    });

    await waitFor(() => {
      expect(result.current.loading).toBe(false);
    });
    expect(result.current.bundle).toBeNull();
    expect(result.current.error).toContain("Page not found");

    act(() => {
      result.current.close();
    });
    expect(result.current.error).toBeUndefined();
    expect(result.current.loading).toBe(false);
    unmount();
  });
});

import { describe, expect, it, vi } from "vitest";
import {
  type LifecycleTimerScheduler,
  RendererLifecycleController,
  RendererLifecycleError,
  type RendererStateSnapshot,
  type RendererWindowHandle,
} from "../src/main/renderer-lifecycle";
import { sanitizeInternalRoute, sanitizeSessionId } from "../src/main/renderer-lifecycle-helpers";

interface FakeTimerEntry {
  readonly id: number;
  readonly runAtMs: number;
  readonly callback: () => void;
  cancelled: boolean;
}

class FakeClockScheduler implements LifecycleTimerScheduler {
  private currentMs: number;
  private nextId = 1;
  private readonly timers: FakeTimerEntry[] = [];

  constructor(startMs = 1_000_000) {
    this.currentMs = startMs;
  }

  nowMs(): number {
    return this.currentMs;
  }

  setTimeout(callback: () => void, delayMs: number): unknown {
    const entry: FakeTimerEntry = {
      id: this.nextId,
      runAtMs: this.currentMs + Math.max(0, delayMs),
      callback,
      cancelled: false,
    };
    this.nextId += 1;
    this.timers.push(entry);
    return entry;
  }

  clearTimeout(handle: unknown): void {
    const entry = handle as FakeTimerEntry | undefined;
    if (entry) entry.cancelled = true;
  }

  pendingCount(): number {
    return this.timers.filter((entry) => !entry.cancelled).length;
  }

  advanceBy(deltaMs: number): void {
    const targetMs = this.currentMs + deltaMs;
    while (true) {
      let nextIdx = -1;
      for (let i = 0; i < this.timers.length; i += 1) {
        const entry = this.timers[i];
        if (!entry || entry.cancelled || entry.runAtMs > targetMs) continue;
        if (nextIdx === -1 || entry.runAtMs < (this.timers[nextIdx]?.runAtMs ?? Infinity)) {
          nextIdx = i;
        }
      }
      if (nextIdx === -1) break;
      const due = this.timers.splice(nextIdx, 1)[0];
      if (!due || due.cancelled) continue;
      this.currentMs = due.runAtMs;
      due.callback();
    }
    this.currentMs = targetMs;
  }
}

class FakeBrowserWindow implements RendererWindowHandle {
  destroyed = false;
  visible = true;
  focused = true;
  minimized = false;
  maximized = false;
  devToolsOpened = false;
  bounds = { x: 120, y: 80, width: 1280, height: 840 };
  normalBounds = { x: 100, y: 60, width: 1200, height: 800 };
  zoomFactor = 1.1;
  showCalls = 0;
  focusCalls = 0;
  restoreCalls = 0;
  destroyCalls = 0;
  devToolsChecks = 0;

  constructor(readonly id: string) {}

  isDestroyed(): boolean {
    return this.destroyed;
  }
  isVisible(): boolean {
    return !this.destroyed && this.visible;
  }
  isFocused(): boolean {
    return !this.destroyed && this.focused;
  }
  isMinimized(): boolean {
    return !this.destroyed && this.minimized;
  }
  isMaximized(): boolean {
    return !this.destroyed && this.maximized;
  }
  isDevToolsOpened(): boolean {
    this.devToolsChecks += 1;
    return !this.destroyed && this.devToolsOpened;
  }
  getBounds() {
    return { ...this.bounds };
  }
  getNormalBounds() {
    return { ...this.normalBounds };
  }
  getZoomFactor(): number {
    return this.zoomFactor;
  }
  show(): void {
    this.visible = true;
    this.showCalls += 1;
  }
  focus(): void {
    this.focused = true;
    this.focusCalls += 1;
  }
  restore(): void {
    this.minimized = false;
    this.restoreCalls += 1;
  }
  destroy(): void {
    this.destroyed = true;
    this.visible = false;
    this.focused = false;
    this.destroyCalls += 1;
  }
}

describe("Electron E3 Tray Hide / Idle Renderer Destruction & Memory Reclamation Controller", () => {
  it("destroys hidden idle renderer after idleRecycleMs, snapshots state, and recreates + restores snapshot on wake", async () => {
    const clock = new FakeClockScheduler(10_000);
    const createdWindows: FakeBrowserWindow[] = [];
    const restoredSnapshots: Array<RendererStateSnapshot | null> = [];
    const recycledSnapshots: RendererStateSnapshot[] = [];

    const initialWindow = new FakeBrowserWindow("win-initial");
    initialWindow.maximized = true;

    const controller = new RendererLifecycleController({
      idleRecycleMs: 30 * 60_000,
      antiThrashCooldownMs: 60_000,
      scheduler: clock,
      captureUiState: () => ({
        route: "/sessions/sess-42",
        activeSessionId: "sess-42",
      }),
      createWindow: () => {
        const win = new FakeBrowserWindow(`win-${createdWindows.length + 1}`);
        win.visible = false;
        win.focused = false;
        createdWindows.push(win);
        return win;
      },
      restoreUiState: (_win, snapshot) => {
        restoredSnapshots.push(snapshot);
      },
      onRecycled: (snapshot) => {
        recycledSnapshots.push(snapshot);
      },
    });

    controller.attachWindow(initialWindow);
    initialWindow.visible = false;
    initialWindow.focused = false;
    controller.onWindowHidden();

    expect(controller.getDiagnostics().phase).toBe("hidden_armed");
    clock.advanceBy(29 * 60_000);
    expect(initialWindow.destroyed).toBe(false);
    expect(recycledSnapshots).toHaveLength(0);

    clock.advanceBy(60_000);
    expect(initialWindow.destroyed).toBe(true);
    expect(initialWindow.destroyCalls).toBe(1);
    expect(recycledSnapshots).toHaveLength(1);
    expect(recycledSnapshots[0]?.route).toBe("/sessions/sess-42");
    expect(recycledSnapshots[0]?.activeSessionId).toBe("sess-42");
    expect(recycledSnapshots[0]?.bounds).toEqual({
      x: 100,
      y: 60,
      width: 1200,
      height: 800,
      maximized: true,
      zoomFactor: 1.1,
    });
    expect(controller.getDiagnostics().phase).toBe("recycled");
    expect(controller.getDiagnostics().hasLiveWindow).toBe(false);

    const woken = await controller.wake("tray_activate");
    expect(woken).toBe(createdWindows[0]);
    expect(createdWindows).toHaveLength(1);
    expect(createdWindows[0]?.visible).toBe(true);
    expect(createdWindows[0]?.focused).toBe(true);
    expect(restoredSnapshots).toHaveLength(1);
    expect(restoredSnapshots[0]?.route).toBe("/sessions/sess-42");
    expect(restoredSnapshots[0]?.activeSessionId).toBe("sess-42");
    expect(controller.getDiagnostics().phase).toBe("live");
    expect(controller.getDiagnostics().wakeCount).toBe(1);
  });

  it("blocks destruction under all safety guards, uses per-acquisition guard tokens without premature release, and backs off instead of 1ms spin-polling", async () => {
    const clock = new FakeClockScheduler(50_000);
    let externalAllow = true;
    const canRecycle = vi.fn(() => externalAllow);
    const initialWindow = new FakeBrowserWindow("win-guard");

    const controller = new RendererLifecycleController({
      idleRecycleMs: 10_000,
      antiThrashCooldownMs: 60_000,
      retryBackoffMs: 15_000,
      scheduler: clock,
      createWindow: () => new FakeBrowserWindow("win-next"),
      canRecycle,
    });

    controller.attachWindow(initialWindow);

    expect(await controller.forceRecycleIfHidden()).toEqual({
      recycled: false,
      blockedBy: "window_visible",
    });

    initialWindow.visible = false;
    expect(await controller.forceRecycleIfHidden()).toEqual({
      recycled: false,
      blockedBy: "window_focused",
    });

    initialWindow.focused = false;
    initialWindow.devToolsOpened = true;
    expect(await controller.forceRecycleIfHidden()).toEqual({
      recycled: false,
      blockedBy: "devtools_open",
    });
    initialWindow.devToolsOpened = false;

    const releaseFirst = controller.acquireGuard("upload:shared");
    const releaseSecond = controller.acquireGuard("upload:shared");
    expect(controller.getDiagnostics().activeGuardHolders).toBe(2);
    releaseFirst();
    expect(controller.getDiagnostics().activeGuardHolders).toBe(1);
    expect(await controller.forceRecycleIfHidden()).toEqual({
      recycled: false,
      blockedBy: "active_guard",
    });

    controller.onWindowHidden();
    expect(clock.pendingCount()).toBe(0);
    releaseSecond();
    expect(controller.getDiagnostics().activeGuardHolders).toBe(0);
    expect(clock.pendingCount()).toBe(1);

    externalAllow = false;
    canRecycle.mockClear();
    clock.advanceBy(10_000);
    expect(initialWindow.destroyed).toBe(false);
    expect(canRecycle).toHaveBeenCalledTimes(1);

    clock.advanceBy(10_000);
    expect(canRecycle).toHaveBeenCalledTimes(1);

    clock.advanceBy(5_000);
    expect(canRecycle).toHaveBeenCalledTimes(2);
    externalAllow = true;

    initialWindow.devToolsOpened = true;
    initialWindow.devToolsChecks = 0;
    canRecycle.mockClear();
    clock.advanceBy(15_000);
    expect(initialWindow.destroyed).toBe(false);
    expect(canRecycle).not.toHaveBeenCalled();
    expect(initialWindow.devToolsChecks).toBe(1);
    expect(controller.getDiagnostics().pendingRecycleAtMs).toBe(clock.nowMs() + 15_000);
    clock.advanceBy(10_000);
    expect(initialWindow.devToolsChecks).toBe(1);
    expect(initialWindow.destroyed).toBe(false);
    clock.advanceBy(5_000);
    expect(initialWindow.devToolsChecks).toBe(2);
    initialWindow.devToolsOpened = false;

    controller.pause();
    expect(await controller.forceRecycleIfHidden()).toEqual({
      recycled: false,
      blockedBy: "paused",
    });
    controller.resume();

    controller.onWindowShown();
    initialWindow.visible = false;
    initialWindow.focused = false;
    controller.onWindowHidden();

    clock.advanceBy(15_000);
    expect(initialWindow.destroyed).toBe(false);

    clock.advanceBy(45_000);
    expect(initialWindow.destroyed).toBe(true);
    expect(controller.getDiagnostics().recycleCount).toBe(1);
  });

  it("coalesces concurrent wakes, blocks live-window recycle during restoreUiState, preserves overrides if createWindow fails, cleans up on restoreUiState failure, and rejects unsafe attachWindow", async () => {
    const clock = new FakeClockScheduler(100_000);
    const liveRestoreGate = Promise.withResolvers<void>();
    const liveWin = new FakeBrowserWindow("win-live");
    liveWin.visible = false;
    liveWin.focused = false;

    const liveWakeRoutes: Array<string | null> = [];
    const liveController = new RendererLifecycleController({
      idleRecycleMs: 5_000,
      antiThrashCooldownMs: 0,
      scheduler: clock,
      createWindow: () => new FakeBrowserWindow("unused"),
      restoreUiState: async (_win, snapshot) => {
        liveWakeRoutes.push(snapshot.route);
        if (snapshot.route === "/inbox") {
          await liveRestoreGate.promise;
        }
      },
    });
    liveController.attachWindow(liveWin);
    expect(() => liveController.attachWindow(new FakeBrowserWindow("dup"))).toThrowError(
      expect.objectContaining({ code: "window_already_attached" }),
    );

    const liveWakePromise = liveController.wake("tray_activate", { route: "/inbox" });
    const coalescedLiveOverride = liveController.wake("deep_link", { route: "/urgent" });
    expect(await liveController.forceRecycleIfHidden()).toEqual({
      recycled: false,
      blockedBy: "wake_in_flight",
    });
    expect(() => liveController.attachWindow(new FakeBrowserWindow("during-wake"))).toThrowError(
      expect.objectContaining({ code: "wake_in_flight" }),
    );
    liveRestoreGate.resolve();
    expect(await liveWakePromise).toBe(liveWin);
    expect(await coalescedLiveOverride).toBe(liveWin);
    expect(liveWakeRoutes).toEqual(["/inbox", "/urgent"]);

    let failCreateOnce = true;
    const createGate = Promise.withResolvers<FakeBrowserWindow>();
    const createWindow = vi.fn(async () => {
      if (failCreateOnce) {
        failCreateOnce = false;
        throw new Error("window_create_transient_fail");
      }
      return createGate.promise;
    });
    const restoredRoutes: Array<string | null> = [];

    const initialWindow = new FakeBrowserWindow("win-1");
    initialWindow.visible = false;
    initialWindow.focused = false;

    const controller = new RendererLifecycleController({
      idleRecycleMs: 5_000,
      antiThrashCooldownMs: 0,
      scheduler: clock,
      captureUiState: () => ({ route: "/board", activeSessionId: "s-1" }),
      createWindow,
      restoreUiState: (_win, snapshot) => {
        restoredRoutes.push(snapshot.route);
      },
    });

    controller.attachWindow(initialWindow);
    expect((await controller.forceRecycleIfHidden()).recycled).toBe(true);

    await expect(controller.wake("urgent_needs_you", { route: "/inbox" })).rejects.toThrowError(
      "window_create_transient_fail",
    );

    const w1 = controller.wake("tray_activate");
    const w2 = controller.wake("dock_click");
    expect(createWindow).toHaveBeenCalledTimes(2);

    const freshWin = new FakeBrowserWindow("win-2");
    freshWin.visible = false;
    freshWin.focused = false;
    createGate.resolve(freshWin);

    const [r1, r2] = await Promise.all([w1, w2]);
    expect(r1).toBe(freshWin);
    expect(r2).toBe(freshWin);
    expect(restoredRoutes).toEqual(["/inbox"]);

    const midRestoreGate = Promise.withResolvers<void>();
    const midRestoreRoutes: Array<string | null> = [];
    const midRestoreController = new RendererLifecycleController({
      idleRecycleMs: 5_000,
      antiThrashCooldownMs: 0,
      scheduler: clock,
      createWindow: () => new FakeBrowserWindow("win-mid-restore"),
      restoreUiState: async (_win, snapshot) => {
        midRestoreRoutes.push(snapshot.route);
        if (snapshot.route === "/first") {
          await midRestoreGate.promise;
        }
      },
    });
    const wakeFirst = midRestoreController.wake("tray_activate", { route: "/first" });
    await Promise.resolve();
    const wakeLate = midRestoreController.wake("deep_link", { route: "/second" });
    midRestoreGate.resolve();
    await Promise.all([wakeFirst, wakeLate]);
    expect(midRestoreRoutes).toEqual(["/first", "/second"]);

    const failRestoreWin = new FakeBrowserWindow("win-fail-restore");
    const failRestoreController = new RendererLifecycleController({
      idleRecycleMs: 5_000,
      antiThrashCooldownMs: 0,
      scheduler: clock,
      createWindow: () => failRestoreWin,
      restoreUiState: async () => {
        throw new Error("restore_failed");
      },
    });
    await expect(failRestoreController.wake("deep_link", { route: "/inbox" })).rejects.toThrowError(
      "restore_failed",
    );
    expect(failRestoreWin.destroyed).toBe(true);
    expect(failRestoreController.getDiagnostics().hasLiveWindow).toBe(false);
  });

  it("handles app quit mid-wake, isolates timer/observer exceptions, sanitizes routes/sessions/bounds, and validates options fail-fast", async () => {
    expect(
      () =>
        new RendererLifecycleController({
          idleRecycleMs: Number.NaN,
          createWindow: () => new FakeBrowserWindow("x"),
        }),
    ).toThrowError(RendererLifecycleError);

    expect(
      () =>
        new RendererLifecycleController({
          idleRecycleMs: 500,
          createWindow: () => new FakeBrowserWindow("x"),
        }),
    ).toThrowError(expect.objectContaining({ code: "invalid_lifecycle_config" }));

    expect(
      () =>
        new RendererLifecycleController({
          createWindow: () => new FakeBrowserWindow("x"),
          canRecycle: "not-a-fn" as unknown as () => boolean,
        }),
    ).toThrowError(expect.objectContaining({ code: "invalid_lifecycle_config" }));

    const clock = new FakeClockScheduler(200_000);
    const logs: string[] = [];
    const win = new FakeBrowserWindow("win-quit");
    win.zoomFactor = -1;
    const createGate = Promise.withResolvers<FakeBrowserWindow>();

    const controller = new RendererLifecycleController({
      idleRecycleMs: 5_000,
      antiThrashCooldownMs: 0,
      scheduler: clock,
      captureUiState: () => ({
        route: "/..//evil\\path\u202E",
        activeSessionId: "../bad session",
      }),
      createWindow: async () => createGate.promise,
      onRecycled: () => {
        throw new Error("observer_boom");
      },
      log: (msg) => {
        logs.push(msg);
      },
    });

    expect(() => controller.acquireGuard(123 as unknown as string)).toThrowError(
      expect.objectContaining({ code: "invalid_guard_id" }),
    );

    controller.attachWindow(win);
    win.visible = false;
    win.focused = false;
    controller.onWindowHidden();
    expect(clock.pendingCount()).toBe(1);

    clock.advanceBy(5_000);
    expect(win.destroyed).toBe(true);
    expect(logs.some((line) => line.includes("onRecycled threw"))).toBe(true);
    const saved = controller.getDiagnostics().lastSnapshot;
    expect(saved?.route).toBeNull();
    expect(saved?.activeSessionId).toBeNull();
    expect(saved?.bounds?.zoomFactor).toBeUndefined();

    const pendingWake = controller.wake("global_shortcut");
    controller.onAppQuit();
    const zombieCandidate = new FakeBrowserWindow("win-zombie");
    createGate.resolve(zombieCandidate);
    expect(await pendingWake).toBeNull();
    expect(zombieCandidate.destroyed).toBe(true);
    expect(await controller.wake("tray_activate")).toBeNull();

    const invalidRoutes = [
      "javascript:alert(1)",
      "//evil.example/path",
      "/a?x=\\",
      "/a/../b",
      "/a/./b",
      "/a//b",
      "/a/%2e%2e/b",
      "/a/%2F/b",
      "/a/%5C/b",
      "/inbox\u202E",
      "/inbox\u0007",
    ];
    for (const badRoute of invalidRoutes) {
      expect(sanitizeInternalRoute(badRoute)).toBeNull();
    }
    expect(sanitizeInternalRoute("/sessions/sess-42?tab=logs")).toBe("/sessions/sess-42?tab=logs");

    const invalidSessionIds = ["a..b", "a/b", "a b", "sess\u202E", ""];
    for (const badSessionId of invalidSessionIds) {
      expect(sanitizeSessionId(badSessionId)).toBeNull();
    }
    expect(sanitizeSessionId("sess_42:run-1")).toBe("sess_42:run-1");
  });

  it("awaits flushState before destroy (F-20) and preserves window handle/counters when destroy throws (M-10)", async () => {
    const events: string[] = [];
    const flushGate = Promise.withResolvers<void>();
    const flushWin = new FakeBrowserWindow("win-flush");
    flushWin.visible = false;
    flushWin.focused = false;
    const origDestroy = flushWin.destroy.bind(flushWin);
    flushWin.destroy = () => {
      events.push("destroy");
      origDestroy();
    };

    const flushedCalls: Array<{
      readonly win: RendererWindowHandle;
      readonly snap: RendererStateSnapshot;
    }> = [];
    const flushController = new RendererLifecycleController({
      idleRecycleMs: 5_000,
      antiThrashCooldownMs: 0,
      createWindow: () => new FakeBrowserWindow("win-recreated"),
      flushState: async (win, snap) => {
        flushedCalls.push({ win, snap });
        events.push("flush:start");
        await flushGate.promise;
        events.push("flush:end");
      },
      onRecycled: () => {
        events.push("onRecycled");
      },
    });
    flushController.attachWindow(flushWin);
    flushController.updateUiState({ route: "/before-flush", activeSessionId: "s-before" });
    const recyclePromise = flushController.forceRecycleIfHidden();
    expect(events).toEqual(["flush:start"]);
    expect(flushedCalls).toHaveLength(1);
    expect(flushedCalls[0]?.win).toBe(flushWin);
    expect(flushedCalls[0]?.snap.route).toBe("/before-flush");
    expect(flushWin.destroyed).toBe(false);
    expect(flushController.getDiagnostics().hasLiveWindow).toBe(true);
    expect(flushController.getDiagnostics().recycleCount).toBe(0);
    expect(() => flushController.attachWindow(new FakeBrowserWindow("during-flush"))).toThrowError(
      expect.objectContaining({ code: "recycle_in_flight" }),
    );
    expect(await flushController.forceRecycleIfHidden()).toEqual({
      recycled: false,
      blockedBy: "recycle_in_flight",
    });

    flushController.updateUiState({ route: "/updated-during-flush", activeSessionId: "s-after" });
    flushGate.resolve();
    const recycleResult = await recyclePromise;
    expect(recycleResult.recycled).toBe(true);
    expect(events).toEqual(["flush:start", "flush:end", "destroy", "onRecycled"]);
    expect(flushController.getDiagnostics().hasLiveWindow).toBe(false);
    expect(flushController.getDiagnostics().recycleCount).toBe(1);
    expect(flushController.getDiagnostics().lastSnapshot?.route).toBe("/updated-during-flush");
    expect(flushController.getDiagnostics().lastSnapshot?.activeSessionId).toBe("s-after");

    const syncThrowWin = new FakeBrowserWindow("win-sync-flush-err");
    syncThrowWin.visible = false;
    syncThrowWin.focused = false;
    const syncClock = new FakeClockScheduler(300_000);
    const onRecycledFlushErr = vi.fn();
    const flushErrController = new RendererLifecycleController({
      idleRecycleMs: 5_000,
      antiThrashCooldownMs: 0,
      retryBackoffMs: 12_000,
      scheduler: syncClock,
      createWindow: () => new FakeBrowserWindow("unused"),
      flushState: () => {
        throw new Error("sync_disk_flush_failed");
      },
      onRecycled: onRecycledFlushErr,
    });
    flushErrController.attachWindow(syncThrowWin);
    flushErrController.onWindowHidden();
    expect(await flushErrController.forceRecycleIfHidden()).toEqual({
      recycled: false,
      blockedBy: "flush_failed",
    });
    expect(syncThrowWin.destroyed).toBe(false);
    expect(flushErrController.getDiagnostics().hasLiveWindow).toBe(true);
    expect(flushErrController.getDiagnostics().recycleCount).toBe(0);
    expect(flushErrController.getDiagnostics().pendingRecycleAtMs).toBe(syncClock.nowMs() + 12_000);
    expect(onRecycledFlushErr).not.toHaveBeenCalled();

    const hungFlushGate = Promise.withResolvers<void>();
    const wakeRaceWin = new FakeBrowserWindow("win-wake-race");
    wakeRaceWin.visible = false;
    wakeRaceWin.focused = false;
    const wakeRaceController = new RendererLifecycleController({
      idleRecycleMs: 5_000,
      antiThrashCooldownMs: 0,
      createWindow: () => new FakeBrowserWindow("must-not-create"),
      flushState: async () => {
        await hungFlushGate.promise;
      },
    });
    wakeRaceController.attachWindow(wakeRaceWin);
    const pendingRecycle = wakeRaceController.forceRecycleIfHidden();
    const wokenImmediately = await wakeRaceController.wake("tray_activate");
    expect(wokenImmediately).toBe(wakeRaceWin);
    expect(wakeRaceWin.destroyed).toBe(false);
    hungFlushGate.resolve();
    expect(await pendingRecycle).toEqual({ recycled: false, blockedBy: "wake_in_flight" });
    expect(wakeRaceWin.destroyed).toBe(false);

    const guardMidFlushGate = Promise.withResolvers<void>();
    const guardWin = new FakeBrowserWindow("win-guard-mid");
    guardWin.visible = false;
    guardWin.focused = false;
    const guardController = new RendererLifecycleController({
      idleRecycleMs: 5_000,
      antiThrashCooldownMs: 0,
      createWindow: () => new FakeBrowserWindow("unused"),
      flushState: async () => {
        await guardMidFlushGate.promise;
      },
    });
    guardController.attachWindow(guardWin);
    const guardRecycle = guardController.forceRecycleIfHidden();
    const releaseGuard = guardController.acquireGuard("upload:mid-flush");
    guardMidFlushGate.resolve();
    expect(await guardRecycle).toEqual({ recycled: false, blockedBy: "active_guard" });
    expect(guardWin.destroyed).toBe(false);
    releaseGuard();

    const quitMidFlushGate = Promise.withResolvers<void>();
    const quitWin = new FakeBrowserWindow("win-quit-mid");
    quitWin.visible = false;
    quitWin.focused = false;
    const quitController = new RendererLifecycleController({
      idleRecycleMs: 5_000,
      antiThrashCooldownMs: 0,
      createWindow: () => new FakeBrowserWindow("unused"),
      flushState: async () => {
        await quitMidFlushGate.promise;
      },
    });
    quitController.attachWindow(quitWin);
    const quitRecycle = quitController.forceRecycleIfHidden();
    quitController.onAppQuit();
    quitMidFlushGate.resolve();
    expect(await quitRecycle).toEqual({ recycled: false, blockedBy: "quitting" });
    expect(quitWin.destroyed).toBe(false);

    const disposeMidFlushGate = Promise.withResolvers<void>();
    const disposeWin = new FakeBrowserWindow("win-dispose-mid");
    disposeWin.visible = false;
    disposeWin.focused = false;
    const disposeController = new RendererLifecycleController({
      idleRecycleMs: 5_000,
      antiThrashCooldownMs: 0,
      createWindow: () => new FakeBrowserWindow("unused"),
      flushState: async () => {
        await disposeMidFlushGate.promise;
      },
    });
    disposeController.attachWindow(disposeWin);
    const disposeRecycle = disposeController.forceRecycleIfHidden();
    disposeController.dispose();
    disposeMidFlushGate.resolve();
    expect(await disposeRecycle).toEqual({ recycled: false, blockedBy: "disposed" });
    expect(disposeWin.destroyed).toBe(false);

    const throwClock = new FakeClockScheduler(400_000);
    const throwingWin = new FakeBrowserWindow("win-throw-destroy");
    throwingWin.visible = false;
    throwingWin.focused = false;
    throwingWin.destroy = () => {
      throw new Error("electron_destroy_boom");
    };
    const onRecycledThrow = vi.fn();
    const createWindowThrow = vi.fn(() => new FakeBrowserWindow("duplicate-leak"));
    const throwController = new RendererLifecycleController({
      idleRecycleMs: 5_000,
      antiThrashCooldownMs: 0,
      retryBackoffMs: 9_000,
      scheduler: throwClock,
      createWindow: createWindowThrow,
      onRecycled: onRecycledThrow,
    });
    throwController.attachWindow(throwingWin);
    throwController.onWindowHidden();
    expect(await throwController.forceRecycleIfHidden()).toEqual({
      recycled: false,
      blockedBy: "destroy_failed",
    });
    expect(throwController.getDiagnostics().hasLiveWindow).toBe(true);
    expect(throwController.getDiagnostics().recycleCount).toBe(0);
    expect(throwController.getDiagnostics().lastSnapshot).toBeNull();
    expect(throwController.getDiagnostics().pendingRecycleAtMs).toBe(throwClock.nowMs() + 9_000);
    expect(onRecycledThrow).not.toHaveBeenCalled();
    expect(await throwController.wake("tray_activate")).toBe(throwingWin);
    expect(createWindowThrow).not.toHaveBeenCalled();
  });
});

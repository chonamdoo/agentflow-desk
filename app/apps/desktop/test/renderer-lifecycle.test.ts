import { describe, expect, it, vi } from "vitest";
import {
  type LifecycleTimerScheduler,
  RendererLifecycleController,
  RendererLifecycleError,
  type RendererStateSnapshot,
  type RendererWindowHandle,
} from "../src/main/renderer-lifecycle";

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

  it("blocks destruction when visible, focused, DevTools open, active guard held, external guard false, paused, or within anti-thrash cooldown", async () => {
    const clock = new FakeClockScheduler(50_000);
    let externalAllow = true;
    const initialWindow = new FakeBrowserWindow("win-guard");

    const controller = new RendererLifecycleController({
      idleRecycleMs: 10_000,
      antiThrashCooldownMs: 60_000,
      scheduler: clock,
      createWindow: () => new FakeBrowserWindow("win-next"),
      canRecycle: () => externalAllow,
    });

    controller.attachWindow(initialWindow);

    expect(controller.forceRecycleIfHidden()).toEqual({
      recycled: false,
      blockedBy: "window_visible",
    });

    initialWindow.visible = false;
    expect(controller.forceRecycleIfHidden()).toEqual({
      recycled: false,
      blockedBy: "window_focused",
    });

    initialWindow.focused = false;
    initialWindow.devToolsOpened = true;
    expect(controller.forceRecycleIfHidden()).toEqual({
      recycled: false,
      blockedBy: "devtools_open",
    });
    initialWindow.devToolsOpened = false;

    const releaseUpload = controller.acquireGuard("upload:attachment-1");
    expect(controller.forceRecycleIfHidden()).toEqual({
      recycled: false,
      blockedBy: "active_guard",
    });
    releaseUpload();

    externalAllow = false;
    expect(controller.forceRecycleIfHidden()).toEqual({
      recycled: false,
      blockedBy: "external_guard_active",
    });
    externalAllow = true;

    controller.pause();
    expect(controller.forceRecycleIfHidden()).toEqual({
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

  it("coalesces rapid concurrent wakes into a single BrowserWindow creation and preserves latest urgent route override", async () => {
    const clock = new FakeClockScheduler(100_000);
    const createGate = Promise.withResolvers<FakeBrowserWindow>();
    const createWindow = vi.fn(async () => createGate.promise);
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
    expect(controller.forceRecycleIfHidden().recycled).toBe(true);

    const w1 = controller.wake("tray_activate");
    const w2 = controller.wake("dock_click");
    const w3 = controller.wake("urgent_needs_you", { route: "/inbox" });

    expect(createWindow).toHaveBeenCalledTimes(1);

    const freshWin = new FakeBrowserWindow("win-2");
    freshWin.visible = false;
    freshWin.focused = false;
    createGate.resolve(freshWin);

    const [r1, r2, r3] = await Promise.all([w1, w2, w3]);
    expect(r1).toBe(freshWin);
    expect(r2).toBe(freshWin);
    expect(r3).toBe(freshWin);
    expect(createWindow).toHaveBeenCalledTimes(1);
    expect(restoredRoutes).toEqual(["/inbox"]);
    expect(freshWin.visible).toBe(true);
    expect(freshWin.focused).toBe(true);
  });

  it("cancels pending recycle on quit, destroys in-flight recreated windows if quit happens mid-wake, sanitizes unsafe routes, and rejects invalid config", async () => {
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

    const clock = new FakeClockScheduler(200_000);
    const win = new FakeBrowserWindow("win-quit");
    const createGate = Promise.withResolvers<FakeBrowserWindow>();

    const controller = new RendererLifecycleController({
      idleRecycleMs: 5_000,
      antiThrashCooldownMs: 0,
      scheduler: clock,
      captureUiState: () => ({
        route: "javascript:alert(1)",
        activeSessionId: "sess-1",
      }),
      createWindow: async () => createGate.promise,
    });

    controller.attachWindow(win);
    win.visible = false;
    win.focused = false;
    controller.onWindowHidden();
    expect(clock.pendingCount()).toBe(1);

    controller.onAppQuit();
    expect(clock.pendingCount()).toBe(0);
    clock.advanceBy(60_000);
    expect(win.destroyed).toBe(false);
    expect(await controller.wake("tray_activate")).toBeNull();

    const midWakeClock = new FakeClockScheduler(300_000);
    const win2 = new FakeBrowserWindow("win-2");
    win2.visible = false;
    win2.focused = false;
    const midWakeController = new RendererLifecycleController({
      idleRecycleMs: 5_000,
      antiThrashCooldownMs: 0,
      scheduler: midWakeClock,
      captureUiState: () => ({ route: "//evil.example/phish", activeSessionId: "ok-sess" }),
      createWindow: async () => createGate.promise,
    });
    midWakeController.attachWindow(win2);
    const recycled = midWakeController.forceRecycleIfHidden();
    expect(recycled.recycled).toBe(true);
    if (recycled.recycled) {
      expect(recycled.snapshot.route).toBeNull();
      expect(recycled.snapshot.activeSessionId).toBe("ok-sess");
    }

    const pendingWake = midWakeController.wake("global_shortcut");
    midWakeController.dispose();
    const zombieCandidate = new FakeBrowserWindow("win-zombie");
    createGate.resolve(zombieCandidate);
    expect(await pendingWake).toBeNull();
    expect(zombieCandidate.destroyed).toBe(true);
  });
});

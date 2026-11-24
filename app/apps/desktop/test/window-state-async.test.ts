import {
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";

const { mockWindow } = vi.hoisted(() => ({
  mockWindow: {
    destroyed: false,
    minimized: false,
    maximized: false,
    bounds: { x: 100, y: 120, width: 1280, height: 820 },
    listeners: new Map<string, Array<(...args: unknown[]) => void>>(),
    emit(event: string, ...args: unknown[]) {
      for (const listener of this.listeners.get(event) ?? []) {
        listener(...args);
      }
    },
    reset() {
      this.destroyed = false;
      this.minimized = false;
      this.maximized = false;
      this.bounds = { x: 100, y: 120, width: 1280, height: 820 };
      this.listeners.clear();
    },
  },
}));

vi.mock("electron", () => {
  class MockBrowserWindow {
    webContents = {
      isDestroyed: () => mockWindow.destroyed,
      setWindowOpenHandler: () => undefined,
      setZoomFactor: () => undefined,
      getZoomFactor: () => 1,
      on: () => undefined,
      session: {
        setPermissionRequestHandler: () => undefined,
        setPermissionCheckHandler: () => undefined,
        webRequest: { onHeadersReceived: () => undefined },
      },
    };
    isDestroyed = () => mockWindow.destroyed;
    isMinimized = () => mockWindow.minimized;
    isMaximized = () => mockWindow.maximized;
    getBounds = () => ({ ...mockWindow.bounds });
    getNormalBounds = () => ({ ...mockWindow.bounds });
    maximize = () => undefined;
    restore = () => undefined;
    show = () => undefined;
    focus = () => undefined;
    hide = () => undefined;
    on = (event: string, listener: (...args: unknown[]) => void) => {
      const list = mockWindow.listeners.get(event) ?? [];
      list.push(listener);
      mockWindow.listeners.set(event, list);
    };
    once = () => undefined;
    loadURL = async () => undefined;
  }

  return {
    BrowserWindow: MockBrowserWindow,
    nativeTheme: { shouldUseDarkColors: false },
    screen: {
      getAllDisplays: () => [{ workArea: { x: 0, y: 0, width: 1920, height: 1080 } }],
      getPrimaryDisplay: () => ({ workArea: { x: 0, y: 0, width: 1920, height: 1080 } }),
    },
    shell: { openExternal: async () => undefined },
  };
});

import { MainWindow } from "../src/main/window";

const tempDirs: string[] = [];

function createTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "afdesk-window-async-"));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  vi.useRealTimers();
  mockWindow.reset();
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

describe("MainWindow async atomic state persistence", () => {
  it("coalesces burst resize/move events into a single debounced async atomic write with 0o600 mode", async () => {
    vi.useFakeTimers();
    const dir = createTempDir();
    const stateFile = join(dir, "desktop", "window-state.json");
    const logs: string[] = [];

    const win = new MainWindow({
      preload: "/tmp/unused-preload.cjs",
      icon: "/tmp/unused-icon.png",
      stateFile,
      show: false,
      hideOnClose: () => true,
      log: (msg) => logs.push(msg),
      quit: () => undefined,
      onRendererGone: () => undefined,
    });

    mockWindow.bounds = { x: 110, y: 130, width: 1100, height: 700 };
    mockWindow.emit("resize");
    mockWindow.bounds = { x: 140, y: 150, width: 1200, height: 760 };
    mockWindow.emit("move");
    mockWindow.bounds = { x: 200, y: 210, width: 1400, height: 900 };
    mockWindow.emit("resize");

    expect(readdirSync(dir)).toEqual([]);

    await vi.advanceTimersByTimeAsync(400);
    await win.flushState();

    expect(logs).toEqual([]);
    expect(JSON.parse(readFileSync(stateFile, "utf8"))).toEqual({
      x: 200,
      y: 210,
      width: 1400,
      height: 900,
      maximized: false,
      zoomFactor: 1,
    });
    expect(statSync(stateFile).mode & 0o777).toBe(0o600);
    expect(readdirSync(join(dir, "desktop"))).toEqual(["window-state.json"]);
  });

  it("flushes the latest bounds immediately on close and cancels pending timers on closed", async () => {
    vi.useFakeTimers();
    const dir = createTempDir();
    const stateFile = join(dir, "window-state.json");

    const win = new MainWindow({
      preload: "/tmp/unused-preload.cjs",
      icon: "/tmp/unused-icon.png",
      stateFile,
      show: false,
      hideOnClose: () => true,
      log: () => undefined,
      quit: () => undefined,
      onRendererGone: () => undefined,
    });

    mockWindow.bounds = { x: 50, y: 60, width: 1024, height: 768 };
    mockWindow.emit("resize");
    mockWindow.bounds = { x: 300, y: 250, width: 1500, height: 920 };
    mockWindow.emit("close", { preventDefault: () => undefined });
    await win.flushState();

    expect(JSON.parse(readFileSync(stateFile, "utf8"))).toMatchObject({
      x: 300,
      y: 250,
      width: 1500,
      height: 920,
    });

    mockWindow.bounds = { x: 999, y: 999, width: 999, height: 999 };
    mockWindow.emit("resize");
    mockWindow.destroyed = true;
    mockWindow.emit("closed");
    await vi.advanceTimersByTimeAsync(500);

    expect(JSON.parse(readFileSync(stateFile, "utf8"))).toMatchObject({
      x: 300,
      y: 250,
      width: 1500,
      height: 920,
    });
  });

  it("refuses to overwrite a symlink target and logs errors cleanly without leaving temp files", async () => {
    const dir = createTempDir();
    const decoy = join(dir, "decoy.txt");
    writeFileSync(decoy, "do-not-overwrite\n", "utf8");
    const symlinkState = join(dir, "window-state.json");
    symlinkSync(decoy, symlinkState);
    const logs: string[] = [];

    const win = new MainWindow({
      preload: "/tmp/unused-preload.cjs",
      icon: "/tmp/unused-icon.png",
      stateFile: symlinkState,
      show: false,
      hideOnClose: () => true,
      log: (msg) => logs.push(msg),
      quit: () => undefined,
      onRendererGone: () => undefined,
    });

    await win.flushState();

    expect(readFileSync(decoy, "utf8")).toBe("do-not-overwrite\n");
    expect(logs.some((line) => line.includes("refusing to overwrite symbolic link"))).toBe(true);
    expect(readdirSync(dir).filter((f) => f.endsWith(".tmp"))).toEqual([]);
  });
});

import {
  existsSync,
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

const { fsSpy, mockWindow } = vi.hoisted(() => ({
  fsSpy: {
    openCount: 0,
    renameCount: 0,
    unlinkCount: 0,
    failNextRename: false,
    reset() {
      this.openCount = 0;
      this.renameCount = 0;
      this.unlinkCount = 0;
      this.failNextRename = false;
    },
  },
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

vi.mock("node:fs/promises", async (importOriginal) => {
  const actual = await importOriginal<typeof import("node:fs/promises")>();
  return {
    ...actual,
    open: async (...args: Parameters<typeof actual.open>) => {
      fsSpy.openCount += 1;
      return actual.open(...args);
    },
    rename: async (...args: Parameters<typeof actual.rename>) => {
      fsSpy.renameCount += 1;
      if (fsSpy.failNextRename) {
        fsSpy.failNextRename = false;
        throw new Error("simulated rename failure");
      }
      return actual.rename(...args);
    },
    unlink: async (...args: Parameters<typeof actual.unlink>) => {
      fsSpy.unlinkCount += 1;
      return actual.unlink(...args);
    },
  };
});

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
  fsSpy.reset();
  for (const dir of tempDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

describe("MainWindow async atomic state persistence", () => {
  it("coalesces burst resize/move events into exactly one debounced atomic write after 400ms", async () => {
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
    const flushSpy = vi.spyOn(win, "flushState");

    mockWindow.bounds = { x: 110, y: 130, width: 1100, height: 700 };
    mockWindow.emit("resize");
    mockWindow.bounds = { x: 140, y: 150, width: 1200, height: 760 };
    mockWindow.emit("move");
    mockWindow.bounds = { x: 200, y: 210, width: 1400, height: 900 };
    mockWindow.emit("resize");

    await vi.advanceTimersByTimeAsync(399);
    expect(flushSpy).toHaveBeenCalledTimes(0);
    expect(existsSync(stateFile)).toBe(false);
    expect(fsSpy.openCount).toBe(0);

    await vi.advanceTimersByTimeAsync(1);
    expect(flushSpy).toHaveBeenCalledTimes(1);
    vi.useRealTimers();
    await vi.waitFor(() => {
      expect(existsSync(stateFile)).toBe(true);
    });

    expect(logs).toEqual([]);
    expect(fsSpy.openCount).toBe(1);
    expect(fsSpy.renameCount).toBe(1);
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

  it("flushes immediately on close without manual flushState, skips duplicate writes, and cancels timers on closed", async () => {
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

    vi.useRealTimers();
    await vi.waitFor(() => {
      expect(existsSync(stateFile)).toBe(true);
    });
    expect(fsSpy.openCount).toBe(1);
    expect(JSON.parse(readFileSync(stateFile, "utf8"))).toMatchObject({
      x: 300,
      y: 250,
      width: 1500,
      height: 920,
    });

    await win.flushState();
    expect(fsSpy.openCount).toBe(1);

    vi.useFakeTimers();
    const closedFlushSpy = vi.spyOn(win, "flushState");
    mockWindow.bounds = { x: 999, y: 999, width: 999, height: 999 };
    mockWindow.emit("resize");
    mockWindow.emit("closed");
    await vi.advanceTimersByTimeAsync(500);
    vi.useRealTimers();

    expect(closedFlushSpy).not.toHaveBeenCalled();
    expect(fsSpy.openCount).toBe(1);
    expect(JSON.parse(readFileSync(stateFile, "utf8"))).toMatchObject({
      x: 300,
      y: 250,
      width: 1500,
      height: 920,
    });
  });

  it("cleans up temp files when rename fails and logs symlink refusal once", async () => {
    const dir = createTempDir();
    const stateFile = join(dir, "window-state.json");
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

    fsSpy.failNextRename = true;
    await expect(win.flushState()).rejects.toThrow("simulated rename failure");
    expect(fsSpy.unlinkCount).toBe(1);
    expect(readdirSync(dir).filter((f) => f.endsWith(".tmp"))).toEqual([]);
    expect(logs.some((line) => line.includes("simulated rename failure"))).toBe(true);

    const decoy = join(dir, "decoy.txt");
    writeFileSync(decoy, "do-not-overwrite\n", "utf8");
    const symlinkState = join(dir, "symlink-window-state.json");
    symlinkSync(decoy, symlinkState);
    const symlinkLogs: string[] = [];

    const symlinkWin = new MainWindow({
      preload: "/tmp/unused-preload.cjs",
      icon: "/tmp/unused-icon.png",
      stateFile: symlinkState,
      show: false,
      hideOnClose: () => true,
      log: (msg) => symlinkLogs.push(msg),
      quit: () => undefined,
      onRendererGone: () => undefined,
    });

    await symlinkWin.flushState();
    await symlinkWin.flushState();

    expect(readFileSync(decoy, "utf8")).toBe("do-not-overwrite\n");
    expect(symlinkLogs).toHaveLength(1);
    expect(symlinkLogs[0]).toContain("refusing to overwrite symbolic link");
  });
});

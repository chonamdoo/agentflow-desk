import { describe, expect, it, vi } from "vitest";

const { mockState } = vi.hoisted(() => ({
  mockState: {
    windowDestroyed: false,
    webContentsDestroyed: false,
    minimized: false,
    showCalls: 0,
    focusCalls: 0,
    restoreCalls: 0,
    sendCalls: [] as Array<{ channel: string; args: unknown[] }>,
  },
}));

vi.mock("electron", () => {
  class MockBrowserWindow {
    webContents = {
      isDestroyed: () => mockState.webContentsDestroyed,
      send: (channel: string, ...args: unknown[]) => {
        if (mockState.webContentsDestroyed) {
          throw new Error("Object has been destroyed");
        }
        mockState.sendCalls.push({ channel, args });
      },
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
    isDestroyed = () => mockState.windowDestroyed;
    isMinimized = () => mockState.minimized;
    restore = () => {
      mockState.restoreCalls += 1;
    };
    show = () => {
      if (mockState.windowDestroyed) throw new Error("Object has been destroyed");
      mockState.showCalls += 1;
    };
    focus = () => {
      if (mockState.windowDestroyed) throw new Error("Object has been destroyed");
      mockState.focusCalls += 1;
    };
    on = () => undefined;
    once = () => undefined;
    getBounds = () => ({ x: 0, y: 0, width: 1200, height: 800 });
    isMaximized = () => false;
    maximize = () => undefined;
    setMenuBarVisibility = () => undefined;
    loadURL = async () => undefined;
  }

  return {
    app: {
      getVersion: () => "0.1.0",
      isPackaged: false,
      getAppPath: () => "/tmp",
      quit: () => undefined,
    },
    BrowserWindow: MockBrowserWindow,
    Menu: { buildFromTemplate: () => ({}), setApplicationMenu: () => undefined },
    Notification: class {},
    dialog: { showMessageBox: async () => ({ response: 0 }) },
    nativeTheme: { shouldUseDarkColors: false },
    screen: {
      getAllDisplays: () => [{ workArea: { x: 0, y: 0, width: 1920, height: 1080 } }],
      getPrimaryDisplay: () => ({ workArea: { x: 0, y: 0, width: 1920, height: 1080 } }),
    },
    shell: { openExternal: async () => undefined },
  };
});

import { DesktopApp } from "../src/main/desktop-app";
import { MainWindow } from "../src/main/window";

const WINDOW_OPTS = {
  preload: "/tmp/unused-preload.cjs",
  icon: "/tmp/unused-icon.png",
  stateFile: "/tmp/unused-window-state.json",
  show: false,
  hideOnClose: () => false,
  log: () => undefined,
  quit: () => undefined,
  onRendererGone: () => undefined,
};

describe("MainWindow and DesktopApp destroyed guards", () => {
  it("reports isDestroyed when BrowserWindow or webContents is destroyed and skips show()", () => {
    mockState.windowDestroyed = false;
    mockState.webContentsDestroyed = false;
    mockState.minimized = false;
    mockState.showCalls = 0;
    mockState.focusCalls = 0;
    mockState.restoreCalls = 0;

    const mainWindow = new MainWindow(WINDOW_OPTS);

    expect(mainWindow.isDestroyed()).toBe(false);
    mainWindow.show();
    expect(mockState.showCalls).toBe(1);
    expect(mockState.focusCalls).toBe(1);

    mockState.webContentsDestroyed = true;
    expect(mainWindow.isDestroyed()).toBe(true);

    mockState.webContentsDestroyed = false;
    mockState.windowDestroyed = true;
    expect(mainWindow.isDestroyed()).toBe(true);
    expect(() => mainWindow.show()).not.toThrow();
    expect(mockState.showCalls).toBe(1);
    expect(mockState.focusCalls).toBe(1);
  });

  it("defers navigation to pendingPath instead of throwing when DesktopApp window is destroyed", () => {
    mockState.windowDestroyed = false;
    mockState.webContentsDestroyed = true;
    mockState.sendCalls = [];

    const mainWindow = new MainWindow(WINDOW_OPTS);
    const desktopApp = new DesktopApp({
      home: "/tmp/unused-desktop-home",
      port: null,
      hidden: true,
      fake: true,
      deepLink: null,
    });
    const internal = desktopApp as unknown as {
      window: MainWindow;
      loaded: boolean;
      pendingPath: string | null;
    };
    internal.window = mainWindow;
    internal.loaded = true;

    expect(() => desktopApp.openLink("agentflow-desk://inbox")).not.toThrow();
    expect(mockState.sendCalls).toHaveLength(0);
    expect(internal.pendingPath).toBe("/inbox");
  });
});

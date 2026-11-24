import { createHash } from "node:crypto";
import { EventEmitter } from "node:events";
import { afterEach, describe, expect, it, vi } from "vitest";
import { buildBwrapCommand } from "../src/main/bot-computer/jail-profile";
import { isAllowedBrowserEgressUrl } from "../src/main/browser/policy";
import type { Connection } from "../src/main/connection";
import { DesktopApp } from "../src/main/desktop-app";
import type {
  RendererLifecycleController,
  RendererWindowHandle,
} from "../src/main/renderer-lifecycle";
import type { MainWindow } from "../src/main/window";

vi.mock("electron", () => ({ dialog: { showMessageBox: vi.fn() } }));
vi.mock("../src/main/system", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../src/main/system")>()),
  fileLogger: () => vi.fn(),
}));

afterEach(() => vi.resetAllMocks());

type DesktopAppWiringInternals = {
  conn: Connection | undefined;
  window: MainWindow;
  loaded: boolean;
  browser: { browsers: { views: () => unknown[] } };
  rendererLifecycle: RendererLifecycleController | undefined;
  createRendererLifecycle(): RendererLifecycleController;
  currentServerReservedPorts(): readonly number[];
  toLifecycleWindowHandle(mainWindow: MainWindow): RendererWindowHandle;
  bindWindowLifecycleEvents(mainWindow: MainWindow): void;
};

function makeDesktopApp(): DesktopAppWiringInternals {
  const instance = new DesktopApp({
    home: "/unused",
    port: null,
    hidden: true,
    fake: true,
    deepLink: null,
  });
  const internals = instance as unknown as DesktopAppWiringInternals;
  internals.browser = { browsers: { views: () => [] } };
  return internals;
}

function makeFakeMainWindow(opts: {
  events: string[];
  throwOnDestroy?: boolean;
  asyncClosed?: boolean;
}): { mainWindow: MainWindow; emitter: EventEmitter; setDestroyed: (value: boolean) => void } {
  const emitter = new EventEmitter();
  let destroyed = false;
  const bw = Object.assign(emitter, {
    isDestroyed: () => destroyed,
    isVisible: () => false,
    isFocused: () => false,
    isMinimized: () => false,
    isMaximized: () => false,
    webContents: {
      isDevToolsOpened: () => false,
    },
    getBounds: () => ({ x: 0, y: 0, width: 1200, height: 800 }),
    getNormalBounds: () => ({ x: 0, y: 0, width: 1200, height: 800 }),
    focus: vi.fn(),
    restore: vi.fn(),
    destroy: () => {
      opts.events.push("destroy");
      if (opts.throwOnDestroy) {
        throw new Error("simulated destroy failure");
      }
      destroyed = true;
      if (opts.asyncClosed) {
        queueMicrotask(() => {
          emitter.emit("closed");
        });
      } else {
        emitter.emit("closed");
      }
    },
  });
  const mainWindow = {
    window: bw,
    zoomFactor: 1,
    serverOrigin: null as string | null,
    isDestroyed: () => destroyed,
    show: vi.fn(),
    flushState: async () => {
      opts.events.push("flush:start");
      await Promise.resolve();
      opts.events.push("flush:done");
    },
  } as unknown as MainWindow;
  return {
    mainWindow,
    emitter,
    setDestroyed: (value: boolean) => {
      destroyed = value;
    },
  };
}

describe("Wave 5 desktop browser egress policy (F-19 & B2)", () => {
  it("blocks metadata, RFC1918 LAN, reserved Desk ports, credentials, dangerous schemes, and DNS/loopback dynamic server port aliases", () => {
    for (const blocked of [
      "http://169.254.169.254/latest/meta-data/",
      "http://0xa9fea9fe/latest/meta-data/",
      "http://metadata.google.internal/computeMetadata/v1/",
      "http://10.0.0.1/",
      "http://172.16.0.1/",
      "http://192.168.1.5/",
      "http://100.64.0.1/",
      "http://[::ffff:169.254.169.254]/",
      "http://[::a9fe:a9fe]/",
      "http://[64:ff9b:1::1]/",
      "http://[2002:0a00:0001::1]/",
      "http://[fec0::1]/",
      "http://[fc00::1]/",
      "http://[fe80::1]/",
      "http://0.0.0.0:4317/",
      "http://[::]:4317/",
      "ws://169.254.169.254/stream",
      "http://service.internal/",
      "http://host.local/",
      "http://box.ts.net/",
      "http://localhost:4310/",
      "http://127.0.0.1:6768/",
      "https://user:secret@example.com/",
      "file:///etc/passwd",
      "javascript:alert(1)",
      "chrome://settings",
    ]) {
      expect(isAllowedBrowserEgressUrl(blocked), blocked).toBe(false);
    }

    for (const allowed of [
      "https://example.com/docs",
      "http://127.0.0.1:5173/",
      "http://localhost:3000/app",
      "http://[::1]:8080/",
      "about:blank",
      "data:text/html,<h1>ok</h1>",
    ]) {
      expect(isAllowedBrowserEgressUrl(allowed), allowed).toBe(true);
    }

    for (const dynamicPortUrl of [
      "http://127.0.0.1:4317/api/health",
      "http://localhost:4317/api/health",
      "ws://127.0.0.1:4317/ws",
      "http://[::1]:4317/",
      "http://[::ffff:127.0.0.1]:4317/",
      "http://127.1:4317/",
      "http://localhost.:4317/",
      "http://localtest.me:4317/",
      "http://127.0.0.1.nip.io:4317/",
    ]) {
      expect(isAllowedBrowserEgressUrl(dynamicPortUrl), `${dynamicPortUrl} without cap`).toBe(true);
      expect(isAllowedBrowserEgressUrl(dynamicPortUrl, [4317]), `${dynamicPortUrl} with 4317`).toBe(
        false,
      );
    }

    expect(isAllowedBrowserEgressUrl("http://0.0.0.0:4317/", [4317])).toBe(false);
    expect(isAllowedBrowserEgressUrl("http://[::]:4317/", [4317])).toBe(false);
    expect(isAllowedBrowserEgressUrl("https://example.com/", [4317])).toBe(true);
    expect(isAllowedBrowserEgressUrl("http://example.com/", [4317])).toBe(true);
  });

  it("extracts reserved ports from DesktopApp.currentServerReservedPorts() only for explicit non-80/443 loopback servers", () => {
    const app = makeDesktopApp();
    expect(app.currentServerReservedPorts()).toEqual([]);

    const setConnUrl = (url: string) => {
      app.conn = { url, token: "t", version: "v", server: null };
    };

    setConnUrl("https://desk.example.com");
    expect(app.currentServerReservedPorts()).toEqual([]);

    setConnUrl("https://desk.example.com:8443");
    expect(app.currentServerReservedPorts()).toEqual([]);

    setConnUrl("http://localhost/");
    expect(app.currentServerReservedPorts()).toEqual([]);

    setConnUrl("http://127.0.0.1:80");
    expect(app.currentServerReservedPorts()).toEqual([]);

    setConnUrl("https://localhost:443");
    expect(app.currentServerReservedPorts()).toEqual([]);

    setConnUrl("http://127.0.0.1:4317");
    expect(app.currentServerReservedPorts()).toEqual([4317]);

    setConnUrl("http://[::1]:5555");
    expect(app.currentServerReservedPorts()).toEqual([5555]);

    setConnUrl("http://localhost.:4319");
    expect(app.currentServerReservedPorts()).toEqual([4319]);

    app.conn = undefined;
    app.window = { serverOrigin: "http://127.0.0.1:4321" } as unknown as MainWindow;
    expect(app.currentServerReservedPorts()).toEqual([4321]);
  });
});

describe("Wave 5 desktop E3+H1 DesktopApp lifecycle wiring (F-20 & B4)", () => {
  it("runs DesktopApp.createRendererLifecycle() flushState/canRecycle/onRecycled and suppresses async closed on intentional recycle", async () => {
    const events: string[] = [];
    const app = makeDesktopApp();
    const { mainWindow } = makeFakeMainWindow({ events, asyncClosed: true });
    app.window = mainWindow;
    app.loaded = false;

    const controller = app.createRendererLifecycle();
    app.rendererLifecycle = controller;
    const externalSpy = vi.spyOn(controller, "onWindowClosedExternally");

    controller.attachWindow(app.toLifecycleWindowHandle(mainWindow));
    app.bindWindowLifecycleEvents(mainWindow);

    controller.onWindowHidden();
    const blocked = await controller.forceRecycleIfHidden();
    expect(blocked).toEqual({ recycled: false, blockedBy: "external_guard_active" });

    app.loaded = true;
    const res = await controller.forceRecycleIfHidden();
    await Promise.resolve();
    await Promise.resolve();

    expect(res.recycled).toBe(true);
    expect(events).toEqual(["flush:start", "flush:done", "destroy"]);
    expect(app.loaded).toBe(false);
    expect(externalSpy).not.toHaveBeenCalled();
    expect(controller.getDiagnostics()).toMatchObject({
      phase: "recycled",
      hasLiveWindow: false,
      recycleCount: 1,
    });
    controller.dispose();
  });

  it("clears DesktopApp recycle marker when destroy() throws so a subsequent external closed still notifies the controller", async () => {
    const events: string[] = [];
    const app = makeDesktopApp();
    const { mainWindow, emitter } = makeFakeMainWindow({ events, throwOnDestroy: true });
    app.window = mainWindow;
    app.loaded = true;

    const controller = app.createRendererLifecycle();
    app.rendererLifecycle = controller;
    const externalSpy = vi.spyOn(controller, "onWindowClosedExternally");

    controller.attachWindow(app.toLifecycleWindowHandle(mainWindow));
    app.bindWindowLifecycleEvents(mainWindow);

    controller.onWindowHidden();
    const res = await controller.forceRecycleIfHidden();
    expect(res).toEqual({ recycled: false, blockedBy: "destroy_failed" });
    expect(externalSpy).not.toHaveBeenCalled();

    emitter.emit("closed");
    expect(externalSpy).toHaveBeenCalledTimes(1);
    expect(controller.getDiagnostics()).toMatchObject({
      phase: "idle_no_window",
      hasLiveWindow: false,
    });
    controller.dispose();
  });

  it("notifies controller on normal external window closed without recycle via DesktopApp.createRendererLifecycle()", () => {
    const events: string[] = [];
    const app = makeDesktopApp();
    const { mainWindow, emitter } = makeFakeMainWindow({ events });
    app.window = mainWindow;
    app.loaded = true;

    const controller = app.createRendererLifecycle();
    app.rendererLifecycle = controller;
    const externalSpy = vi.spyOn(controller, "onWindowClosedExternally");

    controller.attachWindow(app.toLifecycleWindowHandle(mainWindow));
    app.bindWindowLifecycleEvents(mainWindow);

    emitter.emit("closed");
    expect(externalSpy).toHaveBeenCalledTimes(1);
    expect(controller.getDiagnostics()).toMatchObject({
      phase: "idle_no_window",
      hasLiveWindow: false,
    });
    controller.dispose();
  });

  it("keeps window handles intact when flushState() propagates atomic write failure (F-20)", async () => {
    const events: string[] = [];
    const app = makeDesktopApp();
    const { mainWindow } = makeFakeMainWindow({ events });
    (mainWindow as unknown as { flushState: () => Promise<void> }).flushState = async () => {
      events.push("flush:fail");
      throw new Error("disk full during rename");
    };
    app.window = mainWindow;
    app.loaded = true;

    const controller = app.createRendererLifecycle();
    app.rendererLifecycle = controller;
    controller.attachWindow(app.toLifecycleWindowHandle(mainWindow));
    app.bindWindowLifecycleEvents(mainWindow);

    controller.onWindowHidden();
    const res = await controller.forceRecycleIfHidden();
    expect(res).toEqual({ recycled: false, blockedBy: "flush_failed" });
    expect(events).toEqual(["flush:fail"]);
    expect(controller.getDiagnostics()).toMatchObject({
      phase: "hidden_armed",
      hasLiveWindow: true,
      recycleCount: 0,
    });
    controller.dispose();
  });

  it("isolates depth-0 dotless agent-flow directories and files in Linux bwrap specs (M-13)", () => {
    const fakeBin = Buffer.from("fake-linux-bin", "utf8");
    const sha256 = createHash("sha256").update(fakeBin).digest("hex");
    const makeSpec = (agentFlowKind: "dir" | "file") =>
      buildBwrapCommand({
        platform: "linux",
        botId: "bot-m13",
        workspacesRoot: "/var/lib/bots",
        workspaceDir: "/var/lib/bots/bot-m13",
        proxyPort: 18443,
        proxyUnixSocketPath: "/run/afdesk/proxy.sock",
        executable: { path: "/usr/bin/node", realpath: "/usr/bin/node", sha256 },
        args: ["--version"],
        fsOps: {
          realpathSync: (p) => p,
          readFileSync: () => fakeBin,
          existsSync: () => true,
          readdirSync: (dir) =>
            dir === "/var/lib/bots/bot-m13"
              ? [
                  {
                    name: "agent-flow",
                    isDirectory: () => agentFlowKind === "dir",
                    isSymbolicLink: () => false,
                  },
                ]
              : [],
        },
      });

    const dirSpec = makeSpec("dir");
    const dirIdx = dirSpec.args.indexOf("/var/lib/bots/bot-m13/agent-flow");
    expect(dirIdx).toBeGreaterThan(0);
    expect(dirSpec.args[dirIdx - 1]).toBe("--tmpfs");

    const fileSpec = makeSpec("file");
    const fileIdx = fileSpec.args.indexOf("/var/lib/bots/bot-m13/agent-flow");
    expect(fileIdx).toBeGreaterThan(1);
    expect(fileSpec.args[fileIdx - 2]).toBe("--ro-bind");
    expect(fileSpec.args[fileIdx - 1]).toBe("/dev/null");
  });
});

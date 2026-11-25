import { EventEmitter } from "node:events";
import { join } from "node:path";
import { AmbientStatusSchema as ContractsAmbientStatusSchema } from "@codeden/contracts/bots";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  AMBIENT_IPC_CHANNELS,
  type AmbientStatus,
  AmbientStatusSchema,
  createAmbientEstopDispatcher,
  createElectronShortcutRegistrar,
  DEFAULT_GLOBAL_ESTOP_ACCELERATOR,
  FOCUSED_ESTOP_ACCELERATOR,
  type ShortcutRegistrar,
} from "../src/main/ambient/ambient-controller";
import {
  type BotPartitionConfig,
  buildBotPartitionConfig,
  isBotPartitionName,
  JailProfileError,
  validateBotPartitionConfig,
} from "../src/main/bot-computer/jail-profile";
import {
  applyBotPartitionJail,
  type BotDownloadItemLike,
  type BotPartitionSessionLike,
  type BotWebContentsLike,
  botSessionPartition,
  enforceBotWebContentsJail,
  getBotPartitionConfigForSession,
  isBotPartitionSession,
} from "../src/main/browser/partition";
import { DesktopApp } from "../src/main/desktop-app";
import { registerBridge } from "../src/main/ipc";
import type { MainWindow } from "../src/main/window";

const { ipcOnHandlers, ipcHandleHandlers, appEmitter, mockGlobalShortcut } = vi.hoisted(() => {
  const onHandlers = new Map<string, (...args: unknown[]) => void>();
  const handleHandlers = new Map<string, (...args: unknown[]) => unknown>();
  const emitter = {
    listeners: new Map<string, Array<(...args: unknown[]) => void>>(),
    on(event: string, fn: (...args: unknown[]) => void) {
      const list = this.listeners.get(event) ?? [];
      list.push(fn);
      this.listeners.set(event, list);
    },
    emit(event: string, ...args: unknown[]) {
      for (const fn of this.listeners.get(event) ?? []) {
        fn(...args);
      }
    },
    clear() {
      this.listeners.clear();
    },
  };
  const shortcutRegistry = new Map<string, () => void>();
  const globalShortcut = {
    register: vi.fn((acc: string, fn: () => void) => {
      shortcutRegistry.set(acc, fn);
      return true;
    }),
    unregister: vi.fn((acc: string) => {
      shortcutRegistry.delete(acc);
    }),
    isRegistered: vi.fn((acc: string) => shortcutRegistry.has(acc)),
    trigger(acc: string) {
      const fn = shortcutRegistry.get(acc);
      if (!fn) return false;
      fn();
      return true;
    },
    reset() {
      shortcutRegistry.clear();
      this.register.mockClear();
      this.unregister.mockClear();
      this.isRegistered.mockClear();
    },
  };
  return {
    ipcOnHandlers: onHandlers,
    ipcHandleHandlers: handleHandlers,
    appEmitter: emitter,
    mockGlobalShortcut: globalShortcut,
  };
});

vi.mock("electron", () => ({
  app: {
    on: (event: string, fn: (...args: unknown[]) => void) => appEmitter.on(event, fn),
    getVersion: () => "0.7.9",
    isPackaged: false,
    quit: vi.fn(),
  },
  dialog: { showMessageBox: vi.fn(), showOpenDialog: vi.fn() },
  globalShortcut: mockGlobalShortcut,
  ipcMain: {
    on: (channel: string, fn: (...args: unknown[]) => void) => {
      ipcOnHandlers.set(channel, fn);
    },
    handle: (channel: string, fn: (...args: unknown[]) => unknown) => {
      ipcHandleHandlers.set(channel, fn);
    },
  },
  BrowserWindow: { fromWebContents: vi.fn(() => null) },
  Notification: { isSupported: () => false },
  shell: { openExternal: vi.fn(), showItemInFolder: vi.fn() },
  session: { fromPartition: vi.fn() },
}));

vi.mock("../src/main/system", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../src/main/system")>()),
  fileLogger: () => vi.fn(),
}));

afterEach(() => {
  ipcOnHandlers.clear();
  ipcHandleHandlers.clear();
  appEmitter.clear();
  mockGlobalShortcut.reset();
  vi.restoreAllMocks();
});

function createFakeBotSession() {
  const proxyCalls: Array<{ mode?: string; proxyRules?: string; proxyBypassRules?: string }> = [];
  let closedConnections = 0;
  let userAgent = "Mozilla/5.0 AgentFlow-Desk/0.7.9 Electron/45.2.3 Chrome/135.0.0.0";
  let downloadPath: string | null = null;
  let permRequestHandler:
    | ((wc: unknown, permission: string, callback: (granted: boolean) => void) => void)
    | null = null;
  let permCheckHandler: ((wc: unknown, permission: string) => boolean) | null = null;
  let devicePermHandler: ((details: unknown) => boolean) | null = null;
  let displayMediaHandler: ((request: unknown, callback: (streams: null) => void) => void) | null =
    null;
  let beforeRequestHandler:
    | ((details: { url: string }, callback: (response: { cancel?: boolean }) => void) => void)
    | null = null;
  const downloadListeners: Array<(event: unknown, item: BotDownloadItemLike) => void> = [];

  const session: BotPartitionSessionLike = {
    getUserAgent: () => userAgent,
    setUserAgent: (ua) => {
      userAgent = ua;
    },
    setProxy: async (cfg) => {
      proxyCalls.push(cfg);
    },
    closeAllConnections: async () => {
      closedConnections += 1;
    },
    setPermissionRequestHandler: (handler) => {
      permRequestHandler = handler;
    },
    setPermissionCheckHandler: (handler) => {
      permCheckHandler = handler;
    },
    setDevicePermissionHandler: (handler) => {
      devicePermHandler = handler;
    },
    setDisplayMediaRequestHandler: (handler) => {
      displayMediaHandler = handler;
    },
    setDownloadPath: (path) => {
      downloadPath = path;
    },
    webRequest: {
      onBeforeRequest: (listener) => {
        beforeRequestHandler = listener;
      },
    },
    on: (_event, listener) => {
      downloadListeners.push(listener);
    },
  };

  return {
    session,
    proxyCalls,
    get closedConnections() {
      return closedConnections;
    },
    get userAgent() {
      return userAgent;
    },
    get downloadPath() {
      return downloadPath;
    },
    get permRequestHandler() {
      return permRequestHandler;
    },
    get permCheckHandler() {
      return permCheckHandler;
    },
    get devicePermHandler() {
      return devicePermHandler;
    },
    get displayMediaHandler() {
      return displayMediaHandler;
    },
    get beforeRequestHandler() {
      return beforeRequestHandler;
    },
    downloadListeners,
  };
}

function createFakeWebContents(session: object) {
  const emitter = new EventEmitter();
  let webrtcPolicy: string | null = null;
  let windowOpenHandler: ((details: { url: string }) => { action: "deny" }) | null = null;
  const contents: BotWebContentsLike = {
    session,
    setWebRTCIPHandlingPolicy: (policy) => {
      webrtcPolicy = policy;
    },
    on: (event, listener) => emitter.on(event, listener),
    setWindowOpenHandler: (handler) => {
      windowOpenHandler = handler;
    },
  };
  return {
    contents,
    emitter,
    get webrtcPolicy() {
      return webrtcPolicy;
    },
    get windowOpenHandler() {
      return windowOpenHandler;
    },
  };
}

describe("F-16 AmbientStatusSchema single source of truth & Electron shortcuts/IPC wiring", () => {
  it("re-exports AmbientStatusSchema directly from @codeden/contracts/bots", () => {
    expect(AmbientStatusSchema).toBe(ContractsAmbientStatusSchema);
  });

  it("wraps Electron globalShortcut safely and dispatches E-Stop to /api/bots/estop without touching af", async () => {
    const throwingRegistrar: ShortcutRegistrar = {
      register: () => {
        throw new Error("os denied");
      },
      unregister: () => {
        throw new Error("os denied");
      },
      isRegistered: () => {
        throw new Error("os denied");
      },
    };
    const wrapped = createElectronShortcutRegistrar(throwingRegistrar);
    expect(wrapped?.register("Control+.", () => undefined)).toBe(false);
    expect(() => wrapped?.unregister("Control+.")).not.toThrow();
    expect(wrapped?.isRegistered?.("Control+.")).toBe(false);
    expect(createElectronShortcutRegistrar(undefined)).toBeUndefined();

    const calls: Array<{ url: string; init: RequestInit | undefined }> = [];
    const logs: string[] = [];
    const dispatch = createAmbientEstopDispatcher({
      getServer: () => ({ url: "http://127.0.0.1:4317", token: "secret-desktop-token" }),
      fetchImpl: (async (input: string | URL | Request, init?: RequestInit) => {
        calls.push({ url: String(input), init });
        return new Response(JSON.stringify({ estop: true }), { status: 200 });
      }) as typeof fetch,
      log: (msg) => logs.push(msg),
    });

    const ok = await dispatch({ source: "global_shortcut", triggeredAtMs: 1234 });
    expect(ok).toBe(true);
    expect(calls).toHaveLength(1);
    expect(calls[0]?.url).toBe("http://127.0.0.1:4317/api/bots/estop");
    expect(calls[0]?.init?.method).toBe("POST");
    expect(JSON.parse(String(calls[0]?.init?.body))).toEqual({
      active: true,
      reason: "desktop:global_shortcut",
    });
    expect(logs.join("\n")).not.toContain("secret-desktop-token");
  });

  it("wires DesktopApp ambient shortcuts on focus/blur/hide/quit and forwards AmbientStatus updates", () => {
    const desktop = new DesktopApp({
      home: "/tmp/afdesk-ambient-test",
      port: null,
      hidden: true,
      fake: true,
      deepLink: null,
    });
    const internals = desktop as unknown as {
      window: MainWindow;
      loaded: boolean;
      ambientController: ReturnType<typeof createController>;
      lastAmbientPayload: string | null;
      createAmbientController(shortcuts?: ShortcutRegistrar): {
        pushStatus(status: AmbientStatus): void;
        getLatestStatus(): AmbientStatus | null;
        stats(): {
          focused: boolean;
          focusedShortcutActive: boolean;
          globalShortcutActive: boolean;
          estopCount: number;
          disposed: boolean;
        };
        jumpToCard(cardId: string): void;
        dispose(): void;
      };
      bindWindowLifecycleEvents(mainWindow: MainWindow): void;
      navigate(path: string): void;
    };
    const createController = internals.createAmbientController.bind(desktop);

    const sentIpc: Array<{ channel: string; payload: unknown }> = [];
    const bwEmitter = new EventEmitter();
    const fakeWindow = {
      window: Object.assign(bwEmitter, {
        isDestroyed: () => false,
        webContents: {
          send: (channel: string, payload: unknown) => sentIpc.push({ channel, payload }),
        },
      }),
      isDestroyed: () => false,
    } as unknown as MainWindow;

    internals.window = fakeWindow;
    internals.loaded = true;
    const controller = internals.createAmbientController();
    internals.ambientController = controller;
    internals.bindWindowLifecycleEvents(fakeWindow);

    expect(mockGlobalShortcut.isRegistered(DEFAULT_GLOBAL_ESTOP_ACCELERATOR)).toBe(true);
    expect(mockGlobalShortcut.isRegistered(FOCUSED_ESTOP_ACCELERATOR)).toBe(false);

    bwEmitter.emit("focus");
    expect(controller.stats().focused).toBe(true);
    expect(mockGlobalShortcut.isRegistered(FOCUSED_ESTOP_ACCELERATOR)).toBe(true);

    expect(mockGlobalShortcut.trigger(FOCUSED_ESTOP_ACCELERATOR)).toBe(true);
    expect(controller.stats().estopCount).toBe(1);
    expect(controller.getLatestStatus()?.estop).toBe(true);
    expect(sentIpc.at(-1)).toEqual({
      channel: AMBIENT_IPC_CHANNELS.statusUpdated,
      payload: controller.getLatestStatus(),
    });
    expect(internals.lastAmbientPayload).not.toBeNull();

    bwEmitter.emit("blur");
    expect(controller.stats().focused).toBe(false);
    expect(mockGlobalShortcut.isRegistered(FOCUSED_ESTOP_ACCELERATOR)).toBe(false);
    expect(mockGlobalShortcut.isRegistered(DEFAULT_GLOBAL_ESTOP_ACCELERATOR)).toBe(true);

    bwEmitter.emit("focus");
    expect(mockGlobalShortcut.isRegistered(FOCUSED_ESTOP_ACCELERATOR)).toBe(true);
    bwEmitter.emit("hide");
    expect(mockGlobalShortcut.isRegistered(FOCUSED_ESTOP_ACCELERATOR)).toBe(false);

    const navigated: string[] = [];
    internals.navigate = (path: string) => navigated.push(path);
    controller.jumpToCard("card-42");
    expect(navigated).toEqual(["/bots?card=card-42"]);

    controller.dispose();
    expect(mockGlobalShortcut.isRegistered(DEFAULT_GLOBAL_ESTOP_ACCELERATOR)).toBe(false);
    expect(mockGlobalShortcut.isRegistered(FOCUSED_ESTOP_ACCELERATOR)).toBe(false);
  });

  it("enforces origin trust and strict schema validation on AmbientStatus IPC channels", async () => {
    const pushed: AmbientStatus[] = [];
    const jumps: string[] = [];
    const estops: string[] = [];
    let currentStatus: AmbientStatus | null = null;

    registerBridge({
      info: () => ({
        version: "0.7.9",
        platform: "darwin",
        packaged: false,
        ownsServer: true,
        launchAtLoginSupported: true,
      }),
      origin: () => "http://127.0.0.1:4317",
      window: () => null,
      showWindow: vi.fn(),
      setBadge: vi.fn(),
      icon: "/icon.png",
      log: vi.fn(),
      browser: {
        show: vi.fn(),
        hide: vi.fn(),
        capture: vi.fn(async () => null),
        inspect: vi.fn(),
      },
      ambient: {
        pushStatus: (s) => {
          currentStatus = s;
          pushed.push(s);
        },
        getStatus: () => currentStatus,
        getStats: () => ({
          pushCount: pushed.length,
          flushedCount: pushed.length,
          coalescedCount: 0,
          jumpCount: jumps.length,
          estopCount: estops.length,
          focused: true,
          focusedShortcutActive: true,
          globalShortcutActive: true,
          shortcutRegistrationWarning: null,
          disposed: false,
        }),
        triggerEstop: (source = "api") => {
          estops.push(source);
          currentStatus = {
            working: [],
            pendingApprovals: 0,
            openTakeovers: 0,
            needsYou: 0,
            estop: true,
          };
        },
        jumpToCard: (cardId) => jumps.push(cardId),
      },
    });

    const trustedEvent = { senderFrame: { url: "http://127.0.0.1:4317/bots" } };
    const evilEvent = { senderFrame: { url: "https://evil.example/phish" } };

    const validStatus: AmbientStatus = {
      working: [{ botId: "bot-1", name: "Research", verb: "browsing" }],
      pendingApprovals: 2,
      openTakeovers: 0,
      needsYou: 2,
      estop: false,
    };

    const onPush = ipcOnHandlers.get(AMBIENT_IPC_CHANNELS.statusPush);
    const onJump = ipcOnHandlers.get(AMBIENT_IPC_CHANNELS.jumpToCard);
    const handleGet = ipcHandleHandlers.get(AMBIENT_IPC_CHANNELS.statusGet);
    const handleStats = ipcHandleHandlers.get(AMBIENT_IPC_CHANNELS.statsGet);
    const handleEstop = ipcHandleHandlers.get(AMBIENT_IPC_CHANNELS.estopTrigger);

    onPush?.(evilEvent, validStatus);
    expect(pushed).toHaveLength(0);
    expect(handleGet?.(evilEvent)).toBeNull();
    expect(handleStats?.(evilEvent)).toBeNull();
    expect(handleEstop?.(evilEvent, "api")).toBeNull();
    onJump?.(evilEvent, "card-1");
    expect(jumps).toHaveLength(0);

    onPush?.(trustedEvent, { ...validStatus, extraForbidden: true });
    expect(pushed).toHaveLength(0);

    onPush?.(trustedEvent, validStatus);
    expect(pushed).toEqual([validStatus]);
    expect(handleGet?.(trustedEvent)).toEqual(validStatus);
    expect(handleStats?.(trustedEvent)).toMatchObject({ pushCount: 1, globalShortcutActive: true });

    onJump?.(trustedEvent, "../escape");
    expect(jumps).toEqual([]);
    onJump?.(trustedEvent, "card_valid.1");
    expect(jumps).toEqual(["card_valid.1"]);

    const afterEstop = handleEstop?.(trustedEvent, "tray_menu") as AmbientStatus;
    expect(estops).toEqual(["tray_menu"]);
    expect(afterEstop.estop).toBe(true);
  });
});

describe("A-5 / F-19 persist:bot-<id> browser partition jail", () => {
  it("binds proxyBypassRules <-loopback>, denyAllPermissions, egress filter, confined downloads, and WebRTC UDP block to Electron session and WebContents", async () => {
    const fake = createFakeBotSession();
    const logs: string[] = [];
    const openedPartitions: string[] = [];

    const result = await botSessionPartition({
      botId: "ops_bot_1",
      workspaceDir: "/tmp/af-bots/ops_bot_1",
      workspacesRoot: "/tmp/af-bots",
      proxyPort: 19443,
      reservedPorts: () => [4317],
      log: (msg) => logs.push(msg),
      fromPartition: (name) => {
        openedPartitions.push(name);
        return fake.session;
      },
    });

    expect(openedPartitions).toEqual(["persist:bot-ops_bot_1"]);
    expect(result.config.partition).toBe("persist:bot-ops_bot_1");
    expect(isBotPartitionName(result.config.partition)).toBe(true);
    expect(isBotPartitionSession(fake.session)).toBe(true);
    expect(getBotPartitionConfigForSession(fake.session)).toEqual(result.config);

    expect(fake.proxyCalls).toEqual([
      {
        mode: "fixed_servers",
        proxyRules: "127.0.0.1:19443",
        proxyBypassRules: "<-loopback>",
      },
    ]);
    expect(fake.closedConnections).toBe(1);
    expect(fake.downloadPath).toBe(join("/tmp/af-bots/ops_bot_1", "_downloads"));
    expect(fake.userAgent).not.toContain("Electron/");
    expect(fake.userAgent).not.toContain("AgentFlow-Desk/");

    const permissionResults: boolean[] = [];
    for (const perm of [
      "clipboard-sanitized-write",
      "media",
      "geolocation",
      "notifications",
      "display-capture",
      "openExternal",
    ]) {
      fake.permRequestHandler?.({}, perm, (granted) => permissionResults.push(granted));
      expect(fake.permCheckHandler?.({}, perm)).toBe(false);
    }
    expect(permissionResults).toEqual([false, false, false, false, false, false]);
    expect(fake.devicePermHandler?.({})).toBe(false);

    let mediaStreams: unknown = "unset";
    fake.displayMediaHandler?.({}, (streams) => {
      mediaStreams = streams;
    });
    expect(mediaStreams).toBeNull();

    const checkEgress = (url: string): boolean => {
      let cancelled = false;
      fake.beforeRequestHandler?.({ url }, (resp) => {
        cancelled = resp.cancel === true;
      });
      return !cancelled;
    };
    expect(checkEgress("https://example.com/page")).toBe(true);
    expect(checkEgress("http://169.254.169.254/latest/meta-data/")).toBe(false);
    expect(checkEgress("http://10.0.0.1/internal")).toBe(false);
    expect(checkEgress("http://127.0.0.1:4317/api/bots")).toBe(false);
    expect(checkEgress("http://metadata.google.internal/")).toBe(false);
    expect(checkEgress("stun:stun.l.google.com:19302")).toBe(false);
    expect(checkEgress("turn:turn.example.com:3478")).toBe(false);
    expect(checkEgress("file:///etc/passwd")).toBe(false);

    let savedPath = "";
    fake.downloadListeners[0]?.(
      {},
      {
        getFilename: () => "../../evil.pdf",
        getURL: () => "https://example.com/report.pdf?token=secret",
        setSavePath: (p) => {
          savedPath = p;
        },
      },
    );
    expect(savedPath).toBe(join("/tmp/af-bots/ops_bot_1", "_downloads", "evil.pdf"));
    expect(logs.join("\n")).not.toContain("token=secret");

    const botWc = createFakeWebContents(fake.session);
    const enforced = enforceBotWebContentsJail(botWc.contents, {
      reservedPorts: () => [4317],
      log: (msg) => logs.push(msg),
    });
    expect(enforced).toBe(true);
    expect(botWc.webrtcPolicy).toBe("disable_non_proxied_udp");

    let webviewPrevented = false;
    botWc.emitter.emit("will-attach-webview", {
      preventDefault: () => {
        webviewPrevented = true;
      },
    });
    expect(webviewPrevented).toBe(true);

    let blockedNav = false;
    botWc.emitter.emit(
      "will-navigate",
      {
        preventDefault: () => {
          blockedNav = true;
        },
      },
      "http://169.254.169.254/latest/meta-data/",
    );
    expect(blockedNav).toBe(true);
    expect(botWc.windowOpenHandler?.({ url: "https://example.com/popup" })).toEqual({
      action: "deny",
    });

    const normalWc = createFakeWebContents({});
    expect(
      enforceBotWebContentsJail(normalWc.contents, {
        log: vi.fn(),
      }),
    ).toBe(false);
    expect(normalWc.webrtcPolicy).toBeNull();
  });

  it("enforces WebRTC jail automatically on Electron app web-contents-created for bot partitions", async () => {
    const fake = createFakeBotSession();
    await botSessionPartition({
      botId: "auto_wc_bot",
      workspaceDir: "/tmp/af-bots/auto_wc_bot",
      proxyPort: 19555,
      log: vi.fn(),
      fromPartition: () => fake.session,
    });

    const desktop = new DesktopApp({
      home: "/tmp/afdesk-jail-hook",
      port: null,
      hidden: true,
      fake: true,
      deepLink: null,
    });
    const internals = desktop as unknown as { bindWebContentsJail(): void };
    internals.bindWebContentsJail();

    const botWc = createFakeWebContents(fake.session);
    appEmitter.emit("web-contents-created", {}, botWc.contents);
    expect(botWc.webrtcPolicy).toBe("disable_non_proxied_udp");
  });

  it("guard-off falsifier: rejects weakened BotPartitionConfig before applying to Electron session", async () => {
    const valid = buildBotPartitionConfig("guard_bot", "/tmp/af-bots/guard_bot", 19001);
    expect(() => validateBotPartitionConfig(valid)).not.toThrow();

    const badConfigs: BotPartitionConfig[] = [
      { ...valid, partition: "codeden-browser:not-bot" },
      { ...valid, proxyBypassRules: "<local>" },
      { ...valid, proxyBypassRules: "" },
      { ...valid, proxyRules: "192.168.1.10:8080" },
      { ...valid, denyAllPermissions: false as unknown as true },
      {
        ...valid,
        webrtcIPHandlingPolicy: "default" as unknown as "disable_non_proxied_udp",
      },
      {
        ...valid,
        webPreferences: { ...valid.webPreferences, webSecurity: false as unknown as true },
      },
      {
        ...valid,
        webPreferences: { ...valid.webPreferences, nodeIntegration: true as unknown as false },
      },
      {
        ...valid,
        webPreferences: { ...valid.webPreferences, sandbox: false as unknown as true },
      },
    ];

    const fake = createFakeBotSession();
    for (const bad of badConfigs) {
      expect(() => validateBotPartitionConfig(bad)).toThrow(JailProfileError);
      await expect(applyBotPartitionJail(fake.session, bad, { log: vi.fn() })).rejects.toThrow(
        JailProfileError,
      );
    }
    expect(fake.proxyCalls).toHaveLength(0);
  });
});

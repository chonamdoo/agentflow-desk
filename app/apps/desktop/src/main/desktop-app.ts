import { lstat, readFile, realpath } from "node:fs/promises";
import { join, resolve, sep } from "node:path";
import {
  type DesktopFirstRunAfNotice,
  type DesktopInfo,
  type DesktopRemoteDisconnect,
  type DesktopUpdateCommand,
  deepLinkPath,
  parseDeepLink,
} from "@codeden/contracts";
import { DEFAULT_AFDESK_FLAGS } from "@codeden/server/afdesk-flags";
import {
  app,
  dialog,
  globalShortcut,
  Menu,
  Notification,
  type Session,
  safeStorage,
  session,
  shell,
  type WebContents,
  webContents,
} from "electron";
import { z } from "zod";
import { DESKTOP_HOMEPAGE } from "../shared/app-identity.mjs";
import { CHANNELS } from "../shared/channels";
import { ActivityMonitor, type ServerStatus } from "./activity";
import {
  AMBIENT_IPC_CHANNELS,
  type AmbientControllerStats,
  AmbientStatusController,
  createAmbientEstopDispatcher,
  createElectronShortcutRegistrar,
  type EstopTriggerEvent,
  type ShortcutRegistrar,
} from "./ambient/ambient-controller";
import type { LaunchArgs } from "./args";
import { AppBadge } from "./badge";
import {
  buildStaticVaultAad,
  createElectronMainOpaqueFillExecutor,
  createSafeStorageVaultKeyUnwrapper,
  createViewTargetCdpSender,
  ElectronCdpOpaqueFillError,
  type MainSealedVaultEnvelope,
} from "./bot-computer/cdp-opaque-fill";
import { BOT_PARTITION_PREFIX } from "./bot-computer/jail-profile";
import { NativeBrowserFeature } from "./browser/feature";
import {
  type BotSessionPartitionResult,
  type BotWebContentsLike,
  botSessionPartition,
  enforceBotWebContentsJail,
  getBotPartitionConfigForSession,
} from "./browser/partition";
import { ViewTarget } from "./browser/view-target";
import { type Connection, connect, launchUrl } from "./connection";
import { Diagnostics } from "./diagnostics";
import { exportDiagnostics } from "./diagnostics-menu";
import { armQuitWatchdog, forceExit } from "./exit";
import { ensureBundledAfInstalled } from "./first-run";
import { type OpaqueFillIpcRequest, type OpaqueFillIpcResponse, registerBridge } from "./ipc";
import { appMenuTemplate } from "./menu";
import { QUIT_SERVER_WAIT_MS, runningWorkersQuitNotice, stopServersWithLimit } from "./quit-policy";
import { loadAfterReady, waitForServer } from "./recovery";
import {
  attachRemoteServer,
  createEphemeralRemotePartition,
  type RemoteAttachConfig,
  type RemoteAttachSessionLike,
  type RemoteDisconnectInfo,
  readRemoteAttachSettings,
} from "./remote-attach";
import { RendererLifecycleController, type RendererWindowHandle } from "./renderer-lifecycle";
import { homeFiles, mayReconnect, serverHealthy } from "./server-plan";
import type { ServerProcess } from "./server-process";
import {
  applyLaunchAtLogin,
  fileLogger,
  KeepAwake,
  launchAtLoginSupported,
  macSigned,
  openedAtLogin,
} from "./system";
import { AppTray } from "./tray";
import { trayView } from "./tray-view";
import { UpdateController } from "./updates/controller";
import { quitAction, standaloneAction, updateSupport } from "./updates/policy";
import { loadUpdater, waitForRunnerExit } from "./updates/updater";
import { MainWindow } from "./window";
import { windowShot } from "./window-shot";

const DOCS_URL = `${DESKTOP_HOMEPAGE}/blob/main/docs/desktop.md`;
const SAFE_VAULT_ID_RE = /^[a-zA-Z0-9._-]{1,128}$/;
const SealedVaultEnvelopeSchema = z
  .object({
    v: z.literal(1),
    alg: z.literal("aes-256-gcm"),
    kdf: z.literal("hkdf-sha256"),
    salt: z.string().min(1),
    iv: z.string().min(1),
    tag: z.string().min(1),
    ciphertext: z.string(),
  })
  .strict();
/** Longest a quit may take (browser hand-off 15 s + server stop up to 30 s) before it's forced. */
const QUIT_LIMIT_MS = 45_000;

type QuitInitiator =
  | "menu"
  | "tray"
  | "window"
  | "server-stop"
  | "server-crash"
  | "startup"
  | "system";

/**
 * The desktop app (§17): one window on the server's UI, a tray with live counts, the app
 * badge, keep-awake, native notifications and folder picking, `agentflow-desk://` links and updates
 * from GitHub Releases. It starts the server (or attaches to a running one for the same home)
 * and leaves the runner running when it quits, as `codeden` does.
 */
export class DesktopApp {
  private readonly log: (message: string) => void;
  private readonly dist = import.meta.dirname;
  private window!: MainWindow;
  private rendererLifecycle: RendererLifecycleController | undefined;
  private ambientController: AmbientStatusController | undefined;
  private lastAmbientPayload: string | null = null;
  private webContentsCreatedBound = false;
  private readonly botWebContents = new Map<string, Set<WebContents>>();
  private readonly botViewTargets = new WeakMap<WebContents, ViewTarget>();
  private readonly dispatchAmbientEstop: (event: EstopTriggerEvent) => Promise<boolean>;
  private readonly recycledWindows = new WeakSet<MainWindow>();
  private tray!: AppTray;
  private badge!: AppBadge;
  private readonly keepAwake = new KeepAwake();
  private updates!: UpdateController;
  private browser!: NativeBrowserFeature;
  private monitor: ActivityMonitor | undefined;
  private conn: Connection | undefined;
  private startingServer: ServerProcess | null = null;
  private connectAbort: AbortController | null = null;
  private status: ServerStatus = { connected: false, activity: null, settings: null };
  private pendingPath: string | null = null;
  private firstRunAf: DesktopFirstRunAfNotice | null = null;
  private loaded = false;
  private quitting = false;
  private quitInitiator: QuitInitiator = "system";
  private readonly diagnostics: Diagnostics;
  private uiLoad: Connection | undefined;
  private connecting = false;
  private quitReady = false;
  private standaloneTimer: NodeJS.Timeout | undefined;
  private remoteConfig: RemoteAttachConfig | null = null;
  private remoteSession: Session | null = null;
  private lastRemoteDisconnect: RemoteDisconnectInfo | null = null;

  /** True once a quit has started (startup errors after that are part of quitting). */
  get isQuitting(): boolean {
    return this.quitting;
  }
  private notifiedUpdate: string | null = null;

  constructor(private readonly args: LaunchArgs) {
    const { logs } = homeFiles(args.home);
    this.log = fileLogger(join(logs, "desktop.log"));
    this.diagnostics = new Diagnostics(join(logs, "desktop-diagnostics.json"));
    this.dispatchAmbientEstop = createAmbientEstopDispatcher({
      getServer: () => (this.conn ? { url: this.conn.url, token: this.conn.token } : null),
      log: this.log,
    });
    if (args.deepLink) this.pendingPath = this.pathFor(args.deepLink);
  }

  private asset(name: string): string {
    return join(this.dist, "assets", name);
  }

  async start(): Promise<void> {
    this.log(`app: AgentFlow ${app.getVersion()} starting (home ${this.args.home})`);
    const unsupported = DEFAULT_AFDESK_FLAGS.selfUpdate
      ? updateSupport({
          packaged: app.isPackaged,
          platform: process.platform,
          macSigned: await macSigned(join(app.getAppPath(), "..", "..", "..")),
        })
      : "Self-update is disabled";
    this.updates = new UpdateController({
      current: app.getVersion(),
      unsupported,
      enabled: DEFAULT_AFDESK_FLAGS.selfUpdate,
      updater: () => loadUpdater(this.log),
      beforeInstall: () => this.prepareInstall(),
      log: this.log,
    });
    this.updates.onChange((state) => {
      this.conn?.server?.send({ type: "update.state", state });
      this.refresh();
      this.notifyUpdate();
    });

    app.on("child-process-gone", (_event, details) => {
      this.log(
        `app: ${details.type} child exited (code ${details.exitCode}, reason ${details.reason})`,
      );
      this.diagnostics.record({
        kind: "child-exit",
        reason: details.reason,
        code: details.exitCode,
      });
    });
    Menu.setApplicationMenu(Menu.buildFromTemplate(this.menu()));
    this.tray = new AppTray(
      this.asset(process.platform === "darwin" ? "trayTemplate.png" : "tray.png"),
      {
        open: () => this.show(),
        openInbox: () => this.navigate("/inbox"),
        update: (command) => void this.runUpdate(command),
        quit: () => this.quit("tray"),
      },
    );
    this.remoteConfig = await this.resolveRemoteConfig();
    if (this.remoteConfig) {
      this.remoteSession = this.createEphemeralElectronSession(createEphemeralRemotePartition());
    }
    this.bindWebContentsJail();
    this.ambientController = this.createAmbientController();
    this.rendererLifecycle = this.createRendererLifecycle();
    this.window = this.createMainWindow(!this.args.hidden && !openedAtLogin());
    this.rendererLifecycle.attachWindow(this.toLifecycleWindowHandle(this.window));
    this.bindWindowLifecycleEvents(this.window);
    const liveBrowserWindow = () =>
      this.window && !this.window.isDestroyed() ? this.window.window : null;
    this.badge = new AppBadge(liveBrowserWindow, this.asset("badge.png"));
    this.browser = new NativeBrowserFeature({
      window: liveBrowserWindow,
      reservedPorts: () => this.currentServerReservedPorts(),
      log: this.log,
    });
    registerBridge({
      info: () => this.info(),
      origin: () => this.window?.serverOrigin ?? null,
      window: () => liveBrowserWindow() ?? this.window.window,
      showWindow: () => this.show(),
      setBadge: (count) => this.badge.set(count),
      icon: this.asset("icon.png"),
      log: this.log,
      isRemote: () => this.isRemoteMode(),
      browser: this.browser.browsers,
      ambient: {
        pushStatus: (status) => this.ambientController?.pushStatus(status),
        getStatus: () => this.ambientController?.getLatestStatus() ?? null,
        getStats: () => this.ambientStats(),
        triggerEstop: (source = "api") => this.ambientController?.triggerEstop(source),
        jumpToCard: (cardId) => this.ambientController?.jumpToCard(cardId),
      },
      opaqueFill: {
        execute: (request) => this.executeBotOpaqueFill(request),
      },
    });
    this.exposeForTests();
    if (!this.isRemoteMode()) {
      await this.installBundledAf();
    }
    await this.open();
  }

  private async installBundledAf(): Promise<void> {
    try {
      const result = await ensureBundledAfInstalled({
        isPackaged: app.isPackaged,
        resourcesPath: process.resourcesPath,
        log: this.log,
      });
      if (result) {
        if (!process.env.AGENT_FLOW_STATE_ROOT) {
          process.env.AGENT_FLOW_STATE_ROOT = result.stateRoot;
        }
        if (result.mergedPath) {
          process.env.PATH = result.mergedPath;
        }
        this.firstRunAf =
          result.pathHint || result.scopeInitPrompt || !result.toolsResolveOk
            ? {
                stateRoot: result.stateRoot,
                currentLink: result.currentLink,
                pathExportLine: result.pathHint?.exportLine ?? null,
                scopeInitPrompt: result.scopeInitPrompt,
                toolsResolveError: result.toolsResolveOk
                  ? null
                  : (result.toolsResolveMessage ?? "tools resolve failed"),
              }
            : null;
      }
    } catch (error) {
      this.log(`first-run: failed to prepare bundled af: ${String(error)}`);
    }
  }

  private isRemoteMode(): boolean {
    return (
      this.remoteConfig !== null || this.args.remote !== undefined || this.conn?.mode === "remote"
    );
  }

  private async resolveRemoteConfig(): Promise<RemoteAttachConfig | null> {
    if (this.args.remote) {
      return this.args.remote;
    }
    return readRemoteAttachSettings(homeFiles(this.args.home).desktop);
  }

  private createEphemeralElectronSession(partition: string): Session | null {
    if (!session || typeof session.fromPartition !== "function") return null;
    return session.fromPartition(partition, { cache: false });
  }

  private toRemoteSessionAdapter(target: Session | null): RemoteAttachSessionLike | null {
    if (!target) return null;
    return {
      cookies: {
        set: (details) => target.cookies.set(details),
        remove: (url, name) => target.cookies.remove(url, name),
      },
      clearStorageData: (options) =>
        target.clearStorageData(options as Parameters<Session["clearStorageData"]>[0]),
      closeAllConnections:
        typeof target.closeAllConnections === "function"
          ? () => target.closeAllConnections()
          : undefined,
      webRequest: {
        onBeforeRequest: (listener) => {
          target.webRequest.onBeforeRequest(
            listener as Parameters<Session["webRequest"]["onBeforeRequest"]>[0],
          );
        },
        onBeforeSendHeaders: (listener) => {
          target.webRequest.onBeforeSendHeaders(
            listener as Parameters<Session["webRequest"]["onBeforeSendHeaders"]>[0],
          );
        },
      },
    };
  }

  private toWireRemoteDisconnect(
    info: RemoteDisconnectInfo | null,
  ): DesktopRemoteDisconnect | null {
    if (!info) return null;
    return {
      reason: info.reason,
      exitCode: info.exitCode,
      signal: info.signal,
      lastSeenAt: info.lastSeenAt,
      bannerText: info.bannerText,
    };
  }

  private emitRemoteDisconnect(info: RemoteDisconnectInfo | null): void {
    if (!this.window || this.window.isDestroyed() || !this.loaded) return;
    this.window.window.webContents.send(
      CHANNELS.remoteDisconnect,
      this.toWireRemoteDisconnect(info),
    );
  }

  private onRemoteDisconnect(info: RemoteDisconnectInfo): void {
    this.lastRemoteDisconnect = info;
    this.monitor?.stop();
    this.status = { ...this.status, connected: false };
    this.emitRemoteDisconnect(info);
    this.refresh();
  }

  private async openRemote(remoteConfig: RemoteAttachConfig): Promise<void> {
    try {
      this.connectAbort = new AbortController();
      const remote = await attachRemoteServer({
        config: remoteConfig,
        signal: this.connectAbort.signal,
        createSession: (partition) => {
          const target = this.remoteSession ?? this.createEphemeralElectronSession(partition);
          this.remoteSession = target;
          return this.toRemoteSessionAdapter(target);
        },
        onDisconnect: (info) => this.onRemoteDisconnect(info),
        log: this.log,
      });
      this.conn = {
        url: remote.url,
        token: "",
        version: remote.version,
        server: null,
        mode: "remote",
        remote,
      };
      this.lastRemoteDisconnect = null;
      this.emitRemoteDisconnect(null);
    } catch (error) {
      if (this.quitting) return;
      this.log(`app: remote attach failed: ${String(error)}`);
      await dialog.showMessageBox({
        type: "error",
        title: "AgentFlow could not connect",
        message: "AgentFlow could not attach to the remote server.",
        detail: `${error instanceof Error ? error.message : String(error)}\n\nSee ${homeFiles(this.args.home).logs}.`,
      });
      await this.window.showRecovery();
      return;
    } finally {
      this.connecting = false;
      this.connectAbort = null;
    }
    if (this.quitting) {
      await this.conn?.remote?.close();
      return;
    }
    const remoteConn = this.conn?.remote;
    if (!remoteConn) return;
    this.monitor?.stop();
    this.monitor = new ActivityMonitor({
      baseUrl: remoteConn.url,
      token: "",
      authenticatedFetch: (path, init) => remoteConn.gate.fetch(path, init),
      onChange: (status) => this.onStatus(status),
    });
    this.monitor.start();
    await this.loadUi();
  }

  /** Connect to (or start) the server and load the UI. */
  private async open(): Promise<void> {
    if (this.conn || this.connecting || this.quitting) return;
    this.connecting = true;
    const remoteConfig = this.remoteConfig ?? (await this.resolveRemoteConfig());
    if (remoteConfig) {
      this.remoteConfig = remoteConfig;
      await this.openRemote(remoteConfig);
      return;
    }
    try {
      this.connectAbort = new AbortController();
      this.conn = await connect({
        args: this.args,
        serverEntry: join(this.dist, "server.js"),
        signal: this.connectAbort.signal,
        onServerCreated: (server) => {
          this.startingServer = server;
        },
        onUpdateCommand: (id, command) => void this.onServerCommand(id, command),
        onExit: (exit) => this.diagnostics.record({ kind: "server-exit", ...exit }),
        onUnexpectedExit: (code) => {
          void this.onServerExit(code).catch(() => {
            this.log("app: server restart failed");
            return this.window.showRecovery();
          });
        },
        log: this.log,
      });
    } catch (error) {
      if (this.quitting) return;
      this.log(`app: no server: ${String(error)}`);
      await dialog.showMessageBox({
        type: "error",
        title: "AgentFlow could not start",
        message: "AgentFlow could not start its server.",
        detail: `${error instanceof Error ? error.message : String(error)}\n\nSee ${homeFiles(this.args.home).logs}.`,
      });
      await this.window.showRecovery();
      return;
    } finally {
      this.connecting = false;
      if (!this.startingServer?.pid) this.startingServer = null;
      this.connectAbort = null;
    }
    if (this.quitting) {
      if (this.conn.server) {
        await stopServersWithLimit([this.conn.server], {
          timeoutMs: QUIT_SERVER_WAIT_MS,
          log: this.log,
        });
      }
      return;
    }
    this.conn.server?.send({ type: "update.state", state: this.updates.state });
    this.browser.connect(this.conn);
    this.monitor?.stop();
    this.monitor = new ActivityMonitor({
      baseUrl: this.conn.url,
      token: this.conn.token,
      onChange: (status) => this.onStatus(status),
    });
    this.monitor.start();
    if (!this.conn.server && DEFAULT_AFDESK_FLAGS.selfUpdate) this.startStandaloneUpdates();
    await this.loadUi();
  }

  private async loadUi(): Promise<void> {
    const conn = this.conn;
    if (!conn || this.quitting || this.uiLoad === conn) return;
    this.uiLoad = conn;
    const pendingPath = this.pendingPath;
    const load = async () => {
      if (this.quitting || this.conn !== conn) return;
      await this.window.load(launchUrl(conn, pendingPath ?? "/"));
    };
    try {
      await loadAfterReady(load, () =>
        waitForServer(conn.url, () => !this.quitting && this.conn === conn),
      );
      if (this.quitting || this.conn !== conn) return;
      this.loaded = true;
      if (this.lastRemoteDisconnect) {
        this.emitRemoteDisconnect(this.lastRemoteDisconnect);
      }
      const nextPath = this.pendingPath;
      this.pendingPath = null;
      if (nextPath && nextPath !== pendingPath) this.navigate(nextPath);
    } catch (error) {
      if (this.quitting || this.conn !== conn) return;
      this.log(`app: UI navigation failed: ${String(error)}`);
      this.loaded = false;
      await this.window.showRecovery();
    } finally {
      if (this.uiLoad === conn) this.uiLoad = undefined;
    }
  }

  private async retryLoading(): Promise<void> {
    if (this.quitting) return;
    const conn = this.conn;
    if (conn?.mode === "remote") {
      if (!conn.remote || conn.remote.isDisconnected()) {
        await conn.remote?.close();
        this.conn = undefined;
        this.loaded = false;
        this.monitor?.stop();
        await this.open();
        return;
      }
      await this.loadUi();
      return;
    }
    if (conn && !conn.server) {
      const reconnect = !(await serverHealthy(conn.url)) && (await mayReconnect(this.args.home));
      if (this.conn !== conn || this.quitting) return;
      if (reconnect) {
        this.conn = undefined;
        this.loaded = false;
        this.monitor?.stop();
        clearInterval(this.standaloneTimer);
      }
    }
    if (this.conn) await this.loadUi();
    else await this.open();
  }

  private quit(reason: QuitInitiator): void {
    if (this.quitting) return;
    this.quitInitiator = reason;
    app.quit();
  }

  startupFailed(): void {
    this.log("app: quit initiated by startup failure");
    this.diagnostics.record({ kind: "quit", reason: "startup" });
    forceExit(1);
  }

  show(): void {
    if (!this.window || this.window.isDestroyed()) {
      if (this.rendererLifecycle) {
        void this.rendererLifecycle.wake("tray_activate").catch((error: unknown) => {
          this.log(`app: failed to wake recycled window: ${String(error)}`);
        });
      }
      return;
    }
    this.window.show();
  }

  private createMainWindow(show: boolean): MainWindow {
    return new MainWindow({
      preload: join(this.dist, "preload.cjs"),
      icon: this.asset("icon.png"),
      stateFile: join(homeFiles(this.args.home).desktop, "window-state.json"),
      show,
      hideOnClose: () => this.status.settings?.desktop.closeToTray ?? true,
      quit: () => this.quit("window"),
      onRendererGone: (details, retry) => {
        this.diagnostics.record({
          kind: "renderer-exit",
          reason: details.reason,
          code: details.exitCode,
        });
        if (this.uiLoad === this.conn) return;
        this.loaded = false;
        if (retry) void this.loadUi();
        else void this.window.showRecovery();
      },
      log: this.log,
      ...(this.remoteSession ? { session: this.remoteSession } : {}),
    });
  }

  private createRendererLifecycle(): RendererLifecycleController {
    return new RendererLifecycleController({
      createWindow: async (snapshot) => {
        const created = this.createMainWindow(false);
        this.window = created;
        this.loaded = false;
        if (snapshot?.route) this.pendingPath = snapshot.route;
        this.bindWindowLifecycleEvents(created);
        if (this.conn && !this.quitting) {
          void this.loadUi();
        }
        return this.toLifecycleWindowHandle(created);
      },
      flushState: async () => {
        await this.window.flushState();
      },
      canRecycle: () =>
        this.loaded &&
        !this.connecting &&
        this.uiLoad === undefined &&
        Boolean(this.browser) &&
        this.browser.browsers.views().length === 0,
      onRecycled: () => {
        this.loaded = false;
      },
      log: this.log,
    });
  }

  private toLifecycleWindowHandle(mainWindow: MainWindow): RendererWindowHandle {
    const bw = mainWindow.window;
    return {
      isDestroyed: () => mainWindow.isDestroyed(),
      isVisible: () => !bw.isDestroyed() && bw.isVisible(),
      isFocused: () => !bw.isDestroyed() && bw.isFocused(),
      isMinimized: () => !bw.isDestroyed() && bw.isMinimized(),
      isMaximized: () => !bw.isDestroyed() && bw.isMaximized(),
      isDevToolsOpened: () => !bw.isDestroyed() && bw.webContents.isDevToolsOpened(),
      getBounds: () => bw.getBounds(),
      getNormalBounds: () => bw.getNormalBounds(),
      getZoomFactor: () => mainWindow.zoomFactor,
      show: () => mainWindow.show(),
      focus: () => {
        if (!bw.isDestroyed()) bw.focus();
      },
      restore: () => {
        if (!bw.isDestroyed()) bw.restore();
      },
      destroy: () => {
        if (bw.isDestroyed()) return;
        this.recycledWindows.add(mainWindow);
        try {
          bw.destroy();
        } catch (error) {
          this.recycledWindows.delete(mainWindow);
          throw error;
        }
      },
    };
  }

  private currentServerReservedPorts(): readonly number[] {
    const rawUrl = this.conn?.url ?? this.window?.serverOrigin;
    if (!rawUrl) return [];
    try {
      const parsed = new URL(rawUrl);
      const host = parsed.hostname
        .replace(/^\[|\]$/g, "")
        .replace(/\.+$/, "")
        .toLowerCase();
      if (host !== "127.0.0.1" && host !== "localhost" && host !== "::1") {
        return [];
      }
      if (!parsed.port) return [];
      const p = Number(parsed.port);
      return Number.isInteger(p) && p >= 1 && p <= 65535 && p !== 80 && p !== 443 ? [p] : [];
    } catch {
      return [];
    }
  }

  private createAmbientController(shortcuts?: ShortcutRegistrar): AmbientStatusController {
    return new AmbientStatusController({
      shortcuts: shortcuts ?? createElectronShortcutRegistrar(globalShortcut),
      onTrayUpdate: (status, payloadUtf8) => {
        this.lastAmbientPayload = payloadUtf8;
        if (this.window && !this.window.isDestroyed() && this.loaded) {
          this.window.window.webContents.send(AMBIENT_IPC_CHANNELS.statusUpdated, status);
        }
      },
      onJumpToCard: (cardId) => {
        this.navigate(`/bots?card=${encodeURIComponent(cardId)}`);
      },
      onEstopTriggered: (event) => {
        this.log(`ambient: estop triggered via ${event.source}`);
        void this.dispatchAmbientEstop(event);
      },
      onShortcutRegistrationFailed: (accelerator) => {
        this.log(`ambient: failed to register estop shortcut ${accelerator}`);
      },
    });
  }

  private ambientStats(): AmbientControllerStats {
    return (
      this.ambientController?.stats() ?? {
        pushCount: 0,
        flushedCount: 0,
        coalescedCount: 0,
        jumpCount: 0,
        estopCount: 0,
        focused: false,
        focusedShortcutActive: false,
        globalShortcutActive: false,
        shortcutRegistrationWarning: null,
        disposed: true,
      }
    );
  }

  private bindWebContentsJail(): void {
    if (this.webContentsCreatedBound || !app || typeof app.on !== "function") return;
    this.webContentsCreatedBound = true;
    app.on("web-contents-created", (_event, contents) => {
      const botContents = contents as unknown as BotWebContentsLike;
      const enforced = enforceBotWebContentsJail(botContents, {
        reservedPorts: () => this.currentServerReservedPorts(),
        log: this.log,
      });
      if (!enforced) return;
      const config = getBotPartitionConfigForSession(botContents.session);
      if (!config) return;
      let bucket = this.botWebContents.get(config.partition);
      if (!bucket) {
        bucket = new Set<WebContents>();
        this.botWebContents.set(config.partition, bucket);
      }
      bucket.add(contents);
      if (typeof contents.once === "function") {
        contents.once("destroyed", () => {
          bucket?.delete(contents);
          if (bucket && bucket.size === 0) {
            this.botWebContents.delete(config.partition);
          }
          this.botViewTargets.delete(contents);
        });
      }
    });
  }

  private resolveBotWebContents(botId: string): WebContents | null {
    const expectedPartition = `${BOT_PARTITION_PREFIX}${botId}`;
    const tracked = this.botWebContents.get(expectedPartition);
    if (tracked) {
      let latest: WebContents | null = null;
      for (const candidate of [...tracked]) {
        const destroyed =
          typeof candidate.isDestroyed === "function" ? candidate.isDestroyed() : false;
        const cfg = getBotPartitionConfigForSession(
          (candidate as unknown as { session?: object }).session,
        );
        if (destroyed || cfg?.partition !== expectedPartition) {
          tracked.delete(candidate);
          continue;
        }
        latest = candidate;
      }
      if (tracked.size === 0) {
        this.botWebContents.delete(expectedPartition);
      }
      if (latest) return latest;
    }
    if (webContents && typeof webContents.getAllWebContents === "function") {
      for (const candidate of webContents.getAllWebContents()) {
        if (candidate.isDestroyed()) continue;
        const cfg = getBotPartitionConfigForSession(
          (candidate as unknown as { session?: object }).session,
        );
        if (cfg?.partition === expectedPartition) {
          return candidate;
        }
      }
    }
    return null;
  }

  private async getOrAttachBotViewTarget(contents: WebContents): Promise<ViewTarget> {
    const existing = this.botViewTargets.get(contents);
    if (existing && !existing.gone) {
      return existing;
    }
    const target = new ViewTarget(contents, undefined, this.log);
    try {
      const alreadyAttached =
        typeof contents.debugger?.isAttached === "function" && contents.debugger.isAttached();
      if (!alreadyAttached) {
        await target.attach();
      }
    } catch {
      target.markGone();
      throw new ElectronCdpOpaqueFillError(
        "E_CDP_TARGET_UNAVAILABLE",
        "Failed to attach CDP debugger to bot browser target",
      );
    }
    this.botViewTargets.set(contents, target);
    return target;
  }

  private async readWrappedVaultMasterKey(): Promise<Buffer | null> {
    const vaultDir = resolve(this.args.home, "vault");
    const keyPath = resolve(vaultDir, "master.key.enc");
    if (!keyPath.startsWith(`${vaultDir}${sep}`)) {
      return null;
    }
    try {
      const st = await lstat(keyPath);
      if (st.isSymbolicLink() || !st.isFile()) {
        return null;
      }
      const realVaultDir = await realpath(vaultDir);
      const realKeyPath = await realpath(keyPath);
      if (!realKeyPath.startsWith(`${realVaultDir}${sep}`)) {
        return null;
      }
      return await readFile(realKeyPath);
    } catch {
      return null;
    }
  }

  private async loadSealedVaultEnvelope(vaultId: string): Promise<MainSealedVaultEnvelope | null> {
    if (!SAFE_VAULT_ID_RE.test(vaultId) || vaultId.includes("..")) {
      return null;
    }
    const envelopesDir = resolve(this.args.home, "vault", "envelopes");
    const targetPath = resolve(envelopesDir, `${vaultId}.json`);
    if (!targetPath.startsWith(`${envelopesDir}${sep}`)) {
      return null;
    }
    try {
      const st = await lstat(targetPath);
      if (st.isSymbolicLink() || !st.isFile()) {
        return null;
      }
      const realEnvelopesDir = await realpath(envelopesDir);
      const realTargetPath = await realpath(targetPath);
      if (!realTargetPath.startsWith(`${realEnvelopesDir}${sep}`)) {
        return null;
      }
      const raw = await readFile(realTargetPath, "utf8");
      const parsed = SealedVaultEnvelopeSchema.safeParse(JSON.parse(raw));
      return parsed.success ? parsed.data : null;
    } catch {
      return null;
    }
  }

  private assertBotTargetOriginMatches(contents: WebContents, expectedOrigin: string): void {
    if (typeof contents.isDestroyed === "function" && contents.isDestroyed()) {
      throw new ElectronCdpOpaqueFillError(
        "E_CDP_TARGET_UNAVAILABLE",
        "Bot browser target is destroyed",
      );
    }
    const loadingMainFrame =
      typeof (contents as unknown as { isLoadingMainFrame?: () => boolean }).isLoadingMainFrame ===
      "function"
        ? (contents as unknown as { isLoadingMainFrame: () => boolean }).isLoadingMainFrame()
        : false;
    if (loadingMainFrame) {
      throw new ElectronCdpOpaqueFillError(
        "E_VAULT_BINDING_INVALID",
        "Bot browser main frame navigation is in progress",
      );
    }
    const committedUrl = typeof contents.getURL === "function" ? contents.getURL() : "";
    let parsedCommitted: URL;
    let parsedExpected: URL;
    try {
      parsedCommitted = new URL(committedUrl.trim());
      parsedExpected = new URL(expectedOrigin.trim());
    } catch {
      throw new ElectronCdpOpaqueFillError(
        "E_VAULT_BINDING_INVALID",
        "Committed target URL or binding origin is invalid",
      );
    }
    if (
      (parsedCommitted.protocol !== "http:" && parsedCommitted.protocol !== "https:") ||
      (parsedExpected.protocol !== "http:" && parsedExpected.protocol !== "https:") ||
      parsedCommitted.origin.toLowerCase() !== parsedExpected.origin.toLowerCase()
    ) {
      throw new ElectronCdpOpaqueFillError(
        "E_VAULT_BINDING_INVALID",
        "Committed target origin does not match vault binding origin",
      );
    }
  }

  private async verifyServerEstopConfirmedOff(): Promise<boolean> {
    if (!this.conn) return false;
    try {
      const response = await fetch(`${this.conn.url}/api/bots/status`, {
        headers: { authorization: `Bearer ${this.conn.token}` },
        signal: AbortSignal.timeout(3_000),
      });
      if (!response.ok) return false;
      const body = (await response.json()) as { estop?: unknown };
      return body?.estop === false;
    } catch {
      return false;
    }
  }

  async executeBotOpaqueFill(request: OpaqueFillIpcRequest): Promise<OpaqueFillIpcResponse> {
    try {
      if (this.quitting || this.isRemoteMode()) {
        throw new ElectronCdpOpaqueFillError(
          "E_ESTOPPED",
          this.isRemoteMode()
            ? "Opaque fill is disabled in remote mode"
            : "Opaque fill blocked while quitting",
        );
      }
      const initialAmbient = this.ambientController?.getLatestStatus() ?? null;
      let confirmedEstopOff = initialAmbient !== null && initialAmbient.estop === false;
      if (!confirmedEstopOff && initialAmbient === null) {
        confirmedEstopOff = await this.verifyServerEstopConfirmedOff();
      }
      if (!confirmedEstopOff) {
        throw new ElectronCdpOpaqueFillError(
          "E_ESTOPPED",
          "Opaque fill blocked until E-Stop is explicitly confirmed off",
        );
      }

      const contents = this.resolveBotWebContents(request.botId);
      if (!contents) {
        throw new ElectronCdpOpaqueFillError(
          "E_CDP_TARGET_UNAVAILABLE",
          "No active bot browser target for partition",
        );
      }
      const assertNotEstoppedAndOriginPinned = (): void => {
        if (this.quitting) {
          throw new ElectronCdpOpaqueFillError("E_ESTOPPED", "Opaque fill blocked while quitting");
        }
        const currentAmbient = this.ambientController?.getLatestStatus() ?? null;
        if (currentAmbient !== null) {
          if (currentAmbient.estop !== false) {
            throw new ElectronCdpOpaqueFillError(
              "E_ESTOPPED",
              "Opaque fill blocked while E-Stop active",
            );
          }
        } else if (!confirmedEstopOff) {
          throw new ElectronCdpOpaqueFillError(
            "E_ESTOPPED",
            "Opaque fill blocked while E-Stop state is unknown",
          );
        }
        this.assertBotTargetOriginMatches(contents, request.aadBinding.origin);
      };

      assertNotEstoppedAndOriginPinned();
      if (!safeStorage || typeof safeStorage.isEncryptionAvailable !== "function") {
        throw new ElectronCdpOpaqueFillError(
          "E_VAULT_KEY_UNAVAILABLE",
          "Electron safeStorage is unavailable",
        );
      }
      const target = await this.getOrAttachBotViewTarget(contents);
      const cdp = createViewTargetCdpSender(target);
      const keyUnwrapper = createSafeStorageVaultKeyUnwrapper({
        safeStorage,
        readWrappedKey: () => this.readWrappedVaultMasterKey(),
      });
      const executor = createElectronMainOpaqueFillExecutor({
        keyUnwrapper,
        loadEnvelope: (vaultId) => this.loadSealedVaultEnvelope(vaultId),
        cdp,
        log: this.log,
      });
      const aad = buildStaticVaultAad(request.aadBinding);
      const nodeIds = Array.from(
        new Set<number>([request.backendNodeId, ...(request.sensitiveNodeIds ?? [])]),
      );

      await executor.setScriptExecutionDisabled(true, request.childSessionId);
      try {
        await executor.executeFill({
          credentialId: request.credentialId,
          aadBinding: request.aadBinding,
          aad,
          backendNodeId: request.backendNodeId,
          childSessionId: request.childSessionId,
          assertNotEstopped: assertNotEstoppedAndOriginPinned,
        });
        const boxes = await executor.resolveLiveNodeBoundingBoxes(nodeIds, request.childSessionId);
        return {
          ok: true,
          fieldId: request.fieldId,
          redactedBoxes: boxes.map((box) => ({
            backendNodeId: box.backendNodeId,
            x: box.x,
            y: box.y,
            width: box.width,
            height: box.height,
          })),
        };
      } finally {
        await executor.setScriptExecutionDisabled(false, request.childSessionId).catch(() => {});
      }
    } catch (error) {
      const errorCode =
        error instanceof ElectronCdpOpaqueFillError ? error.code : "E_OPAQUE_FILL_FAILED";
      this.log(
        `opaque-fill: rejected (${errorCode}) for bot ${request.botId} field ${request.fieldId}`,
      );
      return {
        ok: false,
        fieldId: request.fieldId,
        redactedBoxes: [],
        errorCode,
      };
    }
  }

  async ensureBotPartition(opts: {
    botId: string;
    workspaceDir: string;
    proxyPort: number;
    proxyHost?: string;
    workspacesRoot?: string;
  }): Promise<BotSessionPartitionResult> {
    return botSessionPartition({
      ...opts,
      reservedPorts: () => this.currentServerReservedPorts(),
      log: this.log,
    });
  }

  private bindWindowLifecycleEvents(mainWindow: MainWindow): void {
    const lifecycle = this.rendererLifecycle;
    const bw = mainWindow.window;
    bw.on("hide", () => {
      if (this.window === mainWindow) {
        lifecycle?.onWindowHidden();
        this.ambientController?.setDeskOrNotchFocused(false);
      }
    });
    bw.on("show", () => {
      if (this.window === mainWindow) lifecycle?.onWindowShown();
    });
    bw.on("focus", () => {
      if (this.window === mainWindow) {
        lifecycle?.onWindowFocused();
        this.ambientController?.setDeskOrNotchFocused(true);
      }
    });
    bw.on("blur", () => {
      if (this.window === mainWindow) {
        this.ambientController?.setDeskOrNotchFocused(false);
      }
    });
    bw.on("closed", () => {
      if (this.recycledWindows.has(mainWindow)) {
        this.recycledWindows.delete(mainWindow);
        return;
      }
      if (this.window === mainWindow) {
        lifecycle?.onWindowClosedExternally();
        this.ambientController?.setDeskOrNotchFocused(false);
      }
    });
  }

  /** A second launch (or an `agentflow-desk://` link on Windows and Linux) focuses this instance. */
  secondInstance(args: LaunchArgs): void {
    if (args.deepLink) this.openLink(args.deepLink);
    else if (!args.hidden) this.show();
  }

  openLink(url: string): void {
    const path = this.pathFor(url);
    if (!path) return;
    if (this.loaded) this.navigate(path);
    else this.pendingPath = path;
  }

  private pathFor(url: string): string | null {
    const target = parseDeepLink(url);
    if (!target) this.log(`app: ignored link ${url.slice(0, 200)}`);
    return target ? deepLinkPath(target) : null;
  }

  private navigate(path: string): void {
    this.rendererLifecycle?.updateUiState({ route: path });
    if (!this.window || this.window.isDestroyed()) {
      this.pendingPath = path;
      if (this.rendererLifecycle) {
        void this.rendererLifecycle.wake("deep_link", { route: path }).catch((error: unknown) => {
          this.log(`app: failed to wake window for navigation: ${String(error)}`);
        });
      }
      return;
    }
    this.show();
    if (this.loaded) this.window.window.webContents.send(CHANNELS.navigate, path);
    else this.pendingPath = path;
  }

  /** Quitting: install a downloaded update on the way out, else leave the runner running. */
  beforeQuit(event: Electron.Event): void {
    if (this.quitReady) return;
    event.preventDefault();
    if (this.quitting) return;
    this.quitting = true;
    this.ambientController?.dispose();
    this.rendererLifecycle?.onAppQuit();
    this.log(`app: quit initiated by ${this.quitInitiator}`);
    this.diagnostics.record({ kind: "quit", reason: this.quitInitiator });
    this.connectAbort?.abort();
    // Every step below is bounded, but quitting must finish even if one isn't: a timer here,
    // and a separate process for when the main thread itself is stuck in native shutdown.
    const watchdog = setTimeout(() => {
      this.log(`app: still quitting after ${QUIT_LIMIT_MS / 1000} s; exiting now`);
      forceExit(0);
    }, QUIT_LIMIT_MS);
    const hardStop = armQuitWatchdog(QUIT_LIMIT_MS + 5_000, this.log);
    void (async () => {
      try {
        const activity = this.status.activity ?? this.monitor?.status.activity;
        const activeWorkers = (activity?.running ?? 0) + (activity?.waiting ?? 0);
        const quitNotice = runningWorkersQuitNotice(activeWorkers);
        this.window?.allowClose();
        clearInterval(this.standaloneTimer);
        this.monitor?.stop();
        this.keepAwake.set(false);
        // Open session browsers move to the runner's Chromium before the views go.
        await this.browser?.quit();
        if (
          DEFAULT_AFDESK_FLAGS.selfUpdate &&
          this.updates &&
          quitAction(this.updates.state.phase) === "install"
        ) {
          // Installing drains the runner first (up to 90 s); the installer ends the app.
          clearTimeout(watchdog);
          hardStop.cancel();
          await this.updates.installOnQuit();
          return;
        }
        if (quitNotice) {
          this.log(`app: ${quitNotice}`);
          if (Notification.isSupported()) {
            new Notification({ title: "AgentFlow", body: quitNotice }).show();
          }
        }
        this.connectAbort?.abort();
        if (this.conn?.remote) {
          await this.conn.remote.close();
        }
        const toStop = [
          ...new Set(
            [this.conn?.server, this.startingServer].filter((s): s is ServerProcess => Boolean(s)),
          ),
        ];
        try {
          await stopServersWithLimit(toStop, { timeoutMs: QUIT_SERVER_WAIT_MS, log: this.log });
        } finally {
          if (!this.startingServer?.pid) this.startingServer = null;
        }
        clearTimeout(watchdog);
        hardStop.cancel();
        this.tray?.destroy();
      } catch (error) {
        // A failed step must not leave the app unable to quit.
        clearTimeout(watchdog);
        hardStop.cancel();
        this.log(`app: while quitting: ${String(error)}`);
      } finally {
        this.botWebContents.clear();
        this.ambientController?.dispose();
        this.rendererLifecycle?.dispose();
      }
      this.quitReady = true;
      app.quit();
    })();
  }

  /** Before the installer runs: stop the server and drain the runner (as `codeden stop`). */
  private async prepareInstall(): Promise<void> {
    this.log("app: preparing to quit for an update");
    this.diagnostics.record({ kind: "quit", reason: "update" });
    this.window.allowClose();
    this.monitor?.stop();
    const server = this.conn?.server;
    if (server) {
      await server.stop({ stopRunner: true, timeoutMs: 90_000 });
      await waitForRunnerExit(homeFiles(this.args.home).runnerLock, 15_000, this.log);
    }
    this.quitReady = true;
  }

  private async onServerCommand(id: string, command: DesktopUpdateCommand): Promise<void> {
    let error: string | null = null;
    try {
      await this.updates.run(command);
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    }
    this.conn?.server?.send({ type: "update.done", id, error });
  }

  private async runUpdate(command: DesktopUpdateCommand): Promise<void> {
    await this.updates.run(command).catch((e: unknown) => this.log(`updates: ${String(e)}`));
  }

  private async onServerExit(code: number | null): Promise<void> {
    if (this.quitting) return;
    this.loaded = false;
    this.conn = undefined;
    this.monitor?.stop();
    if (code === 0) {
      // Stopped on purpose (`codeden stop` from a terminal): quit with it.
      this.log("app: the server was stopped; quitting");
      this.quit("server-stop");
      return;
    }
    const { response } = await dialog.showMessageBox({
      type: "error",
      title: "AgentFlow",
      message: "The AgentFlow server stopped unexpectedly.",
      detail: `Agents keep running in the runner. See ${homeFiles(this.args.home).logs}.`,
      buttons: ["Restart", "Quit"],
      defaultId: 0,
    });
    if (this.quitting) return;
    if (response === 0) await this.open();
    else this.quit("server-crash");
  }

  private onStatus(status: ServerStatus): void {
    this.status = status;
    const desktop = status.settings?.desktop;
    if (desktop) applyLaunchAtLogin(desktop.launchAtLogin);
    const running = status.activity?.running ?? 0;
    this.keepAwake.set(Boolean(desktop?.keepAwake ?? true) && running > 0);
    this.refresh();
  }

  private refresh(): void {
    if (!this.tray || !this.updates) return;
    const view = trayView({
      activity: this.status.activity,
      connected: this.status.connected,
      update: this.updates.state,
      autoUpdate: this.status.settings?.updates.mode === "auto",
    });
    this.tray.update(view);
    if (this.status.connected) this.badge?.set(view.badge);
  }

  /** Attached to a server started by `codeden`: follow the update mode here (§17). */
  private startStandaloneUpdates(): void {
    const conn = this.conn;
    const tick = () => {
      if (this.conn !== conn) return;
      const settings = this.status.settings;
      if (!settings) return;
      const state = this.updates.state;
      const action = standaloneAction({
        mode: settings.updates.mode,
        phase: state.phase,
        unsupported: state.unsupported,
        checkedAt: state.checkedAt ? Date.parse(state.checkedAt) : null,
        now: Date.now(),
      });
      if (action) void this.runUpdate(action);
    };
    this.standaloneTimer = setInterval(tick, 60_000);
    setTimeout(tick, 5_000).unref();
  }

  /** Without our own server there is no update banner: say it with a notification. */
  private notifyUpdate(): void {
    const state = this.updates.state;
    if (this.conn?.server !== null || !Notification.isSupported() || !state.latest) return;
    if (state.phase !== "available" && state.phase !== "downloaded") return;
    const key = `${state.phase}:${state.latest}`;
    if (this.notifiedUpdate === key) return;
    this.notifiedUpdate = key;
    new Notification({
      title: `AgentFlow ${state.latest} is ${state.phase === "downloaded" ? "ready" : "available"}`,
      body:
        state.phase === "downloaded"
          ? "It installs when you quit AgentFlow, or choose Restart to update in the tray menu."
          : "Download it from the tray menu.",
    }).show();
  }

  private info(): DesktopInfo {
    return {
      version: app.getVersion(),
      platform: process.platform as DesktopInfo["platform"],
      packaged: app.isPackaged,
      ownsServer: Boolean(this.conn?.server),
      launchAtLoginSupported,
      nativeBrowser: !this.isRemoteMode(),
      remoteAttach: this.isRemoteMode(),
      remoteDisconnect: this.toWireRemoteDisconnect(this.lastRemoteDisconnect),
      firstRunAf: this.firstRunAf,
    };
  }

  private menu() {
    return appMenuTemplate(process.platform, {
      openSettings: () => this.navigate("/settings/general"),
      openInbox: () => this.navigate("/inbox"),
      checkForUpdates: () => {
        this.navigate("/settings/about");
        void this.runUpdate("check");
      },
      openDocs: () => void shell.openExternal(DOCS_URL),
      openLogs: () => void shell.openPath(homeFiles(this.args.home).logs),
      exportDiagnostics: () => void exportDiagnostics(this.diagnostics),
      retryLoading: () => {
        void this.retryLoading().catch(() => this.log("app: could not retry loading the UI"));
      },
      quit: () => this.quit("menu"),
      zoom: (command) => {
        this.window?.zoom(command);
        this.browser?.browsers.layout();
      },
    });
  }

  /** Read-only hooks for the desktop smoke test (`CODEDEN_DESKTOP_TEST=1`). */
  private exposeForTests(): void {
    if (process.env.CODEDEN_DESKTOP_TEST !== "1") return;
    (globalThis as Record<string, unknown>).__codedenDesktopTest = {
      trayLabels: () => this.tray.menuLabels(),
      status: () => this.status,
      ownsServer: () => Boolean(this.conn?.server),
      serverPid: () => this.conn?.server?.pid ?? null,
      keepAwake: () => this.keepAwake.active,
      updateState: () => this.updates.state,
      zoomFactor: () => this.window.zoomFactor,
      nativeViews: () => this.browser.browsers.views(),
      windowShot: () => windowShot(this.window.window),
      ambientStatus: () => this.ambientController?.getLatestStatus() ?? null,
      ambientStats: () => this.ambientController?.stats() ?? null,
      lastAmbientPayload: () => this.lastAmbientPayload,
      lastRemoteDisconnect: () => this.lastRemoteDisconnect,
    };
  }
}

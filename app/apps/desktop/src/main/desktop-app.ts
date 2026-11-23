import { join } from "node:path";
import {
  type DesktopInfo,
  type DesktopUpdateCommand,
  deepLinkPath,
  parseDeepLink,
} from "@codeden/contracts";
import { DEFAULT_AFDESK_FLAGS } from "@codeden/server/afdesk-flags";
import { app, dialog, Menu, Notification, shell } from "electron";
import { DESKTOP_HOMEPAGE } from "../shared/app-identity.mjs";
import { CHANNELS } from "../shared/channels";
import { ActivityMonitor, type ServerStatus } from "./activity";
import type { LaunchArgs } from "./args";
import { AppBadge } from "./badge";
import { NativeBrowserFeature } from "./browser/feature";
import { type Connection, connect, launchUrl } from "./connection";
import { armQuitWatchdog, forceExit } from "./exit";
import { registerBridge } from "./ipc";
import { appMenuTemplate } from "./menu";
import { homeFiles } from "./server-plan";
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
/** Longest a quit may take (browser hand-off 15 s + server stop up to 30 s) before it's forced. */
const QUIT_LIMIT_MS = 45_000;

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
  private loaded = false;
  private quitting = false;
  private quitReady = false;
  private standaloneTimer: NodeJS.Timeout | undefined;

  /** True once a quit has started (startup errors after that are part of quitting). */
  get isQuitting(): boolean {
    return this.quitting;
  }
  private notifiedUpdate: string | null = null;

  constructor(private readonly args: LaunchArgs) {
    this.log = fileLogger(join(homeFiles(args.home).logs, "desktop.log"));
    if (args.deepLink) this.pendingPath = this.pathFor(args.deepLink);
  }

  private asset(name: string): string {
    return join(this.dist, "assets", name);
  }

  async start(): Promise<void> {
    this.log(`app: AgentFlow Desk ${app.getVersion()} starting (home ${this.args.home})`);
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

    Menu.setApplicationMenu(Menu.buildFromTemplate(this.menu()));
    this.tray = new AppTray(
      this.asset(process.platform === "darwin" ? "trayTemplate.png" : "tray.png"),
      {
        open: () => this.show(),
        openInbox: () => this.navigate("/inbox"),
        update: (command) => void this.runUpdate(command),
        quit: () => app.quit(),
      },
    );
    this.window = new MainWindow({
      preload: join(this.dist, "preload.cjs"),
      icon: this.asset("icon.png"),
      stateFile: join(homeFiles(this.args.home).desktop, "window-state.json"),
      show: !this.args.hidden && !openedAtLogin(),
      hideOnClose: () => this.status.settings?.desktop.closeToTray ?? true,
      log: this.log,
    });
    this.badge = new AppBadge(() => this.window.window, this.asset("badge.png"));
    this.browser = new NativeBrowserFeature({ window: () => this.window.window, log: this.log });
    registerBridge({
      info: () => this.info(),
      origin: () => this.window.serverOrigin,
      window: () => this.window.window,
      showWindow: () => this.show(),
      setBadge: (count) => this.badge.set(count),
      icon: this.asset("icon.png"),
      log: this.log,
      browser: this.browser.browsers,
    });
    this.exposeForTests();
    await this.open();
  }

  /** Connect to (or start) the server and load the UI. */
  private async open(): Promise<void> {
    if (this.quitting) return;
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
        onUnexpectedExit: (code) => void this.onServerExit(code),
        log: this.log,
      });
      if (this.quitting) {
        await this.conn.server?.stop({ stopRunner: false });
        return;
      }
    } catch (error) {
      if (this.quitting) return;
      this.log(`app: no server: ${String(error)}`);
      await dialog.showMessageBox({
        type: "error",
        title: "AgentFlow Desk could not start",
        message: "AgentFlow Desk could not start its server.",
        detail: `${error instanceof Error ? error.message : String(error)}\n\nSee ${homeFiles(this.args.home).logs}.`,
      });
      app.quit();
      return;
    } finally {
      if (!this.startingServer?.pid) this.startingServer = null;
      this.connectAbort = null;
    }
    if (this.quitting) return;
    this.conn.server?.send({ type: "update.state", state: this.updates.state });
    this.browser.connect(this.conn);
    await this.window.load(launchUrl(this.conn, this.pendingPath ?? "/"));
    if (this.quitting) return;
    this.pendingPath = null;
    this.loaded = true;
    this.monitor?.stop();
    this.monitor = new ActivityMonitor({
      baseUrl: this.conn.url,
      token: this.conn.token,
      onChange: (status) => this.onStatus(status),
    });
    this.monitor.start();
    if (!this.conn.server && DEFAULT_AFDESK_FLAGS.selfUpdate) this.startStandaloneUpdates();
  }

  show(): void {
    this.window?.show();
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
        this.connectAbort?.abort();
        const toStop = [
          ...new Set(
            [this.conn?.server, this.startingServer].filter((s): s is ServerProcess => Boolean(s)),
          ),
        ];
        try {
          await Promise.all(toStop.map((s) => s.stop({ stopRunner: false })));
        } finally {
          if (!this.startingServer?.pid) this.startingServer = null;
        }
        this.tray?.destroy();
      } catch (error) {
        // A failed step must not leave the app unable to quit.
        this.log(`app: while quitting: ${String(error)}`);
      }
      this.quitReady = true;
      app.quit();
    })();
  }

  /** Before the installer runs: stop the server and drain the runner (as `codeden stop`). */
  private async prepareInstall(): Promise<void> {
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
    if (code === 0) {
      // Stopped on purpose (`codeden stop` from a terminal): quit with it.
      this.log("app: the server was stopped; quitting");
      app.quit();
      return;
    }
    const { response } = await dialog.showMessageBox({
      type: "error",
      title: "AgentFlow Desk",
      message: "The AgentFlow Desk server stopped unexpectedly.",
      detail: `Agents keep running in the runner. See ${homeFiles(this.args.home).logs}.`,
      buttons: ["Restart", "Quit"],
      defaultId: 0,
    });
    if (response === 0) await this.open();
    else app.quit();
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
    const tick = () => {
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
      title: `AgentFlow Desk ${state.latest} is ${state.phase === "downloaded" ? "ready" : "available"}`,
      body:
        state.phase === "downloaded"
          ? "It installs when you quit AgentFlow Desk, or choose Restart to update in the tray menu."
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
      nativeBrowser: true,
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
      quit: () => app.quit(),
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
    };
  }
}

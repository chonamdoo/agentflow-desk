import { randomBytes } from "node:crypto";
import { constants } from "node:fs";
import { lstat, mkdir, open, rename, unlink } from "node:fs/promises";
import { dirname } from "node:path";
import { BrowserWindow, nativeTheme, type Rectangle, type Session, screen, shell } from "electron";
import { applyContentSecurityPolicy } from "./content-security";
import { allowPermission, externalUrl, isServerUrl, redactToken } from "./security";
import { readWindowState, restoreBounds, type WindowState } from "./window-state";
import { WindowZoom, type ZoomCommand } from "./zoom";

export interface MainWindowOptions {
  preload: string;
  icon: string;
  /** `<home>/desktop/window-state.json`. */
  stateFile: string;
  show: boolean;
  /** Close hides the window instead (keep running in the tray); read on every close. */
  hideOnClose: () => boolean;
  log: (message: string) => void;
  quit: () => void;
  onRendererGone: (details: Electron.RenderProcessGoneDetails, retry: boolean) => void;
  session?: Session;
}

/**
 * The CodeDen window (§17): the server's own UI, sandboxed and context-isolated, with only the
 * preload bridge. It can't navigate away from the server's origin; links open in the system
 * browser. It remembers its bounds and zoom, and hides to the tray on close when the setting
 * says so.
 */
export class MainWindow {
  readonly window: BrowserWindow;
  private readonly zoomControl: WindowZoom;
  private origin: string | null = null;
  private quitting = false;
  private lastRendererExit = -Infinity;
  private saveTimer: NodeJS.Timeout | undefined;
  private pendingState: WindowState | null = null;
  private writeLoop: Promise<void> | null = null;
  private lastWrittenPayload: string | null = null;
  private loggedSymlinkRefusal = false;

  constructor(private readonly opts: MainWindowOptions) {
    const saved = readWindowState(opts.stateFile);
    // The primary display first: the default size is fitted to it.
    const displays = screen.getAllDisplays().map((d) => d.workArea);
    const bounds = restoreBounds(saved, [screen.getPrimaryDisplay().workArea, ...displays]);
    this.window = new BrowserWindow({
      x: bounds.x,
      y: bounds.y,
      width: bounds.width,
      height: bounds.height,
      minWidth: 900,
      minHeight: 600,
      show: false,
      title: "AgentFlow",
      icon: opts.icon,
      backgroundColor: nativeTheme.shouldUseDarkColors ? "#0b0d10" : "#ffffff",
      autoHideMenuBar: process.platform !== "darwin",
      webPreferences: {
        preload: opts.preload,
        contextIsolation: true,
        sandbox: true,
        nodeIntegration: false,
        webSecurity: true,
        spellcheck: true,
        // Keep the live connection and notifications timely while hidden in the tray.
        backgroundThrottling: false,
        ...(opts.session ? { session: opts.session } : {}),
      },
    });
    if (bounds.maximized) this.window.maximize();
    this.zoomControl = new WindowZoom(this.window.webContents, saved?.zoomFactor, () =>
      this.scheduleSaveState(),
    );
    this.window.once("ready-to-show", () => {
      if (opts.show) this.show();
    });
    this.window.webContents.on("render-process-gone", (_event, details) => {
      opts.log(`window: renderer exited (code ${details.exitCode}, reason ${details.reason})`);
      const now = performance.now();
      const retry = now - this.lastRendererExit >= 30_000;
      this.lastRendererExit = now;
      if (!this.quitting) opts.onRendererGone(details, retry);
    });
    this.guard();
    this.trackBounds();
  }

  /** Zoom the UI in or out a step, or back to 100% (View menu); saved with the window state. */
  zoom(command: ZoomCommand): void {
    if (!this.window.isDestroyed()) this.zoomControl.apply(command);
  }

  get zoomFactor(): number {
    return this.zoomControl.factor;
  }

  /** Load the server's UI (the launch URL authenticates and is replaced by a redirect). */
  async load(url: string): Promise<void> {
    this.origin = new URL(url).origin;
    try {
      await this.window.loadURL(url);
    } catch (error) {
      // The error quotes the launch URL, which carries the install token.
      throw new Error(redactToken(String(error)));
    }
  }

  async showRecovery(): Promise<void> {
    if (this.quitting || this.window.isDestroyed()) return;
    const menuHint = process.platform === "darwin" ? "" : "Press Alt to show the menu bar. ";
    const page = `<!doctype html><meta charset="utf-8"><title>AgentFlow</title>
      <h1>AgentFlow could not load</h1>
      <p>${menuHint}In the Help menu, choose Retry Loading AgentFlow or Export Diagnostics.</p>`;
    try {
      await this.window.loadURL(`data:text/html;charset=utf-8,${encodeURIComponent(page)}`);
    } catch {
      this.opts.log("window: could not show the recovery page");
      return;
    }
    if (this.opts.show && !this.window.isVisible()) this.show();
  }

  get serverOrigin(): string | null {
    return this.origin;
  }

  isDestroyed(): boolean {
    return this.window.isDestroyed() || this.window.webContents.isDestroyed();
  }

  show(): void {
    if (this.window.isDestroyed()) return;
    if (this.window.isMinimized()) this.window.restore();
    this.window.show();
    this.window.focus();
  }

  /** Let the next close really close (Quit). */
  allowClose(): void {
    this.quitting = true;
    void this.flushState().catch(() => undefined);
  }

  flushState(): Promise<void> {
    this.clearSaveTimer();
    const snapshot = this.captureState();
    if (snapshot !== null) {
      this.pendingState = snapshot;
    }
    if (this.writeLoop === null && this.pendingState !== null) {
      this.writeLoop = this.drainStateWrites();
    }
    return this.writeLoop ?? Promise.resolve();
  }

  /** Lock navigation to the server and hand everything else to the OS. */
  private guard(): void {
    const contents = this.window.webContents;
    contents.setWindowOpenHandler(({ url }) => {
      const external = externalUrl(url);
      if (external && !(this.origin && isServerUrl(url, this.origin))) {
        void shell.openExternal(external);
      }
      return { action: "deny" };
    });
    contents.on("will-navigate", (event, url) => {
      if (this.origin && isServerUrl(url, this.origin)) return;
      event.preventDefault();
      const external = externalUrl(url);
      if (external) void shell.openExternal(external);
    });
    contents.on("will-attach-webview", (event) => event.preventDefault());
    const session = contents.session;
    applyContentSecurityPolicy(session, () => this.origin);
    session.setPermissionRequestHandler((wc, permission, callback, details) => {
      const media = "mediaTypes" in details ? (details.mediaTypes ?? []) : [];
      const ok =
        this.origin !== null && allowPermission(permission, wc.getURL(), this.origin, media);
      if (!ok) this.opts.log(`window: denied permission ${permission}`);
      callback(ok);
    });
    session.setPermissionCheckHandler((_wc, permission, requestingOrigin) =>
      this.origin === null
        ? false
        : allowPermission(
            permission,
            requestingOrigin,
            this.origin,
            permission === "media" ? ["audio"] : [],
          ),
    );
  }

  private trackBounds(): void {
    const schedule = () => this.scheduleSaveState();
    for (const event of ["resize", "move", "maximize", "unmaximize"] as const) {
      this.window.on(event as "resize", schedule);
    }
    this.window.on("close", (event) => {
      void this.flushState().catch(() => undefined);
      if (this.quitting) return;
      event.preventDefault();
      // Keep running in the tray, or (with that setting off) closing the window quits.
      if (this.opts.hideOnClose()) this.window.hide();
      else this.opts.quit();
    });
    this.window.on("closed", () => {
      this.clearSaveTimer();
    });
  }

  private clearSaveTimer(): void {
    if (this.saveTimer !== undefined) {
      clearTimeout(this.saveTimer);
      this.saveTimer = undefined;
    }
  }

  private scheduleSaveState(): void {
    this.clearSaveTimer();
    this.saveTimer = setTimeout(() => {
      this.saveTimer = undefined;
      void this.flushState().catch(() => undefined);
    }, 400);
  }

  private captureState(): WindowState | null {
    if (this.window.isDestroyed() || this.window.isMinimized()) return null;
    const b: Rectangle = this.window.isMaximized()
      ? this.window.getNormalBounds()
      : this.window.getBounds();
    return {
      ...b,
      maximized: this.window.isMaximized(),
      zoomFactor: this.zoomControl.factor,
    };
  }

  private async drainStateWrites(): Promise<void> {
    try {
      while (this.pendingState !== null) {
        const next = this.pendingState;
        this.pendingState = null;
        await this.writeStateAtomically(next);
      }
    } finally {
      this.writeLoop = null;
    }
  }

  private async writeStateAtomically(state: WindowState): Promise<void> {
    const serialized = JSON.stringify(state);
    if (serialized === this.lastWrittenPayload) return;
    const tmpFile = `${this.opts.stateFile}.${process.pid}.${randomBytes(8).toString("hex")}.tmp`;
    let wroteTmp = false;
    try {
      const existing = await lstat(this.opts.stateFile).catch((error: NodeJS.ErrnoException) => {
        if (error.code === "ENOENT") return null;
        throw error;
      });
      if (existing?.isSymbolicLink()) {
        if (!this.loggedSymlinkRefusal) {
          this.loggedSymlinkRefusal = true;
          this.opts.log(
            `window: could not save its state: refusing to overwrite symbolic link at ${this.opts.stateFile}`,
          );
        }
        return;
      }
      await mkdir(dirname(this.opts.stateFile), { recursive: true });
      const openFlags =
        constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | (constants.O_NOFOLLOW ?? 0);
      const handle = await open(tmpFile, openFlags, 0o600);
      wroteTmp = true;
      try {
        await handle.writeFile(serialized, "utf8");
        await handle.sync();
      } finally {
        await handle.close();
      }
      await this.renameWithRetry(tmpFile, this.opts.stateFile);
      wroteTmp = false;
      this.lastWrittenPayload = serialized;
      this.loggedSymlinkRefusal = false;
    } catch (error) {
      if (wroteTmp) {
        await unlink(tmpFile).catch(() => undefined);
      }
      this.opts.log(`window: could not save its state: ${String(error)}`);
      throw error;
    }
  }

  private async renameWithRetry(from: string, to: string): Promise<void> {
    const maxAttempts = process.platform === "win32" ? 4 : 1;
    for (let attempt = 1; attempt <= maxAttempts; attempt += 1) {
      try {
        await rename(from, to);
        return;
      } catch (error) {
        const code = (error as NodeJS.ErrnoException).code;
        const retryable = code === "EPERM" || code === "EACCES" || code === "EBUSY";
        if (!retryable || attempt >= maxAttempts) throw error;
        await new Promise((resolveDelay) => setTimeout(resolveDelay, attempt * 10));
      }
    }
  }
}

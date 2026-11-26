import { randomUUID } from "node:crypto";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { basename, join, resolve, sep } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import {
  BOT_BROWSER_INTERACT_CAPABILITY,
  BOT_BROWSER_READ_CAPABILITY,
  type BotBrowserCapabilityConfig,
  BotBrowserCapabilityConfigSchema,
  type BotBrowserScreenshotEvent,
  type BotBrowserStepEvent,
  type BotBrowserWallEvent,
} from "@codeden/contracts";
import type { BotRealtimeBroadcaster } from "../../realtime/bot-events";
import { BotBrowserEgressProxy } from "./egress-proxy";
import {
  BotBrowserError,
  type BotBrowserLaunchOptions,
  type LaunchedBotBrowser,
  launchBotChromium,
} from "./launcher";
import { type BotBrowserPosixIdentity, killVerifiedBotBrowserTree } from "./process-tree";
import { BotBrowserSession } from "./session";

const DEFAULT_CONTEXT_IDLE_MS = 120_000;
const DEFAULT_BROWSER_IDLE_MS = 30_000;
const MAX_SCREENSHOT_BYTES = 8 * 1024 * 1024;
const SAFE_ID_PATTERN = /^[a-zA-Z0-9_-]{1,128}$/;

export interface BotBrowserManagerOptions {
  readonly homeDir: string;
  readonly db?: DatabaseSync;
  readonly broadcaster?: BotRealtimeBroadcaster;
  readonly reservedPorts?: () => ReadonlySet<number> | readonly number[];
  readonly contextIdleMs?: number;
  readonly browserIdleMs?: number;
  readonly allowDownloadedChromium?: boolean;
  readonly proxyFactory?: () => Promise<BotBrowserEgressProxy>;
  readonly launchBrowser?: (opts: BotBrowserLaunchOptions) => Promise<LaunchedBotBrowser>;
  readonly log?: (message: string) => void;
}

export interface BotBrowserPolicyConfig extends BotBrowserCapabilityConfig {
  readonly hasRead: boolean;
  readonly hasInteract: boolean;
}

export interface SavedBrowserScreenshotArtifact {
  readonly artifactId: string;
  readonly path: string;
  readonly sizeBytes: number;
}

interface TrackedProcess {
  readonly pid: number;
  readonly posixIdentity: BotBrowserPosixIdentity | null;
}

interface ManagedSessionEntry {
  readonly session: BotBrowserSession;
  readonly dedicatedBrowser: LaunchedBotBrowser | null;
  idleTimer: ReturnType<typeof setTimeout> | null;
}

const HOST_FORBIDDEN_DIRS = [
  "Library/Application Support/Google/Chrome",
  "Library/Application Support/Microsoft Edge",
  "Library/Safari",
  ".config/google-chrome",
  ".config/chromium",
  ".claude",
  ".codex",
  "vault",
];

function sanitizeSafeId(value: string, label: string): string {
  const trimmed = value.trim();
  if (!SAFE_ID_PATTERN.test(trimmed)) {
    throw new BotBrowserError("invalid_identifier", `Invalid ${label}`);
  }
  return trimmed;
}

function ensurePrivateDir(dirPath: string): void {
  mkdirSync(dirPath, { recursive: true, mode: 0o700 });
  chmodSync(dirPath, 0o700);
}

function assertStrictlyInsideRoot(rootDir: string, candidatePath: string): string {
  ensurePrivateDir(rootDir);
  const rootReal = realpathSync(rootDir);
  const targetReal = realpathSync(candidatePath);
  if (targetReal !== rootReal && !targetReal.startsWith(`${rootReal}${sep}`)) {
    throw new BotBrowserError("unsafe_browser_path", "Browser path escapes managed workspace root");
  }
  return targetReal;
}

function assertIsolatedFromHostProfiles(homeDir: string, profileDir: string): void {
  const normalizedHome = resolve(homeDir);
  const normalizedProfile = resolve(profileDir);
  for (const forbidden of HOST_FORBIDDEN_DIRS) {
    const blocked = resolve(normalizedHome, forbidden);
    if (normalizedProfile === blocked || normalizedProfile.startsWith(`${blocked}${sep}`)) {
      throw new BotBrowserError(
        "unsafe_browser_path",
        "Bot browser profile must stay isolated from host browser and secret directories",
      );
    }
  }
}

export class BotBrowserManager {
  readonly homeDir: string;
  readonly profilesRoot: string;
  readonly artifactsRoot: string;
  private readonly contextIdleMs: number;
  private readonly browserIdleMs: number;
  private readonly sessions = new Map<string, ManagedSessionEntry>();
  private readonly trackedProcesses = new Map<number, TrackedProcess>();
  private proxy: BotBrowserEgressProxy | null = null;
  private sharedBrowser: LaunchedBotBrowser | null = null;
  private sharedBrowserStarting: Promise<LaunchedBotBrowser> | null = null;
  private browserIdleTimer: ReturnType<typeof setTimeout> | null = null;
  private shutdownInProgress = false;

  constructor(readonly opts: BotBrowserManagerOptions) {
    this.homeDir = resolve(opts.homeDir);
    this.profilesRoot = join(this.homeDir, "bot-profiles");
    this.artifactsRoot = join(this.homeDir, "bot-browser-artifacts");
    this.contextIdleMs = opts.contextIdleMs ?? DEFAULT_CONTEXT_IDLE_MS;
    this.browserIdleMs = opts.browserIdleMs ?? DEFAULT_BROWSER_IDLE_MS;
    ensurePrivateDir(this.profilesRoot);
    ensurePrivateDir(this.artifactsRoot);
    this.pruneStaleEphemeralProfiles();
  }

  private pruneStaleEphemeralProfiles(): void {
    const ephemeralDir = join(this.profilesRoot, "_ephemeral");
    if (existsSync(ephemeralDir)) {
      rmSync(ephemeralDir, { recursive: true, force: true });
    }
  }

  resolveBotProfileDir(botId: string): string {
    const safeBotId = sanitizeSafeId(botId, "botId");
    const botRoot = join(this.profilesRoot, safeBotId);
    const profileDir = join(botRoot, "chromium");
    ensurePrivateDir(profileDir);
    assertStrictlyInsideRoot(this.profilesRoot, profileDir);
    assertIsolatedFromHostProfiles(this.homeDir, profileDir);
    return profileDir;
  }

  readBotPolicyConfig(botId: string): BotBrowserPolicyConfig {
    if (!this.opts.db) {
      return {
        hasRead: true,
        hasInteract: false,
        enabled: true,
        allowInteract: false,
        dedicatedProfile: false,
        headed: false,
        allowedOrigins: [],
      };
    }

    const rows = this.opts.db
      .prepare("SELECT capability, scope_json FROM bot_capabilities WHERE bot_id = ?")
      .all(botId) as Array<{ capability: string; scope_json: string }>;

    let hasRead = false;
    let hasInteract = false;
    let parsedScope: Record<string, unknown> = {};

    for (const row of rows) {
      if (row.capability === BOT_BROWSER_READ_CAPABILITY) {
        hasRead = true;
        try {
          const parsed = JSON.parse(row.scope_json);
          if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
            parsedScope = parsed as Record<string, unknown>;
          }
        } catch {
          parsedScope = {};
        }
      } else if (row.capability === BOT_BROWSER_INTERACT_CAPABILITY) {
        hasInteract = true;
      }
    }

    const config = BotBrowserCapabilityConfigSchema.parse({
      enabled: hasRead,
      allowInteract: hasInteract,
      dedicatedProfile: parsedScope.dedicatedProfile === true,
      headed: parsedScope.headed === true,
      allowedOrigins: Array.isArray(parsedScope.allowedOrigins) ? parsedScope.allowedOrigins : [],
    });

    return {
      ...config,
      hasRead,
      hasInteract,
    };
  }

  private async ensureProxy(): Promise<BotBrowserEgressProxy> {
    if (this.proxy) {
      return this.proxy;
    }
    const created = this.opts.proxyFactory
      ? await this.opts.proxyFactory()
      : new BotBrowserEgressProxy({
          reservedPorts: this.opts.reservedPorts,
        });
    if (!created.isRunning) {
      await created.start();
    }
    this.proxy = created;
    return created;
  }

  private trackProcess(launched: LaunchedBotBrowser): void {
    if (typeof launched.pid === "number" && launched.pid > 0) {
      this.trackedProcesses.set(launched.pid, {
        pid: launched.pid,
        posixIdentity: launched.posixIdentity,
      });
    }
  }

  private async ensureSharedBrowser(headed: boolean): Promise<LaunchedBotBrowser> {
    if (this.browserIdleTimer) {
      clearTimeout(this.browserIdleTimer);
      this.browserIdleTimer = null;
    }
    if (this.sharedBrowser?.browser?.isConnected()) {
      return this.sharedBrowser;
    }
    if (this.sharedBrowserStarting) {
      return this.sharedBrowserStarting;
    }

    const startPromise = (async () => {
      const proxy = await this.ensureProxy();
      const launcher = this.opts.launchBrowser ?? launchBotChromium;
      const launched = await launcher({
        headed,
        allowDownloadedChromium: this.opts.allowDownloadedChromium,
        proxy,
        log: this.opts.log,
      });
      if (!launched.browser) {
        throw new BotBrowserError(
          "browser_launch_failed",
          "Shared Chromium instance failed to start",
        );
      }
      this.trackProcess(launched);
      this.sharedBrowser = launched;
      launched.browser.on("disconnected", () => {
        if (this.sharedBrowser === launched) {
          this.sharedBrowser = null;
        }
      });
      return launched;
    })();

    this.sharedBrowserStarting = startPromise;
    try {
      return await startPromise;
    } finally {
      this.sharedBrowserStarting = null;
    }
  }

  private scheduleContextIdle(botId: string): void {
    const entry = this.sessions.get(botId);
    if (!entry) return;
    if (entry.idleTimer) {
      clearTimeout(entry.idleTimer);
    }
    if (this.contextIdleMs <= 0) return;
    entry.idleTimer = setTimeout(() => {
      void this.closeBot(botId, "context_idle");
    }, this.contextIdleMs);
    entry.idleTimer.unref?.();
  }

  private scheduleBrowserIdleIfEmpty(): void {
    if (this.sessions.size > 0 || this.browserIdleMs <= 0 || this.shutdownInProgress) {
      return;
    }
    if (this.browserIdleTimer) {
      clearTimeout(this.browserIdleTimer);
    }
    this.browserIdleTimer = setTimeout(() => {
      void this.closeSharedBrowser();
    }, this.browserIdleMs);
    this.browserIdleTimer.unref?.();
  }

  private async closeSharedBrowser(): Promise<void> {
    if (this.browserIdleTimer) {
      clearTimeout(this.browserIdleTimer);
      this.browserIdleTimer = null;
    }
    const current = this.sharedBrowser;
    this.sharedBrowser = null;
    if (!current) return;
    await current.browser?.close().catch(() => undefined);
    if (current.pid) {
      if (current.posixIdentity) {
        await killVerifiedBotBrowserTree(current.posixIdentity, 300);
      }
      this.trackedProcesses.delete(current.pid);
    }
  }

  async getOrCreateSession(
    botId: string,
    overrideConfig?: Partial<BotBrowserCapabilityConfig>,
  ): Promise<BotBrowserSession> {
    if (this.shutdownInProgress) {
      throw new BotBrowserError("browser_shutting_down", "Browser manager is shutting down");
    }
    const safeBotId = sanitizeSafeId(botId, "botId");
    const existing = this.sessions.get(safeBotId);
    if (existing && !existing.session.isClosed) {
      existing.session.touch();
      this.scheduleContextIdle(safeBotId);
      return existing.session;
    }

    const policy = this.readBotPolicyConfig(safeBotId);
    const dedicatedProfile = overrideConfig?.dedicatedProfile ?? policy.dedicatedProfile;
    const headed = overrideConfig?.headed ?? policy.headed;
    const allowedOrigins = overrideConfig?.allowedOrigins ?? policy.allowedOrigins;

    const proxy = await this.ensureProxy();
    let session: BotBrowserSession;
    let dedicatedBrowser: LaunchedBotBrowser | null = null;

    if (dedicatedProfile) {
      const userDataDir = this.resolveBotProfileDir(safeBotId);
      const launcher = this.opts.launchBrowser ?? launchBotChromium;
      dedicatedBrowser = await launcher({
        headed,
        allowDownloadedChromium: this.opts.allowDownloadedChromium,
        proxy,
        userDataDir,
        log: this.opts.log,
      });
      if (!dedicatedBrowser.persistentContext) {
        throw new BotBrowserError(
          "browser_launch_failed",
          "Persistent Chromium context failed to start",
        );
      }
      this.trackProcess(dedicatedBrowser);
      session = new BotBrowserSession({
        botId: safeBotId,
        context: dedicatedBrowser.persistentContext,
        allowedOrigins,
        reservedPorts: this.opts.reservedPorts,
        ownsContext: true,
      });
    } else {
      const shared = await this.ensureSharedBrowser(headed);
      const browser = shared.browser;
      if (!browser) {
        throw new BotBrowserError(
          "browser_launch_failed",
          "Shared Chromium instance is unavailable",
        );
      }
      const context = await browser.newContext({
        acceptDownloads: false,
        permissions: [],
        ignoreHTTPSErrors: false,
        viewport: { width: 1280, height: 800 },
      });
      session = new BotBrowserSession({
        botId: safeBotId,
        context,
        allowedOrigins,
        reservedPorts: this.opts.reservedPorts,
        ownsContext: true,
      });
    }

    const entry: ManagedSessionEntry = {
      session,
      dedicatedBrowser,
      idleTimer: null,
    };
    this.sessions.set(safeBotId, entry);
    this.scheduleContextIdle(safeBotId);
    return session;
  }

  touchSession(botId: string): void {
    const safeBotId = sanitizeSafeId(botId, "botId");
    const entry = this.sessions.get(safeBotId);
    if (!entry) return;
    entry.session.touch();
    this.scheduleContextIdle(safeBotId);
  }

  getActiveSession(botId: string): BotBrowserSession | null {
    const safeBotId = sanitizeSafeId(botId, "botId");
    const entry = this.sessions.get(safeBotId);
    if (!entry || entry.session.isClosed) return null;
    return entry.session;
  }

  saveScreenshotArtifact(botId: string, png: Buffer): SavedBrowserScreenshotArtifact {
    const safeBotId = sanitizeSafeId(botId, "botId");
    if (png.length === 0 || png.length > MAX_SCREENSHOT_BYTES) {
      throw new BotBrowserError("invalid_screenshot", "Screenshot size out of bounds");
    }
    const botArtifactsDir = join(this.artifactsRoot, safeBotId);
    ensurePrivateDir(botArtifactsDir);
    assertStrictlyInsideRoot(this.artifactsRoot, botArtifactsDir);

    const artifactId = `shot_${randomUUID().replaceAll("-", "")}`;
    const targetPath = join(botArtifactsDir, `${artifactId}.png`);
    writeFileSync(targetPath, png, { mode: 0o600 });
    chmodSync(targetPath, 0o600);
    return {
      artifactId,
      path: targetPath,
      sizeBytes: png.length,
    };
  }

  readScreenshotArtifact(botId: string, artifactId: string): Buffer | null {
    const safeBotId = sanitizeSafeId(botId, "botId");
    const safeArtifactId = sanitizeSafeId(artifactId, "artifactId");
    const botArtifactsDir = join(this.artifactsRoot, safeBotId);
    const candidate = join(botArtifactsDir, `${safeArtifactId}.png`);
    if (!existsSync(candidate)) {
      return null;
    }
    const verified = assertStrictlyInsideRoot(this.artifactsRoot, candidate);
    if (basename(verified) !== `${safeArtifactId}.png`) {
      throw new BotBrowserError("unsafe_browser_path", "Artifact basename mismatch");
    }
    return readFileSync(verified);
  }

  emitStep(event: BotBrowserStepEvent): void {
    this.opts.broadcaster?.emitBrowserStep(event);
  }

  emitScreenshot(event: BotBrowserScreenshotEvent): void {
    this.opts.broadcaster?.emitBrowserScreenshot(event);
  }

  emitWall(event: BotBrowserWallEvent): void {
    this.opts.broadcaster?.emitBrowserWall(event);
  }

  trackedPidCount(): number {
    return this.trackedProcesses.size;
  }

  activeSessionCount(): number {
    return this.sessions.size;
  }

  async closeBot(botId: string, _reason = "closed"): Promise<boolean> {
    const safeBotId = sanitizeSafeId(botId, "botId");
    const entry = this.sessions.get(safeBotId);
    if (!entry) {
      return false;
    }
    this.sessions.delete(safeBotId);
    if (entry.idleTimer) {
      clearTimeout(entry.idleTimer);
      entry.idleTimer = null;
    }
    await entry.session.close();
    if (entry.dedicatedBrowser) {
      await entry.dedicatedBrowser.persistentContext?.close().catch(() => undefined);
      await entry.dedicatedBrowser.browser?.close().catch(() => undefined);
      if (entry.dedicatedBrowser.pid) {
        if (entry.dedicatedBrowser.posixIdentity) {
          await killVerifiedBotBrowserTree(entry.dedicatedBrowser.posixIdentity, 300);
        }
        this.trackedProcesses.delete(entry.dedicatedBrowser.pid);
      }
    }
    this.scheduleBrowserIdleIfEmpty();
    return true;
  }

  async killAll(_reason = "shutdown"): Promise<void> {
    this.shutdownInProgress = true;
    try {
      if (this.browserIdleTimer) {
        clearTimeout(this.browserIdleTimer);
        this.browserIdleTimer = null;
      }
      const botIds = [...this.sessions.keys()];
      await Promise.all(botIds.map((botId) => this.closeBot(botId, _reason)));
      await this.closeSharedBrowser();

      for (const proc of [...this.trackedProcesses.values()]) {
        if (proc.posixIdentity) {
          await killVerifiedBotBrowserTree(proc.posixIdentity, 300);
        }
        this.trackedProcesses.delete(proc.pid);
      }

      if (this.proxy) {
        const proxy = this.proxy;
        this.proxy = null;
        await proxy.stop().catch(() => undefined);
      }
    } finally {
      this.shutdownInProgress = false;
    }
  }
}

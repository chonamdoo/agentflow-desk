import { createHash, randomBytes, randomUUID, timingSafeEqual } from "node:crypto";
import {
  closeSync,
  constants,
  fchmodSync,
  mkdirSync,
  openSync,
  readFileSync,
  renameSync,
  rmSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import type { Server as HttpServer } from "node:http";
import { dirname } from "node:path";
import {
  CODEDEN_VERSION,
  MOBILE_SESSION_DAYS,
  type MobileScope,
  type PairExchangeResponse,
  type RemoteSessionRecord,
  type TailscaleEnvironmentInfo,
  type TailscalePairResponse,
  type TailscaleServeState,
  type TailscaleStatus,
  type WsTicketResponse,
} from "@codeden/contracts";
import { matchesBearerBoundHost, normalizeHostHeader } from "../security";
import { conflict, featureDisabledError, forbidden } from "../services/errors";
import type { AuthenticatedMobileSession } from "./ingress";
import { HttpListener } from "./listener";
import type { RemoteAccessStore } from "./store";
import {
  formatTailscaleBaseUrl,
  formatTailscaleHost,
  TailscaleCliError,
  TailscaleServeAdapter,
  type TailscaleServeAdapterOptions,
  TailscaleServeCollisionError,
} from "./tailscale";

const DEFAULT_SERVE_PORT = 443;
const PAIRING_TTL_MS = 120_000;
const PAIRING_MAX_FAILED_ATTEMPTS = 5;
const EXCHANGE_WINDOW_MS = 60_000;
const EXCHANGE_MAX_PER_WINDOW = 10;
const EXCHANGE_GLOBAL_MAX_PER_WINDOW = 60;
const MAX_EXCHANGE_PEER_BUCKETS = 256;
const WS_TICKET_TTL_MS = 30_000;
const MAX_ACTIVE_WS_TICKETS = 256;
const HEALTH_CHECK_INTERVAL_MS = 30_000;
const PAIRING_CODE_PREFIX = "afp_";
const WS_TICKET_PREFIX = "wsk_";

interface ActivePairingGrant {
  readonly pairId: string;
  readonly codeHash: Buffer;
  readonly scope: MobileScope;
  readonly boundHost: string;
  readonly hostId: string;
  readonly expiresAt: number;
  failedAttempts: number;
}

interface WsTicketEntry {
  readonly sessionId: string;
  readonly scope: MobileScope;
  readonly boundHost: string;
  readonly expiresAt: number;
}

export interface PendingServeCleanup {
  readonly magicDnsName: string;
  readonly servePort: number;
  readonly targetPort: number;
}

export interface TailscaleServeDesiredState {
  readonly desired: boolean;
  readonly servePort: number;
}

export interface TailscaleMobileManagerOptions {
  readonly httpServer: HttpServer;
  readonly store: RemoteAccessStore;
  readonly featureEnabled: boolean;
  readonly getHostId: () => Promise<string> | string;
  readonly pendingCleanupFile?: string;
  readonly desiredStateFile?: string;
  readonly adapter?: TailscaleServeAdapter;
  readonly adapterOptions?: TailscaleServeAdapterOptions;
  readonly now?: () => number;
  readonly onRecordSecurityEvent?: (address: string, reason: string) => void;
  readonly onCloseSessionWs?: (sessionId: string) => void;
  readonly onCloseAllMobileWs?: () => void;
  readonly log?: (message: string) => void;
}

export type PairExchangeOutcome =
  | { readonly ok: true; readonly response: PairExchangeResponse }
  | {
      readonly ok: false;
      readonly status: 401 | 410 | 429;
      readonly code: "invalid_pairing_code" | "pairing_code_burned" | "rate_limited";
      readonly message: string;
      readonly retryAfterSec?: number;
    };

function sha256Buf(value: string): Buffer {
  return createHash("sha256").update(value).digest();
}

function sha256Hex(value: string): string {
  return createHash("sha256").update(value).digest("hex");
}

function hashesEqual(a: Buffer, b: Buffer): boolean {
  return a.length === b.length && timingSafeEqual(a, b);
}

function isValidPort(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 1 && value <= 65535;
}

function loadPendingServeCleanup(
  filePath: string | undefined,
  log: (message: string) => void,
): PendingServeCleanup | null {
  if (!filePath) return null;
  let raw: string;
  try {
    raw = readFileSync(filePath, "utf8");
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return null;
    log(`tailscale pending cleanup read failed: ${String(error)}`);
    return null;
  }
  try {
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    if (
      parsed &&
      typeof parsed === "object" &&
      typeof parsed.magicDnsName === "string" &&
      parsed.magicDnsName.trim().length > 0 &&
      isValidPort(parsed.servePort) &&
      isValidPort(parsed.targetPort)
    ) {
      return {
        magicDnsName: parsed.magicDnsName.trim(),
        servePort: parsed.servePort,
        targetPort: parsed.targetPort,
      };
    }
  } catch (error) {
    log(`tailscale pending cleanup parse failed: ${String(error)}`);
  }
  return null;
}

function writeAtomicPrivateJson(
  filePath: string,
  payload: unknown,
  label: string,
  log: (message: string) => void,
): void {
  const tmpPath = `${filePath}.${process.pid}.${randomBytes(8).toString("hex")}.tmp`;
  try {
    mkdirSync(dirname(filePath), { recursive: true, mode: 0o700 });
    const flags =
      constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | (constants.O_NOFOLLOW ?? 0);
    const fd = openSync(tmpPath, flags, 0o600);
    try {
      writeFileSync(fd, `${JSON.stringify(payload)}\n`, "utf8");
      try {
        fchmodSync(fd, 0o600);
      } catch (error) {
        log(`${label} chmod skipped: ${String(error)}`);
      }
    } finally {
      closeSync(fd);
    }
    renameSync(tmpPath, filePath);
  } catch (error) {
    try {
      unlinkSync(tmpPath);
    } catch (unlinkError) {
      log(`${label} temp file not removed: ${String(unlinkError)}`);
    }
    log(`${label} write failed: ${String(error)}`);
  }
}

function persistPendingServeCleanup(
  filePath: string | undefined,
  target: PendingServeCleanup | null,
  log: (message: string) => void,
): void {
  if (!filePath) return;
  if (target === null) {
    try {
      rmSync(filePath, { force: true });
    } catch (error) {
      log(`tailscale pending cleanup delete failed: ${String(error)}`);
    }
    return;
  }
  writeAtomicPrivateJson(filePath, target, "tailscale pending cleanup", log);
}

function loadDesiredServeState(
  filePath: string | undefined,
  log: (message: string) => void,
): TailscaleServeDesiredState | null {
  if (!filePath) return null;
  let raw: string;
  try {
    raw = readFileSync(filePath, "utf8");
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return null;
    log(`tailscale desired state read failed: ${String(error)}`);
    return null;
  }
  try {
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    if (parsed && typeof parsed === "object" && typeof parsed.desired === "boolean") {
      const servePort = isValidPort(parsed.servePort) ? parsed.servePort : DEFAULT_SERVE_PORT;
      return { desired: parsed.desired, servePort };
    }
  } catch (error) {
    log(`tailscale desired state parse failed: ${String(error)}`);
  }
  return null;
}

function persistDesiredServeState(
  filePath: string | undefined,
  state: TailscaleServeDesiredState,
  log: (message: string) => void,
): void {
  if (!filePath) return;
  writeAtomicPrivateJson(filePath, state, "tailscale desired state", log);
}

export class TailscaleMobileManager {
  private readonly store: RemoteAccessStore;
  private readonly featureEnabled: boolean;
  private readonly getHostId: () => Promise<string> | string;
  private readonly pendingCleanupFile: string | undefined;
  private readonly desiredStateFile: string | undefined;
  private readonly adapter: TailscaleServeAdapter;
  private readonly now: () => number;
  private readonly onRecordSecurityEvent: (address: string, reason: string) => void;
  private readonly onCloseSessionWs: (sessionId: string) => void;
  private readonly onCloseAllMobileWs: () => void;
  private readonly log: (message: string) => void;
  private readonly tsListener: HttpListener;

  private state: TailscaleServeState = "disabled";
  private magicDnsName: string | null = null;
  private servePort = DEFAULT_SERVE_PORT;
  private baseUrl: string | null = null;
  private cachedHostId: string | null = null;
  private lastError: { code: string; message: string } | null = null;
  private activeGrant: ActivePairingGrant | null = null;
  private burnedGrantUntil = 0;
  private exchangeTimestamps: number[] = [];
  private readonly exchangeTimestampsByPeer = new Map<string, number[]>();
  private routeDegraded = false;
  private readonly wsTickets = new Map<string, WsTicketEntry>();
  private healthTimer: NodeJS.Timeout | undefined;
  private transitionQueue: Promise<void> = Promise.resolve();
  private activeTransitions = 0;
  private activeDisablePromise: Promise<TailscaleStatus> | null = null;
  private activeDisableClearsDesired = false;
  private pendingServeCleanup: PendingServeCleanup | null = null;

  constructor(opts: TailscaleMobileManagerOptions) {
    this.store = opts.store;
    this.featureEnabled = opts.featureEnabled;
    this.getHostId = opts.getHostId;
    this.pendingCleanupFile = opts.pendingCleanupFile;
    this.desiredStateFile = opts.desiredStateFile;
    this.adapter = opts.adapter ?? new TailscaleServeAdapter(opts.adapterOptions);
    this.now = opts.now ?? Date.now;
    this.onRecordSecurityEvent = opts.onRecordSecurityEvent ?? (() => {});
    this.onCloseSessionWs = opts.onCloseSessionWs ?? (() => {});
    this.onCloseAllMobileWs = opts.onCloseAllMobileWs ?? (() => {});
    this.log = opts.log ?? (() => {});
    this.tsListener = new HttpListener(opts.httpServer, false, "tailscale-remote");
    this.pendingServeCleanup = loadPendingServeCleanup(this.pendingCleanupFile, this.log);
    if (this.pendingServeCleanup !== null) {
      this.lastError = {
        code: "tailscale_disable_serve_failed",
        message: "Pending Tailscale Serve route cleanup from previous session.",
      };
    }
  }

  get enabled(): boolean {
    return (
      this.featureEnabled &&
      !this.routeDegraded &&
      this.state !== "disabled" &&
      this.state !== "checking" &&
      this.state !== "degraded" &&
      this.tsListener.port > 0 &&
      this.magicDnsName !== null
    );
  }

  get probing(): boolean {
    return (
      this.featureEnabled &&
      this.state === "checking" &&
      this.tsListener.port > 0 &&
      this.magicDnsName !== null
    );
  }

  get tsIngressPort(): number | null {
    return this.tsListener.port > 0 ? this.tsListener.port : null;
  }

  expectedHost(): string | null {
    if (!this.magicDnsName) return null;
    return formatTailscaleHost(this.magicDnsName, this.servePort);
  }

  expectedOrigin(): string | null {
    return this.baseUrl;
  }

  async environmentInfo(): Promise<TailscaleEnvironmentInfo> {
    const environmentId = await this.resolveHostId();
    return {
      schema: 1,
      environmentId,
      serverVersion: CODEDEN_VERSION,
      tailscaleIngress: true,
    };
  }

  status(): TailscaleStatus {
    this.expireGrantIfNeeded();
    const pairedDeviceCount = this.mobileSessionCount();
    const currentState = this.computeState(pairedDeviceCount);
    return {
      featureEnabled: this.featureEnabled,
      state: currentState,
      enabled: this.enabled,
      magicDnsName: this.magicDnsName,
      servePort: this.servePort,
      baseUrl: this.baseUrl,
      tsIngressPort: this.tsIngressPort,
      activePairing: this.activeGrant
        ? {
            pairId: this.activeGrant.pairId,
            scope: this.activeGrant.scope,
            expiresAt: new Date(this.activeGrant.expiresAt).toISOString(),
          }
        : null,
      pairedDeviceCount,
      lastError: this.lastError,
    };
  }

  async enable(servePort = DEFAULT_SERVE_PORT): Promise<TailscaleStatus> {
    if (!this.featureEnabled) {
      throw featureDisabledError("tailscaleMobile", "Tailscale mobile access is disabled.");
    }
    if (this.activeTransitions > 0 || this.state === "checking") {
      throw conflict(
        "Tailscale mobile ingress transition is already in progress.",
        "tailscale_busy",
      );
    }
    if (this.enabled && this.servePort === servePort && this.pendingServeCleanup === null) {
      return this.status();
    }
    this.activeTransitions += 1;
    const prev = this.transitionQueue;
    const run = (async () => {
      await prev.catch(() => {});
      try {
        return await this.runEnable(servePort);
      } finally {
        this.activeTransitions -= 1;
      }
    })();
    this.transitionQueue = run.then(
      () => undefined,
      () => undefined,
    );
    return run;
  }

  private async runEnable(servePort: number): Promise<TailscaleStatus> {
    if (
      this.enabled ||
      this.routeDegraded ||
      this.tsListener.port > 0 ||
      this.pendingServeCleanup !== null
    ) {
      await this.performDisable();
    }
    this.routeDegraded = false;
    this.state = "checking";
    this.lastError = null;
    let probeTarget: {
      readonly magicDnsName: string;
      readonly servePort: number;
      readonly targetPort: number;
    } | null = null;
    try {
      const info = await this.adapter.preflight();
      const targetPort = await this.tsListener.listen(0, "127.0.0.1");
      const holder = await this.adapter.checkRootHolder({
        magicDnsName: info.magicDnsName,
        servePort,
        targetPort,
      });
      if (holder === "other" || holder === "unreadable") {
        throw new TailscaleServeCollisionError(holder, servePort);
      }
      this.magicDnsName = info.magicDnsName;
      this.servePort = servePort;
      this.baseUrl = formatTailscaleBaseUrl(info.magicDnsName, servePort);
      const hostId = await this.resolveHostId();
      probeTarget = {
        magicDnsName: info.magicDnsName,
        servePort,
        targetPort,
      };
      const { magicDnsName, baseUrl } = await this.adapter.configureAndProbeServe({
        magicDnsName: info.magicDnsName,
        servePort,
        targetPort,
        expectedEnvironmentId: hostId,
      });
      this.magicDnsName = magicDnsName;
      this.servePort = servePort;
      this.baseUrl = baseUrl;
      this.state = this.mobileSessionCount() > 0 ? "paired_active" : "serve_ready";
      this.startHealthCheck();
      persistDesiredServeState(this.desiredStateFile, { desired: true, servePort }, this.log);
      this.log(`tailscale mobile enabled: ${baseUrl} -> 127.0.0.1:${targetPort}`);
      return this.status();
    } catch (error) {
      await this.tsListener.close();
      this.routeDegraded = false;
      this.state = "disabled";
      this.magicDnsName = null;
      this.baseUrl = null;
      if (error instanceof TailscaleCliError && error.cleanupIncomplete && probeTarget !== null) {
        this.setPendingServeCleanup(probeTarget);
      }
      const code = error instanceof TailscaleCliError ? error.code : "tailscale_enable_failed";
      const message =
        error instanceof TailscaleCliError ? error.message : "Failed to enable Tailscale Serve.";
      this.lastError = { code, message };
      throw error;
    }
  }

  async disable(opts: { readonly clearDesired?: boolean } = {}): Promise<TailscaleStatus> {
    const clearDesired = opts.clearDesired !== false;
    if (this.activeDisablePromise !== null && (!clearDesired || this.activeDisableClearsDesired)) {
      return this.activeDisablePromise;
    }
    this.activeTransitions += 1;
    const prev = this.transitionQueue;
    let run: Promise<TailscaleStatus>;
    run = prev
      .catch(() => {})
      .then(() => {
        if (clearDesired) {
          persistDesiredServeState(
            this.desiredStateFile,
            { desired: false, servePort: this.servePort },
            this.log,
          );
        }
        return this.performDisable();
      })
      .finally(() => {
        if (this.activeDisablePromise === run) {
          this.activeDisablePromise = null;
          this.activeDisableClearsDesired = false;
        }
        this.activeTransitions -= 1;
      });
    this.activeDisablePromise = run;
    this.activeDisableClearsDesired = clearDesired;
    this.transitionQueue = run.then(
      () => undefined,
      () => undefined,
    );
    return run;
  }

  private async performDisable(): Promise<TailscaleStatus> {
    this.stopHealthCheck();
    this.activeGrant = null;
    this.burnedGrantUntil = 0;
    this.wsTickets.clear();
    this.onCloseAllMobileWs();
    const prevDns = this.magicDnsName;
    const prevServePort = this.servePort;
    const prevTargetPort = this.tsListener.port;
    if (prevDns && prevTargetPort > 0) {
      this.setPendingServeCleanup({
        magicDnsName: prevDns,
        servePort: prevServePort,
        targetPort: prevTargetPort,
      });
    }
    this.routeDegraded = false;
    this.state = "disabled";
    this.magicDnsName = null;
    this.baseUrl = null;
    this.tsListener.dropAll();
    await this.tsListener.close();
    await this.flushPendingServeCleanup();
    return this.status();
  }

  private setPendingServeCleanup(target: PendingServeCleanup | null): void {
    this.pendingServeCleanup = target;
    persistPendingServeCleanup(this.pendingCleanupFile, target, this.log);
  }

  private async flushPendingServeCleanup(): Promise<void> {
    const target = this.pendingServeCleanup;
    if (!target) return;
    let removed = false;
    try {
      removed = await this.adapter.disableServe(target);
    } catch {
      removed = false;
    }
    if (!removed) {
      const message =
        "Failed to remove Tailscale Serve route; retry disabling Tailscale mobile access.";
      this.lastError = {
        code: "tailscale_disable_serve_failed",
        message,
      };
      throw new TailscaleCliError("tailscale_disable_serve_failed", message, "unknown");
    }
    this.setPendingServeCleanup(null);
    if (this.lastError?.code === "tailscale_disable_serve_failed") {
      this.lastError = null;
    }
  }

  async recoverPendingCleanup(): Promise<void> {
    if (this.pendingServeCleanup === null) return;
    await this.disable({ clearDesired: false }).catch((err) => {
      this.log(
        `tailscale mobile startup cleanup failed: ${err instanceof Error ? err.message : String(err)}`,
      );
    });
  }

  async restoreDesiredServe(): Promise<boolean> {
    if (!this.featureEnabled) return false;
    const desiredState = loadDesiredServeState(this.desiredStateFile, this.log);
    if (!desiredState?.desired) return false;
    try {
      await this.enable(desiredState.servePort);
      return true;
    } catch (err) {
      this.log(
        `tailscale mobile desired serve auto-restore failed: ${err instanceof Error ? err.message : String(err)}`,
      );
      return false;
    }
  }

  async openPairing(opts: { scope?: MobileScope } = {}): Promise<TailscalePairResponse> {
    if (!this.featureEnabled) {
      throw featureDisabledError("tailscaleMobile", "Tailscale mobile access is disabled.");
    }
    const host = this.expectedHost();
    const baseUrl = this.baseUrl;
    if (!this.enabled || !host || !baseUrl) {
      throw conflict(
        "Enable Tailscale mobile ingress before creating a pairing code.",
        "tailscale_not_enabled",
      );
    }
    const hostId = await this.resolveHostId();
    const scope: MobileScope = opts.scope ?? "mobile:standard";
    const code = `${PAIRING_CODE_PREFIX}${randomBytes(32).toString("base64url")}`;
    const pairId = randomUUID();
    const expiresAt = this.now() + PAIRING_TTL_MS;
    this.burnedGrantUntil = 0;
    this.activeGrant = {
      pairId,
      codeHash: sha256Buf(code),
      scope,
      boundHost: host,
      hostId,
      expiresAt,
      failedAttempts: 0,
    };
    this.state = "pairing_open";
    const qrParams = new URLSearchParams({
      url: baseUrl,
      code,
      env: hostId,
      scope,
    });
    return {
      pairId,
      code,
      qrUri: `afdesk-pair://v1?${qrParams.toString()}`,
      scope,
      host,
      expiresAt: new Date(expiresAt).toISOString(),
    };
  }

  exchangePairingCode(input: {
    code: string;
    deviceLabel: string;
    env: string;
    requestHost: string;
    peerKey?: string;
    biometricPublicKey?: string;
  }): PairExchangeOutcome {
    const now = this.now();
    const peerKey = (input.peerKey?.trim().toLowerCase() || "default").slice(0, 160);
    const peerHistory = (this.exchangeTimestampsByPeer.get(peerKey) ?? []).filter(
      (ts) => now - ts < EXCHANGE_WINDOW_MS,
    );
    if (peerHistory.length >= EXCHANGE_MAX_PER_WINDOW) {
      this.exchangeTimestampsByPeer.set(peerKey, peerHistory);
      const oldest = peerHistory[0] ?? now;
      const retryAfterSec = Math.max(1, Math.ceil((oldest + EXCHANGE_WINDOW_MS - now) / 1000));
      this.onRecordSecurityEvent("tailscale-serve", "pairing exchange rate limited (peer)");
      return {
        ok: false,
        status: 429,
        code: "rate_limited",
        message: "Too many pairing attempts. Wait before trying again.",
        retryAfterSec,
      };
    }

    this.exchangeTimestamps = this.exchangeTimestamps.filter((ts) => now - ts < EXCHANGE_WINDOW_MS);
    if (this.exchangeTimestamps.length >= EXCHANGE_GLOBAL_MAX_PER_WINDOW) {
      const oldest = this.exchangeTimestamps[0] ?? now;
      const retryAfterSec = Math.max(1, Math.ceil((oldest + EXCHANGE_WINDOW_MS - now) / 1000));
      this.onRecordSecurityEvent("tailscale-serve", "pairing exchange rate limited");
      return {
        ok: false,
        status: 429,
        code: "rate_limited",
        message: "Too many pairing attempts. Wait before trying again.",
        retryAfterSec,
      };
    }
    this.pruneExchangePeerBuckets(now);
    peerHistory.push(now);
    this.exchangeTimestampsByPeer.set(peerKey, peerHistory);
    this.exchangeTimestamps.push(now);

    this.expireGrantIfNeeded();
    if (!this.activeGrant) {
      if (this.burnedGrantUntil > now) {
        this.onRecordSecurityEvent("tailscale-serve", "pairing attempted on burned grant");
        return {
          ok: false,
          status: 410,
          code: "pairing_code_burned",
          message: "Pairing code was invalidated after too many failed attempts.",
        };
      }
      this.onRecordSecurityEvent("tailscale-serve", "pairing attempted with no active code");
      return {
        ok: false,
        status: 401,
        code: "invalid_pairing_code",
        message: "Invalid or expired pairing code.",
      };
    }

    const grant = this.activeGrant;
    const normalizedHost = normalizeHostHeader(input.requestHost, "https");
    const normalizedBoundHost = normalizeHostHeader(grant.boundHost, "https");
    const valid =
      input.code.startsWith(PAIRING_CODE_PREFIX) &&
      normalizedHost === normalizedBoundHost &&
      input.env === grant.hostId &&
      hashesEqual(sha256Buf(input.code), grant.codeHash);

    if (!valid) {
      grant.failedAttempts += 1;
      if (grant.failedAttempts >= PAIRING_MAX_FAILED_ATTEMPTS) {
        this.activeGrant = null;
        this.burnedGrantUntil = grant.expiresAt;
        this.state = this.computeState(this.mobileSessionCount());
        this.onRecordSecurityEvent("tailscale-serve", "pairing code burned after failed attempts");
        return {
          ok: false,
          status: 410,
          code: "pairing_code_burned",
          message: "Pairing code was invalidated after too many failed attempts.",
        };
      }
      this.onRecordSecurityEvent("tailscale-serve", "invalid pairing attempt");
      return {
        ok: false,
        status: 401,
        code: "invalid_pairing_code",
        message: "Invalid or expired pairing code.",
      };
    }

    this.activeGrant = null;
    this.burnedGrantUntil = 0;
    const { token, session } = this.store.createSession({
      label: input.deviceLabel,
      address: "tailscale-serve",
      scope: grant.scope,
      boundHost: grant.boundHost,
      ttlDays: MOBILE_SESSION_DAYS,
      ...(input.biometricPublicKey !== undefined
        ? { biometricPublicKey: input.biometricPublicKey }
        : {}),
    });
    this.state = "paired_active";
    return {
      ok: true,
      response: {
        sessionId: session.id,
        sessionToken: token,
        scope: grant.scope,
        boundHost: grant.boundHost,
        expiresAt: session.expiresAt,
        hostId: grant.hostId,
        serverVersion: CODEDEN_VERSION,
      },
    };
  }

  verifyBearerSession(
    token: string | undefined,
    requestHost: string,
  ): AuthenticatedMobileSession | undefined {
    if (!this.enabled || !token) return undefined;
    const session = this.store.verifySession(token);
    if (!session?.scope || session.scope === "desktop:attach") return undefined;
    const normalizedHost = normalizeHostHeader(requestHost, "https");
    if (!session.boundHost || normalizeHostHeader(session.boundHost, "https") !== normalizedHost) {
      return undefined;
    }
    return {
      id: session.id,
      scope: session.scope,
      boundHost: session.boundHost,
    };
  }

  mintWsTicket(session: AuthenticatedMobileSession): WsTicketResponse {
    if (session.scope !== "mobile:standard" && session.scope !== "mobile:readonly") {
      throw forbidden("This session scope cannot mint a WebSocket ticket.", "mobile_scope_denied");
    }
    const boundHost = normalizeHostHeader(session.boundHost ?? "");
    if (!boundHost) {
      throw conflict("Tailscale mobile session has no bound host.", "tailscale_not_enabled");
    }
    const now = this.now();
    this.pruneExpiredTickets(now);
    const ticket = `${WS_TICKET_PREFIX}${randomBytes(32).toString("base64url")}`;
    const expiresAt = now + WS_TICKET_TTL_MS;
    if (this.wsTickets.size >= MAX_ACTIVE_WS_TICKETS) {
      const oldestKey = this.wsTickets.keys().next().value;
      if (oldestKey !== undefined) this.wsTickets.delete(oldestKey);
    }
    this.wsTickets.set(sha256Hex(ticket), {
      sessionId: session.id,
      scope: session.scope,
      boundHost,
      expiresAt,
    });
    return {
      ticket,
      expiresAt: new Date(expiresAt).toISOString(),
    };
  }

  consumeWsTicket(
    ticket: string | undefined,
    requestHost: string,
    opts?: { readonly requireEnabled?: boolean; readonly scheme?: "http" | "https" },
  ): AuthenticatedMobileSession | undefined {
    const requireEnabled = opts?.requireEnabled ?? true;
    if ((requireEnabled && !this.enabled) || !ticket?.startsWith(WS_TICKET_PREFIX)) {
      return undefined;
    }
    const hash = sha256Hex(ticket);
    const entry = this.wsTickets.get(hash);
    if (!entry) return undefined;
    this.wsTickets.delete(hash);
    const now = this.now();
    if (entry.expiresAt <= now) return undefined;
    if (entry.scope !== "mobile:standard" && entry.scope !== "mobile:readonly") return undefined;
    const scheme = opts?.scheme ?? "https";
    if (!matchesBearerBoundHost(entry.boundHost, requestHost, scheme)) return undefined;
    const live = this.store.liveSessions().find((s) => s.id === entry.sessionId);
    if (!live || live.scope !== entry.scope) return undefined;
    return {
      id: entry.sessionId,
      scope: entry.scope,
      boundHost: entry.boundHost,
    };
  }

  revokeSession(sessionId: string): void {
    for (const [hash, entry] of this.wsTickets.entries()) {
      if (entry.sessionId === sessionId) this.wsTickets.delete(hash);
    }
    this.onCloseSessionWs(sessionId);
    if (this.enabled) {
      this.state = this.computeState(this.mobileSessionCount());
    }
  }

  revokeAllSessions(): void {
    this.wsTickets.clear();
    this.onCloseAllMobileWs();
    if (this.enabled) {
      this.state = this.computeState(this.mobileSessionCount());
    }
  }

  async close(): Promise<void> {
    await this.disable({ clearDesired: false }).catch((err) => {
      this.log(
        `tailscale mobile close cleanup failed: ${err instanceof Error ? err.message : String(err)}`,
      );
    });
  }

  private async resolveHostId(): Promise<string> {
    if (this.cachedHostId) return this.cachedHostId;
    const resolved = (await this.getHostId())?.trim();
    this.cachedHostId = resolved || randomUUID();
    return this.cachedHostId;
  }

  private mobileSessionCount(): number {
    return this.store
      .liveSessions()
      .filter((s: RemoteSessionRecord) => s.scope !== undefined && s.scope !== "desktop:attach")
      .length;
  }

  private expireGrantIfNeeded(): void {
    const now = this.now();
    if (this.activeGrant && this.activeGrant.expiresAt <= now) {
      this.activeGrant = null;
    }
    if (this.burnedGrantUntil > 0 && this.burnedGrantUntil <= now) {
      this.burnedGrantUntil = 0;
    }
  }

  private computeState(pairedCount: number): TailscaleServeState {
    if (this.state === "disabled" || this.state === "checking") return this.state;
    if (this.routeDegraded) return "degraded";
    if (this.activeGrant) return "pairing_open";
    return pairedCount > 0 ? "paired_active" : "serve_ready";
  }

  private pruneExchangePeerBuckets(now: number): void {
    for (const [key, timestamps] of this.exchangeTimestampsByPeer.entries()) {
      const fresh = timestamps.filter((ts) => now - ts < EXCHANGE_WINDOW_MS);
      if (fresh.length === 0) this.exchangeTimestampsByPeer.delete(key);
      else this.exchangeTimestampsByPeer.set(key, fresh);
    }
    while (this.exchangeTimestampsByPeer.size >= MAX_EXCHANGE_PEER_BUCKETS) {
      const oldestKey = this.exchangeTimestampsByPeer.keys().next().value;
      if (oldestKey === undefined) break;
      this.exchangeTimestampsByPeer.delete(oldestKey);
    }
  }

  private pruneExpiredTickets(now: number): void {
    for (const [hash, entry] of this.wsTickets.entries()) {
      if (entry.expiresAt <= now) this.wsTickets.delete(hash);
    }
  }

  private startHealthCheck(): void {
    this.stopHealthCheck();
    this.healthTimer = setInterval(() => {
      void this.checkServeHealth();
    }, HEALTH_CHECK_INTERVAL_MS);
    this.healthTimer.unref();
  }

  private stopHealthCheck(): void {
    if (this.healthTimer) {
      clearInterval(this.healthTimer);
      this.healthTimer = undefined;
    }
  }

  private isInactive(): boolean {
    return (
      this.state === "disabled" ||
      this.state === "checking" ||
      !this.magicDnsName ||
      this.tsListener.port <= 0
    );
  }

  async checkServeHealth(): Promise<void> {
    if (this.isInactive()) return;
    const targetPort = this.tsListener.port;
    const magicDnsName = this.magicDnsName;
    if (!magicDnsName) return;
    let holder: string;
    try {
      holder = await this.adapter.checkRootHolder({
        magicDnsName,
        servePort: this.servePort,
        targetPort,
      });
    } catch {
      holder = "unknown";
    }
    if (
      this.isInactive() ||
      this.magicDnsName !== magicDnsName ||
      this.tsListener.port !== targetPort
    ) {
      return;
    }
    if (holder !== "ours") {
      this.routeDegraded = true;
      this.state = "degraded";
      this.lastError = {
        code: "tailscale_route_lost",
        message: "Tailscale Serve route is no longer pointing to this AgentFlow instance.",
      };
      this.log(`tailscale mobile health check detected route drift: ${holder}`);
      return;
    }
    if (this.routeDegraded) {
      this.routeDegraded = false;
      this.lastError = null;
      this.state = this.computeState(this.mobileSessionCount());
    }
  }
}

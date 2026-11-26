import { createHash, randomBytes, randomUUID, timingSafeEqual } from "node:crypto";
import type { Server as HttpServer } from "node:http";
import { CODEDEN_VERSION } from "@codeden/contracts";
import type { AuthenticatedMobileSession } from "./ingress";
import { HttpListener } from "./listener";
import type { RemoteAccessStore } from "./store";

export const DEFAULT_SSH_ATTACH_PORT = 4327;
export const AFDESK_SSH_ATTACH_PORT_ENV = "AFDESK_SSH_ATTACH_PORT";
export const SSH_ATTACH_COOKIE_NAME = "codeden_attach_4327";
export const SSH_ATTACH_SESSION_TTL_SEC = 43_200;
const SSH_ATTACH_SESSION_TTL_MS = SSH_ATTACH_SESSION_TTL_SEC * 1_000;
const DEVICE_CODE_TTL_MS = 120_000;
const DEVICE_CODE_PREFIX = "afd_";
const MAX_ACTIVE_GRANTS = 16;
const MAX_FAILED_ATTEMPTS = 5;
const EXCHANGE_WINDOW_MS = 60_000;
const EXCHANGE_MAX_PER_WINDOW = 10;
const EXCHANGE_GLOBAL_MAX_PER_WINDOW = 60;
const MAX_EXCHANGE_PEER_BUCKETS = 256;

const LOOPBACK_HOST_RE = /^127\.0\.0\.1:([1-9][0-9]{0,4})$/;
const LOOPBACK_ORIGIN_RE = /^http:\/\/127\.0\.0\.1:([1-9][0-9]{0,4})$/;

interface ActiveAttachGrant {
  readonly id: string;
  readonly codeHash: Buffer;
  readonly expiresAt: number;
}

export interface DeviceIssueResponse {
  readonly code: string;
  readonly instanceId: string;
  readonly version: string;
  readonly expiresAt: string;
}

export interface DeviceExchangeResponse {
  readonly sessionId: string;
  readonly scope: "desktop:attach";
  readonly boundOrigin: string;
  readonly expiresAt: string;
  readonly instanceId: string;
  readonly serverVersion: string;
}

export type DeviceExchangeOutcome =
  | {
      readonly ok: true;
      readonly token: string;
      readonly response: DeviceExchangeResponse;
    }
  | {
      readonly ok: false;
      readonly status: 401 | 403 | 409 | 410 | 429;
      readonly code:
        | "invalid_device_code"
        | "device_code_burned"
        | "forbidden_origin"
        | "instance_mismatch"
        | "rate_limited";
      readonly message: string;
      readonly retryAfterSec?: number;
    };

export interface SshAttachManagerOptions {
  readonly httpServer: HttpServer;
  readonly store: RemoteAccessStore;
  readonly featureEnabled: boolean;
  readonly instanceId: string;
  readonly now?: () => number;
  readonly onRecordSecurityEvent?: (address: string, reason: string) => void;
  readonly onCloseSessionWs?: (sessionId: string) => void;
  readonly onCloseAllAttachWs?: () => void;
  readonly log?: (message: string) => void;
}

function sha256Buf(value: string): Buffer {
  return createHash("sha256").update(value).digest();
}

function hashesEqual(a: Buffer, b: Buffer): boolean {
  return a.length === b.length && timingSafeEqual(a, b);
}

function parseLoopbackPort(match: RegExpExecArray | null): number | null {
  if (!match) return null;
  const port = Number(match[1]);
  if (!Number.isInteger(port) || port < 1 || port > 65535) return null;
  return port;
}

export function isValidSshAttachHost(host: string | undefined): boolean {
  if (!host) return false;
  return parseLoopbackPort(LOOPBACK_HOST_RE.exec(host.trim())) !== null;
}

export function isValidSshAttachOrigin(origin: string | undefined): boolean {
  if (!origin) return false;
  return parseLoopbackPort(LOOPBACK_ORIGIN_RE.exec(origin.trim())) !== null;
}

export function hostOfSshAttachOrigin(origin: string): string | null {
  const port = parseLoopbackPort(LOOPBACK_ORIGIN_RE.exec(origin.trim()));
  return port === null ? null : `127.0.0.1:${port}`;
}

export function resolveSshAttachPort(
  opts: {
    readonly port: number;
    readonly sshAttach?: { readonly port?: number };
  },
  env: NodeJS.ProcessEnv = process.env,
): number {
  if (opts.sshAttach?.port !== undefined) {
    return opts.sshAttach.port;
  }
  const rawEnv = env[AFDESK_SSH_ATTACH_PORT_ENV]?.trim();
  if (rawEnv) {
    const parsed = Number(rawEnv);
    if (Number.isInteger(parsed) && parsed >= 0 && parsed <= 65535) {
      return parsed;
    }
  }
  return opts.port === 0 ? 0 : DEFAULT_SSH_ATTACH_PORT;
}

export class SshAttachManager {
  private readonly store: RemoteAccessStore;
  private readonly featureEnabled: boolean;
  private readonly instanceId: string;
  private readonly now: () => number;
  private readonly onRecordSecurityEvent: (address: string, reason: string) => void;
  private readonly onCloseSessionWs: (sessionId: string) => void;
  private readonly onCloseAllAttachWs: () => void;
  private readonly log: (message: string) => void;
  private readonly listener: HttpListener;

  private readonly activeGrants = new Map<string, ActiveAttachGrant>();
  private consecutiveFailures = 0;
  private burnedUntil = 0;
  private exchangeTimestamps: number[] = [];
  private readonly exchangeTimestampsByPeer = new Map<string, number[]>();

  constructor(opts: SshAttachManagerOptions) {
    this.store = opts.store;
    this.featureEnabled = opts.featureEnabled;
    this.instanceId = opts.instanceId;
    this.now = opts.now ?? Date.now;
    this.onRecordSecurityEvent = opts.onRecordSecurityEvent ?? (() => {});
    this.onCloseSessionWs = opts.onCloseSessionWs ?? (() => {});
    this.onCloseAllAttachWs = opts.onCloseAllAttachWs ?? (() => {});
    this.log = opts.log ?? (() => {});
    this.listener = new HttpListener(opts.httpServer, false, "ssh-attach");
  }

  get enabled(): boolean {
    return this.featureEnabled && this.listener.port > 0;
  }

  get port(): number | null {
    return this.listener.port > 0 ? this.listener.port : null;
  }

  async listen(port: number): Promise<number> {
    if (!this.featureEnabled) {
      throw new Error("Refusing to start ssh-attach listener while headlessHost is disabled");
    }
    const bound = await this.listener.listen(port, "127.0.0.1");
    this.log(`ssh-attach ingress listening on http://127.0.0.1:${bound}`);
    return bound;
  }

  async close(): Promise<void> {
    this.activeGrants.clear();
    this.consecutiveFailures = 0;
    this.burnedUntil = 0;
    this.listener.dropAll();
    await this.listener.close();
  }

  issueCode(): DeviceIssueResponse {
    const now = this.now();
    this.pruneExpiredGrants(now);
    const code = `${DEVICE_CODE_PREFIX}${randomBytes(32).toString("base64url")}`;
    const id = randomUUID();
    const expiresAt = now + DEVICE_CODE_TTL_MS;
    if (this.activeGrants.size >= MAX_ACTIVE_GRANTS) {
      const oldestKey = this.activeGrants.keys().next().value;
      if (oldestKey !== undefined) this.activeGrants.delete(oldestKey);
    }
    this.burnedUntil = 0;
    this.consecutiveFailures = 0;
    this.activeGrants.set(id, {
      id,
      codeHash: sha256Buf(code),
      expiresAt,
    });
    return {
      code,
      instanceId: this.instanceId,
      version: CODEDEN_VERSION,
      expiresAt: new Date(expiresAt).toISOString(),
    };
  }

  exchangeCode(input: {
    readonly code: string;
    readonly deviceLabel?: string;
    readonly instanceId?: string;
    readonly origin: string | undefined;
    readonly peerKey?: string;
  }): DeviceExchangeOutcome {
    const origin = input.origin?.trim();
    if (!origin || !isValidSshAttachOrigin(origin)) {
      this.onRecordSecurityEvent("ssh-attach", "device exchange forbidden origin");
      return {
        ok: false,
        status: 403,
        code: "forbidden_origin",
        message: "Valid loopback Origin is required for desktop attach exchange.",
      };
    }

    const now = this.now();
    const peerKey = (input.peerKey?.trim().toLowerCase() || "default").slice(0, 160);
    const peerHistory = (this.exchangeTimestampsByPeer.get(peerKey) ?? []).filter(
      (ts) => now - ts < EXCHANGE_WINDOW_MS,
    );
    if (peerHistory.length >= EXCHANGE_MAX_PER_WINDOW) {
      this.exchangeTimestampsByPeer.set(peerKey, peerHistory);
      const oldest = peerHistory[0] ?? now;
      const retryAfterSec = Math.max(1, Math.ceil((oldest + EXCHANGE_WINDOW_MS - now) / 1000));
      this.onRecordSecurityEvent("ssh-attach", "device exchange rate limited (peer)");
      return {
        ok: false,
        status: 429,
        code: "rate_limited",
        message: "Too many device exchange attempts. Wait before trying again.",
        retryAfterSec,
      };
    }

    this.exchangeTimestamps = this.exchangeTimestamps.filter((ts) => now - ts < EXCHANGE_WINDOW_MS);
    if (this.exchangeTimestamps.length >= EXCHANGE_GLOBAL_MAX_PER_WINDOW) {
      const oldest = this.exchangeTimestamps[0] ?? now;
      const retryAfterSec = Math.max(1, Math.ceil((oldest + EXCHANGE_WINDOW_MS - now) / 1000));
      this.onRecordSecurityEvent("ssh-attach", "device exchange rate limited");
      return {
        ok: false,
        status: 429,
        code: "rate_limited",
        message: "Too many device exchange attempts. Wait before trying again.",
        retryAfterSec,
      };
    }

    this.pruneExchangePeerBuckets(now);
    peerHistory.push(now);
    this.exchangeTimestampsByPeer.set(peerKey, peerHistory);
    this.exchangeTimestamps.push(now);

    if (input.instanceId !== undefined && input.instanceId !== this.instanceId) {
      this.onRecordSecurityEvent("ssh-attach", "device exchange instanceId mismatch");
      return {
        ok: false,
        status: 409,
        code: "instance_mismatch",
        message: "Target server instanceId does not match the issued attach code.",
      };
    }

    this.pruneExpiredGrants(now);
    if (this.activeGrants.size === 0) {
      if (this.burnedUntil > now) {
        this.onRecordSecurityEvent("ssh-attach", "device exchange attempted on burned code");
        return {
          ok: false,
          status: 410,
          code: "device_code_burned",
          message: "Attach code was invalidated after too many failed attempts.",
        };
      }
      this.onRecordSecurityEvent("ssh-attach", "device exchange attempted with no active code");
      return {
        ok: false,
        status: 401,
        code: "invalid_device_code",
        message: "Invalid or expired desktop attach code.",
      };
    }

    let matchedGrant: ActiveAttachGrant | null = null;
    if (input.code.startsWith(DEVICE_CODE_PREFIX)) {
      const candidateHash = sha256Buf(input.code);
      for (const grant of this.activeGrants.values()) {
        if (hashesEqual(candidateHash, grant.codeHash)) {
          matchedGrant = grant;
        }
      }
    }

    if (!matchedGrant) {
      this.consecutiveFailures += 1;
      if (this.consecutiveFailures >= MAX_FAILED_ATTEMPTS) {
        let maxExpiry = now + DEVICE_CODE_TTL_MS;
        for (const grant of this.activeGrants.values()) {
          if (grant.expiresAt > maxExpiry) maxExpiry = grant.expiresAt;
        }
        this.activeGrants.clear();
        this.burnedUntil = maxExpiry;
        this.onRecordSecurityEvent("ssh-attach", "device codes burned after failed attempts");
        return {
          ok: false,
          status: 410,
          code: "device_code_burned",
          message: "Attach code was invalidated after too many failed attempts.",
        };
      }
      this.onRecordSecurityEvent("ssh-attach", "invalid device attach code attempt");
      return {
        ok: false,
        status: 401,
        code: "invalid_device_code",
        message: "Invalid or expired desktop attach code.",
      };
    }

    this.activeGrants.delete(matchedGrant.id);
    this.consecutiveFailures = 0;
    this.burnedUntil = 0;

    const { token, session } = this.store.createSession({
      label: input.deviceLabel?.trim() || "AgentFlow Desktop",
      address: "ssh-attach",
      scope: "desktop:attach",
      boundHost: origin,
      ttlMs: SSH_ATTACH_SESSION_TTL_MS,
    });

    return {
      ok: true,
      token,
      response: {
        sessionId: session.id,
        scope: "desktop:attach",
        boundOrigin: origin,
        expiresAt: session.expiresAt,
        instanceId: this.instanceId,
        serverVersion: CODEDEN_VERSION,
      },
    };
  }

  verifyCookieSession(token: string | undefined): AuthenticatedMobileSession | undefined {
    if (!this.enabled || !token) return undefined;
    const session = this.store.verifySession(token);
    if (session?.scope !== "desktop:attach" || !session.boundHost) {
      return undefined;
    }
    const boundHost = hostOfSshAttachOrigin(session.boundHost);
    if (!boundHost) return undefined;
    return {
      id: session.id,
      scope: "desktop:attach",
      boundHost,
      boundOrigin: session.boundHost,
    };
  }

  revokeSession(sessionId: string): void {
    this.onCloseSessionWs(sessionId);
  }

  revokeAllSessions(): void {
    this.onCloseAllAttachWs();
  }

  private pruneExpiredGrants(now: number): void {
    for (const [id, grant] of this.activeGrants.entries()) {
      if (grant.expiresAt <= now) {
        this.activeGrants.delete(id);
      }
    }
    if (this.burnedUntil > 0 && this.burnedUntil <= now) {
      this.burnedUntil = 0;
    }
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
}

import { createHmac, randomBytes, timingSafeEqual } from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import { z } from "zod";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";

const INTERNAL_BOT_PREFIX = "/api/internal/bot/";
const DEFAULT_CAP_TTL_MS = 60 * 60_000;
const MAX_CAP_TTL_MS = 24 * 60 * 60_000;
const WS_TICKET_TTL_MS = 30_000;
const MAX_WS_TICKETS = 1024;
const MAX_REVOCATION_ENTRIES = 4096;
const CAP_PREFIX = "af_cap_";
const WS_TICKET_RE = /^af_wst_[0-9a-f]{32}$/;

const INTERNAL_DISABLE_ROUTE_FENCE = Symbol("harness_disable_route_fence");

export interface PersistedEstopSnapshot {
  estopped: boolean;
  estopEpoch: number;
  updatedAt?: number;
}

export interface PersistedEstopPort {
  readEstopState(): PersistedEstopSnapshot;
  writeEstopState?(state: PersistedEstopSnapshot): void;
}

export class MemoryEstopStore implements PersistedEstopPort {
  private state: PersistedEstopSnapshot;
  private writeSeq = 0;

  constructor(initial: PersistedEstopSnapshot = { estopped: false, estopEpoch: 0, updatedAt: 0 }) {
    this.state = {
      estopped: Boolean(initial.estopped),
      estopEpoch: initial.estopEpoch,
      updatedAt: initial.updatedAt ?? 0,
    };
  }

  readEstopState(): PersistedEstopSnapshot {
    return { ...this.state };
  }

  writeEstopState(state: PersistedEstopSnapshot): void {
    this.writeSeq += 1;
    this.state = {
      estopped: Boolean(state.estopped),
      estopEpoch: state.estopEpoch,
      updatedAt: state.updatedAt ?? this.writeSeq,
    };
  }
}

export class SqliteEstopStore implements PersistedEstopPort {
  private readonly db: DatabaseSync;
  private readonly ownsDb: boolean;
  private readonly now: () => number;
  private closed = false;

  constructor(
    dbOrPath: DatabaseSync | string,
    opts: { now?: () => number; skipSchemaInit?: boolean } = {},
  ) {
    if (typeof dbOrPath === "string") {
      this.db = new DatabaseSync(dbOrPath);
      this.ownsDb = true;
    } else {
      this.db = dbOrPath;
      this.ownsDb = false;
    }
    this.now = opts.now ?? Date.now;
    bootstrapBotSchemaIfMissing(
      this.db,
      ["desk_flags"],
      (database) => {
        database.exec(
          "CREATE TABLE IF NOT EXISTS desk_flags (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL DEFAULT 0);",
        );
      },
      { skipSchemaInit: opts.skipSchemaInit },
    );
  }

  readEstopState(): PersistedEstopSnapshot {
    const estopRow = this.db
      .prepare("SELECT value, updated_at FROM desk_flags WHERE key = 'estop'")
      .get() as { value: string; updated_at: number } | undefined;
    const epochRow = this.db
      .prepare("SELECT value FROM desk_flags WHERE key = 'estop_epoch'")
      .get() as { value: string } | undefined;
    let estopped = false;
    let updatedAt = 0;
    if (estopRow !== undefined) {
      if (estopRow.value === "1") estopped = true;
      else if (estopRow.value === "0") estopped = false;
      else throw new Error("Corrupt persisted estop flag");
      if (!Number.isInteger(estopRow.updated_at) || estopRow.updated_at < 0) {
        throw new Error("Corrupt persisted estop updated_at");
      }
      updatedAt = estopRow.updated_at;
    }
    const parsedEpoch = epochRow ? Number.parseInt(epochRow.value, 10) : 0;
    if (!Number.isInteger(parsedEpoch) || parsedEpoch < 0) {
      throw new Error("Corrupt persisted estop_epoch");
    }
    return { estopped, estopEpoch: parsedEpoch, updatedAt };
  }

  writeEstopState(state: PersistedEstopSnapshot): void {
    const prevRow = this.db
      .prepare("SELECT updated_at FROM desk_flags WHERE key = 'estop'")
      .get() as { updated_at: number } | undefined;
    const prevUpdatedAt = prevRow && Number.isInteger(prevRow.updated_at) ? prevRow.updated_at : 0;
    const updatedAt = Math.max(this.now(), prevUpdatedAt + 1);
    const upsert = this.db.prepare(
      "INSERT INTO desk_flags(key, value, updated_at) VALUES (?, ?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    );
    this.db.exec("SAVEPOINT estop_write;");
    try {
      upsert.run("estop", state.estopped ? "1" : "0", updatedAt);
      upsert.run("estop_epoch", String(state.estopEpoch), updatedAt);
      this.db.exec("RELEASE SAVEPOINT estop_write;");
    } catch (err) {
      this.db.exec("ROLLBACK TO SAVEPOINT estop_write;");
      this.db.exec("RELEASE SAVEPOINT estop_write;");
      throw err;
    }
  }

  close(): void {
    if (!this.closed && this.ownsDb && this.db.isOpen) {
      this.closed = true;
      this.db.close();
    }
  }
}

export function readPersistedEstopFailClosed(port: PersistedEstopPort): PersistedEstopSnapshot {
  try {
    const snap = port.readEstopState();
    if (
      typeof snap?.estopped !== "boolean" ||
      !Number.isInteger(snap.estopEpoch) ||
      snap.estopEpoch < 0
    ) {
      return { estopped: true, estopEpoch: 1 };
    }
    if (snap.updatedAt !== undefined && (!Number.isInteger(snap.updatedAt) || snap.updatedAt < 0)) {
      return { estopped: true, estopEpoch: 1 };
    }
    return {
      estopped: snap.estopped,
      estopEpoch: snap.estopEpoch,
      updatedAt: snap.updatedAt,
    };
  } catch {
    return { estopped: true, estopEpoch: 1 };
  }
}

const CapPayloadSchema = z
  .object({
    jti: z.string().min(8).max(64),
    botId: z.string().min(1).max(128),
    runId: z.string().min(1).max(128),
    turnId: z.string().min(1).max(128),
    routes: z.array(z.string().min(1).max(256)).min(1).max(64),
    epoch: z.number().int().nonnegative(),
    iat: z.number().int().nonnegative(),
    exp: z.number().int().positive(),
  })
  .strict();

export type CapabilityPayload = z.infer<typeof CapPayloadSchema>;

export interface IssueCapabilityInput {
  botId: string;
  runId: string;
  turnId: string;
  routes: readonly string[];
  ttlMs?: number;
}

export type HarnessAuthResult =
  | {
      ok: true;
      status: 200;
      claims: CapabilityPayload;
      normalizedPath: string;
    }
  | {
      ok: false;
      status: 401 | 403 | 404;
      code:
        | "route_not_found"
        | "estop_active"
        | "invalid_token"
        | "token_expired"
        | "token_revoked"
        | "bot_mismatch"
        | "route_forbidden";
      message: string;
    };

export interface IssuedWsTicket {
  ticket: string;
  expiresAt: number;
  path: string;
  botId: string;
  runId: string;
  turnId: string;
}

export type WsTicketConsumeResult =
  | {
      ok: true;
      botId: string;
      runId: string;
      turnId: string;
      path: string;
    }
  | {
      ok: false;
      status: 401 | 403 | 404;
      code:
        | "estop_active"
        | "route_not_found"
        | "invalid_ticket"
        | "ticket_expired"
        | "ticket_replayed"
        | "ticket_revoked"
        | "path_mismatch"
        | "peer_mismatch";
      message: string;
    };

interface StoredWsTicket {
  botId: string;
  runId: string;
  turnId: string;
  path: string;
  peerSocketBuf: Buffer;
  epoch: number;
  issuedAt: number;
  expiresAt: number;
  consumed: boolean;
}

export interface HarnessGateOptions {
  persistedEstop: PersistedEstopPort;
  now?: () => number;
}

interface InternalHarnessGateOptions extends HarnessGateOptions {
  [INTERNAL_DISABLE_ROUTE_FENCE]?: boolean;
}

function assertVitestOnly(): void {
  if (process.env.VITEST !== "true") {
    throw new Error("HarnessGate test override is forbidden outside VITEST");
  }
}

function hasControlOrBadChars(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const c = value.charCodeAt(i);
    if (c <= 0x1f || c === 0x7f) return true;
  }
  return value.includes("\\");
}

function safeEqualBuf(a: Buffer, b: Buffer): boolean {
  if (a.length !== b.length) return false;
  return timingSafeEqual(a, b);
}

export function normalizeInternalBotPath(rawPath: string): string | null {
  if (!rawPath || hasControlOrBadChars(rawPath)) return null;
  const queryIdx = rawPath.indexOf("?");
  const hashIdx = rawPath.indexOf("#");
  const cut =
    queryIdx >= 0 && hashIdx >= 0
      ? Math.min(queryIdx, hashIdx)
      : queryIdx >= 0
        ? queryIdx
        : hashIdx;
  const pathOnly = cut >= 0 ? rawPath.slice(0, cut) : rawPath;
  if (!pathOnly.startsWith("/") || pathOnly.includes("//")) return null;
  if (/%2e|%2f|%5c|%00|%25/i.test(pathOnly)) return null;
  let decoded: string;
  try {
    decoded = decodeURIComponent(pathOnly);
  } catch {
    return null;
  }
  if (hasControlOrBadChars(decoded) || decoded.includes("//") || decoded.includes("%")) {
    return null;
  }
  const segments = decoded.split("/");
  for (const seg of segments) {
    if (seg === "." || seg === "..") return null;
  }
  if (!decoded.startsWith(INTERNAL_BOT_PREFIX) || decoded.length <= INTERNAL_BOT_PREFIX.length) {
    return null;
  }
  return decoded;
}

function routeMatches(allowedPattern: string, path: string): boolean {
  if (allowedPattern === path) return true;
  if (allowedPattern.endsWith("/*")) {
    const prefix = allowedPattern.slice(0, -1);
    return path.startsWith(prefix);
  }
  return false;
}

export class HarnessGate {
  private readonly key: Buffer;
  private readonly persistedEstop: PersistedEstopPort;
  private readonly now: () => number;
  private readonly disableRouteFence: boolean;
  private readonly revokedTurns = new Map<string, number>();
  private readonly revokedBots = new Map<string, number>();
  private readonly wsTickets = new Map<string, StoredWsTicket>();
  private estopped: boolean;
  private estopEpoch: number;
  private localRevocationGeneration = 0;
  private lastObservedUpdatedAt: number | undefined;
  private localEstopDirty = false;
  private minValidIssuedAt = 0;

  constructor(opts: HarnessGateOptions) {
    if (!opts?.persistedEstop) {
      throw new Error("HarnessGate requires persistedEstop");
    }
    const internal = opts as InternalHarnessGateOptions;
    this.key = randomBytes(32);
    this.persistedEstop = opts.persistedEstop;
    this.now = opts.now ?? Date.now;
    this.disableRouteFence = internal[INTERNAL_DISABLE_ROUTE_FENCE] === true;
    const boot = readPersistedEstopFailClosed(this.persistedEstop);
    this.estopped = boot.estopped;
    this.estopEpoch = boot.estopEpoch;
    this.lastObservedUpdatedAt = boot.updatedAt;
  }

  private effectiveTokenEpoch(): number {
    return this.estopEpoch + this.localRevocationGeneration;
  }

  get isEstopped(): boolean {
    this.syncPersistedEstop();
    return this.estopped;
  }

  get currentEstopEpoch(): number {
    this.syncPersistedEstop();
    return this.estopEpoch;
  }

  private syncPersistedEstop(): void {
    const snap = readPersistedEstopFailClosed(this.persistedEstop);
    let invalidated = false;
    if (snap.estopEpoch > this.estopEpoch) {
      this.estopEpoch = snap.estopEpoch;
      invalidated = true;
    }
    if (
      snap.updatedAt !== undefined &&
      this.lastObservedUpdatedAt !== undefined &&
      snap.updatedAt !== this.lastObservedUpdatedAt
    ) {
      this.localRevocationGeneration += 1;
      invalidated = true;
    }
    if (snap.updatedAt !== undefined) {
      this.lastObservedUpdatedAt = snap.updatedAt;
    }
    if (snap.estopped) {
      if (!this.estopped && !invalidated) {
        this.localRevocationGeneration += 1;
      }
      this.estopped = true;
      invalidated = true;
    } else if (!this.localEstopDirty && snap.estopEpoch >= this.estopEpoch) {
      this.estopped = false;
    }
    if (invalidated) {
      for (const t of this.wsTickets.values()) t.consumed = true;
    }
  }

  issueCapability(input: IssueCapabilityInput): { token: string; claims: CapabilityPayload } {
    this.syncPersistedEstop();
    if (this.estopped) {
      throw new Error("HarnessGate is estopped");
    }
    if (input.routes.length === 0) {
      throw new Error("At least one route is required");
    }
    const normalizedRoutes: string[] = [];
    for (const r of input.routes) {
      const checkTarget = r.endsWith("/*") ? `${r.slice(0, -1)}probe` : r;
      if (normalizeInternalBotPath(checkTarget) === null) {
        throw new Error(`Capability route outside ${INTERNAL_BOT_PREFIX}: ${r}`);
      }
      normalizedRoutes.push(r);
    }
    const issuedAt = this.now();
    const ttl = Math.max(1_000, Math.min(input.ttlMs ?? DEFAULT_CAP_TTL_MS, MAX_CAP_TTL_MS));
    const claims: CapabilityPayload = {
      jti: randomBytes(16).toString("hex"),
      botId: input.botId,
      runId: input.runId,
      turnId: input.turnId,
      routes: normalizedRoutes,
      epoch: this.effectiveTokenEpoch(),
      iat: issuedAt,
      exp: issuedAt + ttl,
    };
    const encoded = Buffer.from(JSON.stringify(claims), "utf8").toString("base64url");
    const sig = this.sign(encoded);
    return { token: `${CAP_PREFIX}${encoded}.${sig}`, claims };
  }

  authorizeRequest(input: {
    token: string;
    path: string;
    expectedBotId?: string;
  }): HarnessAuthResult {
    this.syncPersistedEstop();
    const normalizedPath = normalizeInternalBotPath(input.path);
    if (!this.disableRouteFence && normalizedPath === null) {
      return {
        ok: false,
        status: 404,
        code: "route_not_found",
        message: "Route is not exposed through harness-gate",
      };
    }
    if (this.estopped) {
      return {
        ok: false,
        status: 401,
        code: "estop_active",
        message: "HarnessGate is estopped",
      };
    }
    const verified = this.verifyToken(input.token);
    if (!verified.ok) return verified;

    const claims = verified.claims;
    if (input.expectedBotId !== undefined && claims.botId !== input.expectedBotId) {
      return {
        ok: false,
        status: 403,
        code: "bot_mismatch",
        message: "Capability token does not belong to requested bot",
      };
    }
    const effectivePath = normalizedPath ?? input.path;
    if (!this.disableRouteFence) {
      const matched = claims.routes.some((pattern) => routeMatches(pattern, effectivePath));
      if (!matched) {
        return {
          ok: false,
          status: 403,
          code: "route_forbidden",
          message: `Route ${effectivePath} not allowed by capability`,
        };
      }
    }
    return { ok: true, status: 200, claims, normalizedPath: effectivePath };
  }

  issueWsTicket(input: {
    capToken: string;
    path: string;
    peerSocketId: string;
  }): { ok: true; ticket: IssuedWsTicket } | { ok: false; status: 401 | 403 | 404; code: string } {
    if (!input.peerSocketId || hasControlOrBadChars(input.peerSocketId)) {
      return { ok: false, status: 401, code: "invalid_peer" };
    }
    const auth = this.authorizeRequest({ token: input.capToken, path: input.path });
    if (!auth.ok) {
      return { ok: false, status: auth.status, code: auth.code };
    }
    this.pruneWsTickets();
    const ticket = `af_wst_${randomBytes(16).toString("hex")}`;
    const issuedAt = this.now();
    const expiresAt = issuedAt + WS_TICKET_TTL_MS;
    this.wsTickets.set(ticket, {
      botId: auth.claims.botId,
      runId: auth.claims.runId,
      turnId: auth.claims.turnId,
      path: auth.normalizedPath,
      peerSocketBuf: Buffer.from(input.peerSocketId, "utf8"),
      epoch: this.effectiveTokenEpoch(),
      issuedAt,
      expiresAt,
      consumed: false,
    });
    return {
      ok: true,
      ticket: {
        ticket,
        expiresAt,
        path: auth.normalizedPath,
        botId: auth.claims.botId,
        runId: auth.claims.runId,
        turnId: auth.claims.turnId,
      },
    };
  }

  consumeWsTicket(input: {
    ticket: string;
    path: string;
    peerSocketId: string;
  }): WsTicketConsumeResult {
    this.syncPersistedEstop();
    const normalizedPath = normalizeInternalBotPath(input.path);
    if (!this.disableRouteFence && normalizedPath === null) {
      return {
        ok: false,
        status: 404,
        code: "route_not_found",
        message: "WS route outside harness-gate",
      };
    }
    if (this.estopped) {
      return {
        ok: false,
        status: 401,
        code: "estop_active",
        message: "HarnessGate is estopped",
      };
    }
    if (!WS_TICKET_RE.test(input.ticket)) {
      return {
        ok: false,
        status: 401,
        code: "invalid_ticket",
        message: "Malformed WS ticket",
      };
    }
    const stored = this.wsTickets.get(input.ticket);
    if (!stored) {
      return {
        ok: false,
        status: 401,
        code: "invalid_ticket",
        message: "Unknown WS ticket",
      };
    }
    if (stored.consumed) {
      return {
        ok: false,
        status: 401,
        code: "ticket_replayed",
        message: "WS ticket already consumed",
      };
    }
    if (
      this.revokedTurns.has(stored.turnId) ||
      this.revokedBots.has(stored.botId) ||
      stored.epoch !== this.effectiveTokenEpoch() ||
      stored.issuedAt < this.minValidIssuedAt
    ) {
      stored.consumed = true;
      return {
        ok: false,
        status: 401,
        code: "ticket_revoked",
        message: "WS ticket revoked",
      };
    }
    if (this.now() >= stored.expiresAt) {
      stored.consumed = true;
      return {
        ok: false,
        status: 401,
        code: "ticket_expired",
        message: "WS ticket expired",
      };
    }
    const effectivePath = normalizedPath ?? input.path;
    if (stored.path !== effectivePath) {
      return {
        ok: false,
        status: 403,
        code: "path_mismatch",
        message: "WS ticket path mismatch",
      };
    }
    if (!safeEqualBuf(Buffer.from(input.peerSocketId, "utf8"), stored.peerSocketBuf)) {
      return {
        ok: false,
        status: 401,
        code: "peer_mismatch",
        message: "WS ticket peer mismatch",
      };
    }
    stored.consumed = true;
    return {
      ok: true,
      botId: stored.botId,
      runId: stored.runId,
      turnId: stored.turnId,
      path: stored.path,
    };
  }

  revokeTurn(turnId: string): void {
    this.recordRevocation(this.revokedTurns, turnId);
  }

  revokeBot(botId: string): void {
    this.recordRevocation(this.revokedBots, botId);
  }

  private recordRevocation(target: Map<string, number>, id: string): void {
    const now = this.now();
    target.delete(id);
    target.set(id, now + MAX_CAP_TTL_MS);
    if (target.size > MAX_REVOCATION_ENTRIES) {
      for (const [k, exp] of target) {
        if (exp <= now) target.delete(k);
      }
      while (target.size > MAX_REVOCATION_ENTRIES) {
        const entry = target.entries().next().value;
        if (!entry) break;
        const [oldestKey, oldestExp] = entry;
        target.delete(oldestKey);
        if (oldestExp > now) {
          const revokedAt = oldestExp - MAX_CAP_TTL_MS;
          if (revokedAt + 1 > this.minValidIssuedAt) {
            this.minValidIssuedAt = revokedAt + 1;
          }
        }
      }
    }
  }

  estop(): void {
    this.syncPersistedEstop();
    this.estopped = true;
    this.estopEpoch += 1;
    for (const t of this.wsTickets.values()) t.consumed = true;
    if (!this.persistedEstop.writeEstopState) {
      this.localEstopDirty = true;
      return;
    }
    try {
      this.persistedEstop.writeEstopState({
        estopped: true,
        estopEpoch: this.estopEpoch,
      });
      this.localEstopDirty = false;
      const after = readPersistedEstopFailClosed(this.persistedEstop);
      if (after.updatedAt !== undefined) this.lastObservedUpdatedAt = after.updatedAt;
    } catch {
      this.localEstopDirty = true;
    }
  }

  clearEstop(): void {
    this.syncPersistedEstop();
    this.persistedEstop.writeEstopState?.({
      estopped: false,
      estopEpoch: this.estopEpoch,
    });
    this.localEstopDirty = false;
    this.estopped = false;
    const after = readPersistedEstopFailClosed(this.persistedEstop);
    if (after.updatedAt !== undefined) this.lastObservedUpdatedAt = after.updatedAt;
  }

  private pruneWsTickets(): void {
    if (this.wsTickets.size < MAX_WS_TICKETS) return;
    const now = this.now();
    for (const [k, v] of this.wsTickets) {
      if (v.consumed || now >= v.expiresAt) this.wsTickets.delete(k);
    }
  }

  private sign(encoded: string): string {
    return createHmac("sha256", this.key).update(encoded, "utf8").digest("base64url");
  }

  private verifyToken(token: string):
    | { ok: true; claims: CapabilityPayload }
    | {
        ok: false;
        status: 401;
        code: "invalid_token" | "token_expired" | "token_revoked";
        message: string;
      } {
    if (!token.startsWith(CAP_PREFIX)) {
      return { ok: false, status: 401, code: "invalid_token", message: "Missing af_cap_ prefix" };
    }
    const body = token.slice(CAP_PREFIX.length);
    const dot = body.indexOf(".");
    if (dot <= 0 || body.indexOf(".", dot + 1) !== -1) {
      return {
        ok: false,
        status: 401,
        code: "invalid_token",
        message: "Malformed capability token",
      };
    }
    const encoded = body.slice(0, dot);
    const providedSig = body.slice(dot + 1);
    const expectedSig = this.sign(encoded);
    const a = Buffer.from(providedSig, "utf8");
    const b = Buffer.from(expectedSig, "utf8");
    if (a.length !== b.length || !timingSafeEqual(a, b)) {
      return {
        ok: false,
        status: 401,
        code: "invalid_token",
        message: "Invalid capability signature",
      };
    }
    let parsedJson: unknown;
    try {
      parsedJson = JSON.parse(Buffer.from(encoded, "base64url").toString("utf8"));
    } catch {
      return {
        ok: false,
        status: 401,
        code: "invalid_token",
        message: "Corrupt capability payload",
      };
    }
    const parsed = CapPayloadSchema.safeParse(parsedJson);
    if (!parsed.success) {
      return {
        ok: false,
        status: 401,
        code: "invalid_token",
        message: "Invalid capability schema",
      };
    }
    const claims = parsed.data;
    if (
      this.revokedTurns.has(claims.turnId) ||
      this.revokedBots.has(claims.botId) ||
      claims.epoch !== this.effectiveTokenEpoch() ||
      claims.iat < this.minValidIssuedAt
    ) {
      return {
        ok: false,
        status: 401,
        code: "token_revoked",
        message: "Capability token revoked",
      };
    }
    if (this.now() >= claims.exp) {
      return {
        ok: false,
        status: 401,
        code: "token_expired",
        message: "Capability token expired",
      };
    }
    return { ok: true, claims };
  }
}

export function createHarnessGateForTest(
  opts: HarnessGateOptions,
  overrides: { disableRouteFence?: boolean } = {},
): HarnessGate {
  assertVitestOnly();
  const internal: InternalHarnessGateOptions = {
    ...opts,
    [INTERNAL_DISABLE_ROUTE_FENCE]: overrides.disableRouteFence === true,
  };
  return new HarnessGate(internal);
}

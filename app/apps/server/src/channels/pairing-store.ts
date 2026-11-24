import { createHash, randomBytes, randomUUID, timingSafeEqual } from "node:crypto";
import { chmodSync, mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { z } from "zod";

export const CHANNEL_PROVIDERS = [
  "telegram",
  "whatsapp",
  "slack",
  "discord",
  "matrix",
  "webhook",
] as const;

export type ChannelProvider = (typeof CHANNEL_PROVIDERS)[number];

export const CHANNEL_ALLOWED_SCOPES = [
  "board:read",
  "request:start",
  "action:approve",
  "run:abort",
] as const;

export type ChannelScope = (typeof CHANNEL_ALLOWED_SCOPES)[number];

export const CHANNEL_FORBIDDEN_SCOPES = [
  "host:shell",
  "vault:reveal",
  "project:config",
  "local_files:read",
  "local_files:write",
  "computer:use",
  "af:ledger_write",
  "admin:wildcard",
] as const;

const ALLOWED_SCOPE_SET: ReadonlySet<string> = new Set(CHANNEL_ALLOWED_SCOPES);
const CHANNEL_TOKEN_PREFIX = "cdc_";
const DEFAULT_PAIRING_TTL_MS = 5 * 60_000;
const MAX_PAIRING_TTL_MS = 15 * 60_000;
const DEFAULT_TOKEN_TTL_MS = 30 * 24 * 60 * 60_000;
const MAX_PENDING_PAIRINGS = 64;
const MAX_CONFIRM_ATTEMPTS = 5;
const SENDER_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._@-]{0,127}$/;

export type ChannelGatewayStatus = 400 | 401 | 403 | 404 | 409 | 429;

export class ChannelGatewayError extends Error {
  constructor(
    readonly status: ChannelGatewayStatus,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "ChannelGatewayError";
  }
}

export const ChannelProviderSchema = z.enum(CHANNEL_PROVIDERS);
export const ChannelScopeSchema = z.enum(CHANNEL_ALLOWED_SCOPES);

export interface PendingPairingRequest {
  readonly pairingId: string;
  readonly confirmationCode: string;
  readonly provider: ChannelProvider;
  readonly senderId: string;
  readonly displayName: string;
  readonly requestedScopes: readonly ChannelScope[];
  readonly createdAt: string;
  readonly expiresAt: string;
}

export interface PairedChannelRecord {
  readonly id: string;
  readonly provider: ChannelProvider;
  readonly senderId: string;
  readonly displayName: string;
  readonly provenance: `channel:${ChannelProvider}`;
  readonly scopes: readonly ChannelScope[];
  readonly tokenHash: string;
  readonly createdAt: string;
  readonly expiresAt: string;
  readonly revokedAt: string | null;
}

export interface RequestPairingInput {
  readonly provider: ChannelProvider;
  readonly senderId: string;
  readonly displayName: string;
  readonly requestedScopes: readonly string[];
  readonly ttlMs?: number;
}

export interface ConfirmPairingInput {
  readonly pairingId: string;
  readonly confirmationCode: string;
  readonly approvedBy: string;
  readonly grantedScopes?: readonly string[];
  readonly ttlMs?: number;
}

export interface ChannelPairingStoreOptions {
  readonly filePath?: string;
  readonly now?: () => number;
}

interface StoredPairingFile {
  readonly version: 1;
  readonly records: readonly PairedChannelRecord[];
}

const StoredRecordSchema = z.object({
  id: z.string().min(1),
  provider: ChannelProviderSchema,
  senderId: z.string().regex(SENDER_ID_RE),
  displayName: z.string().min(1).max(128),
  provenance: z.string().startsWith("channel:"),
  scopes: z.array(ChannelScopeSchema).min(1),
  tokenHash: z.string().regex(/^[0-9a-f]{64}$/),
  createdAt: z.string().min(1),
  expiresAt: z.string().min(1),
  revokedAt: z.string().nullable(),
});

const StoredFileSchema = z.object({
  version: z.literal(1),
  records: z.array(StoredRecordSchema),
});

export function isAllowedChannelScope(scope: string): scope is ChannelScope {
  return ALLOWED_SCOPE_SET.has(scope);
}

export function assertAllowedChannelScopes(scopes: readonly string[]): readonly ChannelScope[] {
  if (!Array.isArray(scopes) || scopes.length === 0) {
    throw new ChannelGatewayError(
      400,
      "empty_channel_scopes",
      "At least one allowed channel scope is required",
    );
  }
  const deduped: ChannelScope[] = [];
  const seen = new Set<string>();
  for (const raw of scopes) {
    if (typeof raw !== "string" || !isAllowedChannelScope(raw)) {
      throw new ChannelGatewayError(
        403,
        "channel_scope_forbidden",
        `Channel scope is not permitted: ${String(raw)}`,
      );
    }
    if (!seen.has(raw)) {
      seen.add(raw);
      deduped.push(raw);
    }
  }
  return Object.freeze(deduped);
}

export function hashChannelToken(token: string): string {
  return createHash("sha256").update(token, "utf8").digest("hex");
}

function constantTimeHexEqual(leftHex: string, rightHex: string): boolean {
  if (leftHex.length !== rightHex.length) return false;
  return timingSafeEqual(Buffer.from(leftHex, "utf8"), Buffer.from(rightHex, "utf8"));
}

function generateConfirmationCode(): string {
  const alphabet = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
  const bytes = randomBytes(8);
  let out = "";
  for (const b of bytes) {
    out += alphabet[b % alphabet.length];
  }
  return out;
}

function validateSenderId(senderId: string): string {
  const trimmed = senderId.trim();
  if (!SENDER_ID_RE.test(trimmed)) {
    throw new ChannelGatewayError(
      400,
      "invalid_sender_id",
      "Channel senderId contains unsupported characters",
    );
  }
  return trimmed;
}

function validateDisplayName(displayName: string): string {
  const trimmed = displayName.trim();
  if (trimmed.length === 0 || trimmed.length > 128 || /[\0\r\n]/.test(trimmed)) {
    throw new ChannelGatewayError(
      400,
      "invalid_display_name",
      "Channel displayName must be a single non-empty line up to 128 characters",
    );
  }
  return trimmed;
}

export class ChannelPairingStore {
  private readonly now: () => number;
  private readonly filePath: string | undefined;
  private readonly pending = new Map<string, PendingPairingRequest>();
  private readonly pendingFailures = new Map<string, number>();
  private readonly recordsById = new Map<string, PairedChannelRecord>();
  private readonly recordsByHash = new Map<string, PairedChannelRecord>();

  constructor(opts: ChannelPairingStoreOptions = {}) {
    this.now = opts.now ?? Date.now;
    this.filePath = opts.filePath;
    if (this.filePath) {
      this.loadFromDisk(this.filePath);
    }
  }

  requestPairing(input: RequestPairingInput): PendingPairingRequest {
    const provider = ChannelProviderSchema.parse(input.provider);
    const senderId = validateSenderId(input.senderId);
    const displayName = validateDisplayName(input.displayName);
    const requestedScopes = assertAllowedChannelScopes(input.requestedScopes);
    const nowMs = this.now();
    this.pruneExpiredPending(nowMs);
    if (this.pending.size >= MAX_PENDING_PAIRINGS) {
      throw new ChannelGatewayError(
        429,
        "pairing_queue_full",
        "Too many pending channel pairing requests",
      );
    }
    const ttlMs = Math.min(
      Math.max(1_000, input.ttlMs ?? DEFAULT_PAIRING_TTL_MS),
      MAX_PAIRING_TTL_MS,
    );
    const request: PendingPairingRequest = Object.freeze({
      pairingId: `pair_${randomUUID()}`,
      confirmationCode: generateConfirmationCode(),
      provider,
      senderId,
      displayName,
      requestedScopes,
      createdAt: new Date(nowMs).toISOString(),
      expiresAt: new Date(nowMs + ttlMs).toISOString(),
    });
    this.pending.set(request.pairingId, request);
    return request;
  }

  confirmPairingLocally(input: ConfirmPairingInput): {
    readonly token: string;
    readonly record: PairedChannelRecord;
  } {
    if (input.approvedBy !== "local_ui") {
      throw new ChannelGatewayError(
        403,
        "local_confirmation_required",
        "Channel pairing must be confirmed interactively via local Desk UI",
      );
    }
    const nowMs = this.now();
    const request = this.pending.get(input.pairingId);
    if (!request) {
      throw new ChannelGatewayError(
        404,
        "pairing_not_found",
        "Pending channel pairing request not found",
      );
    }
    if (nowMs >= Date.parse(request.expiresAt)) {
      this.pending.delete(request.pairingId);
      this.pendingFailures.delete(request.pairingId);
      throw new ChannelGatewayError(
        409,
        "pairing_expired",
        "Pending channel pairing request has expired",
      );
    }
    const expectedHash = hashChannelToken(request.confirmationCode);
    const candidateHash = hashChannelToken(input.confirmationCode.trim().toUpperCase());
    if (!constantTimeHexEqual(expectedHash, candidateHash)) {
      const failures = (this.pendingFailures.get(request.pairingId) ?? 0) + 1;
      if (failures >= MAX_CONFIRM_ATTEMPTS) {
        this.pending.delete(request.pairingId);
        this.pendingFailures.delete(request.pairingId);
        throw new ChannelGatewayError(
          429,
          "pairing_locked",
          "Too many failed pairing confirmation attempts",
        );
      }
      this.pendingFailures.set(request.pairingId, failures);
      throw new ChannelGatewayError(
        403,
        "invalid_confirmation_code",
        "Pairing confirmation code does not match",
      );
    }
    const grantedScopes =
      input.grantedScopes !== undefined
        ? assertAllowedChannelScopes(input.grantedScopes)
        : request.requestedScopes;
    for (const scope of grantedScopes) {
      if (!request.requestedScopes.includes(scope)) {
        throw new ChannelGatewayError(
          403,
          "channel_scope_escalation",
          `Granted scope ${scope} exceeds requested scopes`,
        );
      }
    }
    this.pending.delete(request.pairingId);
    this.pendingFailures.delete(request.pairingId);
    const token = `${CHANNEL_TOKEN_PREFIX}${randomBytes(32).toString("base64url")}`;
    const tokenHash = hashChannelToken(token);
    const ttlMs = Math.max(60_000, input.ttlMs ?? DEFAULT_TOKEN_TTL_MS);
    const record: PairedChannelRecord = Object.freeze({
      id: randomUUID(),
      provider: request.provider,
      senderId: request.senderId,
      displayName: request.displayName,
      provenance: `channel:${request.provider}`,
      scopes: grantedScopes,
      tokenHash,
      createdAt: new Date(nowMs).toISOString(),
      expiresAt: new Date(nowMs + ttlMs).toISOString(),
      revokedAt: null,
    });
    this.recordsById.set(record.id, record);
    this.recordsByHash.set(record.tokenHash, record);
    this.persistToDisk();
    return { token, record };
  }

  verifyToken(token: string | undefined, nowMs = this.now()): PairedChannelRecord | null {
    if (!token?.startsWith(CHANNEL_TOKEN_PREFIX)) return null;
    const digest = hashChannelToken(token);
    const record = this.recordsByHash.get(digest);
    if (!record) return null;
    if (!constantTimeHexEqual(record.tokenHash, digest)) return null;
    if (record.revokedAt !== null) return null;
    if (nowMs >= Date.parse(record.expiresAt)) return null;
    return record;
  }

  verifyScopedToken(
    token: string | undefined,
    requiredScope: string,
    nowMs = this.now(),
  ): PairedChannelRecord {
    if (!isAllowedChannelScope(requiredScope)) {
      throw new ChannelGatewayError(
        403,
        "channel_scope_forbidden",
        `Channel scope is not permitted: ${requiredScope}`,
      );
    }
    const record = this.verifyToken(token, nowMs);
    if (!record) {
      throw new ChannelGatewayError(
        401,
        "channel_unauthorized",
        "Missing, expired, or revoked channel token",
      );
    }
    if (!record.scopes.includes(requiredScope)) {
      throw new ChannelGatewayError(
        403,
        "channel_scope_denied",
        `Channel token lacks required scope: ${requiredScope}`,
      );
    }
    return record;
  }

  revokeById(id: string): boolean {
    const existing = this.recordsById.get(id);
    if (!existing || existing.revokedAt !== null) return false;
    const updated: PairedChannelRecord = Object.freeze({
      ...existing,
      revokedAt: new Date(this.now()).toISOString(),
    });
    this.recordsById.set(id, updated);
    this.recordsByHash.set(updated.tokenHash, updated);
    this.persistToDisk();
    return true;
  }

  revokeByToken(token: string): boolean {
    if (!token.startsWith(CHANNEL_TOKEN_PREFIX)) return false;
    const existing = this.recordsByHash.get(hashChannelToken(token));
    if (!existing) return false;
    return this.revokeById(existing.id);
  }

  revokeBySender(provider: ChannelProvider, senderId: string): number {
    let revoked = 0;
    for (const record of this.recordsById.values()) {
      if (
        record.provider === provider &&
        record.senderId === senderId &&
        record.revokedAt === null
      ) {
        if (this.revokeById(record.id)) revoked += 1;
      }
    }
    return revoked;
  }

  listPaired(): readonly PairedChannelRecord[] {
    return Object.freeze([...this.recordsById.values()]);
  }

  listPending(): readonly PendingPairingRequest[] {
    this.pruneExpiredPending(this.now());
    return Object.freeze([...this.pending.values()]);
  }

  private pruneExpiredPending(nowMs: number): void {
    for (const [id, req] of this.pending.entries()) {
      if (nowMs >= Date.parse(req.expiresAt)) {
        this.pending.delete(id);
        this.pendingFailures.delete(id);
      }
    }
  }

  private loadFromDisk(path: string): void {
    let raw: string;
    try {
      raw = readFileSync(path, "utf8");
    } catch (err) {
      if ((err as NodeJS.ErrnoException).code === "ENOENT") return;
      throw err;
    }
    const parsed = StoredFileSchema.parse(JSON.parse(raw));
    for (const item of parsed.records) {
      const record: PairedChannelRecord = Object.freeze({
        ...item,
        provenance: `channel:${item.provider}`,
        scopes: Object.freeze([...item.scopes]),
      });
      this.recordsById.set(record.id, record);
      this.recordsByHash.set(record.tokenHash, record);
    }
  }

  private persistToDisk(): void {
    if (!this.filePath) return;
    mkdirSync(dirname(this.filePath), { recursive: true, mode: 0o700 });
    const payload: StoredPairingFile = {
      version: 1,
      records: [...this.recordsById.values()],
    };
    const tmpPath = `${this.filePath}.tmp.${process.pid}.${randomBytes(4).toString("hex")}`;
    writeFileSync(tmpPath, `${JSON.stringify(payload, null, 2)}\n`, { mode: 0o600 });
    chmodSync(tmpPath, 0o600);
    renameSync(tmpPath, this.filePath);
  }
}

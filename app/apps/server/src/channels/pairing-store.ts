import { createHash, randomBytes, randomUUID, timingSafeEqual } from "node:crypto";
import {
  CHANNEL_ALLOWED_SCOPES,
  CHANNEL_FORBIDDEN_SCOPES,
  CHANNEL_PROVIDERS,
  ChannelGatewayError,
  type ChannelGatewayStatus,
  type ChannelProvider,
  ChannelProviderSchema,
  type ChannelScope,
  ChannelScopeSchema,
  type PairedChannelRecord,
  PROJECT_ID_RE,
  type PublicPairedChannelRecord,
  SENDER_ID_RE,
} from "./channel-types";
import { loadPairingRecordsFromDisk, persistPairingRecordsToDisk } from "./pairing-persistence";

export {
  CHANNEL_ALLOWED_SCOPES,
  CHANNEL_FORBIDDEN_SCOPES,
  CHANNEL_PROVIDERS,
  ChannelGatewayError,
  type ChannelGatewayStatus,
  type ChannelProvider,
  ChannelProviderSchema,
  type ChannelScope,
  ChannelScopeSchema,
  type PairedChannelRecord,
  type PublicPairedChannelRecord,
};

const ALLOWED_SCOPE_SET: ReadonlySet<string> = new Set(CHANNEL_ALLOWED_SCOPES);
const CHANNEL_TOKEN_PREFIX = "cdc_";
const DEFAULT_PAIRING_TTL_MS = 5 * 60_000;
const DEFAULT_TOKEN_TTL_MS = 30 * 24 * 60 * 60_000;
const MAX_TOKEN_TTL_MS = 90 * 24 * 60 * 60_000;
const MAX_PENDING_PAIRINGS = 64;
const MAX_PENDING_PER_PROVIDER = 16;
const MAX_PROVIDER_REQUESTS_PER_WINDOW = 20;
const MAX_CONFIRM_ATTEMPTS = 5;
const DISPLAY_NAME_FORBIDDEN_CHAR_RE = /[\0\r\n\p{Cc}\p{Cf}]/u;
const LOCAL_APPROVAL_CAPABILITY_BRAND = Symbol("LocalPairingApprovalCapability");

export interface LocalPairingApprovalCapability {
  readonly [LOCAL_APPROVAL_CAPABILITY_BRAND]: true;
  readonly source: "local_ui";
  readonly pairingId: string;
  readonly issuedAt: string;
  readonly expiresAt: string;
}

export interface PairingCodeDelivery {
  readonly provider: ChannelProvider;
  readonly senderId: string;
  readonly displayName: string;
  readonly confirmationCode: string;
  readonly expiresAt: string;
}

export type PairingCodeDeliverySink = (delivery: PairingCodeDelivery) => void;

export interface PendingPairingRequest {
  readonly pairingId: string;
  readonly provider: ChannelProvider;
  readonly senderId: string;
  readonly displayName: string;
  readonly requestedScopes: readonly ChannelScope[];
  readonly allowedProjects?: readonly string[];
  readonly createdAt: string;
  readonly expiresAt: string;
}

interface StoredPendingPairing {
  readonly request: PendingPairingRequest;
  readonly confirmationCodeHash: string;
}

export interface RequestPairingInput {
  readonly provider: ChannelProvider;
  readonly senderId: string;
  readonly displayName: string;
  readonly requestedScopes: readonly string[];
  readonly allowedProjects?: readonly string[];
}

export interface ConfirmPairingInput {
  readonly pairingId: string;
  readonly confirmationCode: string;
  readonly approval: LocalPairingApprovalCapability;
  readonly grantedScopes?: readonly string[];
  readonly grantedProjects?: readonly string[];
  readonly ttlMs?: number;
  readonly isOwner?: boolean;
}

export interface ChannelPairingStoreOptions {
  readonly filePath?: string;
  readonly now?: () => number;
}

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

export function assertAllowedChannelProjects(
  projects: readonly string[] | undefined,
): readonly string[] | undefined {
  if (projects === undefined) return undefined;
  if (!Array.isArray(projects) || projects.length === 0) {
    throw new ChannelGatewayError(
      400,
      "empty_allowed_projects",
      "allowedProjects must be omitted or contain at least one valid projectId",
    );
  }
  const deduped: string[] = [];
  const seen = new Set<string>();
  for (const raw of projects) {
    if (typeof raw !== "string") {
      throw new ChannelGatewayError(400, "invalid_project_id", "Invalid project identifier");
    }
    const trimmed = raw.trim();
    if (!PROJECT_ID_RE.test(trimmed) || trimmed.includes("..")) {
      throw new ChannelGatewayError(
        400,
        "invalid_project_id",
        `Invalid project identifier: ${trimmed}`,
      );
    }
    if (!seen.has(trimmed)) {
      seen.add(trimmed);
      deduped.push(trimmed);
    }
  }
  return Object.freeze(deduped);
}

export function toPublicPairedRecord(record: PairedChannelRecord): PublicPairedChannelRecord {
  const { tokenHash: _omitted, ...rest } = record;
  return Object.freeze({
    ...rest,
    scopes: Object.freeze([...rest.scopes]),
    ...(rest.allowedProjects ? { allowedProjects: Object.freeze([...rest.allowedProjects]) } : {}),
  });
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

export function isExpiredTimestamp(iso: string, nowMs: number): boolean {
  const expiresMs = Date.parse(iso);
  return !Number.isFinite(expiresMs) || !Number.isFinite(nowMs) || nowMs >= expiresMs;
}

export function resolveBoundedTtlMs(
  rawTtlMs: number | undefined,
  defaultMs: number,
  minMs: number,
  maxMs: number,
): number {
  if (rawTtlMs === undefined) return defaultMs;
  if (typeof rawTtlMs !== "number" || !Number.isFinite(rawTtlMs) || rawTtlMs <= 0) {
    throw new ChannelGatewayError(400, "invalid_ttl", "TTL must be a positive finite number");
  }
  return Math.min(Math.max(minMs, Math.floor(rawTtlMs)), maxMs);
}

function validateDisplayName(displayName: string): string {
  const trimmed = displayName.trim();
  if (
    trimmed.length === 0 ||
    trimmed.length > 128 ||
    DISPLAY_NAME_FORBIDDEN_CHAR_RE.test(trimmed)
  ) {
    throw new ChannelGatewayError(
      400,
      "invalid_display_name",
      "Channel displayName must be a single non-empty printable line up to 128 characters",
    );
  }
  return trimmed;
}

export class ChannelPairingStore {
  private readonly now: () => number;
  private readonly filePath: string | undefined;
  private readonly pending = new Map<string, StoredPendingPairing>();
  private readonly pendingFailures = new Map<string, number>();
  private readonly providerRequestTimestamps = new Map<ChannelProvider, number[]>();
  private readonly localCapabilities = new WeakSet<LocalPairingApprovalCapability>();
  private readonly recordsById = new Map<string, PairedChannelRecord>();
  private readonly recordsByHash = new Map<string, PairedChannelRecord>();

  constructor(opts: ChannelPairingStoreOptions = {}) {
    this.now = opts.now ?? Date.now;
    this.filePath = opts.filePath;
    if (this.filePath) {
      for (const record of loadPairingRecordsFromDisk(this.filePath)) {
        this.recordsById.set(record.id, record);
        this.recordsByHash.set(record.tokenHash, record);
      }
    }
  }

  issueLocalApprovalCapability(pairingId: string): LocalPairingApprovalCapability {
    const entry = this.pending.get(pairingId);
    if (!entry) {
      throw new ChannelGatewayError(
        404,
        "pairing_not_found",
        "Pending channel pairing request not found",
      );
    }
    const nowMs = this.now();
    const capability: LocalPairingApprovalCapability = Object.freeze({
      [LOCAL_APPROVAL_CAPABILITY_BRAND]: true as const,
      source: "local_ui" as const,
      pairingId: entry.request.pairingId,
      issuedAt: new Date(nowMs).toISOString(),
      expiresAt: new Date(nowMs + DEFAULT_PAIRING_TTL_MS).toISOString(),
    });
    this.localCapabilities.add(capability);
    return capability;
  }

  requestPairing(
    input: RequestPairingInput,
    deliverCode: PairingCodeDeliverySink,
  ): PendingPairingRequest {
    if (typeof deliverCode !== "function") {
      throw new ChannelGatewayError(
        400,
        "invalid_delivery_sink",
        "Pairing confirmation code must be delivered out-of-band to the channel",
      );
    }
    const provider = ChannelProviderSchema.parse(input.provider);
    const senderId = validateSenderId(input.senderId);
    const displayName = validateDisplayName(input.displayName);
    const requestedScopes = assertAllowedChannelScopes(input.requestedScopes);
    const allowedProjects = assertAllowedChannelProjects(input.allowedProjects);
    const nowMs = this.now();
    this.pruneExpiredPending(nowMs);
    this.enforcePairingRateAndQueueCaps(provider, senderId, nowMs);

    const confirmationCode = generateConfirmationCode();
    const confirmationCodeHash = hashChannelToken(confirmationCode);
    const createdAt = new Date(nowMs).toISOString();
    const expiresAt = new Date(nowMs + DEFAULT_PAIRING_TTL_MS).toISOString();

    const request: PendingPairingRequest = Object.freeze({
      pairingId: `pair_${randomUUID()}`,
      provider,
      senderId,
      displayName,
      requestedScopes,
      ...(allowedProjects ? { allowedProjects } : {}),
      createdAt,
      expiresAt,
    });

    deliverCode(
      Object.freeze({
        provider,
        senderId,
        displayName,
        confirmationCode,
        expiresAt,
      }),
    );

    this.pending.set(request.pairingId, Object.freeze({ request, confirmationCodeHash }));
    const providerTimestamps = this.providerRequestTimestamps.get(provider) ?? [];
    providerTimestamps.push(nowMs);
    this.providerRequestTimestamps.set(provider, providerTimestamps);
    return request;
  }

  confirmPairingLocally(input: ConfirmPairingInput): {
    readonly token: string;
    readonly record: PairedChannelRecord;
  } {
    const nowMs = this.now();
    if (
      typeof input.approval !== "object" ||
      input.approval === null ||
      !this.localCapabilities.has(input.approval) ||
      input.approval.pairingId !== input.pairingId ||
      isExpiredTimestamp(input.approval.expiresAt, nowMs)
    ) {
      throw new ChannelGatewayError(
        403,
        "local_confirmation_required",
        "Channel pairing must be confirmed interactively via a valid local Desk UI session",
      );
    }
    const entry = this.pending.get(input.pairingId);
    if (!entry) {
      throw new ChannelGatewayError(
        404,
        "pairing_not_found",
        "Pending channel pairing request not found",
      );
    }
    const { request, confirmationCodeHash } = entry;
    if (isExpiredTimestamp(request.expiresAt, nowMs)) {
      this.pending.delete(input.pairingId);
      this.pendingFailures.delete(input.pairingId);
      this.localCapabilities.delete(input.approval);
      throw new ChannelGatewayError(
        409,
        "pairing_expired",
        "Pending channel pairing request has expired",
      );
    }
    const ttlMs = resolveBoundedTtlMs(input.ttlMs, DEFAULT_TOKEN_TTL_MS, 60_000, MAX_TOKEN_TTL_MS);
    const candidateHash = hashChannelToken(input.confirmationCode.trim().toUpperCase());
    if (!constantTimeHexEqual(confirmationCodeHash, candidateHash)) {
      const failures = (this.pendingFailures.get(request.pairingId) ?? 0) + 1;
      if (failures >= MAX_CONFIRM_ATTEMPTS) {
        this.pending.delete(request.pairingId);
        this.pendingFailures.delete(request.pairingId);
        this.localCapabilities.delete(input.approval);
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
    const grantedProjects =
      input.grantedProjects !== undefined
        ? assertAllowedChannelProjects(input.grantedProjects)
        : request.allowedProjects;
    if (request.allowedProjects && grantedProjects) {
      for (const projectId of grantedProjects) {
        if (!request.allowedProjects.includes(projectId)) {
          throw new ChannelGatewayError(
            403,
            "channel_project_escalation",
            `Granted project ${projectId} exceeds requested projects`,
          );
        }
      }
    }
    const token = `${CHANNEL_TOKEN_PREFIX}${randomBytes(32).toString("base64url")}`;
    const tokenHash = hashChannelToken(token);
    const record: PairedChannelRecord = Object.freeze({
      id: randomUUID(),
      provider: request.provider,
      senderId: request.senderId,
      displayName: request.displayName,
      provenance: `channel:${request.provider}`,
      scopes: grantedScopes,
      ...(grantedProjects ? { allowedProjects: grantedProjects } : {}),
      isOwner: input.isOwner === true,
      tokenHash,
      createdAt: new Date(nowMs).toISOString(),
      expiresAt: new Date(nowMs + ttlMs).toISOString(),
      revokedAt: null,
    });
    if (this.filePath) {
      persistPairingRecordsToDisk(this.filePath, [...this.recordsById.values(), record]);
    }
    this.pending.delete(request.pairingId);
    this.pendingFailures.delete(request.pairingId);
    this.localCapabilities.delete(input.approval);
    this.recordsById.set(record.id, record);
    this.recordsByHash.set(record.tokenHash, record);
    return { token, record };
  }

  verifyToken(token: string | undefined, nowMs = this.now()): PairedChannelRecord | null {
    if (!token?.startsWith(CHANNEL_TOKEN_PREFIX)) return null;
    const digest = hashChannelToken(token);
    const record = this.recordsByHash.get(digest);
    if (!record || record.revokedAt !== null) return null;
    if (isExpiredTimestamp(record.expiresAt, nowMs)) return null;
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

  findActiveBySender(
    provider: ChannelProvider,
    senderId: string,
    nowMs = this.now(),
  ): PairedChannelRecord | null {
    let matched: PairedChannelRecord | null = null;
    for (const record of this.recordsById.values()) {
      if (
        record.provider === provider &&
        record.senderId === senderId &&
        record.revokedAt === null &&
        !isExpiredTimestamp(record.expiresAt, nowMs)
      ) {
        if (!matched || Date.parse(record.createdAt) >= Date.parse(matched.createdAt)) {
          matched = record;
        }
      }
    }
    return matched;
  }

  verifyActiveSenderScope(
    provider: ChannelProvider,
    senderId: string,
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
    const record = this.findActiveBySender(provider, senderId, nowMs);
    if (!record) {
      throw new ChannelGatewayError(
        401,
        "channel_unauthorized",
        "No active channel pairing found for verified sender",
      );
    }
    if (!record.scopes.includes(requiredScope)) {
      throw new ChannelGatewayError(
        403,
        "channel_scope_denied",
        `Paired channel lacks required scope: ${requiredScope}`,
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
    const nextRecords = [...this.recordsById.values()].map((item) =>
      item.id === id ? updated : item,
    );
    if (this.filePath) {
      persistPairingRecordsToDisk(this.filePath, nextRecords);
    }
    this.recordsById.set(id, updated);
    this.recordsByHash.set(updated.tokenHash, updated);
    return true;
  }

  revokeByToken(token: string): boolean {
    if (!token.startsWith(CHANNEL_TOKEN_PREFIX)) return false;
    const existing = this.recordsByHash.get(hashChannelToken(token));
    if (!existing) return false;
    return this.revokeById(existing.id);
  }

  revokeBySender(provider: ChannelProvider, senderId: string): number {
    const revokedAt = new Date(this.now()).toISOString();
    const updatedById = new Map<string, PairedChannelRecord>();
    const nextRecords: PairedChannelRecord[] = [];
    for (const record of this.recordsById.values()) {
      if (
        record.provider === provider &&
        record.senderId === senderId &&
        record.revokedAt === null
      ) {
        const updated: PairedChannelRecord = Object.freeze({ ...record, revokedAt });
        updatedById.set(updated.id, updated);
        nextRecords.push(updated);
      } else {
        nextRecords.push(record);
      }
    }
    if (updatedById.size === 0) return 0;
    if (this.filePath) {
      persistPairingRecordsToDisk(this.filePath, nextRecords);
    }
    for (const updated of updatedById.values()) {
      this.recordsById.set(updated.id, updated);
      this.recordsByHash.set(updated.tokenHash, updated);
    }
    return updatedById.size;
  }

  listPaired(): readonly PairedChannelRecord[] {
    return Object.freeze([...this.recordsById.values()]);
  }

  listPending(): readonly PendingPairingRequest[] {
    this.pruneExpiredPending(this.now());
    return Object.freeze([...this.pending.values()].map((entry) => entry.request));
  }

  private enforcePairingRateAndQueueCaps(
    provider: ChannelProvider,
    senderId: string,
    nowMs: number,
  ): void {
    let providerPendingCount = 0;
    for (const { request } of this.pending.values()) {
      if (request.provider === provider && request.senderId === senderId) {
        throw new ChannelGatewayError(
          429,
          "pairing_already_pending",
          "Sender already has an active pending pairing request",
        );
      }
      if (request.provider === provider) {
        providerPendingCount += 1;
      }
    }
    if (providerPendingCount >= MAX_PENDING_PER_PROVIDER) {
      throw new ChannelGatewayError(
        429,
        "pairing_provider_queue_full",
        `Too many pending channel pairing requests for provider ${provider}`,
      );
    }
    const windowStart = nowMs - DEFAULT_PAIRING_TTL_MS;
    const recentProviderTimestamps = (this.providerRequestTimestamps.get(provider) ?? []).filter(
      (ts) => ts > windowStart,
    );
    this.providerRequestTimestamps.set(provider, recentProviderTimestamps);
    if (recentProviderTimestamps.length >= MAX_PROVIDER_REQUESTS_PER_WINDOW) {
      throw new ChannelGatewayError(
        429,
        "pairing_provider_rate_limited",
        `Pairing request rate limit exceeded for provider ${provider}`,
      );
    }
    if (this.pending.size >= MAX_PENDING_PAIRINGS) {
      throw new ChannelGatewayError(
        429,
        "pairing_queue_full",
        "Too many pending channel pairing requests",
      );
    }
  }

  private pruneExpiredPending(nowMs: number): void {
    for (const [id, entry] of this.pending.entries()) {
      if (isExpiredTimestamp(entry.request.expiresAt, nowMs)) {
        this.pending.delete(id);
        this.pendingFailures.delete(id);
      }
    }
  }
}

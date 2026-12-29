export const REMOTE_PROTOCOL_VERSION = 1;
export const DEFAULT_WEB_PERMISSION_SCOPE = "mobile:readonly";
export const REMOTE_WORKER_KIND = "dedicated_worker";
export const REMOTE_P256_PUBKEY_LEN = 65;
export const REMOTE_X25519_KEY_LEN = 32;
const REMOTE_P256_SIG_LEN = 64;
const REMOTE_MAX_ID_LEN = 128;
const REMOTE_MAX_CLIENT_MESSAGE_ID_LEN = 256;
export const REMOTE_RESUME_TICKET_TTL_MS = 60_000;
export const REMOTE_LAN_DWELL_MS = 2_000;
export const REMOTE_REKEY_AFTER_MS = 1_800_000;
export const REMOTE_REKEY_AFTER_BYTES = 1_073_741_824;
const REMOTE_REKEY_AFTER_MESSAGES = 1_048_576;
export const REMOTE_MAX_CONSUMED_TICKETS = 1_024;
export const REMOTE_MAX_ACTIVE_TICKETS = 256;

const P256_P = 0xffffffff00000001000000000000000000000000ffffffffffffffffffffffffn;
const P256_A = P256_P - 3n;
const P256_B = 0x5ac635d8aa3a93e7b3ebbd55769886bc651d06b0cc53b0f63bce3c3e27d2604bn;

const HOST_ROTATE_DOMAIN = "nara-remote-host-rotate-v1\0";
const HOST_ROTATE_ROLE_OLD = "old\0";
const HOST_ROTATE_ROLE_NEW = "new\0";
const TEXT_ENCODER = new TextEncoder();
const STRICT_AG_UI_CURSOR_RE = /^r:([0-9]+),g:([0-9]+)$/;
const STRICT_GLOBAL_CURSOR_RE = /^g:([0-9]+)$/;
const REMOTE_ID_RE = /^[A-Za-z0-9._:-]+$/;
const CONTROL_CHAR_RE = /[\r\n\0]/;

export type RemoteWorkerKind = "dedicated_worker";
export type RemotePermissionScope = "mobile:readonly" | "mobile:standard" | "desktop:attach";
export type RemoteRouteKind = "relay" | "p2p" | "lan_direct";
const VALID_ROUTE_KINDS = new Set<RemoteRouteKind>(["relay", "p2p", "lan_direct"]);
export type RemoteDisconnectReason = "transport_lost" | "device_revoked" | "user_abort";
export type RemoteHostKeyRotationRole = "old" | "new";
export type RemoteOperationKind =
  | "read"
  | "send_message"
  | "start_agent"
  | "approve"
  | "git_commit"
  | "git_push"
  | "abort"
  | "update_settings"
  | "enroll_device"
  | "revoke_device"
  | "unknown";
const VALID_OPERATIONS = new Set<RemoteOperationKind>([
  "read",
  "send_message",
  "start_agent",
  "approve",
  "git_commit",
  "git_push",
  "abort",
  "update_settings",
  "enroll_device",
  "revoke_device",
  "unknown",
]);

export type RemoteDeviceTrustState = "active" | "revoked";
export type RemoteUserTaskState = "idle" | "running" | "abort_requested";
export type RemoteLogicalSessionState = "inactive" | "active" | "suspended" | "terminated";
export type RemotePhysicalSocketState = "disconnected" | "connecting" | "connected";

export type RemoteContinuityErrorCode =
  | "adapter_disabled"
  | "unsupported_worker_kind"
  | "web_scope_floor_violation"
  | "permission_denied"
  | "subtle_crypto_unavailable"
  | "extractable_key_rejected"
  | "invalid_key_algorithm"
  | "invalid_key_format"
  | "invalid_identifier"
  | "invalid_epoch"
  | "host_key_mismatch"
  | "host_epoch_downgrade"
  | "host_key_rotation_invalid"
  | "device_revoked"
  | "stale_generation"
  | "candidate_unauthenticated"
  | "lan_dwell_incomplete"
  | "clock_rollback_detected"
  | "rekey_required"
  | "ticket_invalid"
  | "ticket_expired"
  | "ticket_replayed"
  | "ticket_zero_rtt_forbidden"
  | "ticket_permission_mismatch"
  | "ticket_handshake_incomplete"
  | "cursor_invalid"
  | "cursor_permission_recheck_required"
  | "cursor_permission_epoch_mismatch"
  | "cursor_regression"
  | "invalid_state_transition";

export class RemoteContinuityError extends Error {
  readonly code: RemoteContinuityErrorCode;

  constructor(code: RemoteContinuityErrorCode, message?: string) {
    super(message ?? code);
    this.name = "RemoteContinuityError";
    this.code = code;
  }
}

export interface RemoteContinuityAdapterConfig {
  enabled: boolean;
  permissionScope: RemotePermissionScope;
  canApproveEnrollments: boolean;
  workerKind: RemoteWorkerKind;
  lanDwellMs: number;
  rekeyAfterMs: number;
  rekeyAfterBytes: number;
  rekeyAfterMessages: number;
  resumeTicketTtlMs: number;
  maxConsumedTicketHistory: number;
  maxActiveTickets: number;
  initialHighWaterNowMs: number;
}

export const DEFAULT_REMOTE_ADAPTER_CONFIG: Readonly<RemoteContinuityAdapterConfig> = Object.freeze(
  {
    enabled: false,
    permissionScope: DEFAULT_WEB_PERMISSION_SCOPE,
    canApproveEnrollments: false,
    workerKind: REMOTE_WORKER_KIND,
    lanDwellMs: REMOTE_LAN_DWELL_MS,
    rekeyAfterMs: REMOTE_REKEY_AFTER_MS,
    rekeyAfterBytes: REMOTE_REKEY_AFTER_BYTES,
    rekeyAfterMessages: REMOTE_REKEY_AFTER_MESSAGES,
    resumeTicketTtlMs: REMOTE_RESUME_TICKET_TTL_MS,
    maxConsumedTicketHistory: REMOTE_MAX_CONSUMED_TICKETS,
    maxActiveTickets: REMOTE_MAX_ACTIVE_TICKETS,
    initialHighWaterNowMs: 0,
  },
);

export interface RemoteLifetimes {
  deviceTrust: RemoteDeviceTrustState;
  userTask: RemoteUserTaskState;
  logicalSession: RemoteLogicalSessionState;
  physicalSocket: RemotePhysicalSocketState;
}

export interface RemoteDisconnectResult {
  reason: RemoteDisconnectReason;
  callAbort: boolean;
  callHoldDisconnect: boolean;
  wipedState: boolean;
  lifetimes: RemoteLifetimes;
}

export interface HostKeyPin {
  hostId: string;
  hostKeyEpoch: number;
  identityPubkey: Uint8Array;
  noisePubkey: Uint8Array;
}

export interface HostKeyRotationCertificate {
  protocolVersion: number;
  hostId: string;
  prevHostKeyEpoch: number;
  newHostKeyEpoch: number;
  newHostIdentityPubkey: Uint8Array;
  newHostNoisePubkey: Uint8Array;
  issuedAtMs: number;
  oldKeySignature: Uint8Array;
  newKeySignature: Uint8Array;
}

export interface ActiveRoute {
  routeId: string;
  kind: RemoteRouteKind;
  generation: number;
  establishedAtMs: number;
  lastRekeyAtMs: number;
  bytesSent: number;
  bytesReceived: number;
  messagesSent: number;
  messagesReceived: number;
}

export interface CandidateRoute {
  routeId: string;
  kind: RemoteRouteKind;
  generation: number;
  verifiedHostKeyMatchesPin: boolean;
  candidateAuthenticated: boolean;
  resetsRekeyWindow: boolean;
  openedAtMs: number;
}

export interface CandidateRouteInput {
  routeId: string;
  kind: RemoteRouteKind;
  generation: number;
  verifiedHostKeyMatchesPin: boolean;
  candidateAuthenticated: boolean;
  resetsRekeyWindow?: boolean;
  nowMs: number;
}

export interface RouteControllerOptions {
  lanDwellMs?: number;
  rekeyAfterMs?: number;
  rekeyAfterBytes?: number;
  rekeyAfterMessages?: number;
  initialHighWaterNowMs?: number;
  clock?: MonotonicClock;
}

export interface ResumeTicket {
  ticketId: string;
  hostId: string;
  hostKeyEpoch: number;
  deviceId: string;
  deviceKeyEpoch: number;
  permissionEpoch: number;
  issuedAtMs: number;
  expiresAtMs: number;
}

export interface IssueResumeTicketInput {
  ticketId: string;
  hostId: string;
  hostKeyEpoch: number;
  deviceId: string;
  deviceKeyEpoch: number;
  permissionEpoch: number;
  ttlMs?: number;
  nowMs: number;
}

export interface ConsumeResumeTicketInput {
  ticketId: string;
  hostId: string;
  hostKeyEpoch: number;
  deviceId: string;
  deviceKeyEpoch: number;
  permissionEpoch: number;
  newNoiseHandshakeCompleted: boolean;
  carriesZeroRttWrite: boolean;
  nowMs: number;
}

export interface ResumeTicketStoreOptions {
  defaultTtlMs?: number;
  maxConsumedHistory?: number;
  maxActiveTickets?: number;
  initialHighWaterNowMs?: number;
  clock?: MonotonicClock;
}

export type ParsedSseCursor =
  | {
      format: "ag_ui";
      runSeq: number;
      globalSeq: number;
    }
  | {
      format: "global";
      runSeq: null;
      globalSeq: number;
    };

export interface CursorUpdateInput {
  eventPermissionEpoch: number;
  uiApplied: boolean;
  lastEventId?: string;
  globalSeq?: number;
  runSeq?: number;
  wsSeq?: number;
}

export interface CursorSnapshot {
  currentPermissionEpoch: number;
  requiresPermissionRecheck: boolean;
  lastGlobalSeq: number | null;
  lastRunSeq: number | null;
  lastWsSeq: number | null;
  revoked: boolean;
}

export interface RemoteRetryRequest {
  operation: RemoteOperationKind;
  clientMessageId?: string | null;
}

export interface RemoteAdapterSnapshot {
  enabled: boolean;
  revoked: boolean;
  permissionScope: RemotePermissionScope;
  workerKind: RemoteWorkerKind;
  lifetimes: RemoteLifetimes;
  activeRoute: ActiveRoute | null;
  candidateRoute: CandidateRoute | null;
  lanStableSinceMs: number | null;
  highestGeneration: number;
  highWaterNowMs: number;
  cursor: CursorSnapshot;
  activeTicketCount: number;
}

export interface RemoteWorkerBridgeRequestBase {
  requestId: string;
  workerKind: RemoteWorkerKind;
}

export type RemoteWorkerBridgeRequest =
  | (RemoteWorkerBridgeRequestBase & {
      kind: "pin_host";
      pin: HostKeyPin;
    })
  | (RemoteWorkerBridgeRequestBase & {
      kind: "rotate_host_key";
      certificate: HostKeyRotationCertificate;
    })
  | (RemoteWorkerBridgeRequestBase & {
      kind: "activate_route";
      routeId: string;
      routeKind: RemoteRouteKind;
      generation: number;
      nowMs: number;
      authenticated: boolean;
    })
  | (RemoteWorkerBridgeRequestBase & {
      kind: "open_candidate";
      candidate: CandidateRouteInput;
    })
  | (RemoteWorkerBridgeRequestBase & {
      kind: "promote_candidate";
      candidateId: string;
      nowMs: number;
    })
  | (RemoteWorkerBridgeRequestBase & {
      kind: "reset_lan_dwell";
    })
  | (RemoteWorkerBridgeRequestBase & {
      kind: "write_frame";
      generation: number;
      operation: RemoteOperationKind;
      payloadBytes: number;
      nowMs: number;
      clientMessageId?: string | null;
    })
  | (RemoteWorkerBridgeRequestBase & {
      kind: "issue_resume_ticket";
      ticket: IssueResumeTicketInput;
    })
  | (RemoteWorkerBridgeRequestBase & {
      kind: "consume_resume_ticket";
      ticket: ConsumeResumeTicketInput;
    })
  | (RemoteWorkerBridgeRequestBase & {
      kind: "apply_cursor";
      update: CursorUpdateInput;
    })
  | (RemoteWorkerBridgeRequestBase & {
      kind: "set_permission_epoch";
      permissionEpoch: number;
    })
  | (RemoteWorkerBridgeRequestBase & {
      kind: "complete_permission_recheck";
      verifiedEpoch: number;
    })
  | (RemoteWorkerBridgeRequestBase & {
      kind: "disconnect";
      reason: RemoteDisconnectReason;
      nowMs: number;
    })
  | (RemoteWorkerBridgeRequestBase & {
      kind: "snapshot";
    });

export type RemoteWorkerBridgeResponse =
  | {
      requestId: string;
      workerKind: RemoteWorkerKind;
      ok: true;
      kind: RemoteWorkerBridgeRequest["kind"];
      payload: unknown;
    }
  | {
      requestId: string;
      workerKind: RemoteWorkerKind;
      ok: false;
      code: RemoteContinuityErrorCode;
      message: string;
    };

export interface RemoteWorkerBridgePort {
  postRequest(request: RemoteWorkerBridgeRequest): Promise<RemoteWorkerBridgeResponse>;
}

function toArrayBufferBytes(bytes: Uint8Array): Uint8Array<ArrayBuffer> {
  const out = new Uint8Array(new ArrayBuffer(bytes.byteLength));
  out.set(bytes);
  return out;
}

function assertSafeNonNegativeInt(
  value: number,
  code: RemoteContinuityErrorCode,
  field: string,
): number {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0) {
    throw new RemoteContinuityError(code, `Invalid ${field}`);
  }
  return value;
}

function assertSafePositiveInt(
  value: number,
  code: RemoteContinuityErrorCode,
  field: string,
): number {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value <= 0) {
    throw new RemoteContinuityError(code, `Invalid ${field}`);
  }
  return value;
}

function writeUint64Be(view: DataView, offset: number, value: number): void {
  view.setBigUint64(offset, BigInt(value), false);
}

function constantTimeEqual(a: Uint8Array, b: Uint8Array): boolean {
  if (a.byteLength !== b.byteLength) {
    return false;
  }
  let diff = 0;
  for (let i = 0; i < a.byteLength; i += 1) {
    const left = a[i] ?? 0;
    const right = b[i] ?? 0;
    diff |= left ^ right;
  }
  return diff === 0;
}

function validateRemoteIdentifier(value: string, field: string): void {
  if (
    typeof value !== "string" ||
    value.length === 0 ||
    value.length > REMOTE_MAX_ID_LEN ||
    !REMOTE_ID_RE.test(value)
  ) {
    throw new RemoteContinuityError("invalid_identifier", `Invalid ${field}`);
  }
}

function assertStrictBoolean(
  value: unknown,
  code: RemoteContinuityErrorCode,
  field: string,
): boolean {
  if (typeof value !== "boolean") {
    throw new RemoteContinuityError(code, `${field} must be a boolean`);
  }
  return value;
}

function assertSafeSum(a: number, b: number, field: string): number {
  const sum = a + b;
  if (!Number.isSafeInteger(sum) || sum < 0) {
    throw new RemoteContinuityError("rekey_required", `${field} exceeds safe integer range`);
  }
  return sum;
}

function assertRouteKind(kind: unknown): asserts kind is RemoteRouteKind {
  if (typeof kind !== "string" || !VALID_ROUTE_KINDS.has(kind as RemoteRouteKind)) {
    throw new RemoteContinuityError("invalid_state_transition", "Invalid route kind");
  }
}

class MonotonicClock {
  private highWaterNowMs: number;

  constructor(initialHighWaterNowMs = 0) {
    this.highWaterNowMs = assertSafeNonNegativeInt(
      initialHighWaterNowMs,
      "clock_rollback_detected",
      "initialHighWaterNowMs",
    );
  }

  getHighWaterNowMs(): number {
    return this.highWaterNowMs;
  }

  advance(nowMs: number): number {
    const validNow = assertSafeNonNegativeInt(nowMs, "clock_rollback_detected", "nowMs");
    if (validNow < this.highWaterNowMs) {
      throw new RemoteContinuityError("clock_rollback_detected");
    }
    this.highWaterNowMs = validNow;
    return validNow;
  }

  restore(persistedMs: number): void {
    const validMs = assertSafeNonNegativeInt(
      persistedMs,
      "clock_rollback_detected",
      "persistedMs",
    );
    if (validMs > this.highWaterNowMs) {
      this.highWaterNowMs = validMs;
    }
  }
}

function bytesToBigIntBe(bytes: Uint8Array, start: number, end: number): bigint {
  let result = 0n;
  for (let i = start; i < end; i += 1) {
    result = (result << 8n) | BigInt(bytes[i] ?? 0);
  }
  return result;
}

function isOnP256Curve(bytes: Uint8Array): boolean {
  const x = bytesToBigIntBe(bytes, 1, 33);
  const y = bytesToBigIntBe(bytes, 33, 65);
  if (x < 0n || x >= P256_P || y < 0n || y >= P256_P) {
    return false;
  }
  if (x === 0n && y === 0n) {
    return false;
  }
  const lhs = (y * y) % P256_P;
  const x2 = (x * x) % P256_P;
  const x3 = (x2 * x) % P256_P;
  const rhs = (x3 + ((P256_A * x) % P256_P) + P256_B) % P256_P;
  return lhs === rhs;
}

function validateCanonicalP256PublicKey(bytes: Uint8Array, field: string): Uint8Array<ArrayBuffer> {
  if (!(bytes instanceof Uint8Array) || bytes.byteLength !== REMOTE_P256_PUBKEY_LEN) {
    throw new RemoteContinuityError("invalid_key_format", `${field} must be 65 bytes`);
  }
  if (bytes[0] !== 0x04) {
    throw new RemoteContinuityError("invalid_key_format", `${field} must use 0x04 SEC1 prefix`);
  }
  if (!isOnP256Curve(bytes)) {
    throw new RemoteContinuityError("invalid_key_format", `${field} is not a valid P-256 curve point`);
  }
  return toArrayBufferBytes(bytes);
}

function validateCanonicalX25519PublicKey(
  bytes: Uint8Array,
  field: string,
): Uint8Array<ArrayBuffer> {
  if (!(bytes instanceof Uint8Array) || bytes.byteLength !== REMOTE_X25519_KEY_LEN) {
    throw new RemoteContinuityError("invalid_key_format", `${field} must be 32 bytes`);
  }
  let nonzero = 0;
  for (let i = 0; i < bytes.byteLength; i += 1) {
    nonzero |= bytes[i] ?? 0;
  }
  if (nonzero === 0) {
    throw new RemoteContinuityError("invalid_key_format", `${field} must not be all zeros`);
  }
  return toArrayBufferBytes(bytes);
}

function validateP256Signature(bytes: Uint8Array, field: string): Uint8Array<ArrayBuffer> {
  if (!(bytes instanceof Uint8Array) || bytes.byteLength !== REMOTE_P256_SIG_LEN) {
    throw new RemoteContinuityError("host_key_rotation_invalid", `${field} must be 64 bytes`);
  }
  return toArrayBufferBytes(bytes);
}

export function assertDedicatedWorkerKind(
  workerKind: unknown,
): asserts workerKind is RemoteWorkerKind {
  if (workerKind !== REMOTE_WORKER_KIND) {
    throw new RemoteContinuityError(
      "unsupported_worker_kind",
      "Only dedicated_worker is permitted; service_worker is forbidden",
    );
  }
}

function assertWebScopeFloor(
  permissionScope: unknown,
  canApproveEnrollments: unknown,
): asserts permissionScope is RemotePermissionScope {
  const canEnroll = assertStrictBoolean(
    canApproveEnrollments,
    "web_scope_floor_violation",
    "canApproveEnrollments",
  );
  const validScope =
    permissionScope === "mobile:readonly" ||
    permissionScope === "mobile:standard" ||
    permissionScope === "desktop:attach";
  if (!validScope || canEnroll === true) {
    throw new RemoteContinuityError(
      "web_scope_floor_violation",
      "Web independent deployment forbids owner scope and enrollment authority",
    );
  }
}

function resolveSubtleCrypto(override?: SubtleCrypto | null): SubtleCrypto {
  if (override === null) {
    throw new RemoteContinuityError("subtle_crypto_unavailable");
  }
  const subtle = override ?? globalThis.crypto?.subtle;
  if (
    !subtle ||
    typeof subtle.generateKey !== "function" ||
    typeof subtle.importKey !== "function" ||
    typeof subtle.exportKey !== "function" ||
    typeof subtle.verify !== "function" ||
    typeof subtle.sign !== "function"
  ) {
    throw new RemoteContinuityError("subtle_crypto_unavailable");
  }
  return subtle;
}

export function assertNonExtractableP256CryptoKey(
  key: CryptoKey,
  expectedType: "private" | "public",
): void {
  const algorithm = key.algorithm as Partial<EcKeyAlgorithm>;
  if (algorithm.name !== "ECDSA" || algorithm.namedCurve !== "P-256") {
    throw new RemoteContinuityError("invalid_key_algorithm", "Expected ECDSA P-256 key");
  }
  if (key.type !== expectedType) {
    throw new RemoteContinuityError("invalid_key_format", `Expected ${expectedType} key`);
  }
  if (expectedType === "private") {
    if (key.extractable !== false) {
      throw new RemoteContinuityError(
        "extractable_key_rejected",
        "Web device signing key must be non-extractable",
      );
    }
    if (!key.usages.includes("sign")) {
      throw new RemoteContinuityError("invalid_key_format", "Private key must allow sign usage");
    }
    return;
  }
  if (!key.usages.includes("verify")) {
    throw new RemoteContinuityError("invalid_key_format", "Public key must allow verify usage");
  }
}

export async function generateNonExtractableDeviceIdentityKeyPair(
  subtleOverride?: SubtleCrypto | null,
): Promise<CryptoKeyPair> {
  const subtle = resolveSubtleCrypto(subtleOverride);
  const pair = await subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, false, [
    "sign",
    "verify",
  ]);
  if (!("privateKey" in pair) || !("publicKey" in pair)) {
    throw new RemoteContinuityError("invalid_key_format", "Expected ECDSA key pair");
  }
  assertNonExtractableP256CryptoKey(pair.privateKey, "private");
  assertNonExtractableP256CryptoKey(pair.publicKey, "public");
  return pair;
}

export async function exportCanonicalP256PublicKey(
  publicKey: CryptoKey,
  subtleOverride?: SubtleCrypto | null,
): Promise<Uint8Array<ArrayBuffer>> {
  const subtle = resolveSubtleCrypto(subtleOverride);
  assertNonExtractableP256CryptoKey(publicKey, "public");
  const raw = await subtle.exportKey("raw", publicKey);
  return validateCanonicalP256PublicKey(new Uint8Array(raw), "publicKey");
}

async function importCanonicalP256PublicKey(
  rawBytes: Uint8Array,
  subtleOverride?: SubtleCrypto | null,
): Promise<CryptoKey> {
  const subtle = resolveSubtleCrypto(subtleOverride);
  const validated = validateCanonicalP256PublicKey(rawBytes, "publicKey");
  return subtle.importKey("raw", validated, { name: "ECDSA", namedCurve: "P-256" }, true, [
    "verify",
  ]);
}

export async function signWithDeviceIdentityKey(
  privateKey: CryptoKey,
  message: Uint8Array,
  subtleOverride?: SubtleCrypto | null,
): Promise<Uint8Array<ArrayBuffer>> {
  const subtle = resolveSubtleCrypto(subtleOverride);
  assertNonExtractableP256CryptoKey(privateKey, "private");
  const signature = await subtle.sign(
    { name: "ECDSA", hash: "SHA-256" },
    privateKey,
    toArrayBufferBytes(message),
  );
  const bytes = new Uint8Array(signature);
  if (bytes.byteLength !== REMOTE_P256_SIG_LEN) {
    throw new RemoteContinuityError("invalid_key_format", "Expected 64-byte P-256 signature");
  }
  return toArrayBufferBytes(bytes);
}

export function encodeHostKeyRotationTranscript(
  cert: HostKeyRotationCertificate,
  prevHostIdentityPubkey: Uint8Array,
  role: RemoteHostKeyRotationRole,
): Uint8Array<ArrayBuffer> {
  if (cert.protocolVersion !== REMOTE_PROTOCOL_VERSION) {
    throw new RemoteContinuityError("host_key_rotation_invalid", "Unsupported protocol version");
  }
  validateRemoteIdentifier(cert.hostId, "hostId");
  const prevEpoch = assertSafeNonNegativeInt(
    cert.prevHostKeyEpoch,
    "host_key_rotation_invalid",
    "prevHostKeyEpoch",
  );
  const newEpoch = assertSafeNonNegativeInt(
    cert.newHostKeyEpoch,
    "host_key_rotation_invalid",
    "newHostKeyEpoch",
  );
  const issuedAtMs = assertSafeNonNegativeInt(
    cert.issuedAtMs,
    "host_key_rotation_invalid",
    "issuedAtMs",
  );
  const prevIdentity = validateCanonicalP256PublicKey(
    prevHostIdentityPubkey,
    "prevHostIdentityPubkey",
  );
  const newIdentity = validateCanonicalP256PublicKey(
    cert.newHostIdentityPubkey,
    "newHostIdentityPubkey",
  );
  const newNoise = validateCanonicalX25519PublicKey(cert.newHostNoisePubkey, "newHostNoisePubkey");

  const domainBytes = TEXT_ENCODER.encode(HOST_ROTATE_DOMAIN);
  const roleBytes = TEXT_ENCODER.encode(
    role === "old" ? HOST_ROTATE_ROLE_OLD : HOST_ROTATE_ROLE_NEW,
  );
  const hostIdBytes = TEXT_ENCODER.encode(cert.hostId);
  if (hostIdBytes.byteLength > 0xffff) {
    throw new RemoteContinuityError("invalid_identifier", "hostId exceeds u16 length");
  }

  const totalLen =
    domainBytes.byteLength +
    roleBytes.byteLength +
    1 +
    2 +
    hostIdBytes.byteLength +
    8 +
    8 +
    REMOTE_P256_PUBKEY_LEN +
    REMOTE_P256_PUBKEY_LEN +
    REMOTE_X25519_KEY_LEN +
    8;
  const out = new Uint8Array(new ArrayBuffer(totalLen));
  const view = new DataView(out.buffer);
  let offset = 0;

  out.set(domainBytes, offset);
  offset += domainBytes.byteLength;
  out.set(roleBytes, offset);
  offset += roleBytes.byteLength;
  view.setUint8(offset, cert.protocolVersion);
  offset += 1;
  view.setUint16(offset, hostIdBytes.byteLength, false);
  offset += 2;
  out.set(hostIdBytes, offset);
  offset += hostIdBytes.byteLength;
  writeUint64Be(view, offset, prevEpoch);
  offset += 8;
  writeUint64Be(view, offset, newEpoch);
  offset += 8;
  out.set(prevIdentity, offset);
  offset += REMOTE_P256_PUBKEY_LEN;
  out.set(newIdentity, offset);
  offset += REMOTE_P256_PUBKEY_LEN;
  out.set(newNoise, offset);
  offset += REMOTE_X25519_KEY_LEN;
  writeUint64Be(view, offset, issuedAtMs);

  return out;
}

function cloneHostPin(pin: HostKeyPin): HostKeyPin {
  return {
    hostId: pin.hostId,
    hostKeyEpoch: pin.hostKeyEpoch,
    identityPubkey: toArrayBufferBytes(pin.identityPubkey),
    noisePubkey: toArrayBufferBytes(pin.noisePubkey),
  };
}

export class HostKeyPinStore {
  private readonly pins = new Map<string, HostKeyPin>();
  private readonly subtleOverride?: SubtleCrypto | null;
  private readonly isEnabledFn?: () => boolean;
  private readonly onRotationCommitted?: (pin: HostKeyPin) => void;
  private revoked = false;

  constructor(
    subtleOverride?: SubtleCrypto | null,
    hooks?: {
      isEnabled?: () => boolean;
      onRotationCommitted?: (pin: HostKeyPin) => void;
    },
  ) {
    this.subtleOverride = subtleOverride;
    this.isEnabledFn = hooks?.isEnabled;
    this.onRotationCommitted = hooks?.onRotationCommitted;
  }

  private assertNotRevoked(): void {
    if (this.revoked) {
      throw new RemoteContinuityError("device_revoked");
    }
  }

  private assertUsable(): void {
    this.assertNotRevoked();
    if (this.isEnabledFn && this.isEnabledFn() !== true) {
      throw new RemoteContinuityError("adapter_disabled");
    }
  }

  revokeAndClear(): void {
    this.revoked = true;
    this.pins.clear();
  }

  pinInitial(pin: HostKeyPin): void {
    this.assertNotRevoked();
    validateRemoteIdentifier(pin.hostId, "hostId");
    const epoch = assertSafeNonNegativeInt(pin.hostKeyEpoch, "invalid_epoch", "hostKeyEpoch");
    const identityPubkey = validateCanonicalP256PublicKey(pin.identityPubkey, "identityPubkey");
    const noisePubkey = validateCanonicalX25519PublicKey(pin.noisePubkey, "noisePubkey");

    const existing = this.pins.get(pin.hostId);
    if (existing) {
      const matches =
        existing.hostKeyEpoch === epoch &&
        constantTimeEqual(existing.identityPubkey, identityPubkey) &&
        constantTimeEqual(existing.noisePubkey, noisePubkey);
      if (matches) {
        return;
      }
      throw new RemoteContinuityError("host_key_mismatch", "Host key pin mismatch");
    }

    this.pins.set(pin.hostId, {
      hostId: pin.hostId,
      hostKeyEpoch: epoch,
      identityPubkey,
      noisePubkey,
    });
  }

  get(hostId: string): HostKeyPin | undefined {
    this.assertNotRevoked();
    const existing = this.pins.get(hostId);
    return existing ? cloneHostPin(existing) : undefined;
  }

  verifyHostKey(
    hostId: string,
    hostKeyEpoch: number,
    identityPubkey: Uint8Array,
    noisePubkey: Uint8Array,
  ): void {
    this.assertNotRevoked();
    validateRemoteIdentifier(hostId, "hostId");
    const pin = this.pins.get(hostId);
    if (!pin) {
      throw new RemoteContinuityError("host_key_mismatch", "No host key pin registered");
    }
    const epoch = assertSafeNonNegativeInt(hostKeyEpoch, "invalid_epoch", "hostKeyEpoch");
    if (epoch < pin.hostKeyEpoch) {
      throw new RemoteContinuityError("host_epoch_downgrade");
    }
    if (epoch !== pin.hostKeyEpoch) {
      throw new RemoteContinuityError("host_key_mismatch");
    }
    const candidateIdentity = validateCanonicalP256PublicKey(identityPubkey, "identityPubkey");
    const candidateNoise = validateCanonicalX25519PublicKey(noisePubkey, "noisePubkey");
    if (
      !constantTimeEqual(pin.identityPubkey, candidateIdentity) ||
      !constantTimeEqual(pin.noisePubkey, candidateNoise)
    ) {
      throw new RemoteContinuityError("host_key_mismatch");
    }
  }

  async applyRotation(cert: HostKeyRotationCertificate): Promise<HostKeyPin> {
    this.assertUsable();
    if (!cert || typeof cert !== "object") {
      throw new RemoteContinuityError("host_key_rotation_invalid", "Invalid rotation certificate");
    }
    const protocolVersion = cert.protocolVersion;
    const hostId = cert.hostId;
    const rawPrevEpoch = cert.prevHostKeyEpoch;
    const rawNewEpoch = cert.newHostKeyEpoch;
    const rawIssuedAtMs = cert.issuedAtMs;
    const rawNewIdentity = cert.newHostIdentityPubkey;
    const rawNewNoise = cert.newHostNoisePubkey;
    const rawOldSig = cert.oldKeySignature;
    const rawNewSig = cert.newKeySignature;

    validateRemoteIdentifier(hostId, "hostId");
    const subtle = resolveSubtleCrypto(this.subtleOverride);
    const pin = this.pins.get(hostId);
    if (!pin) {
      throw new RemoteContinuityError("host_key_mismatch", "No host key pin registered");
    }
    const expectedEpoch = pin.hostKeyEpoch;
    const expectedIdentity = toArrayBufferBytes(pin.identityPubkey);
    const expectedNoise = toArrayBufferBytes(pin.noisePubkey);

    const prevEpoch = assertSafeNonNegativeInt(
      rawPrevEpoch,
      "host_key_rotation_invalid",
      "prevHostKeyEpoch",
    );
    const newEpoch = assertSafeNonNegativeInt(
      rawNewEpoch,
      "host_key_rotation_invalid",
      "newHostKeyEpoch",
    );
    if (prevEpoch < expectedEpoch || newEpoch <= expectedEpoch) {
      throw new RemoteContinuityError("host_epoch_downgrade");
    }
    if (prevEpoch !== expectedEpoch) {
      throw new RemoteContinuityError("host_key_rotation_invalid", "prev_epoch_mismatch");
    }
    if (expectedEpoch + 1 !== newEpoch) {
      throw new RemoteContinuityError("host_key_rotation_invalid", "non_monotonic_epoch");
    }
    if (protocolVersion !== REMOTE_PROTOCOL_VERSION) {
      throw new RemoteContinuityError("host_key_rotation_invalid", "invalid_protocol_version");
    }
    const issuedAtMs = assertSafeNonNegativeInt(
      rawIssuedAtMs,
      "host_key_rotation_invalid",
      "issuedAtMs",
    );
    const newIdentityBytes = validateCanonicalP256PublicKey(
      rawNewIdentity,
      "newHostIdentityPubkey",
    );
    const newNoiseBytes = validateCanonicalX25519PublicKey(rawNewNoise, "newHostNoisePubkey");
    const oldSig = validateP256Signature(rawOldSig, "oldKeySignature");
    const newSig = validateP256Signature(rawNewSig, "newKeySignature");

    if (constantTimeEqual(newIdentityBytes, expectedIdentity)) {
      throw new RemoteContinuityError("host_key_rotation_invalid", "unchanged_identity_key");
    }

    const certSnapshot: HostKeyRotationCertificate = {
      protocolVersion,
      hostId,
      prevHostKeyEpoch: prevEpoch,
      newHostKeyEpoch: newEpoch,
      newHostIdentityPubkey: newIdentityBytes,
      newHostNoisePubkey: newNoiseBytes,
      issuedAtMs,
      oldKeySignature: oldSig,
      newKeySignature: newSig,
    };

    const oldTranscript = encodeHostKeyRotationTranscript(certSnapshot, expectedIdentity, "old");
    const newTranscript = encodeHostKeyRotationTranscript(certSnapshot, expectedIdentity, "new");

    let oldValid: unknown;
    let newValid: unknown;
    try {
      const oldKey = await importCanonicalP256PublicKey(expectedIdentity, subtle);
      const newKey = await importCanonicalP256PublicKey(newIdentityBytes, subtle);
      oldValid = await subtle.verify(
        { name: "ECDSA", hash: "SHA-256" },
        oldKey,
        oldSig,
        oldTranscript,
      );
      newValid = await subtle.verify(
        { name: "ECDSA", hash: "SHA-256" },
        newKey,
        newSig,
        newTranscript,
      );
    } catch (error) {
      if (error instanceof RemoteContinuityError) {
        throw error;
      }
      throw new RemoteContinuityError(
        "host_key_rotation_invalid",
        "Host key rotation verification failed",
      );
    }

    if (oldValid !== true) {
      throw new RemoteContinuityError("host_key_rotation_invalid", "old_signature_invalid");
    }
    if (newValid !== true) {
      throw new RemoteContinuityError("host_key_rotation_invalid", "new_signature_invalid");
    }

    this.assertUsable();
    const currentPin = this.pins.get(hostId);
    if (
      !currentPin ||
      currentPin.hostKeyEpoch !== expectedEpoch ||
      !constantTimeEqual(currentPin.identityPubkey, expectedIdentity) ||
      !constantTimeEqual(currentPin.noisePubkey, expectedNoise)
    ) {
      throw new RemoteContinuityError(
        "host_key_rotation_invalid",
        "Host key pin changed during rotation",
      );
    }

    const nextPin: HostKeyPin = {
      hostId,
      hostKeyEpoch: newEpoch,
      identityPubkey: newIdentityBytes,
      noisePubkey: newNoiseBytes,
    };
    this.pins.set(hostId, nextPin);
    this.onRotationCommitted?.(cloneHostPin(nextPin));
    return cloneHostPin(nextPin);
  }
}

type RekeyWindowState = Pick<
  ActiveRoute,
  "lastRekeyAtMs" | "bytesSent" | "bytesReceived" | "messagesSent" | "messagesReceived"
>;

export class MakeBeforeBreakRouteController {
  private readonly lanDwellMs: number;
  private readonly rekeyAfterMs: number;
  private readonly rekeyAfterBytes: number;
  private readonly rekeyAfterMessages: number;
  private readonly clock: MonotonicClock;
  private highestGeneration = -1;
  private activeRoute: ActiveRoute | null = null;
  private lastRekeyState: RekeyWindowState | null = null;
  private candidateRoute: CandidateRoute | null = null;
  private lanStableSinceMs: number | null = null;
  private revoked = false;

  constructor(options: RouteControllerOptions = {}) {
    const lanDwellMs = assertSafePositiveInt(
      options.lanDwellMs ?? REMOTE_LAN_DWELL_MS,
      "invalid_state_transition",
      "lanDwellMs",
    );
    if (lanDwellMs < REMOTE_LAN_DWELL_MS) {
      throw new RemoteContinuityError(
        "invalid_state_transition",
        `lanDwellMs must be at least ${REMOTE_LAN_DWELL_MS}`,
      );
    }
    this.lanDwellMs = lanDwellMs;
    this.rekeyAfterMs = assertSafePositiveInt(
      options.rekeyAfterMs ?? REMOTE_REKEY_AFTER_MS,
      "invalid_state_transition",
      "rekeyAfterMs",
    );
    this.rekeyAfterBytes = assertSafePositiveInt(
      options.rekeyAfterBytes ?? REMOTE_REKEY_AFTER_BYTES,
      "invalid_state_transition",
      "rekeyAfterBytes",
    );
    this.rekeyAfterMessages = assertSafePositiveInt(
      options.rekeyAfterMessages ?? REMOTE_REKEY_AFTER_MESSAGES,
      "invalid_state_transition",
      "rekeyAfterMessages",
    );
    this.clock = options.clock ?? new MonotonicClock(options.initialHighWaterNowMs ?? 0);
  }

  private assertNotRevoked(): void {
    if (this.revoked) {
      throw new RemoteContinuityError("device_revoked");
    }
  }

  private advanceClock(nowMs: number): number {
    return this.clock.advance(nowMs);
  }

  private isRekeyStateExceeded(state: RekeyWindowState, nowMs: number): boolean {
    return (
      nowMs - state.lastRekeyAtMs >= this.rekeyAfterMs ||
      state.bytesSent >= this.rekeyAfterBytes ||
      state.bytesReceived >= this.rekeyAfterBytes ||
      state.messagesSent >= this.rekeyAfterMessages ||
      state.messagesReceived >= this.rekeyAfterMessages
    );
  }

  getActiveRoute(): ActiveRoute | null {
    return this.activeRoute ? { ...this.activeRoute } : null;
  }

  getCandidateRoute(): CandidateRoute | null {
    return this.candidateRoute ? { ...this.candidateRoute } : null;
  }

  getLanStableSinceMs(): number | null {
    return this.lanStableSinceMs;
  }

  getHighestGeneration(): number {
    return this.highestGeneration;
  }

  getHighWaterNowMs(): number {
    return this.clock.getHighWaterNowMs();
  }

  activateInitialRoute(
    routeId: string,
    kind: RemoteRouteKind,
    generation: number,
    nowMs: number,
    authenticated = false,
  ): ActiveRoute {
    this.assertNotRevoked();
    if (this.activeRoute !== null || this.highestGeneration >= 0) {
      throw new RemoteContinuityError(
        "invalid_state_transition",
        "Initial route already activated; use openCandidate and promoteCandidate",
      );
    }
    const isAuthenticated = assertStrictBoolean(
      authenticated,
      "candidate_unauthenticated",
      "authenticated",
    );
    if (isAuthenticated !== true) {
      throw new RemoteContinuityError("candidate_unauthenticated");
    }
    assertRouteKind(kind);
    validateRemoteIdentifier(routeId, "routeId");
    const validGen = assertSafeNonNegativeInt(generation, "stale_generation", "generation");
    if (validGen <= this.highestGeneration) {
      throw new RemoteContinuityError("stale_generation");
    }
    const validNow = this.advanceClock(nowMs);
    this.highestGeneration = validGen;
    this.activeRoute = {
      routeId,
      kind,
      generation: validGen,
      establishedAtMs: validNow,
      lastRekeyAtMs: validNow,
      bytesSent: 0,
      bytesReceived: 0,
      messagesSent: 0,
      messagesReceived: 0,
    };
    this.candidateRoute = null;
    this.lanStableSinceMs = null;
    return { ...this.activeRoute };
  }

  openCandidate(input: CandidateRouteInput): CandidateRoute {
    this.assertNotRevoked();
    assertRouteKind(input.kind);
    validateRemoteIdentifier(input.routeId, "routeId");
    const validGen = assertSafeNonNegativeInt(input.generation, "stale_generation", "generation");
    const verifiedHostKeyMatchesPin = assertStrictBoolean(
      input.verifiedHostKeyMatchesPin,
      "host_key_mismatch",
      "verifiedHostKeyMatchesPin",
    );
    const candidateAuthenticated = assertStrictBoolean(
      input.candidateAuthenticated,
      "candidate_unauthenticated",
      "candidateAuthenticated",
    );
    const resetsRekeyWindow =
      input.resetsRekeyWindow === undefined
        ? false
        : assertStrictBoolean(
            input.resetsRekeyWindow,
            "invalid_state_transition",
            "resetsRekeyWindow",
          );
    if (validGen <= this.highestGeneration) {
      throw new RemoteContinuityError("stale_generation");
    }
    const validNow = this.advanceClock(input.nowMs);
    this.candidateRoute = {
      routeId: input.routeId,
      kind: input.kind,
      generation: validGen,
      verifiedHostKeyMatchesPin,
      candidateAuthenticated,
      resetsRekeyWindow,
      openedAtMs: validNow,
    };
    if (
      input.kind === "lan_direct" &&
      verifiedHostKeyMatchesPin === true &&
      candidateAuthenticated === true
    ) {
      this.lanStableSinceMs = validNow;
    } else {
      this.lanStableSinceMs = null;
    }
    return { ...this.candidateRoute };
  }

  resetLanDwell(): void {
    this.assertNotRevoked();
    this.lanStableSinceMs = null;
  }

  observeLanStable(nowMs: number): number {
    this.assertNotRevoked();
    const validNow = this.advanceClock(nowMs);
    if (
      this.candidateRoute?.kind !== "lan_direct" ||
      this.candidateRoute.verifiedHostKeyMatchesPin !== true ||
      this.candidateRoute.candidateAuthenticated !== true
    ) {
      this.lanStableSinceMs = null;
      return 0;
    }
    if (this.lanStableSinceMs === null) {
      this.lanStableSinceMs = validNow;
    }
    return validNow - this.lanStableSinceMs;
  }

  promoteCandidate(candidateId: string, nowMs: number): ActiveRoute {
    this.assertNotRevoked();
    const validNow = this.advanceClock(nowMs);
    const candidate = this.candidateRoute;
    if (!candidate || candidate.routeId !== candidateId) {
      throw new RemoteContinuityError("invalid_state_transition", "Candidate route not found");
    }
    if (candidate.verifiedHostKeyMatchesPin !== true) {
      throw new RemoteContinuityError("host_key_mismatch", "Candidate host key mismatch");
    }
    if (candidate.candidateAuthenticated !== true) {
      throw new RemoteContinuityError("candidate_unauthenticated");
    }
    if (this.activeRoute && candidate.generation <= this.activeRoute.generation) {
      throw new RemoteContinuityError("stale_generation");
    }
    if (candidate.generation <= this.highestGeneration) {
      throw new RemoteContinuityError("stale_generation");
    }
    if (candidate.kind === "lan_direct") {
      if (this.lanStableSinceMs === null) {
        throw new RemoteContinuityError("lan_dwell_incomplete");
      }
      if (validNow - this.lanStableSinceMs < this.lanDwellMs) {
        throw new RemoteContinuityError("lan_dwell_incomplete");
      }
    }
    const rekeyBaseline = this.activeRoute ?? this.lastRekeyState;
    const resetsRekeyWindow = candidate.resetsRekeyWindow === true;
    if (
      rekeyBaseline !== null &&
      !resetsRekeyWindow &&
      this.isRekeyStateExceeded(rekeyBaseline, validNow)
    ) {
      throw new RemoteContinuityError("rekey_required");
    }
    this.highestGeneration = candidate.generation;
    this.activeRoute = {
      routeId: candidate.routeId,
      kind: candidate.kind,
      generation: candidate.generation,
      establishedAtMs: validNow,
      lastRekeyAtMs:
        rekeyBaseline !== null && !resetsRekeyWindow ? rekeyBaseline.lastRekeyAtMs : validNow,
      bytesSent: rekeyBaseline !== null && !resetsRekeyWindow ? rekeyBaseline.bytesSent : 0,
      bytesReceived:
        rekeyBaseline !== null && !resetsRekeyWindow ? rekeyBaseline.bytesReceived : 0,
      messagesSent: rekeyBaseline !== null && !resetsRekeyWindow ? rekeyBaseline.messagesSent : 0,
      messagesReceived:
        rekeyBaseline !== null && !resetsRekeyWindow ? rekeyBaseline.messagesReceived : 0,
    };
    this.lastRekeyState = null;
    this.candidateRoute = null;
    this.lanStableSinceMs = null;
    return { ...this.activeRoute };
  }

  assertWriteGeneration(generation: number): void {
    this.assertNotRevoked();
    const validGen = assertSafeNonNegativeInt(generation, "stale_generation", "generation");
    if (!this.activeRoute || validGen !== this.activeRoute.generation) {
      throw new RemoteContinuityError("stale_generation");
    }
  }

  isRekeyRequired(nowMs: number): boolean {
    this.assertNotRevoked();
    const validNow = this.advanceClock(nowMs);
    const active = this.activeRoute;
    if (!active) {
      return false;
    }
    return this.isRekeyStateExceeded(active, validNow);
  }

  recordTraffic(direction: "tx" | "rx", bytes: number, nowMs: number): void {
    this.assertNotRevoked();
    const active = this.activeRoute;
    if (!active) {
      throw new RemoteContinuityError("stale_generation", "No active route");
    }
    const validBytes = assertSafeNonNegativeInt(bytes, "invalid_state_transition", "bytes");
    this.advanceClock(nowMs);
    if (direction === "tx") {
      const nextBytes = assertSafeSum(active.bytesSent, validBytes, "bytesSent");
      const nextMessages = assertSafeSum(active.messagesSent, 1, "messagesSent");
      active.bytesSent = nextBytes;
      active.messagesSent = nextMessages;
    } else {
      const nextBytes = assertSafeSum(active.bytesReceived, validBytes, "bytesReceived");
      const nextMessages = assertSafeSum(active.messagesReceived, 1, "messagesReceived");
      active.bytesReceived = nextBytes;
      active.messagesReceived = nextMessages;
    }
  }

  assertWriteAllowed(generation: number, nowMs: number, payloadBytes = 0): void {
    this.assertWriteGeneration(generation);
    const validPayload = assertSafeNonNegativeInt(
      payloadBytes,
      "invalid_state_transition",
      "payloadBytes",
    );
    if (this.isRekeyRequired(nowMs)) {
      throw new RemoteContinuityError("rekey_required");
    }
    const active = this.activeRoute;
    if (!active) {
      throw new RemoteContinuityError("stale_generation", "No active route");
    }
    const nextBytes = active.bytesSent + validPayload;
    const nextMessages = active.messagesSent + 1;
    if (
      !Number.isSafeInteger(nextBytes) ||
      !Number.isSafeInteger(nextMessages) ||
      nextBytes > this.rekeyAfterBytes ||
      nextMessages > this.rekeyAfterMessages
    ) {
      throw new RemoteContinuityError("rekey_required");
    }
  }

  completeRekey(newGeneration: number, nowMs: number): ActiveRoute {
    this.assertNotRevoked();
    const validNow = this.advanceClock(nowMs);
    if (!this.activeRoute) {
      throw new RemoteContinuityError("invalid_state_transition", "No active route");
    }
    const validGen = assertSafeNonNegativeInt(newGeneration, "stale_generation", "newGeneration");
    if (validGen <= this.activeRoute.generation || validGen <= this.highestGeneration) {
      throw new RemoteContinuityError("stale_generation");
    }
    this.highestGeneration = validGen;
    this.activeRoute.generation = validGen;
    this.activeRoute.lastRekeyAtMs = validNow;
    this.activeRoute.bytesSent = 0;
    this.activeRoute.bytesReceived = 0;
    this.activeRoute.messagesSent = 0;
    this.activeRoute.messagesReceived = 0;
    return { ...this.activeRoute };
  }

  clearPhysicalRoutes(): void {
    if (this.activeRoute !== null) {
      this.lastRekeyState = {
        lastRekeyAtMs: this.activeRoute.lastRekeyAtMs,
        bytesSent: this.activeRoute.bytesSent,
        bytesReceived: this.activeRoute.bytesReceived,
        messagesSent: this.activeRoute.messagesSent,
        messagesReceived: this.activeRoute.messagesReceived,
      };
    }
    this.activeRoute = null;
    this.candidateRoute = null;
    this.lanStableSinceMs = null;
  }

  revokeAndClear(): void {
    this.revoked = true;
    this.clearPhysicalRoutes();
    this.lastRekeyState = null;
  }
}

export class ResumeTicketStore {
  private readonly defaultTtlMs: number;
  private readonly maxConsumedHistory: number;
  private readonly maxActiveTickets: number;
  private readonly activeTickets = new Map<string, ResumeTicket>();
  private readonly consumedSet = new Set<string>();
  private readonly consumedOrder: string[] = [];
  private readonly clock: MonotonicClock;
  private revoked = false;

  constructor(options: ResumeTicketStoreOptions = {}) {
    const defaultTtlMs = assertSafePositiveInt(
      options.defaultTtlMs ?? REMOTE_RESUME_TICKET_TTL_MS,
      "ticket_invalid",
      "defaultTtlMs",
    );
    if (defaultTtlMs > REMOTE_RESUME_TICKET_TTL_MS) {
      throw new RemoteContinuityError("ticket_invalid", "Resume ticket TTL exceeds 60s");
    }
    this.defaultTtlMs = defaultTtlMs;
    this.maxConsumedHistory = assertSafePositiveInt(
      options.maxConsumedHistory ?? REMOTE_MAX_CONSUMED_TICKETS,
      "ticket_invalid",
      "maxConsumedHistory",
    );
    this.maxActiveTickets = assertSafePositiveInt(
      options.maxActiveTickets ?? REMOTE_MAX_ACTIVE_TICKETS,
      "ticket_invalid",
      "maxActiveTickets",
    );
    this.clock = options.clock ?? new MonotonicClock(options.initialHighWaterNowMs ?? 0);
  }

  private assertNotRevoked(): void {
    if (this.revoked) {
      throw new RemoteContinuityError("device_revoked");
    }
  }

  private advanceClock(nowMs: number): number {
    return this.clock.advance(nowMs);
  }

  private recordConsumed(ticketId: string): void {
    if (this.consumedSet.has(ticketId)) {
      return;
    }
    this.consumedSet.add(ticketId);
    this.consumedOrder.push(ticketId);
    while (this.consumedOrder.length > this.maxConsumedHistory) {
      const oldest = this.consumedOrder.shift();
      if (oldest !== undefined) {
        this.consumedSet.delete(oldest);
      }
    }
  }

  private pruneExpired(nowMs: number): void {
    for (const [id, ticket] of this.activeTickets.entries()) {
      if (nowMs >= ticket.expiresAtMs) {
        this.activeTickets.delete(id);
      }
    }
  }

  exportHighWaterNowMs(): number {
    return this.clock.getHighWaterNowMs();
  }

  restoreHighWaterNowMs(persistedMs: number): void {
    this.clock.restore(persistedMs);
  }

  getActiveCount(): number {
    return this.activeTickets.size;
  }

  getConsumedHistoryCount(): number {
    return this.consumedOrder.length;
  }

  revokeActiveTickets(): void {
    this.activeTickets.clear();
  }

  issue(input: IssueResumeTicketInput): ResumeTicket {
    this.assertNotRevoked();
    const validNow = this.advanceClock(input.nowMs);
    validateRemoteIdentifier(input.ticketId, "ticketId");
    validateRemoteIdentifier(input.hostId, "hostId");
    validateRemoteIdentifier(input.deviceId, "deviceId");
    const hostKeyEpoch = assertSafeNonNegativeInt(
      input.hostKeyEpoch,
      "ticket_invalid",
      "hostKeyEpoch",
    );
    const deviceKeyEpoch = assertSafeNonNegativeInt(
      input.deviceKeyEpoch,
      "ticket_invalid",
      "deviceKeyEpoch",
    );
    const permissionEpoch = assertSafeNonNegativeInt(
      input.permissionEpoch,
      "ticket_invalid",
      "permissionEpoch",
    );
    const ttlMs = assertSafePositiveInt(
      input.ttlMs ?? this.defaultTtlMs,
      "ticket_invalid",
      "ttlMs",
    );
    if (ttlMs > REMOTE_RESUME_TICKET_TTL_MS) {
      throw new RemoteContinuityError("ticket_invalid", "Resume ticket TTL exceeds 60s");
    }
    this.pruneExpired(validNow);
    if (this.consumedSet.has(input.ticketId) || this.activeTickets.has(input.ticketId)) {
      throw new RemoteContinuityError("ticket_replayed");
    }
    if (this.activeTickets.size >= this.maxActiveTickets) {
      throw new RemoteContinuityError("ticket_invalid", "Active resume ticket limit exceeded");
    }
    const expiresAtMs = validNow + ttlMs;
    if (!Number.isSafeInteger(expiresAtMs)) {
      throw new RemoteContinuityError("ticket_invalid", "Ticket expiry overflows safe integer");
    }
    const ticket: ResumeTicket = {
      ticketId: input.ticketId,
      hostId: input.hostId,
      hostKeyEpoch,
      deviceId: input.deviceId,
      deviceKeyEpoch,
      permissionEpoch,
      issuedAtMs: validNow,
      expiresAtMs,
    };
    this.activeTickets.set(ticket.ticketId, ticket);
    return { ...ticket };
  }

  consume(input: ConsumeResumeTicketInput): ResumeTicket {
    this.assertNotRevoked();
    const carriesZeroRttWrite = assertStrictBoolean(
      input.carriesZeroRttWrite,
      "ticket_zero_rtt_forbidden",
      "carriesZeroRttWrite",
    );
    const newNoiseHandshakeCompleted = assertStrictBoolean(
      input.newNoiseHandshakeCompleted,
      "ticket_handshake_incomplete",
      "newNoiseHandshakeCompleted",
    );
    const validNow = this.advanceClock(input.nowMs);
    if (carriesZeroRttWrite === true) {
      throw new RemoteContinuityError("ticket_zero_rtt_forbidden");
    }
    if (newNoiseHandshakeCompleted !== true) {
      throw new RemoteContinuityError("ticket_handshake_incomplete");
    }
    validateRemoteIdentifier(input.ticketId, "ticketId");
    if (this.consumedSet.has(input.ticketId)) {
      throw new RemoteContinuityError("ticket_replayed");
    }
    const ticket = this.activeTickets.get(input.ticketId);
    if (!ticket) {
      throw new RemoteContinuityError("ticket_invalid");
    }
    if (validNow >= ticket.expiresAtMs) {
      this.activeTickets.delete(ticket.ticketId);
      throw new RemoteContinuityError("ticket_expired");
    }
    if (
      ticket.hostId !== input.hostId ||
      ticket.hostKeyEpoch !== input.hostKeyEpoch ||
      ticket.deviceId !== input.deviceId ||
      ticket.deviceKeyEpoch !== input.deviceKeyEpoch ||
      ticket.permissionEpoch !== input.permissionEpoch
    ) {
      throw new RemoteContinuityError("ticket_permission_mismatch");
    }
    this.activeTickets.delete(ticket.ticketId);
    this.recordConsumed(ticket.ticketId);
    return { ...ticket };
  }

  clearAll(): void {
    this.activeTickets.clear();
    this.consumedSet.clear();
    this.consumedOrder.length = 0;
  }

  revokeAndClear(): void {
    this.revoked = true;
    this.clearAll();
  }
}

export function parseSseLastEventId(raw: string): ParsedSseCursor {
  if (typeof raw !== "string" || raw.length === 0 || CONTROL_CHAR_RE.test(raw)) {
    throw new RemoteContinuityError("cursor_invalid");
  }
  const agUiMatch = STRICT_AG_UI_CURSOR_RE.exec(raw);
  if (agUiMatch) {
    const runRaw = agUiMatch[1];
    const globalRaw = agUiMatch[2];
    if (runRaw === undefined || globalRaw === undefined) {
      throw new RemoteContinuityError("cursor_invalid");
    }
    const runSeq = Number(runRaw);
    const globalSeq = Number(globalRaw);
    if (!Number.isSafeInteger(runSeq) || !Number.isSafeInteger(globalSeq)) {
      throw new RemoteContinuityError("cursor_invalid");
    }
    return {
      format: "ag_ui",
      runSeq,
      globalSeq,
    };
  }
  const globalMatch = STRICT_GLOBAL_CURSOR_RE.exec(raw);
  if (globalMatch) {
    const globalRaw = globalMatch[1];
    if (globalRaw === undefined) {
      throw new RemoteContinuityError("cursor_invalid");
    }
    const globalSeq = Number(globalRaw);
    if (!Number.isSafeInteger(globalSeq)) {
      throw new RemoteContinuityError("cursor_invalid");
    }
    return {
      format: "global",
      runSeq: null,
      globalSeq,
    };
  }
  throw new RemoteContinuityError("cursor_invalid");
}

export class RemoteCursorStore {
  private currentPermissionEpoch: number;
  private requiresPermissionRecheck = false;
  private lastGlobalSeq: number | null = null;
  private lastRunSeq: number | null = null;
  private lastWsSeq: number | null = null;
  private readonly onPermissionEpochChanged?: () => void;
  private revoked = false;

  constructor(initialPermissionEpoch = 0, hooks?: { onPermissionEpochChanged?: () => void }) {
    this.currentPermissionEpoch = assertSafeNonNegativeInt(
      initialPermissionEpoch,
      "invalid_epoch",
      "initialPermissionEpoch",
    );
    this.onPermissionEpochChanged = hooks?.onPermissionEpochChanged;
  }

  private assertNotRevoked(): void {
    if (this.revoked) {
      throw new RemoteContinuityError("device_revoked");
    }
  }

  snapshot(): CursorSnapshot {
    return {
      currentPermissionEpoch: this.currentPermissionEpoch,
      requiresPermissionRecheck: this.requiresPermissionRecheck,
      lastGlobalSeq: this.lastGlobalSeq,
      lastRunSeq: this.lastRunSeq,
      lastWsSeq: this.lastWsSeq,
      revoked: this.revoked,
    };
  }

  setPermissionEpoch(nextEpoch: number): void {
    this.assertNotRevoked();
    const validEpoch = assertSafeNonNegativeInt(nextEpoch, "invalid_epoch", "permissionEpoch");
    if (validEpoch < this.currentPermissionEpoch) {
      throw new RemoteContinuityError("invalid_epoch", "Permission epoch cannot decrease");
    }
    if (validEpoch > this.currentPermissionEpoch) {
      this.currentPermissionEpoch = validEpoch;
      this.requiresPermissionRecheck = true;
      this.onPermissionEpochChanged?.();
    }
  }

  completePermissionRecheck(verifiedEpoch: number): void {
    this.assertNotRevoked();
    const validEpoch = assertSafeNonNegativeInt(verifiedEpoch, "invalid_epoch", "verifiedEpoch");
    if (validEpoch !== this.currentPermissionEpoch) {
      throw new RemoteContinuityError("cursor_permission_epoch_mismatch");
    }
    this.requiresPermissionRecheck = false;
  }

  applyEvent(input: CursorUpdateInput): CursorSnapshot {
    this.assertNotRevoked();
    if (this.requiresPermissionRecheck) {
      throw new RemoteContinuityError("cursor_permission_recheck_required");
    }
    const eventEpoch = assertSafeNonNegativeInt(
      input.eventPermissionEpoch,
      "invalid_epoch",
      "eventPermissionEpoch",
    );
    if (eventEpoch !== this.currentPermissionEpoch) {
      throw new RemoteContinuityError("cursor_permission_epoch_mismatch");
    }
    const uiApplied = assertStrictBoolean(input.uiApplied, "invalid_state_transition", "uiApplied");
    if (uiApplied !== true) {
      throw new RemoteContinuityError(
        "invalid_state_transition",
        "Stream position may only advance after UI state is applied",
      );
    }

    let nextGlobal = input.globalSeq;
    let nextRun = input.runSeq;
    if (input.lastEventId !== undefined) {
      const parsed = parseSseLastEventId(input.lastEventId);
      if (nextGlobal !== undefined && nextGlobal !== parsed.globalSeq) {
        throw new RemoteContinuityError("cursor_invalid", "globalSeq mismatch with Last-Event-ID");
      }
      nextGlobal = parsed.globalSeq;
      if (parsed.runSeq !== null) {
        if (nextRun !== undefined && nextRun !== parsed.runSeq) {
          throw new RemoteContinuityError("cursor_invalid", "runSeq mismatch with Last-Event-ID");
        }
        nextRun = parsed.runSeq;
      }
    }

    if (nextGlobal !== undefined) {
      const validGlobal = assertSafeNonNegativeInt(nextGlobal, "cursor_invalid", "globalSeq");
      if (this.lastGlobalSeq !== null && validGlobal < this.lastGlobalSeq) {
        throw new RemoteContinuityError("cursor_regression", "globalSeq regressed");
      }
      nextGlobal = validGlobal;
    }

    if (nextRun !== undefined) {
      const validRun = assertSafeNonNegativeInt(nextRun, "cursor_invalid", "runSeq");
      if (this.lastRunSeq !== null && validRun < this.lastRunSeq) {
        throw new RemoteContinuityError("cursor_regression", "runSeq regressed");
      }
      nextRun = validRun;
    }

    let nextWs = input.wsSeq;
    if (nextWs !== undefined) {
      const validWs = assertSafeNonNegativeInt(nextWs, "cursor_invalid", "wsSeq");
      if (this.lastWsSeq !== null && validWs < this.lastWsSeq) {
        throw new RemoteContinuityError("cursor_regression", "wsSeq regressed");
      }
      nextWs = validWs;
    }

    if (nextGlobal !== undefined) {
      this.lastGlobalSeq = nextGlobal;
    }
    if (nextRun !== undefined) {
      this.lastRunSeq = nextRun;
    }
    if (nextWs !== undefined) {
      this.lastWsSeq = nextWs;
    }

    return this.snapshot();
  }

  formatAgUiLastEventId(): string | null {
    if (this.revoked || this.requiresPermissionRecheck) {
      return null;
    }
    if (this.lastGlobalSeq === null && this.lastRunSeq === null) {
      return null;
    }
    return `r:${this.lastRunSeq ?? 0},g:${this.lastGlobalSeq ?? 0}`;
  }

  formatComputerLastEventId(): string | null {
    if (this.revoked || this.requiresPermissionRecheck || this.lastGlobalSeq === null) {
      return null;
    }
    return `g:${this.lastGlobalSeq}`;
  }

  clearAll(): void {
    this.lastGlobalSeq = null;
    this.lastRunSeq = null;
    this.lastWsSeq = null;
  }

  revokeAndClear(): void {
    this.revoked = true;
    this.clearAll();
  }
}

export function canAutoRetry(request: RemoteRetryRequest): boolean {
  if (request.operation === "read") {
    return true;
  }
  if (request.operation === "send_message") {
    if (typeof request.clientMessageId !== "string") {
      return false;
    }
    if (request.clientMessageId.length > REMOTE_MAX_CLIENT_MESSAGE_ID_LEN) {
      return false;
    }
    if (CONTROL_CHAR_RE.test(request.clientMessageId)) {
      return false;
    }
    return request.clientMessageId.trim().length > 0;
  }
  return false;
}

export function isZeroRttForbiddenOperation(operation: RemoteOperationKind): boolean {
  return operation !== "read";
}

export class RemoteContinuityAdapter {
  private enabled: boolean;
  private readonly permissionScope: RemotePermissionScope;
  private readonly workerKind: RemoteWorkerKind;
  private readonly subtleOverride?: SubtleCrypto | null;
  private readonly clock: MonotonicClock;
  private readonly lifetimes: RemoteLifetimes = {
    deviceTrust: "active",
    userTask: "idle",
    logicalSession: "inactive",
    physicalSocket: "disconnected",
  };
  private deviceIdentityKey: CryptoKey | null = null;
  private boundHostId: string | null = null;
  private boundDeviceId: string | null = null;
  private boundDeviceKeyEpoch: number | null = null;
  private candidateRouteId: string | null = null;
  private candidateHostKeyEpoch: number | null = null;
  private revoked = false;

  readonly hostKeyPinStore: HostKeyPinStore;
  readonly routeController: MakeBeforeBreakRouteController;
  readonly ticketStore: ResumeTicketStore;
  readonly cursorStore: RemoteCursorStore;

  constructor(
    config: Partial<RemoteContinuityAdapterConfig> = {},
    options: {
      subtle?: SubtleCrypto | null;
      initialPermissionEpoch?: number;
      hostId?: string;
      deviceId?: string;
      deviceKeyEpoch?: number;
    } = {},
  ) {
    const merged: RemoteContinuityAdapterConfig = {
      ...DEFAULT_REMOTE_ADAPTER_CONFIG,
      ...config,
    };
    assertDedicatedWorkerKind(merged.workerKind);
    assertWebScopeFloor(merged.permissionScope, merged.canApproveEnrollments);
    const enabled = assertStrictBoolean(merged.enabled, "invalid_state_transition", "enabled");
    if (options.hostId !== undefined) {
      validateRemoteIdentifier(options.hostId, "hostId");
      this.boundHostId = options.hostId;
    }
    if (options.deviceId !== undefined) {
      validateRemoteIdentifier(options.deviceId, "deviceId");
      this.boundDeviceId = options.deviceId;
    }
    if (options.deviceKeyEpoch !== undefined) {
      this.boundDeviceKeyEpoch = assertSafeNonNegativeInt(
        options.deviceKeyEpoch,
        "invalid_epoch",
        "deviceKeyEpoch",
      );
    }
    this.enabled = enabled;
    this.permissionScope = merged.permissionScope;
    this.workerKind = merged.workerKind;
    this.subtleOverride = options.subtle;
    this.clock = new MonotonicClock(merged.initialHighWaterNowMs);
    this.ticketStore = new ResumeTicketStore({
      defaultTtlMs: merged.resumeTicketTtlMs,
      maxConsumedHistory: merged.maxConsumedTicketHistory,
      maxActiveTickets: merged.maxActiveTickets,
      clock: this.clock,
    });
    this.hostKeyPinStore = new HostKeyPinStore(options.subtle, {
      isEnabled: () => this.enabled,
      onRotationCommitted: () => {
        this.ticketStore.revokeActiveTickets();
        this.routeController.clearPhysicalRoutes();
        this.lifetimes.physicalSocket = "disconnected";
        if (this.lifetimes.logicalSession === "active") {
          this.lifetimes.logicalSession = "suspended";
        }
      },
    });
    this.routeController = new MakeBeforeBreakRouteController({
      lanDwellMs: merged.lanDwellMs,
      rekeyAfterMs: merged.rekeyAfterMs,
      rekeyAfterBytes: merged.rekeyAfterBytes,
      rekeyAfterMessages: merged.rekeyAfterMessages,
      clock: this.clock,
    });
    this.cursorStore = new RemoteCursorStore(options.initialPermissionEpoch ?? 0, {
      onPermissionEpochChanged: () => {
        this.ticketStore.revokeActiveTickets();
      },
    });
  }

  private assertUsable(): void {
    if (this.revoked) {
      throw new RemoteContinuityError("device_revoked");
    }
    if (!this.enabled) {
      throw new RemoteContinuityError("adapter_disabled");
    }
  }

  private assertHostPinned(): HostKeyPin {
    if (this.boundHostId === null) {
      throw new RemoteContinuityError("host_key_mismatch", "No host key pin registered");
    }
    const pin = this.hostKeyPinStore.get(this.boundHostId);
    if (!pin) {
      throw new RemoteContinuityError("host_key_mismatch", "No host key pin registered");
    }
    return pin;
  }

  isEnabled(): boolean {
    return this.enabled;
  }

  isRevoked(): boolean {
    return this.revoked;
  }

  getPermissionScope(): RemotePermissionScope {
    return this.permissionScope;
  }

  getWorkerKind(): RemoteWorkerKind {
    return this.workerKind;
  }

  enable(): void {
    if (this.revoked) {
      throw new RemoteContinuityError("device_revoked");
    }
    this.enabled = true;
  }

  disable(): void {
    this.enabled = false;
    this.candidateRouteId = null;
    this.candidateHostKeyEpoch = null;
    this.routeController.clearPhysicalRoutes();
    this.lifetimes.physicalSocket = "disconnected";
    if (this.lifetimes.logicalSession === "active") {
      this.lifetimes.logicalSession = "suspended";
    }
  }

  registerDeviceIdentityKey(privateKey: CryptoKey): void {
    this.assertUsable();
    resolveSubtleCrypto(this.subtleOverride);
    assertNonExtractableP256CryptoKey(privateKey, "private");
    this.deviceIdentityKey = privateKey;
  }

  hasDeviceIdentityKey(): boolean {
    return this.deviceIdentityKey !== null;
  }

  markTaskRunning(): void {
    this.assertUsable();
    this.lifetimes.userTask = "running";
  }

  bindDevice(deviceId: string, deviceKeyEpoch: number): void {
    this.assertUsable();
    validateRemoteIdentifier(deviceId, "deviceId");
    const validEpoch = assertSafeNonNegativeInt(deviceKeyEpoch, "invalid_epoch", "deviceKeyEpoch");
    if (this.boundDeviceId !== null && this.boundDeviceId !== deviceId) {
      throw new RemoteContinuityError(
        "invalid_state_transition",
        "Adapter is already bound to a different device",
      );
    }
    if (this.boundDeviceKeyEpoch !== null && validEpoch < this.boundDeviceKeyEpoch) {
      throw new RemoteContinuityError("invalid_epoch", "Device key epoch cannot decrease");
    }
    if (this.boundDeviceKeyEpoch !== null && validEpoch > this.boundDeviceKeyEpoch) {
      this.ticketStore.revokeActiveTickets();
    }
    this.boundDeviceId = deviceId;
    this.boundDeviceKeyEpoch = validEpoch;
  }

  pinHost(pin: HostKeyPin): void {
    this.assertUsable();
    if (this.boundHostId !== null && pin && typeof pin === "object" && pin.hostId !== this.boundHostId) {
      throw new RemoteContinuityError(
        "host_key_mismatch",
        "Adapter is already bound to a different host",
      );
    }
    this.hostKeyPinStore.pinInitial(pin);
    if (this.boundHostId === null) {
      this.boundHostId = pin.hostId;
    }
  }

  async rotateHostKey(cert: HostKeyRotationCertificate): Promise<HostKeyPin> {
    this.assertUsable();
    if (!cert || typeof cert !== "object") {
      throw new RemoteContinuityError("host_key_rotation_invalid", "Invalid rotation certificate");
    }
    validateRemoteIdentifier(cert.hostId, "hostId");
    if (this.boundHostId !== null && cert.hostId !== this.boundHostId) {
      throw new RemoteContinuityError(
        "host_key_mismatch",
        "Host key rotation hostId does not match bound host",
      );
    }
    return this.hostKeyPinStore.applyRotation(cert);
  }

  activateRoute(
    routeId: string,
    kind: RemoteRouteKind,
    generation: number,
    nowMs: number,
    authenticated = false,
  ): ActiveRoute {
    this.assertUsable();
    this.assertHostPinned();
    const active = this.routeController.activateInitialRoute(
      routeId,
      kind,
      generation,
      nowMs,
      authenticated,
    );
    this.lifetimes.logicalSession = "active";
    this.lifetimes.physicalSocket = "connected";
    return active;
  }

  openCandidate(input: CandidateRouteInput): CandidateRoute {
    this.assertUsable();
    const pin = this.assertHostPinned();
    const candidate = this.routeController.openCandidate(input);
    this.candidateRouteId = candidate.routeId;
    this.candidateHostKeyEpoch = pin.hostKeyEpoch;
    this.lifetimes.physicalSocket =
      this.routeController.getActiveRoute() !== null ? "connected" : "connecting";
    return candidate;
  }

  resetLanDwell(): void {
    this.assertUsable();
    this.routeController.resetLanDwell();
  }

  promoteCandidate(candidateId: string, nowMs: number): ActiveRoute {
    this.assertUsable();
    const pin = this.assertHostPinned();
    if (
      this.candidateRouteId !== null &&
      this.candidateRouteId === candidateId &&
      this.candidateHostKeyEpoch !== pin.hostKeyEpoch
    ) {
      throw new RemoteContinuityError(
        "host_key_mismatch",
        "Candidate host key epoch does not match current pin",
      );
    }
    const routeCandidate = this.routeController.getCandidateRoute();
    if (
      routeCandidate &&
      routeCandidate.routeId === candidateId &&
      (this.candidateRouteId !== candidateId || this.candidateHostKeyEpoch !== pin.hostKeyEpoch)
    ) {
      throw new RemoteContinuityError(
        "host_key_mismatch",
        "Candidate host key epoch does not match current pin",
      );
    }
    const promoted = this.routeController.promoteCandidate(candidateId, nowMs);
    this.candidateRouteId = null;
    this.candidateHostKeyEpoch = null;
    this.lifetimes.logicalSession = "active";
    this.lifetimes.physicalSocket = "connected";
    return promoted;
  }

  writeFrame(
    generation: number,
    operation: RemoteOperationKind,
    payloadBytes: number,
    nowMs: number,
    clientMessageId?: string | null,
  ): { accepted: true; canRetry: boolean } {
    this.assertUsable();
    if (typeof operation !== "string" || !VALID_OPERATIONS.has(operation) || operation === "unknown") {
      throw new RemoteContinuityError("permission_denied", "Unknown operation denied");
    }
    if (operation === "enroll_device") {
      throw new RemoteContinuityError(
        "permission_denied",
        "Web cannot approve device enrollments",
      );
    }
    if (operation !== "read") {
      if (this.permissionScope === "mobile:readonly") {
        throw new RemoteContinuityError(
          "permission_denied",
          "Read-only Web scope denies write operations",
        );
      }
      if (operation !== "send_message") {
        throw new RemoteContinuityError(
          "permission_denied",
          "Operation is not permitted for this Web scope",
        );
      }
    }
    this.routeController.assertWriteAllowed(generation, nowMs, payloadBytes);
    this.routeController.recordTraffic("tx", payloadBytes, nowMs);
    return {
      accepted: true,
      canRetry: canAutoRetry({ operation, clientMessageId }),
    };
  }

  setPermissionEpoch(nextEpoch: number): void {
    this.assertUsable();
    this.cursorStore.setPermissionEpoch(nextEpoch);
  }

  completePermissionRecheck(verifiedEpoch: number): void {
    this.assertUsable();
    this.cursorStore.completePermissionRecheck(verifiedEpoch);
  }

  issueResumeTicket(input: IssueResumeTicketInput): ResumeTicket {
    this.assertUsable();
    if (!input || typeof input !== "object") {
      throw new RemoteContinuityError("ticket_invalid");
    }
    validateRemoteIdentifier(input.hostId, "hostId");
    validateRemoteIdentifier(input.deviceId, "deviceId");
    const hostKeyEpoch = assertSafeNonNegativeInt(
      input.hostKeyEpoch,
      "ticket_invalid",
      "hostKeyEpoch",
    );
    const deviceKeyEpoch = assertSafeNonNegativeInt(
      input.deviceKeyEpoch,
      "ticket_invalid",
      "deviceKeyEpoch",
    );
    const permissionEpoch = assertSafeNonNegativeInt(
      input.permissionEpoch,
      "ticket_invalid",
      "permissionEpoch",
    );
    const pin = this.assertHostPinned();
    if (input.hostId !== this.boundHostId) {
      throw new RemoteContinuityError("ticket_permission_mismatch");
    }
    if (pin.hostKeyEpoch !== hostKeyEpoch) {
      throw new RemoteContinuityError("ticket_permission_mismatch");
    }
    if (this.boundDeviceId !== null && input.deviceId !== this.boundDeviceId) {
      throw new RemoteContinuityError("ticket_permission_mismatch");
    }
    if (this.boundDeviceKeyEpoch !== null && deviceKeyEpoch !== this.boundDeviceKeyEpoch) {
      throw new RemoteContinuityError("ticket_permission_mismatch");
    }
    const cursorSnapshot = this.cursorStore.snapshot();
    if (cursorSnapshot.requiresPermissionRecheck) {
      throw new RemoteContinuityError("cursor_permission_recheck_required");
    }
    if (cursorSnapshot.currentPermissionEpoch !== permissionEpoch) {
      throw new RemoteContinuityError("ticket_permission_mismatch");
    }
    return this.ticketStore.issue(input);
  }

  consumeResumeTicket(input: ConsumeResumeTicketInput): ResumeTicket {
    this.assertUsable();
    if (!input || typeof input !== "object") {
      throw new RemoteContinuityError("ticket_invalid");
    }
    const carriesZeroRttWrite = assertStrictBoolean(
      input.carriesZeroRttWrite,
      "ticket_zero_rtt_forbidden",
      "carriesZeroRttWrite",
    );
    const newNoiseHandshakeCompleted = assertStrictBoolean(
      input.newNoiseHandshakeCompleted,
      "ticket_handshake_incomplete",
      "newNoiseHandshakeCompleted",
    );
    if (carriesZeroRttWrite === true) {
      throw new RemoteContinuityError("ticket_zero_rtt_forbidden");
    }
    if (newNoiseHandshakeCompleted !== true) {
      throw new RemoteContinuityError("ticket_handshake_incomplete");
    }
    validateRemoteIdentifier(input.ticketId, "ticketId");
    validateRemoteIdentifier(input.hostId, "hostId");
    validateRemoteIdentifier(input.deviceId, "deviceId");
    const hostKeyEpoch = assertSafeNonNegativeInt(
      input.hostKeyEpoch,
      "ticket_invalid",
      "hostKeyEpoch",
    );
    const deviceKeyEpoch = assertSafeNonNegativeInt(
      input.deviceKeyEpoch,
      "ticket_invalid",
      "deviceKeyEpoch",
    );
    const permissionEpoch = assertSafeNonNegativeInt(
      input.permissionEpoch,
      "ticket_invalid",
      "permissionEpoch",
    );
    if (this.boundHostId === null || input.hostId !== this.boundHostId) {
      throw new RemoteContinuityError("ticket_permission_mismatch");
    }
    const pin = this.hostKeyPinStore.get(input.hostId);
    if (!pin) {
      throw new RemoteContinuityError("host_key_mismatch", "No host key pin registered");
    }
    if (pin.hostKeyEpoch !== hostKeyEpoch) {
      throw new RemoteContinuityError("ticket_permission_mismatch");
    }
    const cursorSnapshot = this.cursorStore.snapshot();
    if (cursorSnapshot.requiresPermissionRecheck) {
      throw new RemoteContinuityError("cursor_permission_recheck_required");
    }
    if (cursorSnapshot.currentPermissionEpoch !== permissionEpoch) {
      throw new RemoteContinuityError("ticket_permission_mismatch");
    }
    if (
      this.boundDeviceId === null ||
      this.boundDeviceKeyEpoch === null ||
      input.deviceId !== this.boundDeviceId ||
      deviceKeyEpoch !== this.boundDeviceKeyEpoch
    ) {
      throw new RemoteContinuityError("ticket_permission_mismatch");
    }
    const ticket = this.ticketStore.consume(input);
    this.lifetimes.logicalSession = "active";
    return ticket;
  }

  applyCursor(input: CursorUpdateInput): CursorSnapshot {
    this.assertUsable();
    return this.cursorStore.applyEvent(input);
  }

  disconnect(reason: RemoteDisconnectReason, nowMs: number): RemoteDisconnectResult {
    if (reason === "device_revoked") {
      this.revoked = true;
      this.deviceIdentityKey = null;
      this.boundHostId = null;
      this.boundDeviceId = null;
      this.boundDeviceKeyEpoch = null;
      this.candidateRouteId = null;
      this.candidateHostKeyEpoch = null;
      this.lifetimes.deviceTrust = "revoked";
      this.lifetimes.logicalSession = "terminated";
      this.lifetimes.physicalSocket = "disconnected";
      this.hostKeyPinStore.revokeAndClear();
      this.routeController.revokeAndClear();
      this.ticketStore.revokeAndClear();
      this.cursorStore.revokeAndClear();
      return {
        reason,
        callAbort: false,
        callHoldDisconnect: true,
        wipedState: true,
        lifetimes: { ...this.lifetimes },
      };
    }

    if (this.revoked) {
      throw new RemoteContinuityError("device_revoked");
    }

    if (reason !== "transport_lost" && reason !== "user_abort") {
      throw new RemoteContinuityError("invalid_state_transition", "Unknown disconnect reason");
    }

    if (!this.enabled) {
      throw new RemoteContinuityError("adapter_disabled");
    }

    this.clock.advance(nowMs);

    if (reason === "transport_lost") {
      this.candidateRouteId = null;
      this.candidateHostKeyEpoch = null;
      this.routeController.clearPhysicalRoutes();
      this.lifetimes.physicalSocket = "disconnected";
      if (this.lifetimes.logicalSession === "active") {
        this.lifetimes.logicalSession = "suspended";
      }
      return {
        reason,
        callAbort: false,
        callHoldDisconnect: false,
        wipedState: false,
        lifetimes: { ...this.lifetimes },
      };
    }

    this.lifetimes.userTask = "abort_requested";
    return {
      reason,
      callAbort: true,
      callHoldDisconnect: false,
      wipedState: false,
      lifetimes: { ...this.lifetimes },
    };
  }

  snapshot(): RemoteAdapterSnapshot {
    return {
      enabled: this.enabled,
      revoked: this.revoked,
      permissionScope: this.permissionScope,
      workerKind: this.workerKind,
      lifetimes: { ...this.lifetimes },
      activeRoute: this.routeController.getActiveRoute(),
      candidateRoute: this.routeController.getCandidateRoute(),
      lanStableSinceMs: this.routeController.getLanStableSinceMs(),
      highestGeneration: this.routeController.getHighestGeneration(),
      highWaterNowMs: this.clock.getHighWaterNowMs(),
      cursor: this.cursorStore.snapshot(),
      activeTicketCount: this.ticketStore.getActiveCount(),
    };
  }
}

export function validateWorkerBridgeRequest(raw: unknown): RemoteWorkerBridgeRequest {
  if (!raw || typeof raw !== "object") {
    throw new RemoteContinuityError("invalid_state_transition", "Worker request must be an object");
  }
  const candidate = raw as Record<string, unknown>;
  assertDedicatedWorkerKind(candidate.workerKind);
  if (typeof candidate.requestId !== "string" || candidate.requestId.length === 0) {
    throw new RemoteContinuityError("invalid_identifier", "Invalid requestId");
  }
  if (typeof candidate.kind !== "string" || candidate.kind.length === 0) {
    throw new RemoteContinuityError("invalid_state_transition", "Invalid request kind");
  }
  switch (candidate.kind) {
    case "pin_host":
      if (!candidate.pin || typeof candidate.pin !== "object") {
        throw new RemoteContinuityError("invalid_state_transition", "pin must be an object");
      }
      break;
    case "rotate_host_key":
      if (!candidate.certificate || typeof candidate.certificate !== "object") {
        throw new RemoteContinuityError(
          "host_key_rotation_invalid",
          "certificate must be an object",
        );
      }
      break;
    case "activate_route":
      assertStrictBoolean(
        candidate.authenticated,
        "candidate_unauthenticated",
        "authenticated",
      );
      break;
    case "open_candidate": {
      if (!candidate.candidate || typeof candidate.candidate !== "object") {
        throw new RemoteContinuityError("invalid_state_transition", "candidate must be an object");
      }
      const c = candidate.candidate as Record<string, unknown>;
      assertStrictBoolean(
        c.verifiedHostKeyMatchesPin,
        "host_key_mismatch",
        "verifiedHostKeyMatchesPin",
      );
      assertStrictBoolean(
        c.candidateAuthenticated,
        "candidate_unauthenticated",
        "candidateAuthenticated",
      );
      if (c.resetsRekeyWindow !== undefined) {
        assertStrictBoolean(
          c.resetsRekeyWindow,
          "invalid_state_transition",
          "resetsRekeyWindow",
        );
      }
      break;
    }
    case "issue_resume_ticket":
      if (!candidate.ticket || typeof candidate.ticket !== "object") {
        throw new RemoteContinuityError("ticket_invalid", "ticket must be an object");
      }
      break;
    case "consume_resume_ticket": {
      if (!candidate.ticket || typeof candidate.ticket !== "object") {
        throw new RemoteContinuityError("ticket_invalid", "ticket must be an object");
      }
      const t = candidate.ticket as Record<string, unknown>;
      assertStrictBoolean(
        t.carriesZeroRttWrite,
        "ticket_zero_rtt_forbidden",
        "carriesZeroRttWrite",
      );
      assertStrictBoolean(
        t.newNoiseHandshakeCompleted,
        "ticket_handshake_incomplete",
        "newNoiseHandshakeCompleted",
      );
      break;
    }
    case "apply_cursor": {
      if (!candidate.update || typeof candidate.update !== "object") {
        throw new RemoteContinuityError("cursor_invalid", "update must be an object");
      }
      const u = candidate.update as Record<string, unknown>;
      assertStrictBoolean(u.uiApplied, "invalid_state_transition", "uiApplied");
      break;
    }
    case "set_permission_epoch":
      assertSafeNonNegativeInt(
        candidate.permissionEpoch as number,
        "invalid_epoch",
        "permissionEpoch",
      );
      break;
    case "complete_permission_recheck":
      assertSafeNonNegativeInt(
        candidate.verifiedEpoch as number,
        "invalid_epoch",
        "verifiedEpoch",
      );
      break;
    case "promote_candidate":
    case "reset_lan_dwell":
    case "write_frame":
    case "disconnect":
    case "snapshot":
      break;
    default:
      throw new RemoteContinuityError("invalid_state_transition", "Unknown bridge kind");
  }
  return raw as RemoteWorkerBridgeRequest;
}

export function createInProcessWorkerBridge(
  adapter: RemoteContinuityAdapter,
): RemoteWorkerBridgePort {
  return {
    async postRequest(rawRequest: RemoteWorkerBridgeRequest): Promise<RemoteWorkerBridgeResponse> {
      const requestId =
        rawRequest && typeof rawRequest.requestId === "string" ? rawRequest.requestId : "unknown";
      try {
        const req = validateWorkerBridgeRequest(rawRequest);
        let payload: unknown;
        switch (req.kind) {
          case "pin_host":
            adapter.pinHost(req.pin);
            payload = { pinned: true, hostId: req.pin.hostId };
            break;
          case "rotate_host_key":
            payload = await adapter.rotateHostKey(req.certificate);
            break;
          case "activate_route":
            payload = adapter.activateRoute(
              req.routeId,
              req.routeKind,
              req.generation,
              req.nowMs,
              req.authenticated,
            );
            break;
          case "open_candidate":
            payload = adapter.openCandidate(req.candidate);
            break;
          case "promote_candidate":
            payload = adapter.promoteCandidate(req.candidateId, req.nowMs);
            break;
          case "reset_lan_dwell":
            adapter.resetLanDwell();
            payload = { reset: true };
            break;
          case "write_frame":
            payload = adapter.writeFrame(
              req.generation,
              req.operation,
              req.payloadBytes,
              req.nowMs,
              req.clientMessageId,
            );
            break;
          case "issue_resume_ticket":
            payload = adapter.issueResumeTicket(req.ticket);
            break;
          case "consume_resume_ticket":
            payload = adapter.consumeResumeTicket(req.ticket);
            break;
          case "apply_cursor":
            payload = adapter.applyCursor(req.update);
            break;
          case "set_permission_epoch":
            adapter.setPermissionEpoch(req.permissionEpoch);
            payload = { permissionEpoch: req.permissionEpoch };
            break;
          case "complete_permission_recheck":
            adapter.completePermissionRecheck(req.verifiedEpoch);
            payload = { verifiedEpoch: req.verifiedEpoch };
            break;
          case "disconnect":
            payload = adapter.disconnect(req.reason, req.nowMs);
            break;
          case "snapshot":
            payload = adapter.snapshot();
            break;
          default:
            throw new RemoteContinuityError("invalid_state_transition", "Unknown bridge kind");
        }
        return {
          requestId: req.requestId,
          workerKind: REMOTE_WORKER_KIND,
          ok: true,
          kind: req.kind,
          payload,
        };
      } catch (error) {
        if (error instanceof RemoteContinuityError) {
          return {
            requestId,
            workerKind: REMOTE_WORKER_KIND,
            ok: false,
            code: error.code,
            message: error.message,
          };
        }
        throw error;
      }
    },
  };
}

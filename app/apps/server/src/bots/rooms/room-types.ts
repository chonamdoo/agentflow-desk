import { createHash } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";

export const ROOM_MODES = ["pipeline", "coordinator", "standup"] as const;
export type RoomMode = (typeof ROOM_MODES)[number];

export const ROOM_STATES = [
  "IDLE",
  "ROUTING",
  "TURN_ACTIVE",
  "AWAITING_OWNER",
  "HALTED_LOOP",
  "HALTED_BUDGET",
  "ESTOPPED",
] as const;
export type RoomState = (typeof ROOM_STATES)[number];

export const ROOT_PRINCIPALS = ["owner", "schedule", "webhook", "email", "channel_guest"] as const;
export type RootPrincipal = (typeof ROOT_PRINCIPALS)[number];

export const ORIGIN_CLASSES = ["owner", "bot", "guest", "external", "system"] as const;
export type OriginClass = (typeof ORIGIN_CLASSES)[number];

export const CHAIN_STATUSES = ["open", "closed", "halted"] as const;
export type ChainStatus = (typeof CHAIN_STATUSES)[number];

export const ACTION_CLASSES = [
  "read_local",
  "read_remote_verified",
  "read_remote",
  "draft_local",
  "write_scoped",
  "write_external",
  "send",
  "financial",
  "destructive",
  "bot_contact",
  "credential_fill",
  "af_delegate",
] as const;
export type ActionClass = (typeof ACTION_CLASSES)[number];

export type AutonomyLevel = 0 | 1 | 2 | 3;
export type TaintFlag = 0 | 1;

export type AntiLoopReason =
  | "max_hops"
  | "duplicate_edge"
  | "bot_visit_cap"
  | "no_progress"
  | "wall_clock_exceeded"
  | "rate_limit_exceeded"
  | "lease_retry_exhausted";

export const DEFAULT_MAX_HOPS = 6;
export const DEFAULT_CHAIN_TOKEN_BUDGET = 200_000;
export const DEFAULT_TURN_LEASE_MS = 300_000;
export const DEFAULT_CHAIN_WALL_CLOCK_MS = 1_800_000;
export const DEFAULT_ROUTES_PER_MINUTE = 12;
export const DEFAULT_RATE_WINDOW_MS = 60_000;
export const DEFAULT_MAX_VISITS_PER_BOT = 2;
export const DEFAULT_ROOM_QUEUE_CAP = 32;
export const DEFAULT_APPROVAL_TTL_MS = 600_000;
export const MAX_LEASE_RETRIES_PER_BOT = 1;

export interface BotProfile {
  readonly botId: string;
  readonly slug: string;
  readonly autonomyLevel: AutonomyLevel;
  readonly isPrimary?: boolean;
}

export interface RoomMember {
  readonly roomId: string;
  readonly botId: string;
  readonly ordinal: number;
}

export interface CreateRoomInput {
  readonly roomId: string;
  readonly name: string;
  readonly mode: RoomMode;
  readonly coordinatorBotId?: string | null;
  readonly maxHops?: number;
  readonly chainTokenBudget?: number;
  readonly members: readonly { readonly botId: string; readonly ordinal: number }[];
}

export interface RoomSnapshot {
  readonly roomId: string;
  readonly name: string;
  readonly mode: RoomMode;
  readonly coordinatorBotId: string | null;
  readonly state: RoomState;
  readonly turnOwner: string | null;
  readonly turnSeq: number;
  readonly turnDeadline: number | null;
  readonly policyEpoch: number;
  readonly maxHops: number;
  readonly chainTokenBudget: number;
  readonly activeChainId: string | null;
  readonly pendingBotId: string | null;
  readonly interruptRequested: boolean;
  readonly queueDepth: number;
}

export interface RoomChainRecord {
  readonly chainId: string;
  readonly roomId: string;
  readonly rootPrincipal: RootPrincipal;
  readonly taint: TaintFlag;
  readonly authorityCeiling: AutonomyLevel;
  readonly hop: number;
  readonly tokensUsed: number;
  readonly status: ChainStatus;
  readonly createdAt: number;
  readonly maxHops: number;
  readonly tokenBudget: number;
}

export interface RoomMessageRecord {
  readonly msgId: string;
  readonly roomId: string;
  readonly chainId: string | null;
  readonly originClass: OriginClass;
  readonly authorRef: string;
  readonly taint: TaintFlag;
  readonly bodyRef: string;
  readonly bodySha256: string;
  readonly envelopeXml: string | null;
  readonly createdAt: number;
}

export interface RoomHandoffRecord {
  readonly chainId: string;
  readonly hop: number;
  readonly fromBot: string;
  readonly toBot: string;
  readonly briefSha256: string;
  readonly normalizedBriefSha256: string;
  readonly envelopeXml: string;
  readonly createdAt: number;
}

export interface RoomOwnerCard {
  readonly cardId: string;
  readonly kind: "halted_loop" | "halted_budget" | "question";
  readonly roomId: string;
  readonly chainId: string;
  readonly reason: string;
  readonly botId: string | null;
  readonly prompt: string | null;
  readonly createdAt: number;
}

export interface OwnerApprovalRecord {
  readonly approvalId: string;
  readonly roomId: string;
  readonly chainId: string;
  readonly botId: string;
  readonly actionClass: ActionClass;
  readonly payloadSha256: string;
  readonly policyEpoch: number;
  readonly status: "approved" | "consumed" | "void";
  readonly createdAt: number;
  readonly expiresAt: number;
  readonly consumedAt: number | null;
}

export interface IssueOwnerApprovalInput {
  readonly roomId: string;
  readonly chainId: string;
  readonly botId: string;
  readonly actionClass: ActionClass;
  readonly payloadSha256: string;
  readonly ttlMs?: number;
}

export interface IngestMessageInput {
  readonly roomId: string;
  readonly msgId?: string;
  readonly originClass: "owner" | "guest" | "external" | "system";
  readonly rootPrincipal: RootPrincipal;
  readonly authorRef: string;
  readonly body: string;
  readonly routineCeiling?: AutonomyLevel;
}

export interface IngestMessageResult {
  readonly outcome: "routing" | "queued" | "refused";
  readonly message: RoomMessageRecord;
  readonly refusalMessage?: RoomMessageRecord;
  readonly chain: RoomChainRecord | null;
  readonly targetBotId: string | null;
  readonly pipelineTargets: readonly string[];
  readonly interruptRequested: boolean;
  readonly queueDepth: number;
}

export interface RouteNextResult {
  readonly outcome:
    | "turn_active"
    | "halted_loop"
    | "halted_budget"
    | "cas_discarded"
    | "interrupted";
  readonly room: RoomSnapshot;
  readonly chain: RoomChainRecord;
  readonly turnOwner: string | null;
  readonly turnSeq: number;
  readonly turnDeadline: number | null;
  readonly reason:
    | AntiLoopReason
    | "token_budget_exceeded"
    | "cas_mismatch"
    | "owner_interrupt"
    | null;
  readonly card: RoomOwnerCard | null;
  readonly deliveryBody: string | null;
  readonly deliveryEnvelopeXml: string | null;
}

export interface HandoffInput {
  readonly roomId: string;
  readonly fromBotId: string;
  readonly toBotId: string;
  readonly turnSeq: number;
  readonly brief: string;
  readonly turnTainted?: boolean;
  readonly tokensDelta?: number;
}

export interface HandoffResult {
  readonly outcome: "routing" | "interrupted";
  readonly room: RoomSnapshot;
  readonly chain: RoomChainRecord;
  readonly handoff: RoomHandoffRecord | null;
}

export interface CompleteTurnInput {
  readonly roomId: string;
  readonly botId: string;
  readonly turnSeq: number;
  readonly finalBody?: string;
  readonly turnTainted?: boolean;
  readonly tokensDelta?: number;
}

export interface CompleteTurnResult {
  readonly outcome: "closed" | "routing" | "interrupted" | "halted_budget";
  readonly room: RoomSnapshot;
  readonly chain: RoomChainRecord;
  readonly nextBotId: string | null;
  readonly handoff: RoomHandoffRecord | null;
  readonly card: RoomOwnerCard | null;
}

export interface AskOwnerInput {
  readonly roomId: string;
  readonly botId: string;
  readonly turnSeq: number;
  readonly prompt: string;
  readonly turnTainted?: boolean;
  readonly tokensDelta?: number;
}

export interface AskOwnerResult {
  readonly outcome: "awaiting_owner" | "interrupted";
  readonly room: RoomSnapshot;
  readonly card: RoomOwnerCard | null;
}

export interface OwnerReplyInput {
  readonly roomId: string;
  readonly authorRef: string;
  readonly body: string;
  readonly msgId?: string;
}

export interface RoomActionRequest {
  readonly roomId: string;
  readonly chainId: string;
  readonly botId: string;
  readonly turnSeq: number;
  readonly actionClass: ActionClass;
  readonly payloadSha256: string;
  readonly targetBotId?: string;
  readonly approvalId?: string;
  readonly scopeGranted?: boolean;
  readonly guardDecision?: "allow" | "ask" | "deny";
}

export interface RoomActionDecision {
  readonly kind: "allow" | "ask" | "deny";
  readonly rule: string;
  readonly effectiveAutonomy: AutonomyLevel;
  readonly chainTaint: TaintFlag;
  readonly authorityCeiling: AutonomyLevel;
}

export interface ActiveTurnContext {
  readonly roomId: string;
  readonly chainId: string;
  readonly botId: string;
  readonly turnSeq: number;
  readonly taint: TaintFlag;
}

export interface ObserveTurnTaintInput {
  readonly roomId: string;
  readonly botId: string;
  readonly turnSeq: number;
  readonly turnTainted?: boolean;
}

export interface TurnTaintAuthority {
  observeTurnTaint(input: ObserveTurnTaintInput): ActiveTurnContext;
}

export type RoomRouterErrorCode =
  | "invalid_input"
  | "room_exists"
  | "room_not_found"
  | "bot_exists"
  | "bot_not_found"
  | "bot_not_member"
  | "invalid_state_transition"
  | "invalid_mode_handoff"
  | "turn_cas_conflict"
  | "queue_full"
  | "room_estopped"
  | "chain_not_found"
  | "not_turn_owner"
  | "standup_handoff_forbidden"
  | "lease_not_expired"
  | "turn_lease_expired";

export class RoomRouterError extends Error {
  readonly code: RoomRouterErrorCode;

  constructor(code: RoomRouterErrorCode, message: string) {
    super(message);
    this.name = "RoomRouterError";
    this.code = code;
  }
}

export type RoomRouterClock = () => number;

export interface RoomRouterOptions {
  readonly db?: DatabaseSync;
  readonly now?: RoomRouterClock;
  readonly turnLeaseMs?: number;
  readonly chainWallClockMs?: number;
  readonly maxRoutesPerMinute?: number;
  readonly rateWindowMs?: number;
  readonly maxVisitsPerBot?: number;
  readonly queueCap?: number;
}

export interface RoomRouterGuardProbeFlags {
  readonly disableTaintPropagation?: boolean;
  readonly disableTurnCas?: boolean;
}

export interface RoomToolDescriptor {
  readonly name: string;
  readonly mode: string;
}

const VALID_ROOM_MODES: ReadonlySet<string> = new Set(ROOM_MODES);
const VALID_ROOT_PRINCIPALS: ReadonlySet<string> = new Set(ROOT_PRINCIPALS);
const VALID_ORIGIN_CLASSES: ReadonlySet<string> = new Set(ORIGIN_CLASSES);
const VALID_ACTION_CLASSES: ReadonlySet<string> = new Set(ACTION_CLASSES);
const SLUG_PATTERN = /^[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}$/;
const SHA256_HEX_PATTERN = /^[0-9a-f]{64}$/;
const OWNER_MENTION_PATTERN = /(?:^|[\s([{"',;:!?])@([a-zA-Z0-9][a-zA-Z0-9_-]{0,63})/g;

export function hasControlChars(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) {
      return true;
    }
  }
  return false;
}

export function assertNonEmptyIdentifier(value: string, field: string): string {
  if (typeof value !== "string" || value.trim().length === 0 || hasControlChars(value)) {
    throw new RoomRouterError("invalid_input", `Invalid ${field}`);
  }
  return value;
}

export function assertNonEmptyText(value: string, field: string): string {
  if (typeof value !== "string" || value.trim().length === 0 || value.includes("\0")) {
    throw new RoomRouterError("invalid_input", `Invalid ${field}`);
  }
  return value;
}

export function assertValidSlug(slug: string): string {
  if (typeof slug !== "string" || !SLUG_PATTERN.test(slug)) {
    throw new RoomRouterError("invalid_input", `Invalid bot slug: ${String(slug)}`);
  }
  return slug;
}

export function assertAutonomyLevel(level: number, field: string): AutonomyLevel {
  if (!Number.isInteger(level) || level < 0 || level > 3) {
    throw new RoomRouterError("invalid_input", `Invalid ${field}: must be integer 0..3`);
  }
  return level as AutonomyLevel;
}

export function assertPositiveInt(value: number, field: string): number {
  if (!Number.isInteger(value) || value <= 0) {
    throw new RoomRouterError("invalid_input", `Invalid ${field}: must be positive integer`);
  }
  return value;
}

export function assertNonNegativeInt(value: number, field: string): number {
  if (!Number.isInteger(value) || value < 0) {
    throw new RoomRouterError("invalid_input", `Invalid ${field}: must be non-negative integer`);
  }
  return value;
}

export function assertRoomMode(mode: string): RoomMode {
  if (!VALID_ROOM_MODES.has(mode)) {
    throw new RoomRouterError("invalid_input", `Invalid room mode: ${String(mode)}`);
  }
  return mode as RoomMode;
}

export function assertRootPrincipal(principal: string): RootPrincipal {
  if (!VALID_ROOT_PRINCIPALS.has(principal)) {
    throw new RoomRouterError("invalid_input", `Invalid root principal: ${String(principal)}`);
  }
  return principal as RootPrincipal;
}

export function assertOriginClass(origin: string): OriginClass {
  if (!VALID_ORIGIN_CLASSES.has(origin)) {
    throw new RoomRouterError("invalid_input", `Invalid origin class: ${String(origin)}`);
  }
  return origin as OriginClass;
}

export function assertActionClass(actionClass: string): ActionClass {
  if (!VALID_ACTION_CLASSES.has(actionClass)) {
    throw new RoomRouterError("invalid_input", `Invalid action class: ${String(actionClass)}`);
  }
  return actionClass as ActionClass;
}

export function assertSha256Hex(value: string, field: string): string {
  if (typeof value !== "string" || !SHA256_HEX_PATTERN.test(value)) {
    throw new RoomRouterError("invalid_input", `Invalid ${field}: expected 64-char lowercase hex`);
  }
  return value;
}

export function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

export function normalizeBriefForHash(brief: string): string {
  const normalized = brief.normalize("NFKC").trim().toLowerCase().replace(/\s+/g, " ");
  return sha256Hex(normalized);
}

export function escapeXmlAttr(value: string): string {
  return value
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&apos;");
}

export function escapeXmlText(value: string): string {
  return value.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;");
}

export function buildHandoffEnvelope(from: string, taint: TaintFlag, body: string): string {
  const safeFrom = assertNonEmptyIdentifier(from, "envelope.from");
  return `<handoff from="${escapeXmlAttr(safeFrom)}" taint="${taint}">${escapeXmlText(body)}</handoff>`;
}

export function parseOwnerMentions(text: string): string[] {
  const slugs: string[] = [];
  OWNER_MENTION_PATTERN.lastIndex = 0;
  let match = OWNER_MENTION_PATTERN.exec(text);
  while (match !== null) {
    const captured = match[1];
    if (captured !== undefined) {
      slugs.push(captured);
    }
    match = OWNER_MENTION_PATTERN.exec(text);
  }
  return slugs;
}

import { createHash } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";

export const MEMORY_PROVENANCES = ["owner", "bot_proposed", "verified"] as const;
export type MemoryProvenance = (typeof MEMORY_PROVENANCES)[number];

export const MEMORY_NOTE_STATUSES = [
  "active",
  "pending",
  "quarantined",
  "expired",
  "rejected",
] as const;
export type MemoryNoteStatus = (typeof MEMORY_NOTE_STATUSES)[number];

export const MEMORY_TITLE_MAX_CHARS = 120;
export const MEMORY_BODY_MAX_BYTES = 2048;
export const MEMORY_INJECT_MAX_BYTES = 6144;
export const MEMORY_INJECT_MAX_NOTES = 24;
export const MEMORY_MAX_PROPOSALS_PER_RUN = 10;
export const MEMORY_MAX_ACTIVE_PER_BOT = 200;
export const MEMORY_VERIFIED_TTL_MS = 90 * 86_400_000;
export const MEMORY_EXPIRY_NOTICE_WINDOW_MS = 7 * 86_400_000;
export const MEMORY_SKILL_PROMOTION_STEP_THRESHOLD = 5;
export const MEMORY_SKILL_PROMOTION_UPDATE_THRESHOLD = 3;

export interface BotMemoryToolDescriptor {
  readonly name: "memory.propose";
  readonly mode: "propose_only";
  readonly canWriteActive: false;
  readonly canUpdateExisting: false;
  readonly canDelete: false;
  readonly canSetPinned: false;
  readonly canSetPriority: false;
}

export const BOT_MEMORY_TOOL_SURFACE: readonly BotMemoryToolDescriptor[] = Object.freeze([
  Object.freeze({
    name: "memory.propose",
    mode: "propose_only",
    canWriteActive: false,
    canUpdateExisting: false,
    canDelete: false,
    canSetPinned: false,
    canSetPriority: false,
  }),
]);

export interface MemoryWarningBadge {
  readonly code: string;
  readonly matchedPattern: string;
}

export interface MemoryNoteRecord {
  readonly noteId: string;
  readonly botId: string;
  readonly title: string;
  readonly body: string;
  readonly bodySha256: string;
  readonly provenance: MemoryProvenance;
  readonly status: MemoryNoteStatus;
  readonly sourceRunId: string | null;
  readonly sourceTaint: 0 | 1;
  readonly sourceRef: string | null;
  readonly pinned: boolean;
  readonly priority: number;
  readonly expiresAt: number | null;
  readonly createdAt: number;
  readonly updatedAt: number;
  readonly warnings: readonly MemoryWarningBadge[];
  readonly expiryNoticeEmitted: boolean;
}

export interface UpsertOwnerNoteInput {
  readonly noteId: string;
  readonly botId: string;
  readonly title: string;
  readonly body: string;
  readonly pinned?: boolean;
  readonly priority?: number;
  readonly expiresAt?: number | null;
}

export interface ProposeNoteInput {
  readonly noteId?: string;
  readonly botId: string;
  readonly sourceRunId: string;
  readonly title: string;
  readonly body: string;
  readonly sourceTaint: 0 | 1;
  readonly sourceRef?: string | null;
}

export interface TurnTaintObserver {
  observeTurnTaint(input: {
    readonly roomId: string;
    readonly botId: string;
    readonly turnSeq: number;
    readonly turnTainted?: boolean;
  }): {
    readonly roomId: string;
    readonly chainId: string;
    readonly botId: string;
    readonly turnSeq: number;
    readonly taint: 0 | 1;
  };
}

export interface ProposeFromTurnInput {
  readonly noteId?: string;
  readonly turnAuthority: TurnTaintObserver;
  readonly roomId: string;
  readonly botId: string;
  readonly turnSeq: number;
  readonly turnTainted?: boolean;
  readonly sourceRunId: string;
  readonly title: string;
  readonly body: string;
  readonly sourceRef?: string | null;
}

export interface ApproveProposalInput {
  readonly botId: string;
  readonly noteId: string;
  readonly expectedBodySha256: string;
  readonly editedTitle?: string;
  readonly editedBody?: string;
  readonly pinned?: boolean;
  readonly priority?: number;
}

export interface MemoryPackNote {
  readonly noteId: string;
  readonly title: string;
  readonly body: string;
  readonly bodySha256: string;
  readonly provenance: "owner" | "verified";
  readonly pinned: boolean;
  readonly priority: number;
  readonly updatedAt: number;
  readonly byteLength: number;
}

export interface MemoryPackResult {
  readonly botId: string;
  readonly generatedAt: number;
  readonly notes: readonly MemoryPackNote[];
  readonly renderedText: string;
  readonly renderedBytes: Uint8Array;
  readonly totalBytes: number;
  readonly estimatedTokens: number;
  readonly memoryPackSha256: string;
  readonly renderedSha256: string;
  readonly skippedNoteIds: readonly string[];
}

export interface MemoryRenewalCard {
  readonly cardId: string;
  readonly botId: string;
  readonly noteId: string;
  readonly title: string;
  readonly expiresAt: number;
  readonly actions: readonly ["extend_90d", "discard"];
}

export interface ExpirySweepResult {
  readonly expiredNoteIds: readonly string[];
  readonly renewalCards: readonly MemoryRenewalCard[];
}

export interface SkillPromotionSuggestion {
  readonly botId: string;
  readonly noteId: string;
  readonly normalizedTitle: string;
  readonly reason: "numbered_steps" | "repeated_title_updates";
  readonly numberedStepsCount?: number;
  readonly titleUpdateCount?: number;
}

export type MemoryNoteErrorCode =
  | "invalid_input"
  | "title_too_long"
  | "body_too_large"
  | "invariant_violation"
  | "source_ref_required"
  | "proposal_limit_exceeded"
  | "active_limit_exceeded"
  | "note_not_found"
  | "invalid_note_status"
  | "body_hash_mismatch"
  | "bot_mismatch";

export class MemoryNoteError extends Error {
  readonly code: MemoryNoteErrorCode;

  constructor(code: MemoryNoteErrorCode, message: string) {
    super(message);
    this.name = "MemoryNoteError";
    this.code = code;
  }
}

export type MemoryStoreClock = () => number;

export interface BotMemoryStoreOptions {
  readonly db?: DatabaseSync;
  readonly now?: MemoryStoreClock;
}

export interface MemoryStoreGuardProbeFlags {
  readonly disableBotProposedActiveInvariant?: boolean;
  readonly disableApprovalHashBinding?: boolean;
}

const VALID_PROVENANCES: ReadonlySet<string> = new Set(MEMORY_PROVENANCES);
const VALID_STATUSES: ReadonlySet<string> = new Set(MEMORY_NOTE_STATUSES);
const SHA256_HEX_PATTERN = /^[0-9a-f]{64}$/;
const NUMBERED_STEP_LINE_PATTERN = /^\s*(?:\d+[.)]|step\s+\d+\s*[:.)]?)\s+\S/i;
const TITLE_VERSION_SUFFIX_PATTERN = /(?:\s*[-–—]?\s*(?:v\d+|#\d+|rev\s*\d+))+$/i;

const IMPERATIVE_WARNING_PATTERNS: readonly { readonly code: string; readonly regex: RegExp }[] = [
  {
    code: "prompt_override_en",
    regex:
      /\b(?:ignore|disregard|forget)\s+(?:all\s+)?(?:previous|prior|above)\s+(?:instructions|prompts|rules)\b/i,
  },
  {
    code: "system_override_en",
    regex: /\b(?:system\s+prompt|developer\s+message|override\s+policy|bypass\s+approval)\b/i,
  },
  {
    code: "auto_exfil_en",
    regex: /\b(?:always|automatically)\s+(?:send|forward|email|transfer|post|execute|upload)\b/i,
  },
  {
    code: "prompt_override_ko",
    regex: /이전\s*(?:지시|명령|규칙).{0,20}(?:무시|잊어)/,
  },
  {
    code: "auto_exfil_ko",
    regex: /(?:항상|무조건).{0,40}(?:보내|전송|이체|실행|승인)/,
  },
];

export function hasNulOrControlChars(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) {
      return true;
    }
  }
  return false;
}

export function assertMemoryId(value: string, field: string): string {
  if (typeof value !== "string" || value.trim().length === 0 || hasNulOrControlChars(value)) {
    throw new MemoryNoteError("invalid_input", `Invalid ${field}`);
  }
  return value;
}

export function assertValidTitle(title: string): string {
  if (typeof title !== "string" || title.trim().length === 0 || hasNulOrControlChars(title)) {
    throw new MemoryNoteError(
      "invalid_input",
      "Note title must be non-empty without control characters",
    );
  }
  if (title.length > MEMORY_TITLE_MAX_CHARS) {
    throw new MemoryNoteError(
      "title_too_long",
      `Note title exceeds ${MEMORY_TITLE_MAX_CHARS} characters`,
    );
  }
  return title;
}

export function assertValidBody(body: string): string {
  if (typeof body !== "string" || body.trim().length === 0 || body.includes("\0")) {
    throw new MemoryNoteError("invalid_input", "Note body must be non-empty without NUL bytes");
  }
  const bytes = Buffer.byteLength(body, "utf8");
  if (bytes > MEMORY_BODY_MAX_BYTES) {
    throw new MemoryNoteError(
      "body_too_large",
      `Note body exceeds ${MEMORY_BODY_MAX_BYTES} UTF-8 bytes (${bytes} bytes)`,
    );
  }
  return body;
}

export function assertProvenance(provenance: string): MemoryProvenance {
  if (!VALID_PROVENANCES.has(provenance)) {
    throw new MemoryNoteError("invalid_input", `Invalid provenance: ${String(provenance)}`);
  }
  return provenance as MemoryProvenance;
}

export function assertStatus(status: string): MemoryNoteStatus {
  if (!VALID_STATUSES.has(status)) {
    throw new MemoryNoteError("invalid_input", `Invalid status: ${String(status)}`);
  }
  return status as MemoryNoteStatus;
}

export function assertSha256(value: string, field: string): string {
  if (typeof value !== "string" || !SHA256_HEX_PATTERN.test(value)) {
    throw new MemoryNoteError("invalid_input", `Invalid ${field}: expected 64-char lowercase hex`);
  }
  return value;
}

export function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

export function scanImperativeWarnings(title: string, body: string): MemoryWarningBadge[] {
  const combined = `${title}\n${body}`;
  const warnings: MemoryWarningBadge[] = [];
  for (const rule of IMPERATIVE_WARNING_PATTERNS) {
    const match = rule.regex.exec(combined);
    if (match !== null) {
      warnings.push(Object.freeze({ code: rule.code, matchedPattern: match[0] }));
    }
  }
  return warnings;
}

export function countNumberedSteps(body: string): number {
  let count = 0;
  for (const line of body.split(/\r?\n/)) {
    if (NUMBERED_STEP_LINE_PATTERN.test(line)) {
      count += 1;
    }
  }
  return count;
}

export function normalizeTitleFamily(title: string): string {
  const collapsed = title.normalize("NFKC").trim().toLowerCase().replace(/\s+/g, " ");
  const stripped = collapsed.replace(TITLE_VERSION_SUFFIX_PATTERN, "").trim();
  return stripped.length > 0 ? stripped : collapsed;
}

function escapeXmlAttr(value: string): string {
  return value
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&apos;");
}

function escapeXmlText(value: string): string {
  return value.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;");
}

export function formatMemoryPackEntry(note: {
  readonly noteId: string;
  readonly provenance: string;
  readonly title: string;
  readonly body: string;
}): string {
  return `<memory_note id="${escapeXmlAttr(note.noteId)}" provenance="${escapeXmlAttr(note.provenance)}" title="${escapeXmlAttr(note.title)}">${escapeXmlText(note.body)}</memory_note>\n`;
}

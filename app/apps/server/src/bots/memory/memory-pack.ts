import {
  assertMemoryId,
  type ExpirySweepResult,
  formatMemoryPackEntry,
  MEMORY_EXPIRY_NOTICE_WINDOW_MS,
  MEMORY_INJECT_MAX_BYTES,
  MEMORY_INJECT_MAX_NOTES,
  MemoryNoteError,
  type MemoryNoteStatus,
  type MemoryPackNote,
  type MemoryPackResult,
  type MemoryProvenance,
  type MemoryRenewalCard,
  type MemoryWarningBadge,
  sha256Hex,
} from "./memory-types.js";

export interface MutableMemoryNote {
  readonly noteId: string;
  readonly botId: string;
  title: string;
  body: string;
  bodySha256: string;
  provenance: MemoryProvenance;
  status: MemoryNoteStatus;
  sourceRunId: string | null;
  sourceTaint: 0 | 1;
  sourceRef: string | null;
  pinned: boolean;
  priority: number;
  expiresAt: number | null;
  readonly createdAt: number;
  updatedAt: number;
  warnings: readonly MemoryWarningBadge[];
  expiryNoticeEmitted: boolean;
}

export function compareCodeUnits(a: string, b: string): number {
  if (a < b) {
    return -1;
  }
  if (a > b) {
    return 1;
  }
  return 0;
}

export function sweepExpiredNotes(
  notes: Iterable<MutableMemoryNote>,
  ts: number,
  nextId: (prefix: string) => string,
): ExpirySweepResult {
  if (!Number.isFinite(ts) || !Number.isInteger(ts) || ts < 0) {
    throw new MemoryNoteError("invalid_input", "Sweep timestamp must be non-negative integer");
  }
  const expiredNoteIds: string[] = [];
  const renewalCards: MemoryRenewalCard[] = [];

  const ordered = [...notes].sort((a, b) => compareCodeUnits(a.noteId, b.noteId));
  for (const note of ordered) {
    if (note.status !== "active" || note.expiresAt === null) {
      continue;
    }
    if (note.expiresAt <= ts) {
      note.status = "expired";
      note.updatedAt = ts;
      expiredNoteIds.push(note.noteId);
    } else if (note.expiresAt - ts <= MEMORY_EXPIRY_NOTICE_WINDOW_MS && !note.expiryNoticeEmitted) {
      note.expiryNoticeEmitted = true;
      renewalCards.push(
        Object.freeze({
          cardId: nextId("renew"),
          botId: note.botId,
          noteId: note.noteId,
          title: note.title,
          expiresAt: note.expiresAt,
          actions: Object.freeze(["extend_90d", "discard"] as const),
        }),
      );
    }
  }

  return { expiredNoteIds, renewalCards };
}

const PACK_PROVENANCE_BYPASS_NOTES = new WeakSet<Iterable<MutableMemoryNote>>();

export function markTestOnlyPackBypass(notes: Iterable<MutableMemoryNote>): void {
  if (process.env.VITEST !== "true") {
    throw new MemoryNoteError("invalid_input", "Pack guard probe is only permitted under Vitest");
  }
  PACK_PROVENANCE_BYPASS_NOTES.add(notes);
}

export function buildDeterministicMemoryPack(
  notes: Iterable<MutableMemoryNote>,
  botId: string,
  ts: number,
  tokenCap: number | null = null,
): MemoryPackResult {
  const validBotId = assertMemoryId(botId, "botId");
  if (!Number.isFinite(ts) || !Number.isInteger(ts) || ts < 0) {
    throw new MemoryNoteError("invalid_input", "Timestamp must be non-negative integer");
  }
  if (tokenCap !== null && (!Number.isInteger(tokenCap) || tokenCap < 0)) {
    throw new MemoryNoteError("invalid_input", "tokenCap must be a non-negative integer or null");
  }

  const bypassProvenance = process.env.VITEST === "true" && PACK_PROVENANCE_BYPASS_NOTES.has(notes);
  const candidates: MutableMemoryNote[] = [];
  for (const note of notes) {
    if (note.botId !== validBotId || note.status !== "active") {
      continue;
    }
    if (note.expiresAt !== null && note.expiresAt <= ts) {
      continue;
    }
    if (!bypassProvenance && note.provenance !== "owner" && note.provenance !== "verified") {
      continue;
    }
    candidates.push(note);
  }

  candidates.sort((a, b) => {
    if (a.pinned !== b.pinned) {
      return a.pinned ? -1 : 1;
    }
    const aOwner = a.provenance === "owner" ? 1 : 0;
    const bOwner = b.provenance === "owner" ? 1 : 0;
    if (aOwner !== bOwner) {
      return bOwner - aOwner;
    }
    if (a.priority !== b.priority) {
      return b.priority - a.priority;
    }
    if (a.updatedAt !== b.updatedAt) {
      return b.updatedAt - a.updatedAt;
    }
    return compareCodeUnits(a.noteId, b.noteId);
  });

  const included: MemoryPackNote[] = [];
  const skippedNoteIds: string[] = [];
  const renderedParts: string[] = [];
  let totalBytes = 0;

  for (const note of candidates) {
    if (included.length >= MEMORY_INJECT_MAX_NOTES) {
      skippedNoteIds.push(note.noteId);
      continue;
    }
    const formatted = formatMemoryPackEntry(note);
    const entryBytes = Buffer.byteLength(formatted, "utf8");
    const nextTotalBytes = totalBytes + entryBytes;
    if (nextTotalBytes > MEMORY_INJECT_MAX_BYTES) {
      skippedNoteIds.push(note.noteId);
      continue;
    }
    if (tokenCap !== null && Math.ceil(nextTotalBytes / 3) > tokenCap) {
      skippedNoteIds.push(note.noteId);
      continue;
    }
    totalBytes = nextTotalBytes;
    renderedParts.push(formatted);
    included.push(
      Object.freeze({
        noteId: note.noteId,
        title: note.title,
        body: note.body,
        bodySha256: note.bodySha256,
        provenance: note.provenance as "owner" | "verified",
        pinned: note.pinned,
        priority: note.priority,
        updatedAt: note.updatedAt,
        byteLength: entryBytes,
      }),
    );
  }

  const renderedText = renderedParts.join("");
  const renderedBytes = new Uint8Array(Buffer.from(renderedText, "utf8"));
  const packSeed = included.map((entry) => `${entry.noteId}:${entry.bodySha256}`).join("\n");
  const memoryPackSha256 = sha256Hex(packSeed);
  const renderedSha256 = sha256Hex(renderedText);
  const estimatedTokens = Math.ceil(totalBytes / 3);

  return Object.freeze({
    botId: validBotId,
    generatedAt: ts,
    notes: Object.freeze(included),
    renderedText,
    renderedBytes,
    totalBytes,
    estimatedTokens,
    memoryPackSha256,
    renderedSha256,
    skippedNoteIds: Object.freeze(skippedNoteIds),
  });
}

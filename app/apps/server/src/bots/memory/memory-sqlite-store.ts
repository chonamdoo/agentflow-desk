import type { DatabaseSync } from "node:sqlite";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";
import { runInSavepointTx } from "../runtime/run-fsm";
import type { MutableMemoryNote } from "./memory-pack.js";
import {
  MEMORY_MAX_ACTIVE_PER_BOT,
  MEMORY_MAX_PROPOSALS_PER_RUN,
  MemoryNoteError,
  type MemoryNoteStatus,
  type MemoryProvenance,
  scanImperativeWarnings,
} from "./memory-types.js";

function runInSavepoint(db: DatabaseSync, fn: () => void): void {
  runInSavepointTx(db, fn);
}

const MEMORY_SQLITE_TABLES = [
  "p4_bot_memory_notes",
  "p4_bot_memory_run_proposals",
  "p4_bot_memory_title_families",
  "p4_bot_memory_meta",
] as const;

const NOTE_REV_PREFIX = "note_rev:";

export class MemoryRevisionConflictError extends Error {
  readonly code = "revision_conflict" as const;

  constructor(message: string) {
    super(message);
    this.name = "MemoryRevisionConflictError";
  }
}

export interface MemoryNoteMutation {
  readonly botId: string;
  readonly noteId: string;
  readonly kind: "upsert" | "delete";
  readonly expectedRev: number;
  readonly note?: MutableMemoryNote;
}

export interface MemoryRunProposalDelta {
  readonly sourceRunId: string;
  readonly botId: string;
}

export interface MemoryTitleFamilyDelta {
  readonly familyKey: string;
  readonly incrementUpdate: boolean;
  readonly promoted: boolean;
}

export interface MemorySaveDelta {
  readonly notes: readonly MemoryNoteMutation[];
  readonly runProposalDelta?: MemoryRunProposalDelta;
  readonly titleFamilyDelta?: MemoryTitleFamilyDelta;
  readonly updateSeqCounter?: boolean;
}

export interface SaveMemoryStoreStateResult {
  readonly committedNoteRevs: ReadonlyMap<string, number>;
  readonly committedRunProposalCount?: { readonly sourceRunId: string; readonly count: number };
  readonly committedTitleFamily?: {
    readonly familyKey: string;
    readonly updateCount: number;
    readonly promoted: boolean;
  };
  readonly committedSeqCounter?: number;
}

function noteRevMetaKey(botId: string, noteId: string): string {
  return `${NOTE_REV_PREFIX}${JSON.stringify([botId, noteId])}`;
}

function defaultNoteStorageKey(botId: string, noteId: string): string {
  return JSON.stringify([botId, noteId]);
}

function parseNoteRevMeta(raw: string | undefined): {
  readonly rev: number;
  readonly deleted: boolean;
} {
  if (raw === undefined) {
    return { rev: 0, deleted: false };
  }
  if (raw.startsWith("deleted:")) {
    const parsed = Number(raw.slice("deleted:".length));
    return { rev: Number.isInteger(parsed) && parsed > 0 ? parsed : 1, deleted: true };
  }
  const parsed = Number(raw);
  return { rev: Number.isInteger(parsed) && parsed > 0 ? parsed : 0, deleted: false };
}

function upsertNoteRow(db: DatabaseSync, note: MutableMemoryNote, isInsert: boolean): void {
  if (isInsert) {
    db.prepare(`
      INSERT INTO p4_bot_memory_notes (
        bot_id, note_id, title, body, body_sha256, provenance, status, source_run_id,
        source_taint, source_ref, pinned, priority, expires_at, created_at, updated_at,
        expiry_notice_emitted
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
    `).run(
      note.botId,
      note.noteId,
      note.title,
      note.body,
      note.bodySha256,
      note.provenance,
      note.status,
      note.sourceRunId,
      note.sourceTaint,
      note.sourceRef,
      note.pinned ? 1 : 0,
      note.priority,
      note.expiresAt,
      note.createdAt,
      note.updatedAt,
      note.expiryNoticeEmitted ? 1 : 0,
    );
    return;
  }
  db.prepare(`
    UPDATE p4_bot_memory_notes
    SET title = ?,
        body = ?,
        body_sha256 = ?,
        provenance = ?,
        status = ?,
        source_run_id = ?,
        source_taint = ?,
        source_ref = ?,
        pinned = ?,
        priority = ?,
        expires_at = ?,
        updated_at = ?,
        expiry_notice_emitted = ?
    WHERE bot_id = ? AND note_id = ?
  `).run(
    note.title,
    note.body,
    note.bodySha256,
    note.provenance,
    note.status,
    note.sourceRunId,
    note.sourceTaint,
    note.sourceRef,
    note.pinned ? 1 : 0,
    note.priority,
    note.expiresAt,
    note.updatedAt,
    note.expiryNoticeEmitted ? 1 : 0,
    note.botId,
    note.noteId,
  );
}

function upsertMetaValue(db: DatabaseSync, key: string, value: string): void {
  db.prepare(`
    INSERT INTO p4_bot_memory_meta (key, value)
    VALUES (?, ?)
    ON CONFLICT(key) DO UPDATE SET value = excluded.value
  `).run(key, value);
}

export function readMemorySeqCounter(db: DatabaseSync): number {
  const row = db.prepare("SELECT value FROM p4_bot_memory_meta WHERE key = ?").get("seqCounter") as
    | { value: string }
    | undefined;
  const parsed = row !== undefined ? Number(row.value) : 0;
  return Number.isInteger(parsed) && parsed >= 0 ? parsed : 0;
}

export function noteExistsInMemoryDb(db: DatabaseSync, botId: string, noteId: string): boolean {
  const row = db
    .prepare("SELECT 1 AS hit FROM p4_bot_memory_notes WHERE bot_id = ? AND note_id = ?")
    .get(botId, noteId);
  return row !== undefined;
}

export function ensureMemorySqliteSchema(db: DatabaseSync): void {
  bootstrapBotSchemaIfMissing(db, MEMORY_SQLITE_TABLES, (database) => {
    database.exec(`
      CREATE TABLE IF NOT EXISTS p4_bot_memory_notes (
        bot_id TEXT NOT NULL,
        note_id TEXT NOT NULL,
        title TEXT NOT NULL CHECK (length(title) <= 120),
        body TEXT NOT NULL CHECK (length(CAST(body AS BLOB)) <= 2048),
        body_sha256 TEXT NOT NULL,
        provenance TEXT NOT NULL CHECK (provenance IN ('owner', 'bot_proposed', 'verified')),
        status TEXT NOT NULL CHECK (status IN ('active', 'pending', 'quarantined', 'expired', 'rejected')),
        source_run_id TEXT,
        source_taint INTEGER NOT NULL CHECK (source_taint IN (0, 1)),
        source_ref TEXT,
        pinned INTEGER NOT NULL CHECK (pinned IN (0, 1)),
        priority INTEGER NOT NULL,
        expires_at INTEGER,
        created_at INTEGER NOT NULL CHECK (created_at >= 0),
        updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
        expiry_notice_emitted INTEGER NOT NULL CHECK (expiry_notice_emitted IN (0, 1)),
        PRIMARY KEY (bot_id, note_id),
        CHECK (NOT (provenance = 'bot_proposed' AND status = 'active')),
        CHECK (NOT (provenance = 'bot_proposed' AND (pinned != 0 OR priority != 0))),
        CHECK (provenance != 'verified' OR expires_at IS NOT NULL)
      );
      CREATE TABLE IF NOT EXISTS p4_bot_memory_run_proposals (
        source_run_id TEXT PRIMARY KEY,
        bot_id TEXT NOT NULL,
        proposal_count INTEGER NOT NULL CHECK (proposal_count >= 0)
      );
      CREATE TABLE IF NOT EXISTS p4_bot_memory_title_families (
        family_key TEXT PRIMARY KEY,
        update_count INTEGER NOT NULL CHECK (update_count >= 0),
        promoted INTEGER NOT NULL CHECK (promoted IN (0, 1))
      );
      CREATE TABLE IF NOT EXISTS p4_bot_memory_meta (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
      );
    `);
  });
}

function applyTargetedNoteMutation(
  db: DatabaseSync,
  mutation: MemoryNoteMutation,
  storageKeyFn: (botId: string, noteId: string) => string,
  committedNoteRevs: Map<string, number>,
): void {
  const metaKey = noteRevMetaKey(mutation.botId, mutation.noteId);
  const existingRow = db
    .prepare("SELECT 1 AS hit FROM p4_bot_memory_notes WHERE bot_id = ? AND note_id = ?")
    .get(mutation.botId, mutation.noteId);
  const metaRow = db.prepare("SELECT value FROM p4_bot_memory_meta WHERE key = ?").get(metaKey) as
    | { value: string }
    | undefined;

  const dbExists = existingRow !== undefined;
  const meta = parseNoteRevMeta(metaRow?.value);
  const currentActiveRev = dbExists ? (meta.deleted || meta.rev === 0 ? 1 : meta.rev) : 0;
  const storageKey = storageKeyFn(mutation.botId, mutation.noteId);

  if (mutation.kind === "delete") {
    if (mutation.expectedRev <= 0 || !dbExists || currentActiveRev !== mutation.expectedRev) {
      throw new MemoryRevisionConflictError(
        `Revision conflict deleting memory note (${mutation.botId}, ${mutation.noteId}): expected rev ${mutation.expectedRev}, actual rev ${currentActiveRev}`,
      );
    }
    const deleted = db
      .prepare("DELETE FROM p4_bot_memory_notes WHERE bot_id = ? AND note_id = ?")
      .run(mutation.botId, mutation.noteId);
    if (Number(deleted.changes ?? 0) !== 1) {
      throw new MemoryRevisionConflictError(
        `Concurrent delete conflict for memory note (${mutation.botId}, ${mutation.noteId})`,
      );
    }
    upsertMetaValue(db, metaKey, `deleted:${currentActiveRev + 1}`);
    committedNoteRevs.set(storageKey, 0);
    return;
  }

  const note = mutation.note;
  if (!note) {
    throw new MemoryNoteError("invalid_input", "Upsert mutation requires note payload");
  }

  let nextRev: number;
  if (mutation.expectedRev === 0) {
    if (dbExists) {
      throw new MemoryRevisionConflictError(
        `Revision conflict inserting memory note (${mutation.botId}, ${mutation.noteId}): row already exists at rev ${currentActiveRev}`,
      );
    }
    nextRev = meta.deleted ? meta.rev + 1 : 1;
    upsertNoteRow(db, note, true);
  } else {
    if (!dbExists || currentActiveRev !== mutation.expectedRev) {
      throw new MemoryRevisionConflictError(
        `Revision conflict updating memory note (${mutation.botId}, ${mutation.noteId}): expected rev ${mutation.expectedRev}, actual rev ${currentActiveRev}`,
      );
    }
    nextRev = mutation.expectedRev + 1;
    upsertNoteRow(db, note, false);
  }

  if (note.status === "active") {
    const activeRow = db
      .prepare(
        "SELECT COUNT(*) AS cnt FROM p4_bot_memory_notes WHERE bot_id = ? AND status = 'active'",
      )
      .get(mutation.botId) as { cnt: number };
    if (activeRow.cnt > MEMORY_MAX_ACTIVE_PER_BOT) {
      throw new MemoryNoteError(
        "active_limit_exceeded",
        `Bot ${mutation.botId} reached active note limit (${MEMORY_MAX_ACTIVE_PER_BOT})`,
      );
    }
  }

  upsertMetaValue(db, metaKey, String(nextRev));
  committedNoteRevs.set(storageKey, nextRev);
}

export function saveMemoryStoreState(
  db: DatabaseSync,
  state: {
    readonly notes: ReadonlyMap<string, MutableMemoryNote>;
    readonly proposalsPerRun: ReadonlyMap<
      string,
      { readonly botId: string; readonly count: number }
    >;
    readonly seenTitleFamilies: ReadonlySet<string>;
    readonly titleFamilyUpdates: ReadonlyMap<string, number>;
    readonly promotedTitleFamilies: ReadonlySet<string>;
    readonly seqCounter: number;
    readonly delta?: MemorySaveDelta;
    readonly noteRevisions?: ReadonlyMap<string, number>;
    readonly noteStorageKey?: (botId: string, noteId: string) => string;
  },
): SaveMemoryStoreStateResult {
  const storageKeyFn = state.noteStorageKey ?? defaultNoteStorageKey;
  const committedNoteRevs = new Map<string, number>();
  let committedRunProposalCount:
    | { readonly sourceRunId: string; readonly count: number }
    | undefined;
  let committedTitleFamily:
    | { readonly familyKey: string; readonly updateCount: number; readonly promoted: boolean }
    | undefined;
  let committedSeqCounter: number | undefined;

  runInSavepoint(db, () => {
    if (state.delta !== undefined) {
      for (const mutation of state.delta.notes) {
        applyTargetedNoteMutation(db, mutation, storageKeyFn, committedNoteRevs);
      }

      if (state.delta.runProposalDelta !== undefined) {
        const { sourceRunId, botId } = state.delta.runProposalDelta;
        const row = db
          .prepare(
            "SELECT bot_id, proposal_count FROM p4_bot_memory_run_proposals WHERE source_run_id = ?",
          )
          .get(sourceRunId) as { bot_id: string; proposal_count: number } | undefined;
        if (row !== undefined && row.bot_id !== botId) {
          throw new MemoryNoteError("bot_mismatch", `Run ${sourceRunId} belongs to another bot`);
        }
        const currentCount = row?.proposal_count ?? 0;
        if (currentCount >= MEMORY_MAX_PROPOSALS_PER_RUN) {
          throw new MemoryNoteError(
            "proposal_limit_exceeded",
            `Run ${sourceRunId} exceeded max ${MEMORY_MAX_PROPOSALS_PER_RUN} memory proposals`,
          );
        }
        const nextCount = currentCount + 1;
        db.prepare(`
          INSERT INTO p4_bot_memory_run_proposals (source_run_id, bot_id, proposal_count)
          VALUES (?, ?, ?)
          ON CONFLICT(source_run_id) DO UPDATE SET proposal_count = excluded.proposal_count
        `).run(sourceRunId, botId, nextCount);
        committedRunProposalCount = { sourceRunId, count: nextCount };
      }

      if (state.delta.titleFamilyDelta !== undefined) {
        const { familyKey, incrementUpdate, promoted } = state.delta.titleFamilyDelta;
        const row = db
          .prepare(
            "SELECT update_count, promoted FROM p4_bot_memory_title_families WHERE family_key = ?",
          )
          .get(familyKey) as { update_count: number; promoted: number } | undefined;
        const nextUpdateCount =
          row === undefined ? 0 : row.update_count + (incrementUpdate ? 1 : 0);
        const nextPromoted = (row !== undefined && row.promoted === 1) || promoted;
        db.prepare(`
          INSERT INTO p4_bot_memory_title_families (family_key, update_count, promoted)
          VALUES (?, ?, ?)
          ON CONFLICT(family_key) DO UPDATE SET
            update_count = excluded.update_count,
            promoted = excluded.promoted
        `).run(familyKey, nextUpdateCount, nextPromoted ? 1 : 0);
        committedTitleFamily = {
          familyKey,
          updateCount: nextUpdateCount,
          promoted: nextPromoted,
        };
      }

      if (state.delta.updateSeqCounter) {
        const nextSeq = Math.max(readMemorySeqCounter(db), state.seqCounter);
        upsertMetaValue(db, "seqCounter", String(nextSeq));
        committedSeqCounter = nextSeq;
      }
      return;
    }

    for (const [key, note] of state.notes.entries()) {
      const expectedRev = state.noteRevisions?.get(key);
      if (expectedRev !== undefined) {
        applyTargetedNoteMutation(
          db,
          {
            botId: note.botId,
            noteId: note.noteId,
            kind: "upsert",
            expectedRev,
            note,
          },
          storageKeyFn,
          committedNoteRevs,
        );
      } else {
        const exists = noteExistsInMemoryDb(db, note.botId, note.noteId);
        upsertNoteRow(db, note, !exists);
        const metaKey = noteRevMetaKey(note.botId, note.noteId);
        const metaRow = db
          .prepare("SELECT value FROM p4_bot_memory_meta WHERE key = ?")
          .get(metaKey) as { value: string } | undefined;
        const meta = parseNoteRevMeta(metaRow?.value);
        const nextRev = exists
          ? meta.rev > 0
            ? meta.rev + 1
            : 2
          : meta.deleted
            ? meta.rev + 1
            : 1;
        upsertMetaValue(db, metaKey, String(nextRev));
        committedNoteRevs.set(key, nextRev);
      }
    }

    const upsertRun = db.prepare(`
      INSERT INTO p4_bot_memory_run_proposals (source_run_id, bot_id, proposal_count)
      VALUES (?, ?, ?)
      ON CONFLICT(source_run_id) DO UPDATE SET
        proposal_count = MAX(p4_bot_memory_run_proposals.proposal_count, excluded.proposal_count)
    `);
    for (const [runId, entry] of state.proposalsPerRun.entries()) {
      upsertRun.run(runId, entry.botId, entry.count);
    }

    const upsertFamily = db.prepare(`
      INSERT INTO p4_bot_memory_title_families (family_key, update_count, promoted)
      VALUES (?, ?, ?)
      ON CONFLICT(family_key) DO UPDATE SET
        update_count = MAX(p4_bot_memory_title_families.update_count, excluded.update_count),
        promoted = MAX(p4_bot_memory_title_families.promoted, excluded.promoted)
    `);
    for (const familyKey of state.seenTitleFamilies) {
      upsertFamily.run(
        familyKey,
        state.titleFamilyUpdates.get(familyKey) ?? 0,
        state.promotedTitleFamilies.has(familyKey) ? 1 : 0,
      );
    }

    const nextSeq = Math.max(readMemorySeqCounter(db), state.seqCounter);
    upsertMetaValue(db, "seqCounter", String(nextSeq));
    committedSeqCounter = nextSeq;
  });

  return {
    committedNoteRevs,
    committedRunProposalCount,
    committedTitleFamily,
    committedSeqCounter,
  };
}

export function loadMemoryStoreState(
  db: DatabaseSync,
  targets: {
    readonly notes: Map<string, MutableMemoryNote>;
    readonly noteRevisions?: Map<string, number>;
    readonly proposalsPerRun: Map<string, { readonly botId: string; count: number }>;
    readonly seenTitleFamilies: Set<string>;
    readonly titleFamilyUpdates: Map<string, number>;
    readonly promotedTitleFamilies: Set<string>;
    readonly assertNoteInvariant: (p: MemoryProvenance, s: MemoryNoteStatus) => void;
    readonly noteStorageKey: (botId: string, noteId: string) => string;
  },
): number {
  const revMetaRows = db
    .prepare("SELECT key, value FROM p4_bot_memory_meta WHERE key LIKE 'note_rev:%'")
    .all() as { key: string; value: string }[];
  const revByMetaKey = new Map<string, string>();
  for (const row of revMetaRows) {
    revByMetaKey.set(row.key, row.value);
  }

  const noteRows = db.prepare("SELECT * FROM p4_bot_memory_notes").all() as Record<
    string,
    unknown
  >[];
  for (const row of noteRows) {
    const provenance = String(row.provenance) as MemoryProvenance;
    const status = String(row.status) as MemoryNoteStatus;
    targets.assertNoteInvariant(provenance, status);
    const botId = String(row.bot_id);
    const noteId = String(row.note_id);
    const title = String(row.title);
    const body = String(row.body);
    const note: MutableMemoryNote = {
      noteId,
      botId,
      title,
      body,
      bodySha256: String(row.body_sha256),
      provenance,
      status,
      sourceRunId: row.source_run_id === null ? null : String(row.source_run_id),
      sourceTaint: Number(row.source_taint) as 0 | 1,
      sourceRef: row.source_ref === null ? null : String(row.source_ref),
      pinned: Number(row.pinned) === 1,
      priority: Number(row.priority),
      expiresAt: row.expires_at === null ? null : Number(row.expires_at),
      createdAt: Number(row.created_at),
      updatedAt: Number(row.updated_at),
      warnings: scanImperativeWarnings(title, body),
      expiryNoticeEmitted: Number(row.expiry_notice_emitted) === 1,
    };
    const key = targets.noteStorageKey(botId, noteId);
    targets.notes.set(key, note);
    if (targets.noteRevisions !== undefined) {
      const meta = parseNoteRevMeta(revByMetaKey.get(noteRevMetaKey(botId, noteId)));
      targets.noteRevisions.set(key, !meta.deleted && meta.rev > 0 ? meta.rev : 1);
    }
  }

  const runRows = db
    .prepare("SELECT source_run_id, bot_id, proposal_count FROM p4_bot_memory_run_proposals")
    .all() as { source_run_id: string; bot_id: string; proposal_count: number }[];
  for (const row of runRows) {
    targets.proposalsPerRun.set(row.source_run_id, {
      botId: row.bot_id,
      count: row.proposal_count,
    });
  }

  const familyRows = db
    .prepare("SELECT family_key, update_count, promoted FROM p4_bot_memory_title_families")
    .all() as { family_key: string; update_count: number; promoted: number }[];
  for (const row of familyRows) {
    targets.seenTitleFamilies.add(row.family_key);
    targets.titleFamilyUpdates.set(row.family_key, row.update_count);
    if (row.promoted === 1) {
      targets.promotedTitleFamilies.add(row.family_key);
    }
  }

  return readMemorySeqCounter(db);
}

import type { DatabaseSync } from "node:sqlite";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";
import { runInSavepointTx } from "../runtime/run-fsm";
import type { MutableMemoryNote } from "./memory-pack.js";
import {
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
  },
): void {
  runInSavepoint(db, () => {
    db.exec(`
      DELETE FROM p4_bot_memory_notes;
      DELETE FROM p4_bot_memory_run_proposals;
      DELETE FROM p4_bot_memory_title_families;
      DELETE FROM p4_bot_memory_meta;
    `);

    const insNote = db.prepare(`
      INSERT INTO p4_bot_memory_notes (
        bot_id, note_id, title, body, body_sha256, provenance, status, source_run_id,
        source_taint, source_ref, pinned, priority, expires_at, created_at, updated_at,
        expiry_notice_emitted
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
    `);
    for (const note of state.notes.values()) {
      insNote.run(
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
    }

    const insRun = db.prepare(
      "INSERT INTO p4_bot_memory_run_proposals (source_run_id, bot_id, proposal_count) VALUES (?, ?, ?)",
    );
    for (const [runId, entry] of state.proposalsPerRun.entries()) {
      insRun.run(runId, entry.botId, entry.count);
    }

    const insFamily = db.prepare(
      "INSERT INTO p4_bot_memory_title_families (family_key, update_count, promoted) VALUES (?, ?, ?)",
    );
    for (const familyKey of state.seenTitleFamilies) {
      insFamily.run(
        familyKey,
        state.titleFamilyUpdates.get(familyKey) ?? 0,
        state.promotedTitleFamilies.has(familyKey) ? 1 : 0,
      );
    }

    db.prepare("INSERT INTO p4_bot_memory_meta (key, value) VALUES (?, ?)").run(
      "seqCounter",
      String(state.seqCounter),
    );
  });
}

export function loadMemoryStoreState(
  db: DatabaseSync,
  targets: {
    readonly notes: Map<string, MutableMemoryNote>;
    readonly proposalsPerRun: Map<string, { readonly botId: string; count: number }>;
    readonly seenTitleFamilies: Set<string>;
    readonly titleFamilyUpdates: Map<string, number>;
    readonly promotedTitleFamilies: Set<string>;
    readonly assertNoteInvariant: (p: MemoryProvenance, s: MemoryNoteStatus) => void;
    readonly noteStorageKey: (botId: string, noteId: string) => string;
  },
): number {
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
    targets.notes.set(targets.noteStorageKey(botId, noteId), note);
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

  const metaRow = db
    .prepare("SELECT value FROM p4_bot_memory_meta WHERE key = ?")
    .get("seqCounter") as { value: string } | undefined;
  return metaRow !== undefined ? Number(metaRow.value) : 0;
}

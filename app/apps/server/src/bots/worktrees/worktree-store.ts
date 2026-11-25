import { randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import {
  type BotWorktreeRecord,
  BotWorktreeRecordSchema,
  type BotWorktreeStatus,
  BotWorktreeStatusSchema,
  type FollowUpItem,
  FollowUpItemSchema,
  MAX_FOLLOW_UPS_PER_WORKTREE,
  type RetiredWorktreeSlug,
  RetiredWorktreeSlugSchema,
  SafeAbsolutePathSchema,
  WorktreeSlugSchema,
} from "@codeden/contracts/bots";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";

export class WorktreeStoreError extends Error {
  readonly code:
    | "E_RETIRED_SLUG_OR_PATH_REUSE"
    | "E_RETIRED_TOMBSTONE_IMMUTABLE"
    | "E_WORKTREE_NOT_FOUND"
    | "E_WORKTREE_DUPLICATE"
    | "E_INVALID_STATE_TRANSITION"
    | "E_FOLLOWUP_QUEUE_FULL"
    | "E_FOLLOWUP_NOT_FOUND";

  constructor(
    code:
      | "E_RETIRED_SLUG_OR_PATH_REUSE"
      | "E_RETIRED_TOMBSTONE_IMMUTABLE"
      | "E_WORKTREE_NOT_FOUND"
      | "E_WORKTREE_DUPLICATE"
      | "E_INVALID_STATE_TRANSITION"
      | "E_FOLLOWUP_QUEUE_FULL"
      | "E_FOLLOWUP_NOT_FOUND",
    message: string,
  ) {
    super(message);
    this.name = "WorktreeStoreError";
    this.code = code;
  }
}

const LEGAL_WORKTREE_TRANSITIONS: Record<BotWorktreeStatus, ReadonlySet<BotWorktreeStatus>> = {
  PREPARING: new Set(["ACTIVE", "FAILED", "RELEASING", "RESTORE_QUARANTINE"]),
  ACTIVE: new Set(["RELEASING", "RESTORE_QUARANTINE"]),
  RELEASING: new Set(["RELEASED", "RESTORE_QUARANTINE"]),
  RESTORE_QUARANTINE: new Set(["RELEASING"]),
  FAILED: new Set(["RELEASING", "RESTORE_QUARANTINE"]),
  RELEASED: new Set([]),
};

export interface AllocateWorktreeInput {
  worktreeId?: string;
  botId: string;
  runId: string;
  repoId: string;
  slug: string;
  canonicalPath: string;
  mirrorRepoPath: string;
  commitSha: string;
  lockReason: string;
}

export interface EnqueueFollowUpRecordInput {
  followUpId?: string;
  worktreeId: string;
  botId: string;
  repoId: string;
  rawTask: string;
  rawAcceptance: string;
  briefSha256: string;
  taint: 0 | 1;
  approvalId: string | null;
}

interface WorktreeRow {
  worktree_id: string;
  bot_id: string;
  run_id: string;
  repo_id: string;
  slug: string;
  canonical_path: string;
  mirror_repo_path: string;
  commit_sha: string;
  status: string;
  lock_reason: string;
  created_at: number;
  updated_at: number;
}

interface RetiredRow {
  slug: string;
  canonical_path: string;
  retired_reason: string;
  retired_at: number;
}

interface FollowUpRow {
  follow_up_id: string;
  worktree_id: string;
  bot_id: string;
  repo_id: string;
  raw_task: string;
  raw_acceptance: string;
  brief_sha256: string;
  taint: number;
  approval_id: string | null;
  status: string;
  delegated_request_id: string | null;
  created_at: number;
  dispatched_at: number | null;
}

function mapWorktreeRow(row: WorktreeRow): BotWorktreeRecord {
  return BotWorktreeRecordSchema.parse({
    worktreeId: row.worktree_id,
    botId: row.bot_id,
    runId: row.run_id,
    repoId: row.repo_id,
    slug: row.slug,
    canonicalPath: row.canonical_path,
    mirrorRepoPath: row.mirror_repo_path,
    commitSha: row.commit_sha,
    status: row.status,
    lockReason: row.lock_reason,
    createdAt: row.created_at,
    updatedAt: row.updated_at,
  });
}

function mapRetiredRow(row: RetiredRow): RetiredWorktreeSlug {
  return RetiredWorktreeSlugSchema.parse({
    slug: row.slug,
    canonicalPath: row.canonical_path,
    retiredReason: row.retired_reason,
    retiredAt: row.retired_at,
  });
}

function mapFollowUpRow(row: FollowUpRow): FollowUpItem {
  return FollowUpItemSchema.parse({
    followUpId: row.follow_up_id,
    worktreeId: row.worktree_id,
    botId: row.bot_id,
    repoId: row.repo_id,
    rawTask: row.raw_task,
    rawAcceptance: row.raw_acceptance,
    briefSha256: row.brief_sha256,
    taint: row.taint === 1 ? 1 : 0,
    approvalId: row.approval_id,
    status: row.status,
    delegatedRequestId: row.delegated_request_id,
    createdAt: row.created_at,
    dispatchedAt: row.dispatched_at,
  });
}

function mapSqliteError(err: unknown): never {
  const msg = err instanceof Error ? err.message : String(err);
  if (msg.includes("E_RETIRED_SLUG_OR_PATH_REUSE")) {
    throw new WorktreeStoreError("E_RETIRED_SLUG_OR_PATH_REUSE", msg);
  }
  if (msg.includes("E_RETIRED_TOMBSTONE_IMMUTABLE")) {
    throw new WorktreeStoreError("E_RETIRED_TOMBSTONE_IMMUTABLE", msg);
  }
  if (msg.includes("UNIQUE constraint failed")) {
    throw new WorktreeStoreError("E_WORKTREE_DUPLICATE", msg);
  }
  throw err;
}

export class WorktreeStore {
  private readonly db: DatabaseSync;
  private readonly clock: () => number;
  private savepointSeq = 0;

  constructor(db: DatabaseSync, options: { clock?: () => number; skipSchemaInit?: boolean } = {}) {
    this.db = db;
    this.clock = options.clock ?? (() => Date.now());
    this.initSchema(options.skipSchemaInit === true);
  }

  private runInSavepoint<T>(fn: () => T): T {
    const insideTx = this.db.isTransaction;
    this.savepointSeq += 1;
    const sp = `p45_wt_${this.savepointSeq}`;
    if (!insideTx) {
      this.db.exec("BEGIN IMMEDIATE");
      try {
        const result = fn();
        this.db.exec("COMMIT");
        return result;
      } catch (err) {
        if (this.db.isTransaction) {
          this.db.exec("ROLLBACK");
        }
        throw err;
      }
    }
    this.db.exec(`SAVEPOINT ${sp}`);
    try {
      const result = fn();
      this.db.exec(`RELEASE SAVEPOINT ${sp}`);
      return result;
    } catch (err) {
      if (this.db.isTransaction) {
        this.db.exec(`ROLLBACK TO SAVEPOINT ${sp}`);
        this.db.exec(`RELEASE SAVEPOINT ${sp}`);
      }
      throw err;
    }
  }

  private initSchema(skipSchemaInit: boolean): void {
    this.db.exec("PRAGMA foreign_keys = ON;");
    bootstrapBotSchemaIfMissing(
      this.db,
      ["retired_worktree_slugs", "bot_worktrees", "bot_worktree_followups"],
      (database) => {
        database.exec(`
          CREATE TABLE IF NOT EXISTS retired_worktree_slugs (
            slug TEXT PRIMARY KEY,
            canonical_path TEXT NOT NULL UNIQUE,
            retired_reason TEXT NOT NULL,
            retired_at INTEGER NOT NULL
          );

          CREATE TABLE IF NOT EXISTS bot_worktrees (
            worktree_id TEXT PRIMARY KEY,
            bot_id TEXT NOT NULL,
            run_id TEXT NOT NULL,
            repo_id TEXT NOT NULL,
            slug TEXT NOT NULL UNIQUE,
            canonical_path TEXT NOT NULL UNIQUE,
            mirror_repo_path TEXT NOT NULL,
            commit_sha TEXT NOT NULL CHECK (length(commit_sha) = 40),
            status TEXT NOT NULL CHECK (status IN ('PREPARING','ACTIVE','RELEASING','RELEASED','RESTORE_QUARANTINE','FAILED')),
            lock_reason TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
          );

          CREATE TABLE IF NOT EXISTS bot_worktree_followups (
            follow_up_id TEXT PRIMARY KEY,
            worktree_id TEXT NOT NULL REFERENCES bot_worktrees(worktree_id) ON DELETE CASCADE,
            bot_id TEXT NOT NULL,
            repo_id TEXT NOT NULL,
            raw_task TEXT NOT NULL CHECK (length(raw_task) >= 1),
            raw_acceptance TEXT NOT NULL CHECK (length(raw_acceptance) >= 1),
            brief_sha256 TEXT NOT NULL CHECK (length(brief_sha256) = 64),
            taint INTEGER NOT NULL CHECK (taint IN (0, 1)),
            approval_id TEXT,
            status TEXT NOT NULL CHECK (status IN ('queued','dispatching','dispatched','cancelled')),
            delegated_request_id TEXT,
            created_at INTEGER NOT NULL,
            dispatched_at INTEGER,
            UNIQUE(worktree_id, brief_sha256)
          );
        `);
      },
      { skipSchemaInit },
    );
    if (!skipSchemaInit) {
      const triggerNames = [
        "trg_retired_worktree_slugs_no_update",
        "trg_retired_worktree_slugs_no_delete",
        "trg_bot_worktrees_block_retired_insert",
        "trg_bot_worktrees_block_retired_update",
      ];
      const existing = new Set(
        (
          this.db
            .prepare(
              "SELECT name FROM sqlite_master WHERE type = 'trigger' AND name IN (?, ?, ?, ?)",
            )
            .all(...triggerNames) as Array<{ readonly name: string }>
        ).map((r) => r.name),
      );
      if (existing.size < triggerNames.length) {
        this.db.exec(`
          CREATE TRIGGER IF NOT EXISTS trg_retired_worktree_slugs_no_update
          BEFORE UPDATE ON retired_worktree_slugs
          BEGIN
            SELECT RAISE(ABORT, 'E_RETIRED_TOMBSTONE_IMMUTABLE');
          END;

          CREATE TRIGGER IF NOT EXISTS trg_retired_worktree_slugs_no_delete
          BEFORE DELETE ON retired_worktree_slugs
          BEGIN
            SELECT RAISE(ABORT, 'E_RETIRED_TOMBSTONE_IMMUTABLE');
          END;

          CREATE TRIGGER IF NOT EXISTS trg_bot_worktrees_block_retired_insert
          BEFORE INSERT ON bot_worktrees
          WHEN EXISTS (
            SELECT 1 FROM retired_worktree_slugs
            WHERE slug = NEW.slug OR canonical_path = NEW.canonical_path
          )
          BEGIN
            SELECT RAISE(ABORT, 'E_RETIRED_SLUG_OR_PATH_REUSE');
          END;

          CREATE TRIGGER IF NOT EXISTS trg_bot_worktrees_block_retired_update
          BEFORE UPDATE ON bot_worktrees
          WHEN EXISTS (
            SELECT 1 FROM retired_worktree_slugs
            WHERE slug = NEW.slug OR canonical_path = NEW.canonical_path
          )
          BEGIN
            SELECT RAISE(ABORT, 'E_RETIRED_SLUG_OR_PATH_REUSE');
          END;
        `);
      }
    }
  }

  allocateWorktree(input: AllocateWorktreeInput): BotWorktreeRecord {
    const now = this.clock();
    const record = BotWorktreeRecordSchema.parse({
      worktreeId: input.worktreeId ?? `wt_${randomUUID().slice(0, 12)}`,
      botId: input.botId,
      runId: input.runId,
      repoId: input.repoId,
      slug: input.slug,
      canonicalPath: input.canonicalPath,
      mirrorRepoPath: input.mirrorRepoPath,
      commitSha: input.commitSha,
      status: "PREPARING",
      lockReason: input.lockReason,
      createdAt: now,
      updatedAt: now,
    });

    try {
      return this.runInSavepoint(() => {
        this.db
          .prepare(
            `INSERT INTO bot_worktrees (
              worktree_id, bot_id, run_id, repo_id, slug, canonical_path,
              mirror_repo_path, commit_sha, status, lock_reason, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
          )
          .run(
            record.worktreeId,
            record.botId,
            record.runId,
            record.repoId,
            record.slug,
            record.canonicalPath,
            record.mirrorRepoPath,
            record.commitSha,
            record.status,
            record.lockReason,
            record.createdAt,
            record.updatedAt,
          );
        return record;
      });
    } catch (err) {
      mapSqliteError(err);
    }
  }

  getWorktree(worktreeId: string): BotWorktreeRecord | null {
    const row = this.db
      .prepare("SELECT * FROM bot_worktrees WHERE worktree_id = ?")
      .get(worktreeId) as WorktreeRow | undefined;
    return row ? mapWorktreeRow(row) : null;
  }

  listWorktrees(filter?: { botId?: string; status?: BotWorktreeStatus }): BotWorktreeRecord[] {
    if (filter?.botId && filter?.status) {
      const rows = this.db
        .prepare(
          "SELECT * FROM bot_worktrees WHERE bot_id = ? AND status = ? ORDER BY created_at ASC",
        )
        .all(filter.botId, filter.status) as unknown as WorktreeRow[];
      return rows.map(mapWorktreeRow);
    }
    if (filter?.botId) {
      const rows = this.db
        .prepare("SELECT * FROM bot_worktrees WHERE bot_id = ? ORDER BY created_at ASC")
        .all(filter.botId) as unknown as WorktreeRow[];
      return rows.map(mapWorktreeRow);
    }
    if (filter?.status) {
      const rows = this.db
        .prepare("SELECT * FROM bot_worktrees WHERE status = ? ORDER BY created_at ASC")
        .all(filter.status) as unknown as WorktreeRow[];
      return rows.map(mapWorktreeRow);
    }
    const rows = this.db
      .prepare("SELECT * FROM bot_worktrees ORDER BY created_at ASC")
      .all() as unknown as WorktreeRow[];
    return rows.map(mapWorktreeRow);
  }

  transitionWorktreeStatus(
    worktreeId: string,
    expectedFromStatuses: readonly BotWorktreeStatus[],
    nextStatus: BotWorktreeStatus,
  ): BotWorktreeRecord {
    const validatedNext = BotWorktreeStatusSchema.parse(nextStatus);
    if (expectedFromStatuses.length === 0) {
      throw new WorktreeStoreError(
        "E_INVALID_STATE_TRANSITION",
        "expectedFromStatuses must not be empty",
      );
    }
    const allowedFrom: BotWorktreeStatus[] = [];
    for (const from of expectedFromStatuses) {
      const parsedFrom = BotWorktreeStatusSchema.parse(from);
      if (LEGAL_WORKTREE_TRANSITIONS[parsedFrom].has(validatedNext)) {
        allowedFrom.push(parsedFrom);
      }
    }
    if (allowedFrom.length === 0) {
      throw new WorktreeStoreError(
        "E_INVALID_STATE_TRANSITION",
        `Illegal state transition to "${validatedNext}" from [${expectedFromStatuses.join(", ")}]`,
      );
    }

    const now = this.clock();
    const placeholders = allowedFrom.map(() => "?").join(", ");
    try {
      return this.runInSavepoint(() => {
        const res = this.db
          .prepare(
            `UPDATE bot_worktrees
             SET status = ?, updated_at = ?
             WHERE worktree_id = ? AND status IN (${placeholders})`,
          )
          .run(validatedNext, now, worktreeId, ...allowedFrom);
        if (res.changes === 0) {
          const existing = this.getWorktree(worktreeId);
          if (!existing) {
            throw new WorktreeStoreError(
              "E_WORKTREE_NOT_FOUND",
              `Worktree "${worktreeId}" not found`,
            );
          }
          throw new WorktreeStoreError(
            "E_INVALID_STATE_TRANSITION",
            `CAS transition failed for "${worktreeId}": current status "${existing.status}" cannot transition to "${validatedNext}"`,
          );
        }
        const updated = this.getWorktree(worktreeId);
        if (!updated) {
          throw new WorktreeStoreError(
            "E_WORKTREE_NOT_FOUND",
            `Worktree "${worktreeId}" not found`,
          );
        }
        return updated;
      });
    } catch (err) {
      mapSqliteError(err);
    }
  }

  retireWorktree(worktreeId: string, retiredReason: string): RetiredWorktreeSlug {
    const now = this.clock();
    try {
      return this.runInSavepoint(() => {
        const existing = this.getWorktree(worktreeId);
        if (!existing) {
          throw new WorktreeStoreError(
            "E_WORKTREE_NOT_FOUND",
            `Worktree "${worktreeId}" not found`,
          );
        }
        const res = this.db
          .prepare(
            `UPDATE bot_worktrees
             SET status = 'RELEASED', updated_at = ?
             WHERE worktree_id = ? AND status = 'RELEASING'`,
          )
          .run(now, worktreeId);
        if (res.changes === 0) {
          if (existing.status === "RELEASED") {
            throw new WorktreeStoreError(
              "E_RETIRED_SLUG_OR_PATH_REUSE",
              `Worktree "${worktreeId}" is already retired`,
            );
          }
          throw new WorktreeStoreError(
            "E_INVALID_STATE_TRANSITION",
            `Cannot retire worktree "${worktreeId}" from status "${existing.status}"; must transition to RELEASING first`,
          );
        }
        const tombstone = RetiredWorktreeSlugSchema.parse({
          slug: existing.slug,
          canonicalPath: existing.canonicalPath,
          retiredReason,
          retiredAt: now,
        });
        this.db
          .prepare(
            `INSERT INTO retired_worktree_slugs (slug, canonical_path, retired_reason, retired_at)
             VALUES (?, ?, ?, ?)`,
          )
          .run(
            tombstone.slug,
            tombstone.canonicalPath,
            tombstone.retiredReason,
            tombstone.retiredAt,
          );
        return tombstone;
      });
    } catch (err) {
      mapSqliteError(err);
    }
  }

  isSlugOrPathRetired(slug: string, canonicalPath: string): boolean {
    const safeSlug = WorktreeSlugSchema.parse(slug);
    const safePath = SafeAbsolutePathSchema.parse(canonicalPath);
    const row = this.db
      .prepare("SELECT 1 AS hit FROM retired_worktree_slugs WHERE slug = ? OR canonical_path = ?")
      .get(safeSlug, safePath) as { hit: number } | undefined;
    return row !== undefined;
  }

  listRetiredSlugs(): RetiredWorktreeSlug[] {
    const rows = this.db
      .prepare("SELECT * FROM retired_worktree_slugs ORDER BY retired_at ASC")
      .all() as unknown as RetiredRow[];
    return rows.map(mapRetiredRow);
  }

  markActiveWorktreesForRestoreQuarantine(): number {
    const now = this.clock();
    return this.runInSavepoint(() => {
      const res = this.db
        .prepare(
          `UPDATE bot_worktrees
           SET status = 'RESTORE_QUARANTINE', updated_at = ?
           WHERE status IN ('PREPARING', 'ACTIVE', 'RELEASING')`,
        )
        .run(now);
      return Number(res.changes);
    });
  }

  checkFollowUpEnqueue(
    worktreeId: string,
    briefSha256: string,
  ): { status: "ok" } | { status: "duplicate"; existing: FollowUpItem } | { status: "full" } {
    const worktree = this.getWorktree(worktreeId);
    if (!worktree) {
      throw new WorktreeStoreError("E_WORKTREE_NOT_FOUND", `Worktree "${worktreeId}" not found`);
    }
    const existing = this.db
      .prepare("SELECT * FROM bot_worktree_followups WHERE worktree_id = ? AND brief_sha256 = ?")
      .get(worktreeId, briefSha256) as FollowUpRow | undefined;
    if (existing) {
      return { status: "duplicate", existing: mapFollowUpRow(existing) };
    }
    const countRow = this.db
      .prepare(
        "SELECT COUNT(*) AS cnt FROM bot_worktree_followups WHERE worktree_id = ? AND status IN ('queued', 'dispatching')",
      )
      .get(worktreeId) as { cnt: number };
    if ((countRow?.cnt ?? 0) >= MAX_FOLLOW_UPS_PER_WORKTREE) {
      return { status: "full" };
    }
    return { status: "ok" };
  }

  enqueueFollowUp(input: EnqueueFollowUpRecordInput): {
    item: FollowUpItem;
    deduplicated: boolean;
  } {
    const now = this.clock();
    return this.runInSavepoint(() => {
      const check = this.checkFollowUpEnqueue(input.worktreeId, input.briefSha256);
      if (check.status === "duplicate") {
        return { item: check.existing, deduplicated: true };
      }
      if (check.status === "full") {
        throw new WorktreeStoreError(
          "E_FOLLOWUP_QUEUE_FULL",
          `Follow-up queue cap (${MAX_FOLLOW_UPS_PER_WORKTREE}) exceeded for worktree "${input.worktreeId}"`,
        );
      }
      const item = FollowUpItemSchema.parse({
        followUpId: input.followUpId ?? `fu_${randomUUID().slice(0, 12)}`,
        worktreeId: input.worktreeId,
        botId: input.botId,
        repoId: input.repoId,
        rawTask: input.rawTask,
        rawAcceptance: input.rawAcceptance,
        briefSha256: input.briefSha256,
        taint: input.taint,
        approvalId: input.approvalId,
        status: "queued",
        delegatedRequestId: null,
        createdAt: now,
        dispatchedAt: null,
      });
      this.db
        .prepare(
          `INSERT INTO bot_worktree_followups (
            follow_up_id, worktree_id, bot_id, repo_id, raw_task, raw_acceptance,
            brief_sha256, taint, approval_id, status, delegated_request_id, created_at, dispatched_at
          ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          item.followUpId,
          item.worktreeId,
          item.botId,
          item.repoId,
          item.rawTask,
          item.rawAcceptance,
          item.briefSha256,
          item.taint,
          item.approvalId,
          item.status,
          item.delegatedRequestId,
          item.createdAt,
          item.dispatchedAt,
        );
      return { item, deduplicated: false };
    });
  }

  listQueuedFollowUps(worktreeId: string): FollowUpItem[] {
    const rows = this.db
      .prepare(
        "SELECT * FROM bot_worktree_followups WHERE worktree_id = ? AND status = 'queued' ORDER BY created_at ASC, rowid ASC",
      )
      .all(worktreeId) as unknown as FollowUpRow[];
    return rows.map(mapFollowUpRow);
  }

  beginDispatchFollowUp(followUpId: string, delegatedRequestId: string): FollowUpItem {
    return this.runInSavepoint(() => {
      const res = this.db
        .prepare(
          `UPDATE bot_worktree_followups
           SET status = 'dispatching', delegated_request_id = ?
           WHERE follow_up_id = ? AND status = 'queued'`,
        )
        .run(delegatedRequestId, followUpId);
      if (res.changes === 0) {
        throw new WorktreeStoreError(
          "E_FOLLOWUP_NOT_FOUND",
          `Queued follow-up "${followUpId}" not found for dispatch`,
        );
      }
      const row = this.db
        .prepare("SELECT * FROM bot_worktree_followups WHERE follow_up_id = ?")
        .get(followUpId) as FollowUpRow | undefined;
      if (!row) {
        throw new WorktreeStoreError("E_FOLLOWUP_NOT_FOUND", `Follow-up "${followUpId}" not found`);
      }
      return mapFollowUpRow(row);
    });
  }

  completeDispatchFollowUp(followUpId: string): FollowUpItem {
    const now = this.clock();
    return this.runInSavepoint(() => {
      const res = this.db
        .prepare(
          `UPDATE bot_worktree_followups
           SET status = 'dispatched', dispatched_at = ?
           WHERE follow_up_id = ? AND status = 'dispatching'`,
        )
        .run(now, followUpId);
      if (res.changes === 0) {
        throw new WorktreeStoreError(
          "E_FOLLOWUP_NOT_FOUND",
          `Dispatching follow-up "${followUpId}" not found`,
        );
      }
      const row = this.db
        .prepare("SELECT * FROM bot_worktree_followups WHERE follow_up_id = ?")
        .get(followUpId) as FollowUpRow | undefined;
      if (!row) {
        throw new WorktreeStoreError("E_FOLLOWUP_NOT_FOUND", `Follow-up "${followUpId}" not found`);
      }
      return mapFollowUpRow(row);
    });
  }

  rollbackDispatchFollowUp(followUpId: string): FollowUpItem {
    return this.runInSavepoint(() => {
      const res = this.db
        .prepare(
          `UPDATE bot_worktree_followups
           SET status = 'queued'
           WHERE follow_up_id = ? AND status = 'dispatching'`,
        )
        .run(followUpId);
      if (res.changes === 0) {
        throw new WorktreeStoreError(
          "E_FOLLOWUP_NOT_FOUND",
          `Dispatching follow-up "${followUpId}" not found for rollback`,
        );
      }
      const row = this.db
        .prepare("SELECT * FROM bot_worktree_followups WHERE follow_up_id = ?")
        .get(followUpId) as FollowUpRow | undefined;
      if (!row) {
        throw new WorktreeStoreError("E_FOLLOWUP_NOT_FOUND", `Follow-up "${followUpId}" not found`);
      }
      return mapFollowUpRow(row);
    });
  }

  recoverStuckDispatchingFollowUps(): number {
    return this.runInSavepoint(() => {
      const res = this.db
        .prepare(
          `UPDATE bot_worktree_followups
           SET status = 'queued'
           WHERE status = 'dispatching'`,
        )
        .run();
      return Number(res.changes);
    });
  }

  cancelFollowUp(followUpId: string): FollowUpItem {
    return this.runInSavepoint(() => {
      const res = this.db
        .prepare(
          "UPDATE bot_worktree_followups SET status = 'cancelled' WHERE follow_up_id = ? AND status = 'queued'",
        )
        .run(followUpId);
      if (res.changes === 0) {
        throw new WorktreeStoreError(
          "E_FOLLOWUP_NOT_FOUND",
          `Queued follow-up "${followUpId}" not found`,
        );
      }
      const row = this.db
        .prepare("SELECT * FROM bot_worktree_followups WHERE follow_up_id = ?")
        .get(followUpId) as FollowUpRow | undefined;
      if (!row) {
        throw new WorktreeStoreError("E_FOLLOWUP_NOT_FOUND", `Follow-up "${followUpId}" not found`);
      }
      return mapFollowUpRow(row);
    });
  }
}

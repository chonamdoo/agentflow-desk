import { randomUUID } from "node:crypto";
import { unlink } from "node:fs/promises";
import { DatabaseSync } from "node:sqlite";
import type { SqliteRestoreSanitizationReport } from "./backup-constants-and-schemas";
import {
  assertQuickCheckOk,
  isSqliteDatabaseFile,
  listSqliteColumns,
  listSqliteTables,
  requireSqliteColumns,
  restoreSaturationDayKeys,
} from "./backup-sqlite-helpers";
import {
  type SqliteSanitizationContext,
  sanitizeCoreTablesInTx,
} from "./backup-sqlite-sanitize-core";
import { verifyCoreTablesReadOnly } from "./backup-sqlite-verify-core";

function sanitizeP45TablesInTx(
  db: DatabaseSync,
  tables: ReadonlySet<string>,
  ctx: SqliteSanitizationContext,
): void {
  if (tables.has("workflow_handoffs")) {
    db.prepare(
      "UPDATE workflow_handoffs SET state = 'expired', updated_at = ? WHERE state IN ('queued', 'dispatched')",
    ).run(ctx.nowMs);
  }
  if (tables.has("workflow_runs")) {
    db.prepare(
      "UPDATE workflow_runs SET status = 'NEEDS_YOU', updated_at = ? WHERE status IN ('PENDING', 'RUNNING', 'WAITING_HANDOFF')",
    ).run(ctx.nowMs);
  }
  if (tables.has("bot_pages")) {
    db.prepare(
      "UPDATE bot_pages SET visibility = 'private', approved_version = NULL, share_approval_id = NULL, share_approval_digest = NULL, updated_at = ? WHERE visibility != 'private'",
    ).run(ctx.nowMs);
  }
  if (tables.has("bot_worktrees")) {
    db.prepare(
      "UPDATE bot_worktrees SET status = 'RESTORE_QUARANTINE', updated_at = ? WHERE status IN ('PREPARING', 'ACTIVE', 'RELEASING')",
    ).run(ctx.nowMs);
  }
  if (tables.has("bot_external_effects")) {
    db.prepare(
      "UPDATE bot_external_effects SET state = 'released', pending_cost_micros = 0, confirmed_cost_micros = 0, updated_at = ? WHERE state = 'reserved'",
    ).run(ctx.nowMs);
    db.prepare(
      "UPDATE bot_external_effects SET state = 'uncertain', updated_at = ? WHERE state = 'submitted'",
    ).run(ctx.nowMs);
  }
  if (tables.has("bot_occurrences")) {
    db.prepare(
      "UPDATE bot_occurrences SET state = 'failed', updated_at = ? WHERE state IN ('pending', 'claimed')",
    ).run(ctx.nowMs);
  }
  if (tables.has("bot_outbox_deliveries")) {
    db.prepare(
      "UPDATE bot_outbox_deliveries SET consumer_lease_owner = NULL, lease_until = NULL, state = 'failed', updated_at = ? WHERE state IN ('pending', 'claimed')",
    ).run(ctx.nowMs);
  }
  if (tables.has("bot_watch_cursors")) {
    const cursorCols = listSqliteColumns(db, "bot_watch_cursors");
    if (cursorCols.has("watch_disabled")) {
      db.prepare("UPDATE bot_watch_cursors SET watch_disabled = 1, updated_at = ?").run(ctx.nowMs);
    }
  }
  if (tables.has("p45_install_intents")) {
    db.prepare(
      "UPDATE p45_install_intents SET state = 'rejected', updated_at = ? WHERE state = 'previewed'",
    ).run(ctx.nowMs);
  }
  if (tables.has("bot_worktree_followups")) {
    db.prepare(
      "UPDATE bot_worktree_followups SET status = 'cancelled' WHERE status IN ('queued', 'dispatching')",
    ).run();
  }
  if (tables.has("bot_skill_script_approvals")) {
    db.prepare("DELETE FROM bot_skill_script_approvals").run();
  }
  if (tables.has("owner_install_approvals")) {
    const res = db
      .prepare(
        "UPDATE owner_install_approvals SET status = 'void' WHERE status IN ('pending', 'approved')",
      )
      .run();
    ctx.voidedApprovals += Number(res.changes);
  }
  if (tables.has("bot_mcp_tasks")) {
    db.prepare(
      "UPDATE bot_mcp_tasks SET send_intent_state = 'reconcile_required', updated_at = ? WHERE terminal_at IS NULL",
    ).run(ctx.nowMs);
  }
  if (tables.has("external_connectors")) {
    db.prepare(
      "UPDATE external_connectors SET state = 'paused', updated_at = ? WHERE state IN ('connected','reconnecting')",
    ).run(ctx.nowMs);
  }
  if (tables.has("outbound_send_approvals")) {
    db.prepare("UPDATE outbound_send_approvals SET status = 'void' WHERE status = 'pending'").run();
  }

  if (tables.has("desk_flags")) {
    const flagCols = requireSqliteColumns(db, "desk_flags", ["key", "value"]);
    const backupEstopRow = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
      | { value?: string }
      | undefined;
    const backupEpochRow = db
      .prepare("SELECT value FROM desk_flags WHERE key = 'estop_epoch'")
      .get() as { value?: string } | undefined;
    const parsedBackupEpoch =
      backupEpochRow?.value !== undefined ? Number(backupEpochRow.value) : 0;
    const backupEstopEpoch =
      Number.isSafeInteger(parsedBackupEpoch) && parsedBackupEpoch >= 0 ? parsedBackupEpoch : 0;
    const mergedEstopActive = ctx.liveEstopActive || backupEstopRow?.value === "1";
    const nextEstopEpoch = Math.max(ctx.liveEstopEpoch, backupEstopEpoch) + 1;
    ctx.expectedEstopActive = mergedEstopActive;
    ctx.expectedEstopEpoch = nextEstopEpoch;

    const upsertFlag = flagCols.has("updated_at")
      ? db.prepare(
          `INSERT INTO desk_flags (key, value, updated_at)
           VALUES (?, ?, ?)
           ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at`,
        )
      : db.prepare(
          `INSERT INTO desk_flags (key, value)
           VALUES (?, ?)
           ON CONFLICT(key) DO UPDATE SET value = excluded.value`,
        );
    const generationId = randomUUID();
    if (flagCols.has("updated_at")) {
      upsertFlag.run("post_restore_sanitized", "1", ctx.nowMs);
      upsertFlag.run("post_restore_generation", generationId, ctx.nowMs);
      upsertFlag.run("estop_epoch", String(nextEstopEpoch), ctx.nowMs);
      if (mergedEstopActive) upsertFlag.run("estop", "1", ctx.nowMs);
    } else {
      upsertFlag.run("post_restore_sanitized", "1");
      upsertFlag.run("post_restore_generation", generationId);
      upsertFlag.run("estop_epoch", String(nextEstopEpoch));
      if (mergedEstopActive) upsertFlag.run("estop", "1");
    }
  }
}

function assertZeroRows(
  verifyDb: DatabaseSync,
  tables: ReadonlySet<string>,
  table: string,
  sql: string,
  errorMessage: string,
): void {
  if (!tables.has(table)) return;
  const cnt = (verifyDb.prepare(sql).get() as { cnt: number }).cnt;
  if (cnt !== 0) {
    throw new Error(errorMessage);
  }
}

function verifyP45TablesReadOnly(
  verifyDb: DatabaseSync,
  tables: ReadonlySet<string>,
  ctx: SqliteSanitizationContext,
): void {
  assertZeroRows(
    verifyDb,
    tables,
    "workflow_handoffs",
    "SELECT COUNT(*) AS cnt FROM workflow_handoffs WHERE state IN ('queued', 'dispatched')",
    "Post-restore verification failed: active workflow_handoffs remain",
  );
  assertZeroRows(
    verifyDb,
    tables,
    "bot_pages",
    "SELECT COUNT(*) AS cnt FROM bot_pages WHERE visibility != 'private'",
    "Post-restore verification failed: non-private bot_pages remain",
  );
  assertZeroRows(
    verifyDb,
    tables,
    "bot_worktrees",
    "SELECT COUNT(*) AS cnt FROM bot_worktrees WHERE status IN ('PREPARING', 'ACTIVE', 'RELEASING')",
    "Post-restore verification failed: unquarantined bot_worktrees remain",
  );
  assertZeroRows(
    verifyDb,
    tables,
    "bot_external_effects",
    "SELECT COUNT(*) AS cnt FROM bot_external_effects WHERE state IN ('reserved', 'submitted')",
    "Post-restore verification failed: reserved or submitted bot_external_effects remain",
  );
  assertZeroRows(
    verifyDb,
    tables,
    "bot_skill_script_approvals",
    "SELECT COUNT(*) AS cnt FROM bot_skill_script_approvals",
    "Post-restore verification failed: bot_skill_script_approvals remain",
  );
  assertZeroRows(
    verifyDb,
    tables,
    "owner_install_approvals",
    "SELECT COUNT(*) AS cnt FROM owner_install_approvals WHERE status IN ('pending', 'approved')",
    "Post-restore verification failed: open owner_install_approvals remain",
  );
  assertZeroRows(
    verifyDb,
    tables,
    "workflow_runs",
    "SELECT COUNT(*) AS cnt FROM workflow_runs WHERE status IN ('PENDING', 'RUNNING', 'WAITING_HANDOFF')",
    "Post-restore verification failed: active workflow_runs remain",
  );
  assertZeroRows(
    verifyDb,
    tables,
    "bot_occurrences",
    "SELECT COUNT(*) AS cnt FROM bot_occurrences WHERE state IN ('pending', 'claimed')",
    "Post-restore verification failed: active bot_occurrences remain",
  );
  assertZeroRows(
    verifyDb,
    tables,
    "bot_outbox_deliveries",
    "SELECT COUNT(*) AS cnt FROM bot_outbox_deliveries WHERE state IN ('pending', 'claimed')",
    "Post-restore verification failed: active bot_outbox_deliveries remain",
  );
  assertZeroRows(
    verifyDb,
    tables,
    "p45_install_intents",
    "SELECT COUNT(*) AS cnt FROM p45_install_intents WHERE state = 'previewed'",
    "Post-restore verification failed: previewed p45_install_intents remain",
  );
  assertZeroRows(
    verifyDb,
    tables,
    "bot_worktree_followups",
    "SELECT COUNT(*) AS cnt FROM bot_worktree_followups WHERE status IN ('queued', 'dispatching')",
    "Post-restore verification failed: active bot_worktree_followups remain",
  );
  assertZeroRows(
    verifyDb,
    tables,
    "bot_watch_cursors",
    "SELECT COUNT(*) AS cnt FROM bot_watch_cursors WHERE watch_disabled != 1",
    "Post-restore verification failed: enabled bot_watch_cursors remain",
  );
  assertZeroRows(
    verifyDb,
    tables,
    "bot_mcp_tasks",
    "SELECT COUNT(*) AS cnt FROM bot_mcp_tasks WHERE terminal_at IS NULL AND (send_intent_state IS NULL OR send_intent_state != 'reconcile_required')",
    "Post-restore verification failed: unreconciled bot_mcp_tasks remain",
  );

  if (tables.has("desk_flags")) {
    const sanitizedFlag = verifyDb
      .prepare("SELECT value FROM desk_flags WHERE key = 'post_restore_sanitized'")
      .get() as { value: string } | undefined;
    if (sanitizedFlag?.value !== "1") {
      throw new Error("Post-restore verification failed: post_restore_sanitized flag not set");
    }
    const epochFlag = verifyDb
      .prepare("SELECT value FROM desk_flags WHERE key = 'estop_epoch'")
      .get() as { value: string } | undefined;
    if (epochFlag?.value !== String(ctx.expectedEstopEpoch)) {
      throw new Error("Post-restore verification failed: estop_epoch mismatch");
    }
    if (ctx.expectedEstopActive) {
      const estopFlag = verifyDb
        .prepare("SELECT value FROM desk_flags WHERE key = 'estop'")
        .get() as { value: string } | undefined;
      if (estopFlag?.value !== "1") {
        throw new Error("Post-restore verification failed: live estop flag not preserved");
      }
    }
  }
}

export async function sanitizeAndVerifyRestoredDeskDb(
  stagedDeskDbPath: string,
  liveMap: ReadonlyMap<string, number>,
  liveEstopActive: boolean,
  liveEstopEpoch = 0,
): Promise<SqliteRestoreSanitizationReport> {
  const isSqlite = await isSqliteDatabaseFile(stagedDeskDbPath);
  if (!isSqlite) {
    throw new Error("Restored desk.db is not a valid SQLite database");
  }

  const nowMs = Date.now();
  const ctx: SqliteSanitizationContext = {
    nowMs,
    saturationDays: restoreSaturationDayKeys(nowMs),
    liveMap,
    liveEstopActive,
    liveEstopEpoch,
    unifiedNextEpochs: new Map<string, number>(),
    expectedRoomEpochs: new Map<string, number>(),
    bumpedBotEpochs: {},
    bumpedRoomEpochs: {},
    expectedEstopActive: liveEstopActive,
    expectedEstopEpoch: liveEstopEpoch + 1,
    voidedApprovals: 0,
    voidedTickets: 0,
    uncertainVaultUses: 0,
    pausedRoutines: 0,
    estoppedRuns: 0,
    uncertainRunSteps: 0,
    cancelledDelegations: 0,
    estoppedRooms: 0,
    haltedRoomChains: 0,
    saturatedGuardLedgers: 0,
  };

  const db = new DatabaseSync(stagedDeskDbPath);
  try {
    db.exec("PRAGMA foreign_keys = ON;");
    db.exec("PRAGMA busy_timeout = 5000;");
    db.exec("PRAGMA journal_mode = DELETE;");
    assertQuickCheckOk(db);

    const tables = listSqliteTables(db);
    let inTx = false;
    db.exec("BEGIN IMMEDIATE");
    inTx = true;
    try {
      sanitizeCoreTablesInTx(db, tables, ctx);
      sanitizeP45TablesInTx(db, tables, ctx);
      db.exec("COMMIT");
      inTx = false;
      db.exec("PRAGMA wal_checkpoint(TRUNCATE);");
    } catch (txErr) {
      if (inTx) {
        db.exec("ROLLBACK");
      }
      throw txErr;
    }
  } finally {
    db.close();
  }

  await unlink(`${stagedDeskDbPath}-wal`).catch(() => undefined);
  await unlink(`${stagedDeskDbPath}-shm`).catch(() => undefined);
  await unlink(`${stagedDeskDbPath}-journal`).catch(() => undefined);

  const verifyDb = new DatabaseSync(stagedDeskDbPath, { readOnly: true });
  try {
    verifyDb.exec("PRAGMA busy_timeout = 5000;");
    assertQuickCheckOk(verifyDb);
    const tables = listSqliteTables(verifyDb);
    verifyCoreTablesReadOnly(verifyDb, tables, ctx);
    verifyP45TablesReadOnly(verifyDb, tables, ctx);
  } finally {
    verifyDb.close();
  }

  return {
    sanitizedDeskDb: true,
    bumpedBotEpochs: ctx.bumpedBotEpochs,
    bumpedRoomEpochs: ctx.bumpedRoomEpochs,
    voidedApprovals: ctx.voidedApprovals,
    voidedTickets: ctx.voidedTickets,
    uncertainVaultUses: ctx.uncertainVaultUses,
    pausedRoutines: ctx.pausedRoutines,
    estoppedRuns: ctx.estoppedRuns,
    uncertainRunSteps: ctx.uncertainRunSteps,
    cancelledDelegations: ctx.cancelledDelegations,
    estoppedRooms: ctx.estoppedRooms,
    haltedRoomChains: ctx.haltedRoomChains,
    saturatedGuardLedgers: ctx.saturatedGuardLedgers,
  };
}

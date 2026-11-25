import type { DatabaseSync } from "node:sqlite";
import { listSqliteColumns, requireSqliteColumns } from "./backup-sqlite-helpers";

export interface SqliteSanitizationContext {
  readonly nowMs: number;
  readonly saturationDays: readonly string[];
  readonly liveMap: ReadonlyMap<string, number>;
  readonly liveEstopActive: boolean;
  readonly liveEstopEpoch: number;
  readonly unifiedNextEpochs: Map<string, number>;
  readonly expectedRoomEpochs: Map<string, number>;
  readonly bumpedBotEpochs: Record<string, number>;
  readonly bumpedRoomEpochs: Record<string, number>;
  expectedEstopActive: boolean;
  expectedEstopEpoch: number;
  voidedApprovals: number;
  voidedTickets: number;
  uncertainVaultUses: number;
  pausedRoutines: number;
  estoppedRuns: number;
  uncertainRunSteps: number;
  cancelledDelegations: number;
  estoppedRooms: number;
  haltedRoomChains: number;
  saturatedGuardLedgers: number;
}

export function sanitizeCoreTablesInTx(
  db: DatabaseSync,
  tables: ReadonlySet<string>,
  ctx: SqliteSanitizationContext,
): void {
  const botIdsInBots = new Set<string>();
  const botIdsInTicketEpochs = new Set<string>();
  const observedEpochs = new Map<string, number>();

  if (tables.has("bots")) {
    requireSqliteColumns(db, "bots", ["bot_id", "policy_epoch"]);
    const rows = db.prepare("SELECT bot_id, policy_epoch FROM bots").all() as Array<{
      bot_id: string;
      policy_epoch: number;
    }>;
    for (const row of rows) {
      const epoch = Number(row.policy_epoch);
      if (!Number.isSafeInteger(epoch) || epoch < 0) {
        throw new Error(`Invalid bots.policy_epoch for ${row.bot_id}`);
      }
      botIdsInBots.add(row.bot_id);
      observedEpochs.set(row.bot_id, Math.max(observedEpochs.get(row.bot_id) ?? 0, epoch));
    }
  }

  if (tables.has("action_ticket_bot_epochs")) {
    requireSqliteColumns(db, "action_ticket_bot_epochs", ["bot_id", "policy_epoch"]);
    const rows = db
      .prepare("SELECT bot_id, policy_epoch FROM action_ticket_bot_epochs")
      .all() as Array<{ bot_id: string; policy_epoch: number }>;
    for (const row of rows) {
      const epoch = Number(row.policy_epoch);
      if (!Number.isSafeInteger(epoch) || epoch < 0) {
        throw new Error(`Invalid action_ticket_bot_epochs.policy_epoch for ${row.bot_id}`);
      }
      botIdsInTicketEpochs.add(row.bot_id);
      observedEpochs.set(row.bot_id, Math.max(observedEpochs.get(row.bot_id) ?? 0, epoch));
    }
  }

  for (const [botId, maxBackupEpoch] of observedEpochs.entries()) {
    const liveEpoch = ctx.liveMap.get(botId) ?? 0;
    const nextEpoch = Math.max(maxBackupEpoch, liveEpoch) + 1;
    ctx.unifiedNextEpochs.set(botId, nextEpoch);
    ctx.bumpedBotEpochs[botId] = nextEpoch;
  }

  if (tables.has("bots") && botIdsInBots.size > 0) {
    const botCols = listSqliteColumns(db, "bots");
    const updateBot = botCols.has("updated_at")
      ? db.prepare("UPDATE bots SET policy_epoch = ?, updated_at = ? WHERE bot_id = ?")
      : db.prepare("UPDATE bots SET policy_epoch = ? WHERE bot_id = ?");
    for (const botId of botIdsInBots) {
      const nextEpoch = ctx.unifiedNextEpochs.get(botId);
      if (nextEpoch !== undefined) {
        if (botCols.has("updated_at")) updateBot.run(nextEpoch, ctx.nowMs, botId);
        else updateBot.run(nextEpoch, botId);
      }
    }
  }

  if (tables.has("action_ticket_bot_epochs") && botIdsInTicketEpochs.size > 0) {
    const updateEpoch = db.prepare(
      "UPDATE action_ticket_bot_epochs SET policy_epoch = ? WHERE bot_id = ?",
    );
    for (const botId of botIdsInTicketEpochs) {
      const nextEpoch = ctx.unifiedNextEpochs.get(botId);
      if (nextEpoch !== undefined) updateEpoch.run(nextEpoch, botId);
    }
  }

  if (tables.has("bot_guard_ledger")) {
    requireSqliteColumns(db, "bot_guard_ledger", ["bot_id", "guard", "day_key", "used"]);
    if (tables.has("bot_guards")) {
      requireSqliteColumns(db, "bot_guards", ["bot_id", "guard", "mode", "daily_cap"]);
      const res = db
        .prepare(
          `UPDATE bot_guard_ledger
           SET used = MAX(
             used,
             COALESCE(
               (SELECT daily_cap FROM bot_guards
                WHERE bot_guards.bot_id = bot_guard_ledger.bot_id
                  AND bot_guards.guard = bot_guard_ledger.guard
                  AND bot_guards.daily_cap IS NOT NULL),
               2147483647
             )
           )`,
        )
        .run();
      ctx.saturatedGuardLedgers += Number(res.changes);
      const guards = db
        .prepare(
          "SELECT bot_id, guard, daily_cap FROM bot_guards WHERE mode = 'daily_allowance' AND daily_cap IS NOT NULL",
        )
        .all() as Array<{ bot_id: string; guard: string; daily_cap: number }>;
      const upsertLedger = db.prepare(
        `INSERT INTO bot_guard_ledger (bot_id, guard, day_key, used)
         VALUES (?, ?, ?, ?)
         ON CONFLICT(bot_id, guard, day_key) DO UPDATE SET used = MAX(used, excluded.used)`,
      );
      for (const g of guards) {
        for (const dayKey of ctx.saturationDays) {
          const up = upsertLedger.run(g.bot_id, g.guard, dayKey, g.daily_cap);
          ctx.saturatedGuardLedgers += Number(up.changes);
        }
      }
    } else {
      const res = db.prepare("UPDATE bot_guard_ledger SET used = MAX(used, 2147483647)").run();
      ctx.saturatedGuardLedgers += Number(res.changes);
    }
  }

  if (tables.has("bot_approvals")) {
    requireSqliteColumns(db, "bot_approvals", ["status"]);
    const res = db
      .prepare("UPDATE bot_approvals SET status = 'void' WHERE status IN ('pending', 'approved')")
      .run();
    ctx.voidedApprovals += Number(res.changes);
  }

  if (tables.has("p4_room_approvals")) {
    requireSqliteColumns(db, "p4_room_approvals", ["status"]);
    const res = db
      .prepare("UPDATE p4_room_approvals SET status = 'void' WHERE status = 'approved'")
      .run();
    ctx.voidedApprovals += Number(res.changes);
  }

  if (tables.has("af_delegation_approvals")) {
    requireSqliteColumns(db, "af_delegation_approvals", ["consumed_at"]);
    const res = db.prepare("DELETE FROM af_delegation_approvals WHERE consumed_at IS NULL").run();
    ctx.voidedApprovals += Number(res.changes);
  }

  if (tables.has("af_delegations")) {
    requireSqliteColumns(db, "af_delegations", ["status"]);
    const res = db
      .prepare(
        `UPDATE af_delegations
         SET status = 'CANCELLED'
         WHERE status NOT IN ('DONE_VERIFIED', 'FAILED', 'CANCELLED')`,
      )
      .run();
    ctx.cancelledDelegations += Number(res.changes);
  }

  if (tables.has("p4_rooms")) {
    requireSqliteColumns(db, "p4_rooms", [
      "room_id",
      "state",
      "policy_epoch",
      "turn_owner",
      "turn_deadline",
      "active_chain_id",
      "active_turn_body",
      "active_turn_envelope_xml",
      "pending_bot_id",
      "pending_from_bot_id",
      "pending_delivery_body",
      "pending_delivery_envelope_xml",
      "pending_pipeline_targets_json",
      "pending_pipeline_index",
      "ingress_queue_json",
    ]);
    const roomRows = db.prepare("SELECT room_id, policy_epoch FROM p4_rooms").all() as Array<{
      room_id: string;
      policy_epoch: number;
    }>;
    const updateRoom = db.prepare(
      `UPDATE p4_rooms
       SET state = 'ESTOPPED',
           policy_epoch = ?,
           turn_owner = NULL,
           turn_deadline = NULL,
           active_chain_id = NULL,
           active_turn_body = NULL,
           active_turn_envelope_xml = NULL,
           pending_bot_id = NULL,
           pending_from_bot_id = NULL,
           pending_delivery_body = NULL,
           pending_delivery_envelope_xml = NULL,
           pending_pipeline_targets_json = '[]',
           pending_pipeline_index = 0,
           ingress_queue_json = '[]'
       WHERE room_id = ?`,
    );
    for (const room of roomRows) {
      const epoch = Number(room.policy_epoch);
      if (!Number.isSafeInteger(epoch) || epoch < 1) {
        throw new Error(`Invalid p4_rooms.policy_epoch for ${room.room_id}`);
      }
      const nextEpoch = epoch + 1;
      ctx.expectedRoomEpochs.set(room.room_id, nextEpoch);
      ctx.bumpedRoomEpochs[room.room_id] = nextEpoch;
      const res = updateRoom.run(nextEpoch, room.room_id);
      ctx.estoppedRooms += Number(res.changes);
    }
  }

  if (tables.has("p4_room_chains")) {
    requireSqliteColumns(db, "p4_room_chains", ["status"]);
    const res = db
      .prepare("UPDATE p4_room_chains SET status = 'halted' WHERE status = 'open'")
      .run();
    ctx.haltedRoomChains += Number(res.changes);
  }

  if (tables.has("action_ticket_approvals")) {
    requireSqliteColumns(db, "action_ticket_approvals", ["status"]);
    const res = db
      .prepare("UPDATE action_ticket_approvals SET status = 'void' WHERE status = 'pending'")
      .run();
    ctx.voidedApprovals += Number(res.changes);
  }

  if (tables.has("action_tickets")) {
    requireSqliteColumns(db, "action_tickets", ["status"]);
    const res = db
      .prepare("UPDATE action_tickets SET status = 'void' WHERE status = 'pending'")
      .run();
    ctx.voidedTickets += Number(res.changes);
  }

  if (tables.has("bot_runs")) {
    requireSqliteColumns(db, "bot_runs", ["state"]);
    let backupEstopActive = false;
    if (tables.has("desk_flags")) {
      const estopRow = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
        | { value?: string }
        | undefined;
      backupEstopActive = estopRow?.value === "1";
    }
    const effectiveEstopActive = ctx.liveEstopActive || backupEstopActive;
    const targetRunState = effectiveEstopActive ? "ESTOPPED" : "NEEDS_YOU";
    const res = db
      .prepare(
        `UPDATE bot_runs
         SET state = ?
         WHERE state NOT IN ('DONE','NEEDS_YOU','FAILED','CANCELLED','ESTOPPED','QUIET_SKIP')`,
      )
      .run(targetRunState);
    if (effectiveEstopActive) {
      ctx.estoppedRuns += Number(res.changes);
    }
  }

  if (tables.has("bot_run_steps")) {
    const stepCols = requireSqliteColumns(db, "bot_run_steps", ["state"]);
    if (stepCols.has("side_effect")) {
      const uncertainRes = db
        .prepare(
          "UPDATE bot_run_steps SET state = 'uncertain' WHERE state = 'executing' AND side_effect = 1",
        )
        .run();
      ctx.uncertainRunSteps += Number(uncertainRes.changes);
      db.prepare(
        "UPDATE bot_run_steps SET state = 'failed' WHERE state = 'executing' AND side_effect = 0",
      ).run();
    } else {
      const res = db
        .prepare("UPDATE bot_run_steps SET state = 'uncertain' WHERE state = 'executing'")
        .run();
      ctx.uncertainRunSteps += Number(res.changes);
    }
  }

  for (const useTable of ["vault_uses", "credential_uses"] as const) {
    if (tables.has(useTable)) {
      requireSqliteColumns(db, useTable, ["status"]);
      const res = db
        .prepare(
          `UPDATE "${useTable}" SET status = 'uncertain' WHERE status IN ('pending', 'claimed')`,
        )
        .run();
      ctx.uncertainVaultUses += Number(res.changes);
    }
  }

  if (tables.has("trigger_routine_state")) {
    requireSqliteColumns(db, "trigger_routine_state", ["state"]);
    const res = db
      .prepare("UPDATE trigger_routine_state SET state = 'paused' WHERE state != 'paused'")
      .run();
    ctx.pausedRoutines += Number(res.changes);
  }

  for (const routineTable of ["bot_routines", "routines", "automations"] as const) {
    if (!tables.has(routineTable)) continue;
    const cols = listSqliteColumns(db, routineTable);
    if (!cols.has("status") && !cols.has("enabled") && !cols.has("state")) {
      throw new Error(
        `Post-restore sanitization failed closed: table ${routineTable} lacks status/enabled/state column`,
      );
    }
    if (cols.has("status")) {
      const res = db
        .prepare(`UPDATE "${routineTable}" SET status = 'paused' WHERE status != 'paused'`)
        .run();
      ctx.pausedRoutines += Number(res.changes);
    }
    if (cols.has("state")) {
      const res = db
        .prepare(`UPDATE "${routineTable}" SET state = 'paused' WHERE state != 'paused'`)
        .run();
      ctx.pausedRoutines += Number(res.changes);
    }
    if (cols.has("enabled")) {
      const res = db.prepare(`UPDATE "${routineTable}" SET enabled = 0 WHERE enabled != 0`).run();
      ctx.pausedRoutines += Number(res.changes);
    }
  }
}

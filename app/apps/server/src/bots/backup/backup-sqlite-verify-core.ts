import type { DatabaseSync } from "node:sqlite";
import { listSqliteColumns } from "./backup-sqlite-helpers";
import type { SqliteSanitizationContext } from "./backup-sqlite-sanitize-core";

export function verifyCoreTablesReadOnly(
  verifyDb: DatabaseSync,
  tables: ReadonlySet<string>,
  ctx: SqliteSanitizationContext,
): void {
  if (tables.has("bots") && ctx.unifiedNextEpochs.size > 0) {
    const rows = verifyDb.prepare("SELECT bot_id, policy_epoch FROM bots").all() as Array<{
      bot_id: string;
      policy_epoch: number;
    }>;
    for (const row of rows) {
      const expected = ctx.unifiedNextEpochs.get(row.bot_id);
      if (expected !== undefined && Number(row.policy_epoch) !== expected) {
        throw new Error(
          `Post-restore verification failed: bots.policy_epoch mismatch for ${row.bot_id}`,
        );
      }
    }
  }

  if (tables.has("action_ticket_bot_epochs") && ctx.unifiedNextEpochs.size > 0) {
    const rows = verifyDb
      .prepare("SELECT bot_id, policy_epoch FROM action_ticket_bot_epochs")
      .all() as Array<{ bot_id: string; policy_epoch: number }>;
    for (const row of rows) {
      const expected = ctx.unifiedNextEpochs.get(row.bot_id);
      if (expected !== undefined && Number(row.policy_epoch) !== expected) {
        throw new Error(
          `Post-restore verification failed: action_ticket_bot_epochs mismatch for ${row.bot_id}`,
        );
      }
    }
  }

  if (tables.has("bot_guard_ledger") && tables.has("bot_guards")) {
    const guards = verifyDb
      .prepare(
        "SELECT bot_id, guard, daily_cap FROM bot_guards WHERE mode = 'daily_allowance' AND daily_cap IS NOT NULL",
      )
      .all() as Array<{ bot_id: string; guard: string; daily_cap: number }>;
    const checkLedger = verifyDb.prepare(
      "SELECT used FROM bot_guard_ledger WHERE bot_id = ? AND guard = ? AND day_key = ?",
    );
    for (const g of guards) {
      for (const dayKey of ctx.saturationDays) {
        const row = checkLedger.get(g.bot_id, g.guard, dayKey) as { used: number } | undefined;
        if (!row || Number(row.used) < Number(g.daily_cap)) {
          throw new Error(
            `Post-restore verification failed: bot_guard_ledger not saturated for ${g.bot_id}/${g.guard}/${dayKey}`,
          );
        }
      }
    }
  }

  if (tables.has("bot_approvals")) {
    const openCount = (
      verifyDb
        .prepare(
          "SELECT COUNT(*) AS cnt FROM bot_approvals WHERE status IN ('pending', 'approved')",
        )
        .get() as { cnt: number }
    ).cnt;
    if (openCount !== 0) {
      throw new Error("Post-restore verification failed: open bot_approvals remain");
    }
  }

  if (tables.has("p4_room_approvals")) {
    const openCount = (
      verifyDb
        .prepare("SELECT COUNT(*) AS cnt FROM p4_room_approvals WHERE status = 'approved'")
        .get() as { cnt: number }
    ).cnt;
    if (openCount !== 0) {
      throw new Error("Post-restore verification failed: open p4_room_approvals remain");
    }
  }

  if (tables.has("af_delegation_approvals")) {
    const openCount = (
      verifyDb
        .prepare("SELECT COUNT(*) AS cnt FROM af_delegation_approvals WHERE consumed_at IS NULL")
        .get() as { cnt: number }
    ).cnt;
    if (openCount !== 0) {
      throw new Error(
        "Post-restore verification failed: unconsumed af_delegation_approvals remain",
      );
    }
  }

  if (tables.has("af_delegations")) {
    const activeCount = (
      verifyDb
        .prepare(
          `SELECT COUNT(*) AS cnt FROM af_delegations
           WHERE status NOT IN ('DONE_VERIFIED', 'FAILED', 'CANCELLED')`,
        )
        .get() as { cnt: number }
    ).cnt;
    if (activeCount !== 0) {
      throw new Error("Post-restore verification failed: non-terminal af_delegations remain");
    }
  }

  if (tables.has("p4_rooms")) {
    const activeCount = (
      verifyDb
        .prepare(
          `SELECT COUNT(*) AS cnt FROM p4_rooms
           WHERE state != 'ESTOPPED'
              OR pending_bot_id IS NOT NULL
              OR active_chain_id IS NOT NULL`,
        )
        .get() as { cnt: number }
    ).cnt;
    if (activeCount !== 0) {
      throw new Error("Post-restore verification failed: active or pending p4_rooms remain");
    }
    const roomRows = verifyDb.prepare("SELECT room_id, policy_epoch FROM p4_rooms").all() as Array<{
      room_id: string;
      policy_epoch: number;
    }>;
    for (const room of roomRows) {
      const expected = ctx.expectedRoomEpochs.get(room.room_id);
      if (expected !== undefined && Number(room.policy_epoch) !== expected) {
        throw new Error(
          `Post-restore verification failed: p4_rooms.policy_epoch mismatch for ${room.room_id}`,
        );
      }
    }
  }

  if (tables.has("p4_room_chains")) {
    const openCount = (
      verifyDb
        .prepare("SELECT COUNT(*) AS cnt FROM p4_room_chains WHERE status = 'open'")
        .get() as { cnt: number }
    ).cnt;
    if (openCount !== 0) {
      throw new Error("Post-restore verification failed: open p4_room_chains remain");
    }
  }

  if (tables.has("action_ticket_approvals")) {
    const openCount = (
      verifyDb
        .prepare("SELECT COUNT(*) AS cnt FROM action_ticket_approvals WHERE status = 'pending'")
        .get() as { cnt: number }
    ).cnt;
    if (openCount !== 0) {
      throw new Error("Post-restore verification failed: open action_ticket_approvals remain");
    }
  }

  if (tables.has("action_tickets")) {
    const openCount = (
      verifyDb
        .prepare("SELECT COUNT(*) AS cnt FROM action_tickets WHERE status = 'pending'")
        .get() as { cnt: number }
    ).cnt;
    if (openCount !== 0) {
      throw new Error("Post-restore verification failed: open action_tickets remain");
    }
  }

  if (tables.has("bot_runs")) {
    const activeCount = (
      verifyDb
        .prepare(
          `SELECT COUNT(*) AS cnt FROM bot_runs
           WHERE state NOT IN ('DONE','NEEDS_YOU','FAILED','CANCELLED','ESTOPPED','QUIET_SKIP')`,
        )
        .get() as { cnt: number }
    ).cnt;
    if (activeCount !== 0) {
      throw new Error("Post-restore verification failed: non-terminal bot_runs remain");
    }
  }

  if (tables.has("bot_run_steps")) {
    const execCount = (
      verifyDb
        .prepare("SELECT COUNT(*) AS cnt FROM bot_run_steps WHERE state = 'executing'")
        .get() as { cnt: number }
    ).cnt;
    if (execCount !== 0) {
      throw new Error("Post-restore verification failed: executing bot_run_steps remain");
    }
  }

  for (const useTable of ["vault_uses", "credential_uses"] as const) {
    if (tables.has(useTable)) {
      const openCount = (
        verifyDb
          .prepare(
            `SELECT COUNT(*) AS cnt FROM "${useTable}" WHERE status IN ('pending', 'claimed')`,
          )
          .get() as { cnt: number }
      ).cnt;
      if (openCount !== 0) {
        throw new Error(`Post-restore verification failed: in-flight ${useTable} remain`);
      }
    }
  }

  if (tables.has("trigger_routine_state")) {
    const activeCount = (
      verifyDb
        .prepare("SELECT COUNT(*) AS cnt FROM trigger_routine_state WHERE state != 'paused'")
        .get() as { cnt: number }
    ).cnt;
    if (activeCount !== 0) {
      throw new Error("Post-restore verification failed: unpaused trigger_routine_state remain");
    }
  }

  for (const routineTable of ["bot_routines", "routines", "automations"] as const) {
    if (!tables.has(routineTable)) continue;
    const cols = listSqliteColumns(verifyDb, routineTable);
    if (cols.has("status")) {
      const activeCount = (
        verifyDb
          .prepare(`SELECT COUNT(*) AS cnt FROM "${routineTable}" WHERE status != 'paused'`)
          .get() as { cnt: number }
      ).cnt;
      if (activeCount !== 0) {
        throw new Error(
          `Post-restore verification failed: unpaused rows remain in ${routineTable}`,
        );
      }
    }
    if (cols.has("state")) {
      const activeCount = (
        verifyDb
          .prepare(`SELECT COUNT(*) AS cnt FROM "${routineTable}" WHERE state != 'paused'`)
          .get() as { cnt: number }
      ).cnt;
      if (activeCount !== 0) {
        throw new Error(
          `Post-restore verification failed: unpaused state rows remain in ${routineTable}`,
        );
      }
    }
    if (cols.has("enabled")) {
      const enabledCount = (
        verifyDb
          .prepare(`SELECT COUNT(*) AS cnt FROM "${routineTable}" WHERE enabled != 0`)
          .get() as { cnt: number }
      ).cnt;
      if (enabledCount !== 0) {
        throw new Error(`Post-restore verification failed: enabled rows remain in ${routineTable}`);
      }
    }
  }
}

import type { DatabaseSync } from "node:sqlite";
import {
  type ActionDescriptor,
  type Decision,
  isHighRiskGuardKey,
  type PolicySnapshot,
} from "@codeden/contracts/bots";
import { decide, GENERAL_APPROVAL_TTL_SEC } from "../policy/policy-engine";
import {
  formatDayKeyInTimeZone,
  isEphemeralBotExpired,
  isEstopFlagActive,
  runInImmediateTx,
} from "./bot-validation";
import { type BotVitestFaults, readActiveVitestFaults } from "./vitest-fault-harness";

export interface GuardAllowanceConsumeResult {
  readonly consumed: boolean;
  readonly used: number;
  readonly remaining: number;
  readonly dayKey: string | null;
}

export interface AuthorizeActionResult {
  readonly decision: Decision;
  readonly snapshot: PolicySnapshot;
  readonly guardConsumed: boolean;
}

function consumeSingleLedgerRow(
  db: DatabaseSync,
  botId: string,
  guard: string,
  dayKey: string,
  cap: number,
  faults?: BotVitestFaults,
): { readonly consumed: boolean; readonly used: number; readonly remaining: number } {
  db.prepare(
    "INSERT OR IGNORE INTO bot_guard_ledger (bot_id, guard, day_key, used) VALUES (?, ?, ?, 0)",
  ).run(botId, guard, dayKey);

  const upd = faults?.disableGuardAtomicCapCheck
    ? db
        .prepare(
          `UPDATE bot_guard_ledger
              SET used = used + 1
            WHERE bot_id = ? AND guard = ? AND day_key = ?`,
        )
        .run(botId, guard, dayKey)
    : db
        .prepare(
          `UPDATE bot_guard_ledger
              SET used = used + 1
            WHERE bot_id = ? AND guard = ? AND day_key = ? AND used < ?`,
        )
        .run(botId, guard, dayKey, cap);

  const current = db
    .prepare("SELECT used FROM bot_guard_ledger WHERE bot_id = ? AND guard = ? AND day_key = ?")
    .get(botId, guard, dayKey) as { used: number };
  return {
    consumed: Number(upd.changes) === 1,
    used: current.used,
    remaining: Math.max(0, cap - current.used),
  };
}

export function consumeGuardAllowanceInTx(
  db: DatabaseSync,
  botId: string,
  guard: string,
  nowMs: number,
): GuardAllowanceConsumeResult {
  const faults = readActiveVitestFaults();
  if (!faults?.disableLedgerEstopCheck && isEstopFlagActive(db)) {
    return { consumed: false, used: 0, remaining: 0, dayKey: null };
  }
  const bot = db
    .prepare("SELECT kind, state, parent_bot_id, expires_at FROM bots WHERE bot_id = ?")
    .get(botId) as
    | { kind: string; state: string; parent_bot_id: string | null; expires_at: number | null }
    | undefined;
  if (
    bot?.state !== "active" ||
    isEphemeralBotExpired({ kind: bot.kind, expiresAt: bot.expires_at }, nowMs)
  ) {
    return { consumed: false, used: 0, remaining: 0, dayKey: null };
  }
  const guardRow = db
    .prepare("SELECT mode, daily_cap, tz FROM bot_guards WHERE bot_id = ? AND guard = ?")
    .get(botId, guard) as { mode: string; daily_cap: number | null; tz: string } | undefined;
  if (
    guardRow?.mode !== "daily_allowance" ||
    guardRow.daily_cap === null ||
    isHighRiskGuardKey(guard)
  ) {
    return { consumed: false, used: 0, remaining: 0, dayKey: null };
  }

  const dayKey = formatDayKeyInTimeZone(nowMs, guardRow.tz);

  if (bot.kind === "ephemeral" && bot.parent_bot_id !== null) {
    const parent = db.prepare("SELECT state FROM bots WHERE bot_id = ?").get(bot.parent_bot_id) as
      | { state: string }
      | undefined;
    if (parent?.state !== "active") {
      return { consumed: false, used: 0, remaining: 0, dayKey: null };
    }
    const parentGuard = db
      .prepare("SELECT mode, daily_cap, tz FROM bot_guards WHERE bot_id = ? AND guard = ?")
      .get(bot.parent_bot_id, guard) as
      | { mode: string; daily_cap: number | null; tz: string }
      | undefined;
    if (parentGuard?.mode !== "daily_allowance" || parentGuard.daily_cap === null) {
      return { consumed: false, used: 0, remaining: 0, dayKey: null };
    }
    const parentDayKey = formatDayKeyInTimeZone(nowMs, parentGuard.tz);
    const parentBotId = bot.parent_bot_id;
    const parentCap = parentGuard.daily_cap;
    const selfCap = guardRow.daily_cap;

    if (faults?.disableEphemeralDualDeductAtomicRollback) {
      const selfRes = consumeSingleLedgerRow(db, botId, guard, dayKey, selfCap, faults);
      if (!selfRes.consumed) {
        return { ...selfRes, dayKey };
      }
      const parentRes = consumeSingleLedgerRow(
        db,
        parentBotId,
        guard,
        parentDayKey,
        parentCap,
        faults,
      );
      if (!parentRes.consumed) {
        return { consumed: false, used: parentRes.used, remaining: 0, dayKey: parentDayKey };
      }
      return { ...selfRes, dayKey };
    }

    let failedResult: GuardAllowanceConsumeResult | null = null;
    try {
      return runInImmediateTx(db, () => {
        const selfRes = consumeSingleLedgerRow(db, botId, guard, dayKey, selfCap, faults);
        if (!selfRes.consumed) {
          failedResult = { ...selfRes, dayKey };
          throw new Error("self_cap_exhausted_rollback");
        }
        const parentRes = consumeSingleLedgerRow(
          db,
          parentBotId,
          guard,
          parentDayKey,
          parentCap,
          faults,
        );
        if (!parentRes.consumed) {
          failedResult = {
            consumed: false,
            used: parentRes.used,
            remaining: 0,
            dayKey: parentDayKey,
          };
          throw new Error("parent_cap_exhausted_rollback");
        }
        return { ...selfRes, dayKey };
      });
    } catch (error) {
      if (failedResult !== null) {
        return failedResult;
      }
      throw error;
    }
  }

  const selfRes = consumeSingleLedgerRow(db, botId, guard, dayKey, guardRow.daily_cap, faults);
  return { ...selfRes, dayKey };
}

export function consumeGuardAllowanceRecord(
  db: DatabaseSync,
  botId: string,
  guard: string,
  nowMs: number,
): GuardAllowanceConsumeResult {
  return runInImmediateTx(db, () => consumeGuardAllowanceInTx(db, botId, guard, nowMs));
}

export function authorizeActionAtomic(
  db: DatabaseSync,
  buildSnapshotInTx: (botId: string, nowMs: number) => PolicySnapshot,
  action: ActionDescriptor,
  nowMs: number,
): AuthorizeActionResult {
  const faults = readActiveVitestFaults();
  if (faults?.disableAuthorizeAtomicTx) {
    const snapshot = buildSnapshotInTx(action.botId, nowMs);
    const decision = decide(action, snapshot);
    const prefix = "guard_daily_allowance:";
    if (decision.kind === "allow" && decision.rule.startsWith(prefix)) {
      const guardKey = decision.rule.slice(prefix.length);
      const consumed = consumeGuardAllowanceRecord(db, action.botId, guardKey, nowMs);
      if (!consumed.consumed) {
        return {
          decision: {
            kind: "ask",
            rule: `guard_daily_cap_exhausted:${guardKey}`,
            approvalTtlSec: GENERAL_APPROVAL_TTL_SEC,
          },
          snapshot,
          guardConsumed: false,
        };
      }
      return { decision, snapshot, guardConsumed: true };
    }
    return { decision, snapshot, guardConsumed: false };
  }
  return runInImmediateTx(db, () => {
    const snapshot = buildSnapshotInTx(action.botId, nowMs);
    const decision = decide(action, snapshot);
    const prefix = "guard_daily_allowance:";
    if (decision.kind === "allow" && decision.rule.startsWith(prefix)) {
      const guardKey = decision.rule.slice(prefix.length);
      const consumed = consumeGuardAllowanceInTx(db, action.botId, guardKey, nowMs);
      if (!consumed.consumed) {
        return {
          decision: {
            kind: "ask",
            rule: `guard_daily_cap_exhausted:${guardKey}`,
            approvalTtlSec: GENERAL_APPROVAL_TTL_SEC,
          },
          snapshot,
          guardConsumed: false,
        };
      }
      return { decision, snapshot, guardConsumed: true };
    }
    return { decision, snapshot, guardConsumed: false };
  });
}

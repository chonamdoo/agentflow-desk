import type { DatabaseSync } from "node:sqlite";
import {
  type ActionDescriptor,
  type Decision,
  isHighRiskGuardKey,
  type PolicySnapshot,
} from "../../../../../packages/contracts/src/bots";
import { decide, GENERAL_APPROVAL_TTL_SEC, type PolicyFaults } from "../policy/policy-engine";
import { formatDayKeyInTimeZone, runInImmediateTx } from "./bot-validation";

export interface GuardAllowanceConsumeResult {
  readonly consumed: boolean;
  readonly used: number;
  readonly remaining: number;
  readonly dayKey: string | null;
}

export interface GuardLedgerFaults {
  readonly disableGuardAtomicCapCheck?: boolean;
  readonly disableEstopCheck?: boolean;
}

export interface AuthorizeActionResult {
  readonly decision: Decision;
  readonly snapshot: PolicySnapshot;
  readonly guardConsumed: boolean;
}

function isEstopFlagActive(db: DatabaseSync): boolean {
  const row = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
    | { value: string }
    | undefined;
  return row?.value === "1";
}

export function consumeGuardAllowanceInTx(
  db: DatabaseSync,
  botId: string,
  guard: string,
  nowMs: number,
  faults?: GuardLedgerFaults,
): GuardAllowanceConsumeResult {
  if (!faults?.disableEstopCheck && isEstopFlagActive(db)) {
    return { consumed: false, used: 0, remaining: 0, dayKey: null };
  }
  const bot = db.prepare("SELECT state FROM bots WHERE bot_id = ?").get(botId) as
    | { state: string }
    | undefined;
  if (bot?.state !== "active") {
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
  const cap = guardRow.daily_cap;
  const dayKey = formatDayKeyInTimeZone(nowMs, guardRow.tz);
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
    dayKey,
  };
}

export function consumeGuardAllowanceRecord(
  db: DatabaseSync,
  botId: string,
  guard: string,
  nowMs: number,
  faults?: GuardLedgerFaults,
): GuardAllowanceConsumeResult {
  return runInImmediateTx(db, () => consumeGuardAllowanceInTx(db, botId, guard, nowMs, faults));
}

export function authorizeActionAtomic(
  db: DatabaseSync,
  buildSnapshotInTx: (botId: string, nowMs: number) => PolicySnapshot,
  action: ActionDescriptor,
  nowMs: number,
  faults?: PolicyFaults & GuardLedgerFaults,
): AuthorizeActionResult {
  return runInImmediateTx(db, () => {
    const snapshot = buildSnapshotInTx(action.botId, nowMs);
    const decision = decide(action, snapshot, faults);
    const prefix = "guard_daily_allowance:";
    if (decision.kind === "allow" && decision.rule.startsWith(prefix)) {
      const guardKey = decision.rule.slice(prefix.length);
      const consumed = consumeGuardAllowanceInTx(db, action.botId, guardKey, nowMs, faults);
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

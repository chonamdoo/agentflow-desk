import type { DatabaseSync } from "node:sqlite";
import { redactSecrets } from "@codeden/contracts";

/**
 * Server-verified facts about an approval that the owner reads before deciding (tool, target,
 * amount). They are written by the code that creates the approval, never taken from bot prose,
 * and stored next to `bot_approvals` so the approvals list can return them. An approval created
 * without a summary simply has none: callers omit fields instead of guessing them.
 */
export interface ApprovalSummaryInput {
  readonly tool?: string;
  readonly target?: string;
  readonly amount?: { readonly minor: number; readonly currency: string };
}

export interface ApprovalSummary {
  readonly tool?: string;
  readonly target?: string;
  readonly amount?: {
    readonly minor: number;
    readonly currency: string;
    readonly display: string;
  };
}

const TOOL_MAX = 128;
const TARGET_MAX = 256;
const CURRENCY_RE = /^[A-Z]{3}$/;

const SUMMARY_TABLE_SQL = `CREATE TABLE IF NOT EXISTS bot_approval_summaries (
  approval_id TEXT PRIMARY KEY REFERENCES bot_approvals(approval_id),
  tool TEXT,
  target TEXT,
  amount_minor INTEGER,
  currency TEXT,
  CHECK ((amount_minor IS NULL) = (currency IS NULL))
)`;

function hasSummaryTable(db: DatabaseSync): boolean {
  return (
    db
      .prepare("SELECT 1 AS present FROM sqlite_master WHERE type = 'table' AND name = ?")
      .get("bot_approval_summaries") !== undefined
  );
}

function cleanText(raw: string | undefined, max: number): string | null {
  if (raw === undefined) return null;
  const cleaned = redactSecrets(raw)
    .replace(/\p{Cc}/gu, " ")
    .trim();
  return cleaned.length === 0 ? null : cleaned.slice(0, max);
}

/** Display string for an amount in minor units, e.g. `₩420,000` or `$12.50`. */
function formatAmountDisplay(minor: number, currency: string): string {
  const probe = new Intl.NumberFormat("en", { style: "currency", currency });
  const digits = probe.resolvedOptions().maximumFractionDigits ?? 2;
  const major = minor / 10 ** digits;
  return new Intl.NumberFormat("ko-KR", {
    style: "currency",
    currency,
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  }).format(major);
}

/** Inserts the summary row inside the caller's transaction. Empty summaries write nothing. */
export function writeApprovalSummary(
  db: DatabaseSync,
  approvalId: string,
  input: ApprovalSummaryInput,
): void {
  const tool = cleanText(input.tool, TOOL_MAX);
  const target = cleanText(input.target, TARGET_MAX);
  let amountMinor: number | null = null;
  let currency: string | null = null;
  if (input.amount !== undefined) {
    if (!Number.isSafeInteger(input.amount.minor) || input.amount.minor < 0) {
      throw new RangeError("approval summary amount.minor must be a non-negative safe integer");
    }
    if (!CURRENCY_RE.test(input.amount.currency)) {
      throw new RangeError("approval summary amount.currency must be an ISO 4217 code");
    }
    amountMinor = input.amount.minor;
    currency = input.amount.currency;
  }
  if (tool === null && target === null && amountMinor === null) return;
  db.exec(SUMMARY_TABLE_SQL);
  db.prepare(
    `INSERT INTO bot_approval_summaries (approval_id, tool, target, amount_minor, currency)
     VALUES (?, ?, ?, ?, ?)`,
  ).run(approvalId, tool, target, amountMinor, currency);
}

/** Summaries for the given approval ids; ids without a recorded summary are absent. */
export function readApprovalSummaries(
  db: DatabaseSync,
  approvalIds: readonly string[],
): Map<string, ApprovalSummary> {
  const out = new Map<string, ApprovalSummary>();
  if (approvalIds.length === 0 || !hasSummaryTable(db)) return out;
  const rows = db
    .prepare(
      `SELECT approval_id, tool, target, amount_minor, currency
         FROM bot_approval_summaries
        WHERE approval_id IN (${approvalIds.map(() => "?").join(", ")})`,
    )
    .all(...approvalIds) as unknown as ReadonlyArray<{
    readonly approval_id: string;
    readonly tool: string | null;
    readonly target: string | null;
    readonly amount_minor: number | null;
    readonly currency: string | null;
  }>;
  for (const row of rows) {
    out.set(row.approval_id, {
      ...(row.tool !== null ? { tool: row.tool } : {}),
      ...(row.target !== null ? { target: row.target } : {}),
      ...(row.amount_minor !== null && row.currency !== null
        ? {
            amount: {
              minor: Number(row.amount_minor),
              currency: row.currency,
              display: formatAmountDisplay(Number(row.amount_minor), row.currency),
            },
          }
        : {}),
    });
  }
  return out;
}

/** What the mobile approval card shows: verified summary plus facts already on the record. */
export interface ApprovalSummaryView extends ApprovalSummary {
  readonly actionClass: string;
  readonly sha256: string;
  readonly epoch: number;
  readonly botName: string;
  readonly createdAt: number;
}

export function composeApprovalSummaryView(
  recorded: ApprovalSummary | undefined,
  facts: Pick<ApprovalSummaryView, "actionClass" | "sha256" | "epoch" | "botName" | "createdAt">,
): ApprovalSummaryView {
  return { ...(recorded ?? {}), ...facts };
}

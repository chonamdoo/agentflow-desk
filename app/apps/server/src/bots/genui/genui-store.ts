import { createHash, randomBytes } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import { redactSecrets } from "@codeden/contracts";
import { consumeApprovalRecord, createApprovalRequestRecord } from "../core/bot-approvals-store";
import { runInImmediateTx } from "../core/bot-validation";
import { GENERAL_APPROVAL_TTL_SEC } from "../policy/policy-engine";
import { GENUI_SUBMISSION_EVENT } from "../runtime/owner-messages";
import { BotRunRuntime, TERMINAL_BOT_RUN_STATES } from "../runtime/run-fsm";
import {
  buildGenUiActivityContent,
  type GenUiBlockInput,
  GenUiBlockInputSchema,
  parseGenUiBlock,
} from "./genui-content";

const TABLE_SQL = `CREATE TABLE IF NOT EXISTS bot_genui_blocks (
  block_id TEXT PRIMARY KEY,
  bot_id TEXT NOT NULL REFERENCES bots(bot_id),
  run_id TEXT,
  kind TEXT NOT NULL,
  block_json TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('open','submitted')),
  submitted_values_json TEXT,
  approval_id TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
)`;

const INDEX_SQL = `CREATE INDEX IF NOT EXISTS bot_genui_blocks_bot_status_idx
  ON bot_genui_blocks(bot_id, status)`;

/** Most open blocks one bot may have on screen; the oldest is dropped when it is exceeded. */
const GENUI_MAX_OPEN_BLOCKS_PER_BOT = 20;
const SUBMIT_VALUE_MAX = 500;

export interface StoredGenUiBlock {
  readonly blockId: string;
  readonly botId: string;
  readonly runId: string | null;
  readonly status: "open" | "submitted";
  readonly block: GenUiBlockInput;
  readonly submittedValues: Readonly<Record<string, string>> | null;
  readonly approvalId: string | null;
  readonly createdAt: number;
  readonly updatedAt: number;
  readonly content: Record<string, unknown>;
}

interface BlockRow {
  readonly block_id: string;
  readonly bot_id: string;
  readonly run_id: string | null;
  readonly block_json: string;
  readonly status: "open" | "submitted";
  readonly submitted_values_json: string | null;
  readonly approval_id: string | null;
  readonly created_at: number;
  readonly updated_at: number;
}

function ensureTable(db: DatabaseSync): void {
  db.exec(TABLE_SQL);
  db.exec(INDEX_SQL);
}

function hasTable(db: DatabaseSync): boolean {
  return (
    db
      .prepare("SELECT 1 AS present FROM sqlite_master WHERE type = 'table' AND name = ?")
      .get("bot_genui_blocks") !== undefined
  );
}

function rowToBlock(row: BlockRow): StoredGenUiBlock {
  const block = GenUiBlockInputSchema.parse(JSON.parse(row.block_json));
  return {
    blockId: row.block_id,
    botId: row.bot_id,
    runId: row.run_id,
    status: row.status,
    block,
    submittedValues:
      row.submitted_values_json === null
        ? null
        : (JSON.parse(row.submitted_values_json) as Record<string, string>),
    approvalId: row.approval_id,
    createdAt: row.created_at,
    updatedAt: row.updated_at,
    content: buildGenUiActivityContent(row.block_id, block, row.status),
  };
}

export function createGenUiBlock(
  db: DatabaseSync,
  input: { readonly botId: string; readonly runId?: string | null; readonly block: unknown },
  nowMs: number,
): StoredGenUiBlock {
  const block = parseGenUiBlock(input.block);
  ensureTable(db);
  // 80 random bits: long enough to be unguessable, short enough that the AG-UI secret scrubber
  // (which masks 32+ char hex runs) leaves the id readable in `messageId`.
  const blockId = `gen_${randomBytes(10).toString("hex")}`;
  runInImmediateTx(db, () => {
    db.prepare(
      `INSERT INTO bot_genui_blocks
         (block_id, bot_id, run_id, kind, block_json, status, created_at, updated_at)
       VALUES (?, ?, ?, ?, ?, 'open', ?, ?)`,
    ).run(
      blockId,
      input.botId,
      input.runId ?? null,
      block.kind,
      JSON.stringify(block),
      nowMs,
      nowMs,
    );
    db.prepare(
      `DELETE FROM bot_genui_blocks
        WHERE bot_id = ? AND status = 'open' AND block_id NOT IN (
          SELECT block_id FROM bot_genui_blocks
           WHERE bot_id = ? AND status = 'open'
           ORDER BY created_at DESC, rowid DESC LIMIT ?)`,
    ).run(input.botId, input.botId, GENUI_MAX_OPEN_BLOCKS_PER_BOT);
  });
  const stored = getGenUiBlock(db, input.botId, blockId);
  if (!stored) throw new Error("genui block vanished after insert");
  return stored;
}

export function getGenUiBlock(
  db: DatabaseSync,
  botId: string,
  blockId: string,
): StoredGenUiBlock | null {
  if (!hasTable(db)) return null;
  const row = db
    .prepare("SELECT * FROM bot_genui_blocks WHERE block_id = ? AND bot_id = ?")
    .get(blockId, botId) as BlockRow | undefined;
  return row ? rowToBlock(row) : null;
}

export function listOpenGenUiBlocks(db: DatabaseSync, botId: string): StoredGenUiBlock[] {
  if (!hasTable(db)) return [];
  const rows = db
    .prepare(
      "SELECT * FROM bot_genui_blocks WHERE bot_id = ? AND status = 'open' ORDER BY created_at ASC, rowid ASC",
    )
    .all(botId) as unknown as BlockRow[];
  return rows.map(rowToBlock);
}

export type GenUiSubmitFailure =
  | { readonly code: "block_not_found"; readonly status: 404; readonly message: string }
  | { readonly code: "block_not_open"; readonly status: 409; readonly message: string }
  | { readonly code: "block_not_form"; readonly status: 409; readonly message: string }
  | { readonly code: "block_has_no_run"; readonly status: 409; readonly message: string }
  | { readonly code: "run_not_active"; readonly status: 409; readonly message: string }
  | { readonly code: "invalid_values"; readonly status: 400; readonly message: string };

export interface GenUiSubmitSuccess {
  readonly ok: true;
  readonly block: StoredGenUiBlock;
  readonly approvalId: string;
  readonly runId: string;
  readonly payloadSha256: string;
  readonly policyEpoch: number;
  readonly expiresAt: number;
  readonly createdAt: number;
}

export type GenUiSubmitResult = GenUiSubmitSuccess | GenUiSubmitFailure;

function genUiSubmissionSha256(input: {
  readonly blockId: string;
  readonly botId: string;
  readonly runId: string;
  readonly values: Readonly<Record<string, string>>;
}): string {
  const sortedValues = Object.keys(input.values)
    .sort()
    .map((key) => [key, input.values[key]]);
  return createHash("sha256")
    .update(JSON.stringify(["genui_submit", input.blockId, input.botId, input.runId, sortedValues]))
    .digest("hex");
}

function validateValues(
  block: GenUiBlockInput,
  values: Readonly<Record<string, string>>,
): string | null {
  const fieldIds = new Set(block.fields.map((field) => field.id));
  for (const [key, value] of Object.entries(values)) {
    if (!fieldIds.has(key)) return `unknown field '${key}'`;
    if (typeof value !== "string" || value.length > SUBMIT_VALUE_MAX) {
      return `field '${key}' must be a string of at most ${SUBMIT_VALUE_MAX} characters`;
    }
  }
  for (const field of block.fields) {
    if (field.required && (values[field.id] ?? "").trim().length === 0) {
      return `field '${field.id}' is required`;
    }
  }
  return null;
}

/**
 * Turns a form submission into a pending `write_external` approval in one transaction: the block
 * flips to `submitted` exactly once, and the approval's tool, target and hash are computed here
 * from what the owner sent, never from bot prose. The caller emits the realtime events.
 */
export function submitGenUiForm(
  db: DatabaseSync,
  input: {
    readonly botId: string;
    readonly blockId: string;
    readonly values: Readonly<Record<string, string>>;
  },
  nowMs: number,
): GenUiSubmitResult {
  return runInImmediateTx(db, () => {
    const current = getGenUiBlock(db, input.botId, input.blockId);
    if (!current) {
      return {
        code: "block_not_found",
        status: 404,
        message: "GenUI block not found",
      } as const;
    }
    if (current.status !== "open") {
      return {
        code: "block_not_open",
        status: 409,
        message: "GenUI block was already submitted",
      } as const;
    }
    if (current.block.kind !== "form") {
      return {
        code: "block_not_form",
        status: 409,
        message: "Only form blocks accept a submission",
      } as const;
    }
    if (current.runId === null) {
      return {
        code: "block_has_no_run",
        status: 409,
        message: "This block is not attached to a run, so a submission would reach nobody",
      } as const;
    }
    const run = new BotRunRuntime(db, {
      vault: { get: () => null },
      now: () => nowMs,
      skipSchemaInit: true,
      approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
    }).getRun(current.runId);
    if (!run || run.botId !== current.botId || TERMINAL_BOT_RUN_STATES.has(run.state)) {
      return {
        code: "run_not_active",
        status: 409,
        message: "The run this form belongs to has finished, so an answer would reach nobody",
      } as const;
    }
    const invalid = validateValues(current.block, input.values);
    if (invalid !== null) {
      return { code: "invalid_values", status: 400, message: invalid } as const;
    }
    const runId = current.runId;
    // What is stored, hashed, shown and later delivered is the redacted text, so all four agree.
    const values = Object.fromEntries(
      Object.entries(input.values).map(([key, value]) => [key, redactSecrets(value)]),
    );
    const payloadSha256 = genUiSubmissionSha256({
      blockId: current.blockId,
      botId: current.botId,
      runId,
      values,
    });
    const targetValue =
      current.block.targetFieldId !== undefined
        ? (values[current.block.targetFieldId] ?? "").trim()
        : "";
    const approval = createApprovalRequestRecord(
      db,
      {
        botId: current.botId,
        runId,
        actionId: `genui:${current.blockId}`,
        actionClass: "write_external",
        reversible: false,
        tainted: true,
        payloadSha256,
        ttlSec: GENERAL_APPROVAL_TTL_SEC,
        summary: {
          tool: "genui.submit",
          target: targetValue.length > 0 ? targetValue : current.block.title,
        },
      },
      nowMs,
    );
    db.prepare(
      `UPDATE bot_genui_blocks
          SET status = 'submitted', submitted_values_json = ?, approval_id = ?, updated_at = ?
        WHERE block_id = ? AND status = 'open'`,
    ).run(JSON.stringify(values), approval.approvalId, nowMs, current.blockId);
    const updated = getGenUiBlock(db, current.botId, current.blockId);
    if (!updated) throw new Error("genui block vanished after submit");
    return {
      ok: true,
      block: updated,
      approvalId: approval.approvalId,
      runId,
      payloadSha256,
      policyEpoch: approval.policyEpoch,
      expiresAt: approval.expiresAt,
      createdAt: approval.createdAt,
    } as const;
  });
}

export type GenUiConsumeResult =
  | { readonly delivered: true; readonly runId: string }
  | { readonly delivered: false; readonly reason: string };

/**
 * Called when the owner approves a form-submission approval. It re-derives the payload hash from
 * the stored values, spends the approval (single use) and appends the submission to the bot's run
 * log, where the next turn reads it. Any mismatch delivers nothing.
 */
export function consumeGenUiSubmission(
  db: DatabaseSync,
  input: { readonly approvalId: string; readonly nowMs: number },
): GenUiConsumeResult {
  ensureTable(db);
  const row = db
    .prepare("SELECT * FROM bot_genui_blocks WHERE approval_id = ?")
    .get(input.approvalId) as BlockRow | undefined;
  if (!row) return { delivered: false, reason: "not_a_genui_approval" };
  if (row.run_id === null || row.submitted_values_json === null) {
    return { delivered: false, reason: "no_run" };
  }
  const approval = db
    .prepare(
      "SELECT payload_sha256, policy_epoch, action_class FROM bot_approvals WHERE approval_id = ?",
    )
    .get(input.approvalId) as
    | { payload_sha256: string; policy_epoch: number; action_class: string }
    | undefined;
  if (!approval) return { delivered: false, reason: "approval_not_found" };
  const values = JSON.parse(row.submitted_values_json) as Record<string, string>;
  const expected = genUiSubmissionSha256({
    blockId: row.block_id,
    botId: row.bot_id,
    runId: row.run_id,
    values,
  });
  if (expected !== approval.payload_sha256) {
    return { delivered: false, reason: "payload_hash_mismatch" };
  }
  const runtime = new BotRunRuntime(db, {
    vault: { get: () => null },
    now: () => input.nowMs,
    skipSchemaInit: true,
    approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
  });
  const run = runtime.getRun(row.run_id);
  if (!run || run.botId !== row.bot_id || TERMINAL_BOT_RUN_STATES.has(run.state)) {
    return { delivered: false, reason: "run_not_active" };
  }
  const consumed = consumeApprovalRecord(db, {
    approvalId: input.approvalId,
    botId: row.bot_id,
    runId: row.run_id,
    actionClass: approval.action_class,
    payloadSha256: approval.payload_sha256,
    policyEpoch: approval.policy_epoch,
    nowMs: input.nowMs,
  });
  if (!consumed.consumed) return { delivered: false, reason: consumed.reason };
  const block = JSON.parse(row.block_json) as { title?: unknown };
  runtime.appendEvent(row.run_id, GENUI_SUBMISSION_EVENT, {
    approvalId: input.approvalId,
    blockId: row.block_id,
    title: typeof block.title === "string" ? block.title : "",
    payloadSha256: approval.payload_sha256,
    values,
  });
  return { delivered: true, runId: row.run_id };
}

const FENCE_RE = /```(?:genui|a2ui)[ \t]*\r?\n([\s\S]*?)\r?\n```/g;
const MAX_FENCED_BLOCKS = 4;
const MAX_FENCED_BYTES = 16_384;

/**
 * Pulls ```genui fenced JSON blocks out of a bot's output. Blocks that are not valid JSON or do
 * not pass the policy gate are dropped: the bot's prose still reaches the owner as text.
 */
export function extractGenUiBlocks(output: string): GenUiBlockInput[] {
  const blocks: GenUiBlockInput[] = [];
  for (const match of output.matchAll(FENCE_RE)) {
    if (blocks.length >= MAX_FENCED_BLOCKS) break;
    const body = match[1] ?? "";
    if (Buffer.byteLength(body, "utf8") > MAX_FENCED_BYTES) continue;
    try {
      blocks.push(parseGenUiBlock(JSON.parse(body)));
    } catch {
      // not a valid block: skipped on purpose, see above
    }
  }
  return blocks;
}

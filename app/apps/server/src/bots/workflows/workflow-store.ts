import { createHash } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import type {
  HandoffKind,
  HandoffState,
  WorkflowHandoffRecord,
  WorkflowRunRecord,
  WorkflowRunStatus,
  WorkflowStepExecutionRecord,
  WorkflowStepKind,
} from "@codeden/contracts/bots";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";
import { runInImmediateSavepoint } from "../watches/occurrence-outbox.js";

const WORKFLOW_TABLES = ["workflow_runs", "workflow_step_executions", "workflow_handoffs"] as const;

export function ensureWorkflowSchema(db: DatabaseSync): void {
  bootstrapBotSchemaIfMissing(db, WORKFLOW_TABLES, (database) => {
    database.exec(`
    CREATE TABLE IF NOT EXISTS workflow_runs (
      workflow_run_id TEXT PRIMARY KEY CHECK (length(trim(workflow_run_id)) > 0),
      workflow_id TEXT NOT NULL CHECK (length(trim(workflow_id)) > 0),
      definition_version INTEGER NOT NULL DEFAULT 1 CHECK (definition_version >= 1),
      definition_sha256 TEXT NOT NULL CHECK (length(definition_sha256) = 64 AND definition_sha256 NOT GLOB '*[^0-9a-f]*'),
      bot_id TEXT NOT NULL CHECK (length(trim(bot_id)) > 0),
      status TEXT NOT NULL CHECK (status IN ('PENDING','RUNNING','WAITING_HANDOFF','SUCCEEDED','FAILED','CANCELLED','NEEDS_YOU')),
      step_count INTEGER NOT NULL CHECK (step_count >= 1),
      completed_steps INTEGER NOT NULL DEFAULT 0 CHECK (completed_steps >= 0 AND completed_steps <= step_count),
      current_step_index INTEGER NOT NULL DEFAULT 0 CHECK (current_step_index >= 0),
      state_seq INTEGER NOT NULL DEFAULT 0 CHECK (state_seq >= 0),
      state_json TEXT NOT NULL CHECK (json_valid(state_json)),
      state_sha256 TEXT NOT NULL CHECK (length(state_sha256) = 64 AND state_sha256 NOT GLOB '*[^0-9a-f]*'),
      taint INTEGER NOT NULL DEFAULT 0 CHECK (taint IN (0, 1)),
      authority_ceiling INTEGER NOT NULL DEFAULT 3 CHECK (authority_ceiling BETWEEN 0 AND 3),
      policy_epoch INTEGER NOT NULL DEFAULT 1 CHECK (policy_epoch >= 1),
      created_at INTEGER NOT NULL CHECK (created_at >= 0),
      updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
      CHECK (status != 'SUCCEEDED' OR (step_count >= 1 AND completed_steps = step_count AND state_seq >= 1)),
      CHECK (taint = 0 OR authority_ceiling <= 1)
    );
    CREATE TABLE IF NOT EXISTS workflow_step_executions (
      workflow_run_id TEXT NOT NULL REFERENCES workflow_runs(workflow_run_id),
      step_index INTEGER NOT NULL CHECK (step_index >= 0),
      attempt INTEGER NOT NULL CHECK (attempt >= 1),
      kind TEXT NOT NULL CHECK (kind IN ('check','file','tabular_query','connector_read','decide_rule','code','ai','review','ask_owner','delegate_af')),
      status TEXT NOT NULL CHECK (status IN ('succeeded','failed','waiting_handoff','skipped')),
      input_sha256 TEXT NOT NULL CHECK (length(input_sha256) = 64),
      output_sha256 TEXT NOT NULL CHECK (length(output_sha256) = 64),
      output_json TEXT NOT NULL CHECK (json_valid(output_json)),
      llm_calls INTEGER NOT NULL DEFAULT 0 CHECK (llm_calls >= 0),
      started_at INTEGER NOT NULL CHECK (started_at >= 0),
      ended_at INTEGER NOT NULL CHECK (ended_at >= 0),
      PRIMARY KEY (workflow_run_id, step_index, attempt)
    );
    CREATE TABLE IF NOT EXISTS workflow_handoffs (
      handoff_id TEXT PRIMARY KEY CHECK (length(trim(handoff_id)) > 0),
      workflow_run_id TEXT NOT NULL REFERENCES workflow_runs(workflow_run_id),
      step_index INTEGER NOT NULL CHECK (step_index >= 0),
      generation INTEGER NOT NULL CHECK (generation >= 1),
      kind TEXT NOT NULL CHECK (kind IN ('ai','review','ask_owner','delegate_af')),
      token_sha256 TEXT NOT NULL CHECK (length(token_sha256) = 64 AND token_sha256 NOT GLOB '*[^0-9a-f]*'),
      goal_json TEXT NOT NULL CHECK (json_valid(goal_json)),
      deadline_at INTEGER NOT NULL CHECK (deadline_at >= 0),
      state TEXT NOT NULL CHECK (state IN ('queued','dispatched','consumed','superseded','expired')),
      escalation_card_id TEXT,
      result_json TEXT CHECK (result_json IS NULL OR json_valid(result_json)),
      created_at INTEGER NOT NULL CHECK (created_at >= 0),
      updated_at INTEGER NOT NULL CHECK (updated_at >= 0),
      UNIQUE (workflow_run_id, step_index, generation)
    );
  `);
  });
}

interface RawWorkflowRunRow {
  workflow_run_id: string;
  workflow_id: string;
  definition_version: number;
  definition_sha256: string;
  bot_id: string;
  status: WorkflowRunStatus;
  step_count: number;
  completed_steps: number;
  current_step_index: number;
  state_seq: number;
  state_json: string;
  state_sha256: string;
  taint: 0 | 1;
  authority_ceiling: number;
  policy_epoch: number;
  created_at: number;
  updated_at: number;
}

interface RawHandoffRow {
  handoff_id: string;
  workflow_run_id: string;
  step_index: number;
  generation: number;
  kind: HandoffKind;
  token_sha256: string;
  goal_json: string;
  deadline_at: number;
  state: HandoffState;
  escalation_card_id: string | null;
  result_json: string | null;
  created_at: number;
  updated_at: number;
}

function mapRunRow(row: RawWorkflowRunRow): WorkflowRunRecord {
  return {
    workflowRunId: row.workflow_run_id,
    workflowId: row.workflow_id,
    definitionVersion: row.definition_version,
    definitionSha256: row.definition_sha256,
    botId: row.bot_id,
    status: row.status,
    stepCount: row.step_count,
    completedSteps: row.completed_steps,
    currentStepIndex: row.current_step_index,
    stateSeq: row.state_seq,
    stateJson: row.state_json,
    stateSha256: row.state_sha256,
    taint: row.taint,
    authorityCeiling: row.authority_ceiling,
    policyEpoch: row.policy_epoch,
    createdAt: row.created_at,
    updatedAt: row.updated_at,
  };
}

export function mapHandoffRow(row: RawHandoffRow): WorkflowHandoffRecord {
  return {
    handoffId: row.handoff_id,
    workflowRunId: row.workflow_run_id,
    stepIndex: row.step_index,
    generation: row.generation,
    kind: row.kind,
    tokenSha256: row.token_sha256,
    goalJson: row.goal_json,
    deadlineAt: row.deadline_at,
    state: row.state,
    escalationCardId: row.escalation_card_id,
    resultJson: row.result_json,
    createdAt: row.created_at,
    updatedAt: row.updated_at,
  };
}

export function hashJsonPayload(value: unknown): {
  readonly json: string;
  readonly sha256: string;
} {
  const json = JSON.stringify(value);
  const sha256 = createHash("sha256").update(json, "utf8").digest("hex");
  return { json, sha256 };
}

export class WorkflowStore {
  readonly db: DatabaseSync;

  constructor(db: DatabaseSync) {
    this.db = db;
    ensureWorkflowSchema(db);
  }

  createRun(input: {
    readonly workflowRunId: string;
    readonly workflowId: string;
    readonly definitionVersion: number;
    readonly definitionSha256: string;
    readonly botId: string;
    readonly stepCount: number;
    readonly initialState: Record<string, unknown>;
    readonly taint: 0 | 1;
    readonly authorityCeiling: number;
    readonly policyEpoch: number;
    readonly nowMs: number;
  }): WorkflowRunRecord {
    const effectiveCeiling =
      input.taint === 1 ? Math.min(input.authorityCeiling, 1) : input.authorityCeiling;
    const { json, sha256 } = hashJsonPayload(input.initialState);
    return runInImmediateSavepoint(this.db, "wf_create", () => {
      this.db
        .prepare(
          `INSERT INTO workflow_runs (
            workflow_run_id, workflow_id, definition_version, definition_sha256, bot_id, status, step_count, completed_steps,
            current_step_index, state_seq, state_json, state_sha256, taint,
            authority_ceiling, policy_epoch, created_at, updated_at
          ) VALUES (?, ?, ?, ?, ?, 'PENDING', ?, 0, 0, 0, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          input.workflowRunId,
          input.workflowId,
          input.definitionVersion,
          input.definitionSha256,
          input.botId,
          input.stepCount,
          json,
          sha256,
          input.taint,
          effectiveCeiling,
          input.policyEpoch,
          input.nowMs,
          input.nowMs,
        );
      const created = this.getRun(input.workflowRunId);
      if (!created) {
        throw new Error("E_WORKFLOW_RUN_NOT_FOUND");
      }
      return created;
    });
  }

  getRun(workflowRunId: string): WorkflowRunRecord | null {
    const row = this.db
      .prepare(
        `SELECT workflow_run_id, workflow_id, definition_version, definition_sha256, bot_id, status, step_count, completed_steps,
                current_step_index, state_seq, state_json, state_sha256, taint,
                authority_ceiling, policy_epoch, created_at, updated_at
         FROM workflow_runs WHERE workflow_run_id = ?`,
      )
      .get(workflowRunId) as unknown as RawWorkflowRunRow | undefined;
    return row ? mapRunRow(row) : null;
  }

  updateRunProgress(input: {
    readonly workflowRunId: string;
    readonly expectedStateSeq: number;
    readonly status: WorkflowRunStatus;
    readonly completedSteps: number;
    readonly currentStepIndex: number;
    readonly state: Record<string, unknown>;
    readonly taint: 0 | 1;
    readonly authorityCeiling: number;
    readonly nowMs: number;
  }): WorkflowRunRecord {
    const { json, sha256 } = hashJsonPayload(input.state);
    return runInImmediateSavepoint(this.db, "wf_prog", () => {
      const res = this.db
        .prepare(
          `UPDATE workflow_runs
           SET status = ?,
               completed_steps = ?,
               current_step_index = ?,
               state_seq = state_seq + 1,
               state_json = ?,
               state_sha256 = ?,
               taint = MAX(taint, ?),
               authority_ceiling = CASE
                 WHEN MAX(taint, ?) = 1 THEN MIN(authority_ceiling, ?, 1)
                 ELSE MIN(authority_ceiling, ?)
               END,
               updated_at = ?
           WHERE workflow_run_id = ?
             AND state_seq = ?
             AND status NOT IN ('SUCCEEDED', 'FAILED', 'CANCELLED')`,
        )
        .run(
          input.status,
          input.completedSteps,
          input.currentStepIndex,
          json,
          sha256,
          input.taint,
          input.taint,
          input.authorityCeiling,
          input.authorityCeiling,
          input.nowMs,
          input.workflowRunId,
          input.expectedStateSeq,
        );
      if (res.changes !== 1) {
        throw new Error("E_WORKFLOW_STATE_CAS_CONFLICT");
      }
      const updated = this.getRun(input.workflowRunId);
      if (!updated) {
        throw new Error("E_WORKFLOW_RUN_NOT_FOUND");
      }
      return updated;
    });
  }

  recordStepExecution(input: {
    readonly workflowRunId: string;
    readonly stepIndex: number;
    readonly kind: WorkflowStepKind;
    readonly status: "succeeded" | "failed" | "waiting_handoff" | "skipped";
    readonly inputPayload: unknown;
    readonly outputPayload: unknown;
    readonly llmCalls: number;
    readonly startedAt: number;
    readonly endedAt: number;
  }): number {
    const inHash = hashJsonPayload(input.inputPayload);
    const outHash = hashJsonPayload(input.outputPayload);
    return runInImmediateSavepoint(this.db, "wf_step", () => {
      const prev = this.db
        .prepare(
          `SELECT COALESCE(MAX(attempt), 0) AS max_attempt
           FROM workflow_step_executions
           WHERE workflow_run_id = ? AND step_index = ?`,
        )
        .get(input.workflowRunId, input.stepIndex) as unknown as { max_attempt: number };
      const attempt = prev.max_attempt + 1;
      this.db
        .prepare(
          `INSERT INTO workflow_step_executions (
            workflow_run_id, step_index, attempt, kind, status,
            input_sha256, output_sha256, output_json, llm_calls, started_at, ended_at
          ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          input.workflowRunId,
          input.stepIndex,
          attempt,
          input.kind,
          input.status,
          inHash.sha256,
          outHash.sha256,
          outHash.json,
          input.llmCalls,
          input.startedAt,
          input.endedAt,
        );
      return attempt;
    });
  }

  getTotalLlmCalls(workflowRunId: string): number {
    const row = this.db
      .prepare(
        "SELECT COALESCE(SUM(llm_calls), 0) AS total FROM workflow_step_executions WHERE workflow_run_id = ?",
      )
      .get(workflowRunId) as unknown as { total: number };
    return row.total;
  }

  listStepExecutions(workflowRunId: string): Array<{
    stepIndex: number;
    attempt: number;
    kind: WorkflowStepKind;
    status: string;
    llmCalls: number;
  }> {
    const rows = this.db
      .prepare(
        `SELECT step_index, attempt, kind, status, llm_calls
         FROM workflow_step_executions
         WHERE workflow_run_id = ?
         ORDER BY step_index ASC, attempt ASC`,
      )
      .all(workflowRunId) as unknown as Array<{
      step_index: number;
      attempt: number;
      kind: WorkflowStepKind;
      status: string;
      llm_calls: number;
    }>;
    return rows.map((row) => ({
      stepIndex: row.step_index,
      attempt: row.attempt,
      kind: row.kind,
      status: row.status,
      llmCalls: row.llm_calls,
    }));
  }

  listStepExecutionsDetailed(workflowRunId: string): WorkflowStepExecutionRecord[] {
    const rows = this.db
      .prepare(
        `SELECT step_index, attempt, kind, status, llm_calls, output_json, started_at, ended_at
         FROM workflow_step_executions
         WHERE workflow_run_id = ?
         ORDER BY step_index ASC, attempt ASC`,
      )
      .all(workflowRunId) as unknown as Array<{
      step_index: number;
      attempt: number;
      kind: WorkflowStepKind;
      status: WorkflowStepExecutionRecord["status"];
      llm_calls: number;
      output_json: string;
      started_at: number;
      ended_at: number;
    }>;
    return rows.map((row) => ({
      stepIndex: row.step_index,
      attempt: row.attempt,
      kind: row.kind,
      status: row.status,
      llmCalls: row.llm_calls,
      outputJson: row.output_json,
      startedAt: Number(row.started_at),
      endedAt: Number(row.ended_at),
    }));
  }

  listHandoffsForRun(workflowRunId: string): WorkflowHandoffRecord[] {
    const rows = this.db
      .prepare(
        `SELECT handoff_id, workflow_run_id, step_index, generation, kind,
                token_sha256, goal_json, deadline_at, state, escalation_card_id,
                result_json, created_at, updated_at
           FROM workflow_handoffs
          WHERE workflow_run_id = ?
          ORDER BY step_index ASC, generation ASC`,
      )
      .all(workflowRunId) as unknown as RawHandoffRow[];
    return rows.map(mapHandoffRow);
  }

  cancelRun(workflowRunId: string, nowMs: number): WorkflowRunRecord | null {
    return runInImmediateSavepoint(this.db, "wf_cancel", () => {
      const existing = this.getRun(workflowRunId);
      if (!existing) return null;
      if (
        existing.status === "SUCCEEDED" ||
        existing.status === "FAILED" ||
        existing.status === "CANCELLED"
      ) {
        return existing;
      }
      this.db
        .prepare(
          `UPDATE workflow_handoffs
              SET state = 'superseded', updated_at = ?
            WHERE workflow_run_id = ? AND state IN ('queued', 'dispatched')`,
        )
        .run(nowMs, workflowRunId);
      this.db
        .prepare(
          `UPDATE workflow_runs
              SET status = 'CANCELLED', updated_at = ?
            WHERE workflow_run_id = ?
              AND status NOT IN ('SUCCEEDED', 'FAILED', 'CANCELLED')`,
        )
        .run(nowMs, workflowRunId);
      return this.getRun(workflowRunId);
    });
  }
}

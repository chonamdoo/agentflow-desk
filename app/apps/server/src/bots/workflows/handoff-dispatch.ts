import { createHash, randomBytes, randomUUID, timingSafeEqual } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import type {
  HandoffKind,
  WorkflowHandoffRecord,
} from "../../../../../packages/contracts/src/p45-workflows.js";
import { runInImmediateSavepoint } from "../watches/occurrence-outbox.js";
import { ensureWorkflowSchema, mapHandoffRow } from "./workflow-store.js";

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

function timingSafeHexEqual(aHex: string, bHex: string): boolean {
  if (aHex.length !== bHex.length || aHex.length % 2 !== 0) {
    return false;
  }
  const aBuf = Buffer.from(aHex, "hex");
  const bBuf = Buffer.from(bHex, "hex");
  if (aBuf.length !== bBuf.length) {
    return false;
  }
  return timingSafeEqual(aBuf, bBuf);
}

export interface IssuedHandoff {
  readonly record: WorkflowHandoffRecord;
  readonly rawToken: string;
}

export type ConsumeHandoffResult =
  | { readonly ok: true; readonly record: WorkflowHandoffRecord }
  | {
      readonly ok: false;
      readonly reason: "invalid_credentials" | "expired" | "invalid_state";
      readonly escalationCardId?: string | null;
    };

export interface HandoffEscalationEvent {
  readonly cardId: string;
  readonly handoffId: string;
  readonly workflowRunId: string;
  readonly stepIndex: number;
  readonly generation: number;
  readonly kind: HandoffKind;
  readonly deadlineAt: number;
  readonly nowMs: number;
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
  state: "queued" | "dispatched" | "consumed" | "superseded" | "expired";
  escalation_card_id: string | null;
  result_json: string | null;
  created_at: number;
  updated_at: number;
}

const ZERO_SHA256 = "0".repeat(64);

function buildDeterministicEscalationCardId(handoffId: string, generation: number): string {
  const digest = sha256Hex(`${handoffId}:${generation}:expired`);
  return `hoff_esc_${digest.slice(0, 20)}`;
}

export class HandoffDispatch {
  private readonly db: DatabaseSync;

  constructor(db: DatabaseSync) {
    this.db = db;
    ensureWorkflowSchema(db);
  }

  issueHandoff(input: {
    readonly workflowRunId: string;
    readonly stepIndex: number;
    readonly kind: HandoffKind;
    readonly goal: Record<string, unknown>;
    readonly deadlineAt: number;
    readonly nowMs: number;
    readonly dispatchImmediately?: boolean;
  }): IssuedHandoff {
    const rawToken = `af_hoff_${randomBytes(24).toString("hex")}`;
    const tokenSha256 = sha256Hex(rawToken);
    const goalJson = JSON.stringify(input.goal);
    const initialState = input.dispatchImmediately ? "dispatched" : "queued";

    const record = runInImmediateSavepoint(this.db, "hoff_issue", () => {
      this.db
        .prepare(
          `UPDATE workflow_handoffs
           SET state = 'superseded', updated_at = ?
           WHERE workflow_run_id = ? AND step_index = ? AND state IN ('queued','dispatched')`,
        )
        .run(input.nowMs, input.workflowRunId, input.stepIndex);

      const maxRow = this.db
        .prepare(
          `SELECT COALESCE(MAX(generation), 0) AS max_gen
           FROM workflow_handoffs
           WHERE workflow_run_id = ? AND step_index = ?`,
        )
        .get(input.workflowRunId, input.stepIndex) as unknown as { max_gen: number };

      const generation = maxRow.max_gen + 1;
      const handoffId = `hoff_${randomUUID()}`;

      this.db
        .prepare(
          `INSERT INTO workflow_handoffs (
            handoff_id, workflow_run_id, step_index, generation, kind,
            token_sha256, goal_json, deadline_at, state, escalation_card_id,
            result_json, created_at, updated_at
          ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, NULL, ?, ?)`,
        )
        .run(
          handoffId,
          input.workflowRunId,
          input.stepIndex,
          generation,
          input.kind,
          tokenSha256,
          goalJson,
          input.deadlineAt,
          initialState,
          input.nowMs,
          input.nowMs,
        );

      const inserted = this.getHandoff(handoffId);
      if (!inserted) {
        throw new Error("E_HANDOFF_INSERT_FAILED");
      }
      return inserted;
    });

    return { record, rawToken };
  }

  dispatchHandoff(handoffId: string, generation: number, nowMs: number): boolean {
    return runInImmediateSavepoint(this.db, "hoff_disp", () => {
      const res = this.db
        .prepare(
          `UPDATE workflow_handoffs
           SET state = 'dispatched', updated_at = ?
           WHERE handoff_id = ? AND generation = ? AND state = 'queued' AND deadline_at > ?`,
        )
        .run(nowMs, handoffId, generation, nowMs);
      return res.changes === 1;
    });
  }

  consumeHandoff(input: {
    readonly handoffId: string;
    readonly generation: number;
    readonly rawToken: string;
    readonly result: unknown;
    readonly nowMs: number;
    readonly expectedWorkflowRunId?: string;
    readonly expectedStepIndex?: number;
    readonly onEscalationCard?: (event: HandoffEscalationEvent) => void;
  }): ConsumeHandoffResult {
    const providedSha256 = sha256Hex(input.rawToken);
    const resultJson = JSON.stringify(input.result ?? null);

    let pendingEscalation: HandoffEscalationEvent | null = null;

    const outcome = runInImmediateSavepoint<ConsumeHandoffResult>(this.db, "hoff_cons", () => {
      const existing = this.getHandoff(input.handoffId);
      const tokenMatches = timingSafeHexEqual(providedSha256, existing?.tokenSha256 ?? ZERO_SHA256);
      if (!existing || existing.generation !== input.generation || !tokenMatches) {
        return { ok: false, reason: "invalid_credentials" };
      }
      if (
        (input.expectedWorkflowRunId !== undefined &&
          existing.workflowRunId !== input.expectedWorkflowRunId) ||
        (input.expectedStepIndex !== undefined && existing.stepIndex !== input.expectedStepIndex)
      ) {
        return { ok: false, reason: "invalid_credentials" };
      }
      if (existing.state !== "dispatched") {
        return { ok: false, reason: "invalid_state" };
      }
      if (input.nowMs > existing.deadlineAt) {
        const cardId =
          existing.escalationCardId ??
          buildDeterministicEscalationCardId(existing.handoffId, existing.generation);
        const needNotify = existing.escalationCardId === null;
        this.db
          .prepare(
            `UPDATE workflow_handoffs
             SET state = 'expired', escalation_card_id = ?, updated_at = ?
             WHERE handoff_id = ? AND generation = ? AND state = 'dispatched'`,
          )
          .run(cardId, input.nowMs, input.handoffId, input.generation);
        if (needNotify) {
          pendingEscalation = {
            cardId,
            handoffId: existing.handoffId,
            workflowRunId: existing.workflowRunId,
            stepIndex: existing.stepIndex,
            generation: existing.generation,
            kind: existing.kind,
            deadlineAt: existing.deadlineAt,
            nowMs: input.nowMs,
          };
        }
        return { ok: false, reason: "expired", escalationCardId: cardId };
      }

      const res = this.db
        .prepare(
          `UPDATE workflow_handoffs
           SET state = 'consumed', result_json = ?, updated_at = ?
           WHERE handoff_id = ? AND generation = ? AND state = 'dispatched'`,
        )
        .run(resultJson, input.nowMs, input.handoffId, input.generation);

      if (res.changes !== 1) {
        return { ok: false, reason: "invalid_state" };
      }
      const updated = this.getHandoff(input.handoffId);
      if (!updated) {
        return { ok: false, reason: "invalid_credentials" };
      }
      return { ok: true, record: updated };
    });

    if (pendingEscalation && input.onEscalationCard) {
      input.onEscalationCard(pendingEscalation);
    }
    return outcome;
  }

  sweepExpiredHandoffs(
    nowMs: number,
    onEscalationCard: (event: HandoffEscalationEvent) => void,
  ): Array<{ readonly handoffId: string; readonly escalationCardId: string }> {
    const eventsToNotify: HandoffEscalationEvent[] = [];

    const escalated = runInImmediateSavepoint(this.db, "hoff_sweep", () => {
      const dueRows = this.db
        .prepare(
          `SELECT handoff_id, workflow_run_id, step_index, generation, kind,
                  token_sha256, goal_json, deadline_at, state, escalation_card_id,
                  result_json, created_at, updated_at
           FROM workflow_handoffs
           WHERE state IN ('queued','dispatched') AND deadline_at <= ?
           ORDER BY deadline_at ASC, handoff_id ASC`,
        )
        .all(nowMs) as unknown as RawHandoffRow[];

      const list: Array<{ readonly handoffId: string; readonly escalationCardId: string }> = [];
      for (const row of dueRows) {
        const cardId =
          row.escalation_card_id ??
          buildDeterministicEscalationCardId(row.handoff_id, row.generation);
        const newlyCreated = row.escalation_card_id === null;
        const res = this.db
          .prepare(
            `UPDATE workflow_handoffs
             SET state = 'expired', escalation_card_id = ?, updated_at = ?
             WHERE handoff_id = ? AND generation = ? AND state IN ('queued','dispatched')`,
          )
          .run(cardId, nowMs, row.handoff_id, row.generation);
        if (res.changes === 1) {
          this.db
            .prepare(
              `UPDATE workflow_runs
               SET status = 'NEEDS_YOU', state_seq = state_seq + 1, updated_at = ?
               WHERE workflow_run_id = ? AND status = 'WAITING_HANDOFF' AND current_step_index = ?`,
            )
            .run(nowMs, row.workflow_run_id, row.step_index);
          list.push({ handoffId: row.handoff_id, escalationCardId: cardId });
          if (newlyCreated) {
            eventsToNotify.push({
              cardId,
              handoffId: row.handoff_id,
              workflowRunId: row.workflow_run_id,
              stepIndex: row.step_index,
              generation: row.generation,
              kind: row.kind,
              deadlineAt: row.deadline_at,
              nowMs,
            });
          }
        }
      }
      return list;
    });

    for (const ev of eventsToNotify) {
      onEscalationCard(ev);
    }
    return escalated;
  }

  getHandoff(handoffId: string): WorkflowHandoffRecord | null {
    const row = this.db
      .prepare(
        `SELECT handoff_id, workflow_run_id, step_index, generation, kind,
                token_sha256, goal_json, deadline_at, state, escalation_card_id,
                result_json, created_at, updated_at
         FROM workflow_handoffs WHERE handoff_id = ?`,
      )
      .get(handoffId) as unknown as RawHandoffRow | undefined;
    return row ? mapHandoffRow(row) : null;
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
}

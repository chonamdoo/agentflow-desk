import { randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import type { McpTaskRecord, McpTaskStatus } from "@codeden/contracts";
import { consumeApprovalRecord, createApprovalRequestRecord } from "../core/bot-approvals-store";
import { isEstopFlagActive } from "../core/bot-validation";
import type { NormalizedMcpTask, OutboundMcpClient } from "../mcp-client";
import { MemoryArtifactVault } from "../receipts/receipt-validators";
import { BotRunRuntime, runInSavepointTx, TERMINAL_BOT_RUN_STATES } from "../runtime/run-fsm";
import {
  canonicalJsonSha256,
  computeEffectivePollIntervalMs,
  isTerminalTaskStatus,
  McpTasksStore,
} from "./store";

export interface McpTasksRuntimeOptions {
  readonly db: DatabaseSync;
  readonly mcpClient: OutboundMcpClient;
  readonly localPollIntervalMs?: number;
  readonly skipSchemaInit?: boolean;
  readonly isShimAvailable?: (shimId: string) => boolean;
  readonly now?: () => number;
}

export interface StartMcpTaskInput {
  readonly serverId: string;
  readonly botId: string;
  readonly runId: string;
  readonly stepId: string;
  readonly toolName: string;
  readonly routeMode: "native" | "shim";
  readonly shimId?: string | null;
  readonly task: NormalizedMcpTask;
}

export interface PollDueMcpTasksResult {
  readonly polled: number;
  readonly completed: number;
  readonly inputRequired: number;
  readonly failed: number;
  readonly stopped: number;
  readonly capabilityUnavailable: number;
  readonly reconciled: number;
}

export interface SubmitTaskApprovalInput {
  readonly serverId: string;
  readonly taskId: string;
  readonly approvalId: string;
  readonly botId: string;
  readonly runId: string;
  readonly policyEpoch: number;
  readonly inputResponses: Readonly<Record<string, unknown>>;
  readonly actionClass?: "write_external" | "bot_contact";
  readonly simulateCrashBeforeAck?: boolean;
  readonly simulateCrashBeforeSend?: boolean;
}

export type SubmitTaskApprovalResult =
  | {
      readonly ok: true;
      readonly sendIntentId: string;
      readonly task: McpTaskRecord;
    }
  | {
      readonly ok: false;
      readonly code: string;
      readonly sendIntentId?: string;
    };

export interface HandleMcpTasksEstopResult {
  readonly cancelAttempted: number;
  readonly cancelSucceeded: number;
  readonly stoppedTasks: number;
  readonly afAbortCalls: 0;
}

export interface ReconcileRestoreMcpTasksResult {
  readonly updatedTasks: number;
  readonly needsYouRuns: number;
  readonly voidedApprovals: number;
}

const DEFAULT_ESTOP_CANCEL_TIMEOUT_MS = 2_000;
const APPROVAL_CARD_TTL_SEC = 300;

function hasTable(db: DatabaseSync, tableName: string): boolean {
  return Boolean(
    db
      .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?")
      .get(tableName),
  );
}

function getRunState(db: DatabaseSync, runId: string): string | null {
  const row = db.prepare("SELECT state FROM bot_runs WHERE run_id = ?").get(runId) as
    | { state?: string }
    | undefined;
  return typeof row?.state === "string" ? row.state : null;
}

function createBotRunRuntime(db: DatabaseSync, nowFn: () => number): BotRunRuntime {
  return new BotRunRuntime(db, {
    vault: new MemoryArtifactVault(),
    now: nowFn,
    skipSchemaInit: true,
    approvalConsumer: {
      consume(req) {
        const res = consumeApprovalRecord(db, {
          approvalId: req.approvalId,
          botId: req.botId,
          runId: req.runId,
          actionClass: req.actionClass,
          payloadSha256: req.payloadSha256,
          policyEpoch: req.policyEpoch,
          nowMs: req.nowMs,
        });
        return res.consumed ? { consumed: true } : { consumed: false, reason: res.reason };
      },
    },
  });
}

function transitionRunNeedsYouInTx(
  db: DatabaseSync,
  runId: string,
  reasonCode: string,
  metadata: Record<string, unknown>,
  nowFn: () => number,
): boolean {
  const state = getRunState(db, runId);
  if (!state || TERMINAL_BOT_RUN_STATES.has(state as never) || state === "NEEDS_YOU") {
    return false;
  }
  const runtime = createBotRunRuntime(db, nowFn);
  runtime.transitionRun(runId, "NEEDS_YOU", { reasonCode, metadata });
  runtime.appendEvent(runId, "run.outcome", {
    state: "NEEDS_YOU",
    reasonCode,
    ...metadata,
  });
  return true;
}

function transitionRunEstoppedInTx(
  db: DatabaseSync,
  runId: string,
  reasonCode: string,
  nowFn: () => number,
): boolean {
  const state = getRunState(db, runId);
  if (!state || TERMINAL_BOT_RUN_STATES.has(state as never)) {
    return false;
  }
  const runtime = createBotRunRuntime(db, nowFn);
  runtime.transitionRun(runId, "ESTOPPED", { reasonCode });
  runtime.appendEvent(runId, "run.outcome", {
    state: "ESTOPPED",
    reasonCode,
  });
  return true;
}

function createInputRequiredCardInTx(opts: {
  readonly db: DatabaseSync;
  readonly botId: string;
  readonly runId: string;
  readonly serverId: string;
  readonly taskId: string;
  readonly inputRequests: readonly Readonly<Record<string, unknown>>[] | undefined;
  readonly nowMs: number;
}): string {
  const approvalId = `apr_${randomUUID().replaceAll("-", "")}`;
  const payloadSha256 = canonicalJsonSha256({
    serverId: opts.serverId,
    taskId: opts.taskId,
    inputRequests: opts.inputRequests ?? [],
  });
  createApprovalRequestRecord(
    opts.db,
    {
      approvalId,
      botId: opts.botId,
      runId: opts.runId,
      actionId: `mcp_task:${opts.serverId}:${opts.taskId}`,
      actionClass: "write_external",
      reversible: false,
      tainted: true,
      payloadSha256,
      ttlSec: APPROVAL_CARD_TTL_SEC,
    },
    opts.nowMs,
  );
  return approvalId;
}

async function runWithBoundedTimeout<T>(
  promise: Promise<T>,
  timeoutMs: number,
  onTimeout: () => void,
): Promise<{ readonly timedOut: true } | { readonly timedOut: false; readonly value: T }> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      promise.then((value) => ({ timedOut: false as const, value })),
      new Promise<{ readonly timedOut: true }>((resolve) => {
        timer = setTimeout(() => {
          onTimeout();
          resolve({ timedOut: true });
        }, timeoutMs);
        timer.unref?.();
      }),
    ]);
  } finally {
    if (timer !== undefined) {
      clearTimeout(timer);
    }
  }
}

export class McpTasksRuntime {
  readonly store: McpTasksStore;
  private readonly db: DatabaseSync;
  private readonly mcpClient: OutboundMcpClient;
  private readonly localPollIntervalMs: number;
  private readonly isShimAvailable?: (shimId: string) => boolean;
  private readonly now: () => number;

  constructor(opts: McpTasksRuntimeOptions) {
    this.db = opts.db;
    this.mcpClient = opts.mcpClient;
    this.localPollIntervalMs = Math.max(250, opts.localPollIntervalMs ?? 250);
    this.isShimAvailable = opts.isShimAvailable;
    this.now = opts.now ?? Date.now;
    this.store = new McpTasksStore(opts.db, { skipSchemaInit: opts.skipSchemaInit });
  }

  async startTaskFromToolResult(input: StartMcpTaskInput): Promise<McpTaskRecord> {
    const nowMs = this.now();
    const effectivePollIntervalMs = computeEffectivePollIntervalMs(
      input.task.pollIntervalMs,
      this.localPollIntervalMs,
    );
    const expiresAt = input.task.ttlMs !== null ? nowMs + input.task.ttlMs : null;
    const inputRequestsJson =
      input.task.inputRequests !== undefined ? JSON.stringify(input.task.inputRequests) : null;
    const estoppedAtArrival =
      isEstopFlagActive(this.db) || getRunState(this.db, input.runId) === "ESTOPPED";

    const committed = runInSavepointTx(this.db, () => {
      let needsYouCardId: string | null = null;
      const initialStatus: McpTaskStatus = input.task.status;
      if (!estoppedAtArrival && initialStatus === "input_required") {
        needsYouCardId = createInputRequiredCardInTx({
          db: this.db,
          botId: input.botId,
          runId: input.runId,
          serverId: input.serverId,
          taskId: input.task.taskId,
          inputRequests: input.task.inputRequests,
          nowMs,
        });
        transitionRunNeedsYouInTx(
          this.db,
          input.runId,
          "mcp_task_input_required",
          {
            serverId: input.serverId,
            taskId: input.task.taskId,
            taint: 1,
            needsYouCardId,
          },
          this.now,
        );
      }

      const terminalAt = isTerminalTaskStatus(initialStatus) ? nowMs : null;
      const resultSha256 =
        input.task.content !== undefined ? canonicalJsonSha256(input.task.content) : null;
      return this.store.insertTaskInTx({
        serverId: input.serverId,
        taskId: input.task.taskId,
        botId: input.botId,
        runId: input.runId,
        stepId: input.stepId,
        toolName: input.toolName,
        routeMode: input.routeMode,
        shimId: input.shimId ?? null,
        protocolVersion: input.task.protocolVersion,
        status: initialStatus,
        statusMessage: input.task.statusMessage,
        ttlMs: input.task.ttlMs,
        remotePollIntervalMs: input.task.pollIntervalMs ?? null,
        effectivePollIntervalMs,
        nextPollAt: nowMs + effectivePollIntervalMs,
        expiresAt,
        inputRequestsJson,
        needsYouCardId,
        sendIntentId: null,
        sendIntentState: null,
        sendIntentPayloadSha256: null,
        stopRequestedAt: estoppedAtArrival ? nowMs : null,
        resultSha256,
        resultIsError: input.task.isError === true,
        errorJson: null,
        createdAt: nowMs,
        updatedAt: nowMs,
        terminalAt,
      });
    });

    if (estoppedAtArrival && committed.terminalAt === null) {
      await this.cancelSingleTaskBounded(committed, DEFAULT_ESTOP_CANCEL_TIMEOUT_MS);
      return this.store.getTask(committed.serverId, committed.taskId) ?? committed;
    }

    return committed;
  }

  async pollDueTasks(
    opts: {
      readonly maxBatch?: number;
      readonly isShimAvailable?: (shimId: string) => boolean;
    } = {},
  ): Promise<PollDueMcpTasksResult> {
    if (hasTable(this.db, "desk_flags") && isEstopFlagActive(this.db)) {
      return {
        polled: 0,
        completed: 0,
        inputRequired: 0,
        failed: 0,
        stopped: 0,
        capabilityUnavailable: 0,
        reconciled: 0,
      };
    }

    const nowMs = this.now();
    const shimCheck = opts.isShimAvailable ?? this.isShimAvailable;
    const due = this.store.listDueTasks(nowMs, Math.min(25, opts.maxBatch ?? 25));

    let polled = 0;
    let completed = 0;
    let inputRequired = 0;
    let failed = 0;
    let stopped = 0;
    let capabilityUnavailable = 0;
    let reconciled = 0;

    for (const task of due) {
      if (hasTable(this.db, "desk_flags") && isEstopFlagActive(this.db)) {
        break;
      }

      if (task.routeMode === "shim" && task.shimId && shimCheck && !shimCheck(task.shimId)) {
        const closed = runInSavepointTx(this.db, () => {
          transitionRunNeedsYouInTx(
            this.db,
            task.runId,
            "capability_unavailable",
            { capability: "io.modelcontextprotocol/tasks", shimId: task.shimId },
            this.now,
          );
          return this.store.applyPollUpdateIfNonTerminal({
            serverId: task.serverId,
            taskId: task.taskId,
            status: "failed",
            statusMessage: "capability_unavailable",
            remotePollIntervalMs: task.remotePollIntervalMs,
            effectivePollIntervalMs: task.effectivePollIntervalMs,
            nextPollAt: task.nextPollAt,
            inputRequestsJson: task.inputRequestsJson,
            needsYouCardId: task.needsYouCardId,
            sendIntentState: task.sendIntentState,
            resultSha256: null,
            resultIsError: true,
            errorJson: JSON.stringify({ code: "capability_unavailable", shimId: task.shimId }),
            nowMs: this.now(),
          });
        });
        if (closed) {
          capabilityUnavailable += 1;
          failed += 1;
        }
        continue;
      }

      const runStateBeforePoll = getRunState(this.db, task.runId);
      if (runStateBeforePoll === "ESTOPPED" || task.stopRequestedAt !== null) {
        await this.cancelSingleTaskBounded(task, DEFAULT_ESTOP_CANCEL_TIMEOUT_MS);
        stopped += 1;
        continue;
      }

      polled += 1;
      let remote: NormalizedMcpTask;
      try {
        remote = await this.mcpClient.tasksGet({
          serverId: task.serverId,
          taskId: task.taskId,
          mcpName: task.toolName,
        });
        if (remote.protocolVersion === "2025-11-25" && remote.status === "completed") {
          remote = await this.mcpClient.tasksResult({
            serverId: task.serverId,
            taskId: task.taskId,
            mcpName: task.toolName,
          });
        }
      } catch (err) {
        const currentNow = this.now();
        if (task.expiresAt !== null && task.expiresAt <= currentNow) {
          const markedFailed = runInSavepointTx(this.db, () =>
            this.store.applyPollUpdateIfNonTerminal({
              serverId: task.serverId,
              taskId: task.taskId,
              status: "failed",
              statusMessage: "task_expired_unreachable",
              remotePollIntervalMs: task.remotePollIntervalMs,
              effectivePollIntervalMs: task.effectivePollIntervalMs,
              nextPollAt: task.nextPollAt,
              inputRequestsJson: task.inputRequestsJson,
              needsYouCardId: task.needsYouCardId,
              sendIntentState: task.sendIntentState,
              resultSha256: null,
              resultIsError: true,
              errorJson: JSON.stringify({
                code: "task_expired_unreachable",
                detail: err instanceof Error ? err.name : "poll_error",
              }),
              nowMs: currentNow,
            }),
          );
          if (markedFailed) failed += 1;
        } else {
          this.store.bumpNextPollIfNonTerminal(
            task.serverId,
            task.taskId,
            currentNow + task.effectivePollIntervalMs,
            currentNow,
          );
        }
        continue;
      }

      const applyNow = this.now();
      const effectivePollIntervalMs = computeEffectivePollIntervalMs(
        remote.pollIntervalMs ?? task.remotePollIntervalMs,
        this.localPollIntervalMs,
      );

      const outcome = runInSavepointTx(this.db, () => {
        const latest = this.store.getTask(task.serverId, task.taskId);
        if (!latest || latest.terminalAt !== null) {
          return "ignored_terminal" as const;
        }
        const latestRunState = getRunState(this.db, latest.runId);
        if (
          latestRunState === "ESTOPPED" ||
          latest.stopRequestedAt !== null ||
          (hasTable(this.db, "desk_flags") && isEstopFlagActive(this.db))
        ) {
          this.store.markStoppedIfNonTerminal(latest.serverId, latest.taskId, applyNow);
          return "stopped" as const;
        }

        let nextSendIntentState = latest.sendIntentState;
        let nextNeedsYouCardId = latest.needsYouCardId;
        const wasReconcileRequired = latest.sendIntentState === "reconcile_required";

        if (wasReconcileRequired) {
          if (remote.status === "input_required") {
            nextSendIntentState = null;
          } else {
            nextSendIntentState = "acked";
          }
        }

        let nextInputRequestsJson = latest.inputRequestsJson;
        if (remote.inputRequests !== undefined) {
          nextInputRequestsJson = JSON.stringify(remote.inputRequests);
        }

        if (remote.status === "input_required") {
          if (!nextNeedsYouCardId || wasReconcileRequired) {
            nextNeedsYouCardId = createInputRequiredCardInTx({
              db: this.db,
              botId: latest.botId,
              runId: latest.runId,
              serverId: latest.serverId,
              taskId: latest.taskId,
              inputRequests: remote.inputRequests,
              nowMs: applyNow,
            });
          }
          transitionRunNeedsYouInTx(
            this.db,
            latest.runId,
            wasReconcileRequired ? "reconcile_input_required" : "mcp_task_input_required",
            {
              serverId: latest.serverId,
              taskId: latest.taskId,
              taint: 1,
              needsYouCardId: nextNeedsYouCardId,
            },
            this.now,
          );
        }

        const resultSha256 =
          remote.status === "completed"
            ? canonicalJsonSha256(
                remote.content ?? { status: remote.status, isError: remote.isError === true },
              )
            : latest.resultSha256;

        const applied = this.store.applyPollUpdateIfNonTerminal({
          serverId: latest.serverId,
          taskId: latest.taskId,
          status: remote.status,
          statusMessage: remote.statusMessage,
          remotePollIntervalMs: remote.pollIntervalMs ?? latest.remotePollIntervalMs,
          effectivePollIntervalMs,
          nextPollAt: applyNow + effectivePollIntervalMs,
          inputRequestsJson: nextInputRequestsJson,
          needsYouCardId: nextNeedsYouCardId,
          sendIntentState: nextSendIntentState,
          resultSha256,
          resultIsError: remote.isError === true,
          errorJson:
            remote.status === "failed"
              ? JSON.stringify({
                  code: "remote_task_failed",
                  message: remote.statusMessage ?? "failed",
                })
              : latest.errorJson,
          nowMs: applyNow,
        });

        if (!applied) return "ignored_terminal" as const;
        if (wasReconcileRequired) {
          reconciled += 1;
        }
        return remote.status;
      });

      if (outcome === "completed") completed += 1;
      else if (outcome === "input_required") inputRequired += 1;
      else if (outcome === "failed") failed += 1;
      else if (outcome === "stopped") stopped += 1;
    }

    return {
      polled,
      completed,
      inputRequired,
      failed,
      stopped,
      capabilityUnavailable,
      reconciled,
    };
  }

  async submitTaskApprovalResponse(
    input: SubmitTaskApprovalInput,
  ): Promise<SubmitTaskApprovalResult> {
    if (hasTable(this.db, "desk_flags") && isEstopFlagActive(this.db)) {
      return { ok: false, code: "estop_active" };
    }

    const nowMs = this.now();
    const sendIntentId = `intent_${randomUUID().replaceAll("-", "")}`;
    const payloadSha256 = canonicalJsonSha256({
      serverId: input.serverId,
      taskId: input.taskId,
      inputResponses: input.inputResponses,
    });

    const txStep = runInSavepointTx(this.db, () => {
      const task = this.store.getTask(input.serverId, input.taskId);
      if (!task) {
        return { ok: false as const, code: "task_not_found" };
      }
      if (task.terminalAt !== null) {
        return { ok: false as const, code: "task_already_terminal" };
      }
      if (task.stopRequestedAt !== null || getRunState(this.db, task.runId) === "ESTOPPED") {
        return { ok: false as const, code: "estop_active" };
      }
      if (task.status !== "input_required") {
        return { ok: false as const, code: "task_not_input_required" };
      }
      if (task.sendIntentState === "pending" || task.sendIntentState === "sent") {
        return { ok: false as const, code: "send_intent_in_flight" };
      }

      const approvalPayloadRow = this.db
        .prepare("SELECT payload_sha256, action_class FROM bot_approvals WHERE approval_id = ?")
        .get(input.approvalId) as { payload_sha256?: string; action_class?: string } | undefined;
      if (!approvalPayloadRow?.payload_sha256) {
        return { ok: false as const, code: "not_consumable" };
      }

      const consumed = consumeApprovalRecord(this.db, {
        approvalId: input.approvalId,
        botId: input.botId,
        runId: input.runId,
        actionClass: input.actionClass ?? approvalPayloadRow.action_class ?? "write_external",
        payloadSha256: approvalPayloadRow.payload_sha256,
        policyEpoch: input.policyEpoch,
        nowMs,
      });
      if (!consumed.consumed) {
        return { ok: false as const, code: consumed.reason };
      }

      const upd = this.db
        .prepare(
          `UPDATE bot_mcp_tasks
           SET send_intent_id = ?,
               send_intent_state = 'pending',
               send_intent_payload_sha256 = ?,
               updated_at = ?
           WHERE server_id = ?
             AND task_id = ?
             AND terminal_at IS NULL
             AND status = 'input_required'
             AND (send_intent_state IS NULL OR send_intent_state = 'reconcile_required')`,
        )
        .run(sendIntentId, payloadSha256, nowMs, input.serverId, input.taskId);

      if (Number(upd.changes) !== 1) {
        throw new Error("task_send_intent_cas_failed");
      }

      return { ok: true as const, task };
    });

    if (!txStep.ok) {
      return txStep;
    }

    if (input.simulateCrashBeforeSend) {
      this.store.transitionSendIntentState({
        serverId: input.serverId,
        taskId: input.taskId,
        sendIntentId,
        fromStates: ["pending"],
        toState: "reconcile_required",
        nowMs: this.now(),
      });
      return { ok: false, code: "reconcile_required", sendIntentId };
    }

    this.store.transitionSendIntentState({
      serverId: input.serverId,
      taskId: input.taskId,
      sendIntentId,
      fromStates: ["pending"],
      toState: "sent",
      nowMs: this.now(),
    });

    try {
      if (input.simulateCrashBeforeAck) {
        await this.mcpClient.tasksUpdate({
          serverId: input.serverId,
          taskId: input.taskId,
          inputResponses: input.inputResponses,
          mcpName: txStep.task.toolName,
        });
        throw new Error("simulated_crash_before_ack");
      }

      await this.mcpClient.tasksUpdate({
        serverId: input.serverId,
        taskId: input.taskId,
        inputResponses: input.inputResponses,
        mcpName: txStep.task.toolName,
      });
    } catch {
      this.store.transitionSendIntentState({
        serverId: input.serverId,
        taskId: input.taskId,
        sendIntentId,
        fromStates: ["pending", "sent"],
        toState: "reconcile_required",
        nowMs: this.now(),
      });
      return { ok: false, code: "reconcile_required", sendIntentId };
    }

    const ackNow = this.now();
    this.store.transitionSendIntentState({
      serverId: input.serverId,
      taskId: input.taskId,
      sendIntentId,
      fromStates: ["sent"],
      toState: "acked",
      nowMs: ackNow,
    });

    try {
      const remote = await this.mcpClient.tasksGet({
        serverId: input.serverId,
        taskId: input.taskId,
        mcpName: txStep.task.toolName,
      });
      const reconcileNow = this.now();
      runInSavepointTx(this.db, () => {
        const latest = this.store.getTask(input.serverId, input.taskId);
        if (!latest || latest.terminalAt !== null) return;
        if (
          latest.stopRequestedAt !== null ||
          getRunState(this.db, latest.runId) === "ESTOPPED" ||
          (hasTable(this.db, "desk_flags") && isEstopFlagActive(this.db))
        ) {
          this.store.markStoppedIfNonTerminal(latest.serverId, latest.taskId, reconcileNow);
          return;
        }
        const effectivePollIntervalMs = computeEffectivePollIntervalMs(
          remote.pollIntervalMs ?? latest.remotePollIntervalMs,
          this.localPollIntervalMs,
        );
        const resultSha256 =
          remote.status === "completed"
            ? canonicalJsonSha256(
                remote.content ?? { status: remote.status, isError: remote.isError === true },
              )
            : latest.resultSha256;
        this.store.applyPollUpdateIfNonTerminal({
          serverId: latest.serverId,
          taskId: latest.taskId,
          status: remote.status,
          statusMessage: remote.statusMessage,
          remotePollIntervalMs: remote.pollIntervalMs ?? latest.remotePollIntervalMs,
          effectivePollIntervalMs,
          nextPollAt: reconcileNow + effectivePollIntervalMs,
          inputRequestsJson:
            remote.inputRequests !== undefined
              ? JSON.stringify(remote.inputRequests)
              : latest.inputRequestsJson,
          needsYouCardId: latest.needsYouCardId,
          sendIntentState: "acked",
          resultSha256,
          resultIsError: remote.isError === true,
          errorJson:
            remote.status === "failed"
              ? JSON.stringify({
                  code: "remote_task_failed",
                  message: remote.statusMessage ?? "failed",
                })
              : latest.errorJson,
          nowMs: reconcileNow,
        });
      });
    } catch {
      this.store.bumpNextPollIfNonTerminal(input.serverId, input.taskId, ackNow, ackNow);
    }

    const updated = this.store.getTask(input.serverId, input.taskId);
    if (!updated) {
      return { ok: false, code: "task_not_found", sendIntentId };
    }
    return { ok: true, sendIntentId, task: updated };
  }

  private async cancelSingleTaskBounded(
    task: McpTaskRecord,
    perTaskTimeoutMs: number,
  ): Promise<boolean> {
    const controller = new AbortController();
    let succeeded = false;
    try {
      const race = await runWithBoundedTimeout(
        this.mcpClient.tasksCancel({
          serverId: task.serverId,
          taskId: task.taskId,
          mcpName: task.toolName,
          signal: controller.signal,
        }),
        perTaskTimeoutMs,
        () => controller.abort(),
      );
      succeeded = !race.timedOut;
    } catch {
      succeeded = false;
    }
    const stopNow = this.now();
    runInSavepointTx(this.db, () => {
      this.store.markStoppedIfNonTerminal(task.serverId, task.taskId, stopNow);
      transitionRunEstoppedInTx(this.db, task.runId, "E_ESTOP", this.now);
    });
    return succeeded;
  }

  async handleEstop(
    opts: { readonly perTaskTimeoutMs?: number } = {},
  ): Promise<HandleMcpTasksEstopResult> {
    const perTaskTimeoutMs = Math.max(50, opts.perTaskTimeoutMs ?? DEFAULT_ESTOP_CANCEL_TIMEOUT_MS);
    const nowMs = this.now();

    const toCancel = runInSavepointTx(this.db, () => {
      const candidates = this.store.listActiveForEstop();
      const claimed: McpTaskRecord[] = [];
      for (const task of candidates) {
        if (this.store.markStopRequestedIfUnset(task.serverId, task.taskId, nowMs)) {
          claimed.push(task);
        }
        transitionRunEstoppedInTx(this.db, task.runId, "E_ESTOP", this.now);
      }
      return claimed;
    });

    let cancelSucceeded = 0;
    let stoppedTasks = 0;
    for (const task of toCancel) {
      const ok = await this.cancelSingleTaskBounded(task, perTaskTimeoutMs);
      if (ok) cancelSucceeded += 1;
      stoppedTasks += 1;
    }

    const residualStopRequested = this.store.listStopRequestedNonTerminal();
    for (const task of residualStopRequested) {
      runInSavepointTx(this.db, () => {
        if (this.store.markStoppedIfNonTerminal(task.serverId, task.taskId, this.now())) {
          stoppedTasks += 1;
        }
        transitionRunEstoppedInTx(this.db, task.runId, "E_ESTOP", this.now);
      });
    }

    return {
      cancelAttempted: toCancel.length,
      cancelSucceeded,
      stoppedTasks,
      afAbortCalls: 0,
    };
  }

  reconcileOnRestore(): ReconcileRestoreMcpTasksResult {
    const nowMs = this.now();
    return runInSavepointTx(this.db, () => {
      const nonTerminal = this.db
        .prepare("SELECT server_id, task_id, run_id FROM bot_mcp_tasks WHERE terminal_at IS NULL")
        .all() as Array<{ server_id: string; task_id: string; run_id: string }>;

      const updTasks = this.db
        .prepare(
          `UPDATE bot_mcp_tasks
           SET send_intent_state = 'reconcile_required',
               updated_at = ?
           WHERE terminal_at IS NULL`,
        )
        .run(nowMs);

      let voidedApprovals = 0;
      if (hasTable(this.db, "bot_approvals")) {
        const voidRes = this.db
          .prepare(
            "UPDATE bot_approvals SET status = 'void' WHERE status IN ('pending', 'approved')",
          )
          .run();
        voidedApprovals = Number(voidRes.changes);
      }

      let needsYouRuns = 0;
      const seenRunIds = new Set<string>();
      for (const row of nonTerminal) {
        if (seenRunIds.has(row.run_id)) continue;
        seenRunIds.add(row.run_id);
        if (
          transitionRunNeedsYouInTx(
            this.db,
            row.run_id,
            "post_restore_reconcile_required",
            { serverId: row.server_id, taskId: row.task_id },
            this.now,
          )
        ) {
          needsYouRuns += 1;
        }
      }

      return {
        updatedTasks: Number(updTasks.changes),
        needsYouRuns,
        voidedApprovals,
      };
    });
  }
}

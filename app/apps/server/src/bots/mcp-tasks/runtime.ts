import { createHash, randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import type { McpTaskRecord, McpTaskStatus } from "@codeden/contracts";
import type { BotApproval } from "@codeden/contracts/bots";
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
  taskCompositeKey,
} from "./store";

export interface McpTasksRuntimeOptions {
  readonly db: DatabaseSync;
  readonly mcpClient: OutboundMcpClient;
  readonly localPollIntervalMs?: number;
  readonly pollRequestTimeoutMs?: number;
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

export interface CreateTaskInputApprovalInput {
  readonly serverId: string;
  readonly taskId: string;
  readonly inputResponses: Readonly<Record<string, unknown>>;
  readonly action?: string;
  readonly actionClass?: "write_external" | "bot_contact";
  readonly ttlSec?: number;
  readonly approvalId?: string;
}

export interface SubmitTaskApprovalInput {
  readonly serverId: string;
  readonly taskId: string;
  readonly approvalId: string;
  readonly botId?: string;
  readonly runId?: string;
  readonly stepId?: string;
  readonly needsYouCardId?: string;
  readonly policyEpoch: number;
  readonly inputResponses: Readonly<Record<string, unknown>>;
  readonly action?: string;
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
const DEFAULT_POLL_REQUEST_TIMEOUT_MS = 5_000;
const APPROVAL_CARD_TTL_SEC = 300;
const DEFAULT_TASK_UPDATE_ACTION = "tasks/update";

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

export function formatMcpTaskApprovalActionId(input: {
  readonly serverId: string;
  readonly taskId: string;
  readonly stepId: string;
  readonly needsYouCardId: string;
}): string {
  return `mcp_task:${input.serverId}:${input.taskId}:${input.stepId}:${input.needsYouCardId}`;
}

export function computeMcpTaskApprovalPayloadSha256(input: {
  readonly serverId: string;
  readonly taskId: string;
  readonly botId: string;
  readonly runId: string;
  readonly stepId: string;
  readonly needsYouCardId: string;
  readonly action: string;
  readonly policyEpoch: number;
  readonly inputResponses: Readonly<Record<string, unknown>>;
}): string {
  const sortedKeys = Object.keys(input.inputResponses).sort();
  const answerTextHashes: Record<string, string> = {};
  for (const key of sortedKeys) {
    const val = input.inputResponses[key];
    const answerText = typeof val === "string" ? val : JSON.stringify(val ?? null);
    answerTextHashes[key] = createHash("sha256").update(answerText, "utf8").digest("hex");
  }
  return canonicalJsonSha256({
    kind: "mcp_task_input_approval",
    serverId: input.serverId,
    taskId: input.taskId,
    botId: input.botId,
    runId: input.runId,
    stepId: input.stepId,
    needsYouCardId: input.needsYouCardId,
    action: input.action,
    policyEpoch: input.policyEpoch,
    inputKeys: sortedKeys,
    answerTextHashes,
  });
}

function extractRequestedInputKeys(inputRequestsJson: string | null): ReadonlySet<string> | null {
  if (!inputRequestsJson) return null;
  try {
    const parsed = JSON.parse(inputRequestsJson) as unknown;
    if (!Array.isArray(parsed) || parsed.length === 0) return null;
    const keys = new Set<string>();
    for (const item of parsed) {
      if (item && typeof item === "object" && !Array.isArray(item)) {
        const key =
          (item as { key?: unknown; name?: unknown }).key ?? (item as { name?: unknown }).name;
        if (typeof key === "string" && key.trim().length > 0) {
          keys.add(key);
        }
      }
    }
    return keys.size > 0 ? keys : null;
  } catch {
    return null;
  }
}

function validateTaskInputResponses(
  inputRequestsJson: string | null,
  inputResponses: Readonly<Record<string, unknown>>,
): boolean {
  if (!inputResponses || typeof inputResponses !== "object" || Array.isArray(inputResponses)) {
    return false;
  }
  const responseKeys = Object.keys(inputResponses);
  if (responseKeys.length === 0) {
    return false;
  }
  const expectedKeys = extractRequestedInputKeys(inputRequestsJson);
  if (!expectedKeys) {
    return true;
  }
  for (const key of responseKeys) {
    if (!expectedKeys.has(key)) {
      return false;
    }
  }
  for (const reqKey of expectedKeys) {
    if (!Object.hasOwn(inputResponses, reqKey)) {
      return false;
    }
  }
  return true;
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

function computeSendIntentInputKey(
  needsYouCardId: string,
  inputRequestsJson: string | null,
): string {
  return canonicalJsonSha256({
    needsYouCardId,
    inputRequestsJson,
  });
}

function createInputRequiredCardInTx(opts: {
  readonly db: DatabaseSync;
  readonly botId: string;
  readonly runId: string;
  readonly stepId: string;
  readonly serverId: string;
  readonly taskId: string;
  readonly inputRequests: readonly Readonly<Record<string, unknown>>[] | undefined;
  readonly nowMs: number;
}): string {
  const cardId = `ny_mcp_${randomUUID().replaceAll("-", "")}`;
  const payloadSha256 = canonicalJsonSha256({
    kind: "mcp_task_input_prompt",
    serverId: opts.serverId,
    taskId: opts.taskId,
    stepId: opts.stepId,
    inputRequests: opts.inputRequests ?? [],
  });
  createApprovalRequestRecord(
    opts.db,
    {
      approvalId: cardId,
      botId: opts.botId,
      runId: opts.runId,
      actionId: `mcp_task_prompt:${opts.serverId}:${opts.taskId}:${opts.stepId}`,
      actionClass: "write_external",
      reversible: false,
      tainted: true,
      payloadSha256,
      ttlSec: APPROVAL_CARD_TTL_SEC,
    },
    opts.nowMs,
  );
  return cardId;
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
  private readonly pollRequestTimeoutMs: number;
  private readonly isShimAvailable?: (shimId: string) => boolean;
  private readonly now: () => number;
  private readonly startupCheckKeys: Set<string>;

  constructor(opts: McpTasksRuntimeOptions) {
    this.db = opts.db;
    this.mcpClient = opts.mcpClient;
    this.localPollIntervalMs = Math.max(250, opts.localPollIntervalMs ?? 250);
    this.pollRequestTimeoutMs = Math.max(
      25,
      opts.pollRequestTimeoutMs ?? DEFAULT_POLL_REQUEST_TIMEOUT_MS,
    );
    this.isShimAvailable = opts.isShimAvailable;
    this.now = opts.now ?? Date.now;
    this.store = new McpTasksStore(opts.db, { skipSchemaInit: opts.skipSchemaInit });
    const startup = this.store.reconcileUncertainOnStartup(this.now());
    this.startupCheckKeys = new Set(startup.startupCheckKeys);
  }

  private async fetchRemoteTaskBounded(
    serverId: string,
    taskId: string,
    timeoutMs: number,
  ): Promise<NormalizedMcpTask> {
    const controller = new AbortController();
    const getRace = await runWithBoundedTimeout(
      this.mcpClient.tasksGet({
        serverId,
        taskId,
        mcpName: taskId,
        signal: controller.signal,
      }),
      timeoutMs,
      () => controller.abort(),
    );
    if (getRace.timedOut) {
      throw new Error("mcp_poll_timeout");
    }
    let remote = getRace.value;
    if (remote.protocolVersion === "2025-11-25" && remote.status === "completed") {
      const resController = new AbortController();
      const resRace = await runWithBoundedTimeout(
        this.mcpClient.tasksResult({
          serverId,
          taskId,
          mcpName: taskId,
          signal: resController.signal,
        }),
        timeoutMs,
        () => resController.abort(),
      );
      if (resRace.timedOut) {
        throw new Error("mcp_poll_timeout");
      }
      remote = resRace.value;
    }
    return remote;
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
      (hasTable(this.db, "desk_flags") && isEstopFlagActive(this.db)) ||
      getRunState(this.db, input.runId) === "ESTOPPED";

    const committed = runInSavepointTx(this.db, () => {
      let needsYouCardId: string | null = null;
      const initialStatus: McpTaskStatus = input.task.status;
      if (!estoppedAtArrival && initialStatus === "input_required") {
        needsYouCardId = createInputRequiredCardInTx({
          db: this.db,
          botId: input.botId,
          runId: input.runId,
          stepId: input.stepId,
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

  createTaskInputApproval(input: CreateTaskInputApprovalInput): BotApproval {
    const nowMs = this.now();
    const actionClass = input.actionClass ?? "write_external";
    const action = input.action ?? DEFAULT_TASK_UPDATE_ACTION;
    const task = this.store.getTask(input.serverId, input.taskId);
    if (!task) {
      throw new Error("task_not_found");
    }
    if (task.terminalAt !== null) {
      throw new Error("task_already_terminal");
    }
    if (task.status !== "input_required") {
      throw new Error("task_not_input_required");
    }
    if (!task.needsYouCardId) {
      throw new Error("missing_needs_you_card");
    }
    if (!validateTaskInputResponses(task.inputRequestsJson, input.inputResponses)) {
      throw new Error("invalid_input_keys");
    }
    const botRow = this.db
      .prepare("SELECT policy_epoch FROM bots WHERE bot_id = ?")
      .get(task.botId) as { readonly policy_epoch?: number } | undefined;
    if (typeof botRow?.policy_epoch !== "number") {
      throw new Error("bot_not_found");
    }
    const payloadSha256 = computeMcpTaskApprovalPayloadSha256({
      serverId: task.serverId,
      taskId: task.taskId,
      botId: task.botId,
      runId: task.runId,
      stepId: task.stepId,
      needsYouCardId: task.needsYouCardId,
      action,
      policyEpoch: botRow.policy_epoch,
      inputResponses: input.inputResponses,
    });
    return createApprovalRequestRecord(
      this.db,
      {
        approvalId: input.approvalId,
        botId: task.botId,
        runId: task.runId,
        actionId: formatMcpTaskApprovalActionId({
          serverId: task.serverId,
          taskId: task.taskId,
          stepId: task.stepId,
          needsYouCardId: task.needsYouCardId,
        }),
        actionClass,
        reversible: false,
        tainted: true,
        payloadSha256,
        ttlSec: input.ttlSec ?? APPROVAL_CARD_TTL_SEC,
      },
      nowMs,
    );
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
    const due = this.store.listDueTasks(
      nowMs,
      Math.min(25, opts.maxBatch ?? 25),
      this.startupCheckKeys,
    );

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

      this.startupCheckKeys.delete(taskCompositeKey(task.serverId, task.taskId));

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
        polled += 1;
        const confirmed = await this.confirmOrCancelStopRequestedTask(
          task,
          this.pollRequestTimeoutMs,
        );
        if (confirmed) {
          stopped += 1;
        }
        continue;
      }

      polled += 1;
      let remote: NormalizedMcpTask;
      try {
        remote = await this.fetchRemoteTaskBounded(
          task.serverId,
          task.taskId,
          this.pollRequestTimeoutMs,
        );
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
          this.store.markStopRequestedIfUnset(latest.serverId, latest.taskId, applyNow);
          transitionRunEstoppedInTx(this.db, latest.runId, "E_ESTOP", this.now);
          return "stop_pending" as const;
        }

        let nextSendIntentState = latest.sendIntentState;
        let nextNeedsYouCardId = latest.needsYouCardId;
        const wasReconcileRequired = latest.sendIntentState === "reconcile_required";
        const wasAcked = latest.sendIntentState === "acked";

        if (wasReconcileRequired) {
          if (remote.status === "input_required") {
            nextSendIntentState = null;
          } else {
            nextSendIntentState = "acked";
          }
        }

        let nextInputRequestsJson =
          remote.status === "input_required" ? latest.inputRequestsJson : null;
        if (remote.inputRequests !== undefined) {
          nextInputRequestsJson = JSON.stringify(remote.inputRequests);
        }

        if (remote.status === "input_required") {
          if (!nextNeedsYouCardId || wasReconcileRequired || wasAcked) {
            nextNeedsYouCardId = createInputRequiredCardInTx({
              db: this.db,
              botId: latest.botId,
              runId: latest.runId,
              stepId: latest.stepId,
              serverId: latest.serverId,
              taskId: latest.taskId,
              inputRequests: remote.inputRequests,
              nowMs: applyNow,
            });
            nextSendIntentState = null;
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
        } else {
          nextNeedsYouCardId = null;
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
                  statusClass: "remote",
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
    const actionClass = input.actionClass ?? "write_external";
    const action = input.action ?? DEFAULT_TASK_UPDATE_ACTION;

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
      if (!task.needsYouCardId) {
        return { ok: false as const, code: "missing_needs_you_card" };
      }
      if (input.needsYouCardId !== undefined && input.needsYouCardId !== task.needsYouCardId) {
        return { ok: false as const, code: "needs_you_card_mismatch" };
      }
      if (
        (input.botId !== undefined && input.botId !== task.botId) ||
        (input.runId !== undefined && input.runId !== task.runId) ||
        (input.stepId !== undefined && input.stepId !== task.stepId)
      ) {
        return { ok: false as const, code: "task_owner_mismatch" };
      }
      if (task.sendIntentState === "pending" || task.sendIntentState === "sent") {
        return { ok: false as const, code: "send_intent_in_flight" };
      }
      if (task.sendIntentState === "reconcile_required") {
        return { ok: false as const, code: "reconcile_required" };
      }
      const inputKey = computeSendIntentInputKey(task.needsYouCardId, task.inputRequestsJson);
      if (task.sendIntentState === "acked" && task.sendIntentInputKey === inputKey) {
        return { ok: false as const, code: "send_intent_in_flight" };
      }
      if (!validateTaskInputResponses(task.inputRequestsJson, input.inputResponses)) {
        return { ok: false as const, code: "invalid_input_keys" };
      }

      const expectedActionId = formatMcpTaskApprovalActionId({
        serverId: task.serverId,
        taskId: task.taskId,
        stepId: task.stepId,
        needsYouCardId: task.needsYouCardId,
      });
      const approvalActionRow = this.db
        .prepare("SELECT action_id FROM bot_approvals WHERE approval_id = ?")
        .get(input.approvalId) as { action_id?: string } | undefined;
      if (!approvalActionRow?.action_id) {
        return { ok: false as const, code: "not_consumable" };
      }
      if (approvalActionRow.action_id !== expectedActionId) {
        return { ok: false as const, code: "needs_you_card_mismatch" };
      }

      const expectedPayloadSha256 = computeMcpTaskApprovalPayloadSha256({
        serverId: task.serverId,
        taskId: task.taskId,
        botId: task.botId,
        runId: task.runId,
        stepId: task.stepId,
        needsYouCardId: task.needsYouCardId,
        action,
        policyEpoch: input.policyEpoch,
        inputResponses: input.inputResponses,
      });

      const consumed = consumeApprovalRecord(this.db, {
        approvalId: input.approvalId,
        botId: task.botId,
        runId: task.runId,
        actionClass,
        payloadSha256: expectedPayloadSha256,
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
               send_intent_input_key = ?,
               updated_at = ?
           WHERE server_id = ?
             AND task_id = ?
             AND bot_id = ?
             AND run_id = ?
             AND step_id = ?
             AND needs_you_card_id = ?
             AND terminal_at IS NULL
             AND status = 'input_required'
             AND (
               send_intent_state IS NULL
               OR (
                 send_intent_state = 'acked'
                 AND (send_intent_input_key IS NULL OR send_intent_input_key != ?)
               )
             )`,
        )
        .run(
          sendIntentId,
          expectedPayloadSha256,
          inputKey,
          nowMs,
          task.serverId,
          task.taskId,
          task.botId,
          task.runId,
          task.stepId,
          task.needsYouCardId,
          inputKey,
        );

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
      const controller = new AbortController();
      const updateRace = await runWithBoundedTimeout(
        this.mcpClient.tasksUpdate({
          serverId: input.serverId,
          taskId: input.taskId,
          inputResponses: input.inputResponses,
          mcpName: input.taskId,
          signal: controller.signal,
        }),
        this.pollRequestTimeoutMs,
        () => controller.abort(),
      );
      if (updateRace.timedOut || input.simulateCrashBeforeAck) {
        throw new Error(updateRace.timedOut ? "mcp_update_timeout" : "simulated_crash_before_ack");
      }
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
      const remote = await this.fetchRemoteTaskBounded(
        input.serverId,
        input.taskId,
        this.pollRequestTimeoutMs,
      );
      const reconcileNow = this.now();
      runInSavepointTx(this.db, () => {
        const latest = this.store.getTask(input.serverId, input.taskId);
        if (!latest || latest.terminalAt !== null) return;
        if (
          latest.stopRequestedAt !== null ||
          getRunState(this.db, latest.runId) === "ESTOPPED" ||
          (hasTable(this.db, "desk_flags") && isEstopFlagActive(this.db))
        ) {
          this.store.markStopRequestedIfUnset(latest.serverId, latest.taskId, reconcileNow);
          transitionRunEstoppedInTx(this.db, latest.runId, "E_ESTOP", this.now);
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
        let nextNeedsYouCardId: string | null = null;
        let nextSendIntentState: "acked" | null = "acked";
        const nextInputRequestsJson: string | null =
          remote.inputRequests !== undefined ? JSON.stringify(remote.inputRequests) : null;

        if (remote.status === "input_required") {
          nextNeedsYouCardId = createInputRequiredCardInTx({
            db: this.db,
            botId: latest.botId,
            runId: latest.runId,
            stepId: latest.stepId,
            serverId: latest.serverId,
            taskId: latest.taskId,
            inputRequests: remote.inputRequests,
            nowMs: reconcileNow,
          });
          nextSendIntentState = null;
          transitionRunNeedsYouInTx(
            this.db,
            latest.runId,
            "mcp_task_input_required",
            {
              serverId: latest.serverId,
              taskId: latest.taskId,
              taint: 1,
              needsYouCardId: nextNeedsYouCardId,
            },
            this.now,
          );
        }

        this.store.applyPollUpdateIfNonTerminal({
          serverId: latest.serverId,
          taskId: latest.taskId,
          status: remote.status,
          statusMessage: remote.statusMessage,
          remotePollIntervalMs: remote.pollIntervalMs ?? latest.remotePollIntervalMs,
          effectivePollIntervalMs,
          nextPollAt: reconcileNow + effectivePollIntervalMs,
          inputRequestsJson: nextInputRequestsJson,
          needsYouCardId: nextNeedsYouCardId,
          sendIntentState: nextSendIntentState,
          resultSha256,
          resultIsError: remote.isError === true,
          errorJson:
            remote.status === "failed"
              ? JSON.stringify({
                  code: "remote_task_failed",
                  statusClass: "remote",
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

  async updateTaskGated(input: {
    readonly serverId: string;
    readonly taskId: string;
    readonly inputResponses: Readonly<Record<string, unknown>>;
    readonly approvalId?: string;
    readonly botId?: string;
    readonly runId?: string;
    readonly stepId?: string;
    readonly needsYouCardId?: string;
    readonly policyEpoch?: number;
    readonly action?: string;
    readonly actionClass?: "write_external" | "bot_contact";
  }): Promise<SubmitTaskApprovalResult> {
    if (
      !input.approvalId ||
      typeof input.policyEpoch !== "number" ||
      !Number.isInteger(input.policyEpoch) ||
      input.policyEpoch <= 0
    ) {
      return { ok: false, code: "approval_required" };
    }
    return this.submitTaskApprovalResponse({
      serverId: input.serverId,
      taskId: input.taskId,
      approvalId: input.approvalId,
      botId: input.botId,
      runId: input.runId,
      stepId: input.stepId,
      needsYouCardId: input.needsYouCardId,
      policyEpoch: input.policyEpoch,
      inputResponses: input.inputResponses,
      action: input.action,
      actionClass: input.actionClass,
    });
  }

  async cancelTask(input: {
    readonly serverId?: string;
    readonly taskId: string;
    readonly perTaskTimeoutMs?: number;
  }): Promise<McpTaskRecord | null> {
    const task = input.serverId
      ? this.store.getTask(input.serverId, input.taskId)
      : this.store.findTaskByTaskId(input.taskId);
    if (!task) {
      return null;
    }
    if (task.terminalAt !== null) {
      return task;
    }
    const nowMs = this.now();
    this.store.markStopRequestedIfUnset(task.serverId, task.taskId, nowMs);
    const claimed: McpTaskRecord =
      task.stopRequestedAt !== null ? task : { ...task, stopRequestedAt: nowMs };
    const perTaskTimeoutMs = Math.max(
      50,
      input.perTaskTimeoutMs ?? DEFAULT_ESTOP_CANCEL_TIMEOUT_MS,
    );
    await this.cancelSingleTaskBounded(claimed, perTaskTimeoutMs, { estopRun: false });
    return this.store.getTask(task.serverId, task.taskId) ?? claimed;
  }

  private async cancelSingleTaskBounded(
    task: McpTaskRecord,
    perTaskTimeoutMs: number,
    opts: { readonly estopRun?: boolean } = {},
  ): Promise<boolean> {
    const estopRun = opts.estopRun ?? true;
    const controller = new AbortController();
    let confirmedTerminalStatus: "stopped" | "completed" | "failed" | null = null;
    let remoteResultSha256: string | null = null;
    let remoteIsError = false;
    try {
      const race = await runWithBoundedTimeout(
        this.mcpClient.tasksCancel({
          serverId: task.serverId,
          taskId: task.taskId,
          mcpName: task.taskId,
          signal: controller.signal,
        }),
        perTaskTimeoutMs,
        () => controller.abort(),
      );
      if (!race.timedOut && isTerminalTaskStatus(race.value.status)) {
        confirmedTerminalStatus = race.value.status as "stopped" | "completed" | "failed";
        remoteIsError = race.value.isError === true;
        if (race.value.content !== undefined) {
          remoteResultSha256 = canonicalJsonSha256(race.value.content);
        }
      }
    } catch {
      confirmedTerminalStatus = null;
    }
    const stopNow = this.now();
    runInSavepointTx(this.db, () => {
      if (estopRun) {
        transitionRunEstoppedInTx(this.db, task.runId, "E_ESTOP", this.now);
      }
      if (confirmedTerminalStatus !== null) {
        this.store.markTerminalConfirmed(
          task.serverId,
          task.taskId,
          confirmedTerminalStatus,
          stopNow,
          {
            preserveStopRequestedAt: true,
            confirmRemoteStop: true,
            resultSha256: remoteResultSha256,
            resultIsError: remoteIsError,
          },
        );
      } else {
        this.store.markStopRequestedIfUnset(task.serverId, task.taskId, stopNow);
        this.store.bumpNextPollIfNonTerminal(
          task.serverId,
          task.taskId,
          stopNow + task.effectivePollIntervalMs,
          stopNow,
        );
      }
    });
    return confirmedTerminalStatus !== null;
  }

  private async confirmOrCancelStopRequestedTask(
    task: McpTaskRecord,
    timeoutMs: number,
  ): Promise<boolean> {
    try {
      const remote = await this.fetchRemoteTaskBounded(task.serverId, task.taskId, timeoutMs);
      if (isTerminalTaskStatus(remote.status)) {
        const confirmNow = this.now();
        runInSavepointTx(this.db, () => {
          transitionRunEstoppedInTx(this.db, task.runId, "E_ESTOP", this.now);
          this.store.markTerminalConfirmed(
            task.serverId,
            task.taskId,
            remote.status as "stopped" | "completed" | "failed",
            confirmNow,
            {
              preserveStopRequestedAt: true,
              confirmRemoteStop: true,
              resultSha256:
                remote.content !== undefined ? canonicalJsonSha256(remote.content) : null,
              resultIsError: remote.isError === true,
            },
          );
        });
        return true;
      }
    } catch {
      const retryNow = this.now();
      runInSavepointTx(this.db, () => {
        transitionRunEstoppedInTx(this.db, task.runId, "E_ESTOP", this.now);
        this.store.bumpNextPollIfNonTerminal(
          task.serverId,
          task.taskId,
          retryNow + task.effectivePollIntervalMs,
          retryNow,
        );
      });
      return false;
    }
    const retryNow = this.now();
    runInSavepointTx(this.db, () => {
      transitionRunEstoppedInTx(this.db, task.runId, "E_ESTOP", this.now);
      this.store.bumpNextPollIfNonTerminal(
        task.serverId,
        task.taskId,
        retryNow + task.effectivePollIntervalMs,
        retryNow,
      );
    });
    return false;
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
          claimed.push({ ...task, stopRequestedAt: nowMs });
        }
        transitionRunEstoppedInTx(this.db, task.runId, "E_ESTOP", this.now);
      }
      return claimed;
    });

    let cancelSucceeded = 0;
    let stoppedTasks = 0;
    for (const task of toCancel) {
      const confirmed = await this.cancelSingleTaskBounded(task, perTaskTimeoutMs);
      if (confirmed) {
        cancelSucceeded += 1;
        stoppedTasks += 1;
      }
    }

    const residualStopRequested = this.store.listStopRequestedNonTerminal();
    for (const task of residualStopRequested) {
      runInSavepointTx(this.db, () => {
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
               next_poll_at = MIN(next_poll_at, ?),
               updated_at = ?
           WHERE terminal_at IS NULL`,
        )
        .run(nowMs, nowMs);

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
        this.startupCheckKeys.add(taskCompositeKey(row.server_id, row.task_id));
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

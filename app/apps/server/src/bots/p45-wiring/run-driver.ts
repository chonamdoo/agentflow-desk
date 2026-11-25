import { createHash } from "node:crypto";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import {
  type HandoffKind,
  PROGRESSIVE_SKILL_META_TOOLS,
  stableStringify,
  type WorkflowDefinition,
  type WorkflowRunRecord,
} from "@codeden/contracts/bots";
import type { BotRealtimeBroadcaster } from "../../realtime/bot-events";
import { cronError, nextOccurrence } from "../../services/automations/cron";
import type { AfDelegationManager } from "../af-delegation/af-delegation";
import { consumeApprovalRecord } from "../core/bot-approvals-store";
import { BotStore } from "../core/bot-store";
import type { OutboundMcpClient } from "../mcp-client";
import {
  type HandleMcpTasksEstopResult,
  McpTasksRuntime,
  type ReconcileRestoreMcpTasksResult,
} from "../mcp-tasks";
import type { ArtifactVault } from "../receipts/receipt-validators";
import { frameExternalData, type TriggerPipeline } from "../routines/trigger-pipeline";
import {
  type BotModelExecutor,
  executeBotRunLive,
  finalizeCodingDelegationOutcome,
} from "../runtime/bot-live-run";
import { BotRunRuntime, runInSavepointTx } from "../runtime/run-fsm";
import { ProgressiveSkillLoader } from "../scenarios/progressive-skill-loader";
import type {
  ApprovalsPort,
  ClockPort,
  EstopPort,
  JailSpawnPort,
  PolicyPort,
  SecretScanPort,
  SkillTreeFsPort,
} from "../scenarios/scenario-ports";
import { SkillCatalogStore } from "../scenarios/skill-catalog-store";
import { createFsSkillTreeReader } from "../scenarios/skill-tree-verify";
import type { SubscriptionManager } from "../subscriptions";
import {
  type CatalogToolGrantPort,
  LazyToolCatalog,
  type RegisteredCatalogTool,
} from "../tool-catalog/lazy-tool-catalog";
import {
  type ClaimedOutboxItem,
  isRoutineActiveForOutboxDispatch,
  OccurrenceOutbox,
} from "../watches/occurrence-outbox";
import { HandoffDispatch } from "../workflows/handoff-dispatch";
import type { WorkflowExecutionOutcome, WorkflowRunner } from "../workflows/workflow-runner";

export type OccurrenceDispatchOutcome = "completed" | "retry" | "failed";

export interface WorkflowHandoffDispatchEvent {
  readonly handoffId: string;
  readonly workflowRunId: string;
  readonly parentWorkflowRunId?: string;
  readonly stepIndex: number;
  readonly generation: number;
  readonly kind?: HandoffKind;
  readonly rawToken?: string;
}

export function syncParentWorkflowRunRow(
  db: DatabaseSync,
  parentWorkflowRunId: string,
  execRun: WorkflowRunRecord,
): void {
  db.prepare(
    `UPDATE workflow_runs
        SET status = ?,
            step_count = ?,
            completed_steps = ?,
            current_step_index = ?,
            state_seq = ?,
            state_json = ?,
            state_sha256 = ?,
            updated_at = ?
      WHERE workflow_run_id = ?`,
  ).run(
    execRun.status,
    execRun.stepCount,
    execRun.completedSteps,
    execRun.currentStepIndex,
    execRun.stateSeq,
    execRun.stateJson,
    execRun.stateSha256,
    execRun.updatedAt,
    parentWorkflowRunId,
  );
}

export interface RunDriverTurnContext {
  readonly runId: string;
  readonly botId: string;
  readonly systemPrompt: string;
  readonly discoveryIndexText: string;
  readonly discoveryIndexBytes: number;
  readonly discoveryIndexSha256: string;
  readonly tools: readonly string[];
  readonly prefixSha256: string;
  readonly classBEnabled: boolean;
}

export interface P45RunDriverOptions {
  readonly db: DatabaseSync;
  readonly estop?: EstopPort;
  readonly clock?: ClockPort;
  readonly approvals?: ApprovalsPort;
  readonly policy?: PolicyPort;
  readonly secrets?: SecretScanPort;
  readonly vault?: ArtifactVault;
  readonly botsRoot?: string;
  readonly skillTreeFs?: SkillTreeFsPort;
  readonly jail?: JailSpawnPort;
  readonly grants?: CatalogToolGrantPort;
  readonly workflowRunner?: WorkflowRunner;
  readonly resolveWorkflowDefinition?: (workflowId: string) => WorkflowDefinition | null;
  readonly onHandoffDispatched?: (event: WorkflowHandoffDispatchEvent) => void | Promise<void>;
  readonly onWorkflowHandoffDispatched?: (
    event: WorkflowHandoffDispatchEvent,
  ) => void | Promise<void>;
  readonly scratchRoot?: string;
  readonly catalogTools?: readonly RegisteredCatalogTool[];
  readonly pollIntervalMs?: number;
  readonly localTaskPollIntervalMs?: number;
  readonly mcpClient?: OutboundMcpClient;
  readonly mcpTasksRuntime?: McpTasksRuntime;
  readonly isShimAvailable?: (shimId: string) => boolean;
  readonly subscriptions?: SubscriptionManager;
  readonly triggerPipeline?: TriggerPipeline;
  readonly modelExecutor?: BotModelExecutor | ((botId?: string) => BotModelExecutor | undefined);
  readonly broadcaster?: BotRealtimeBroadcaster;
  readonly delegationManager?: AfDelegationManager;
  readonly flushShimTelemetry?: () => number | undefined;
  readonly shimFlushIntervalMs?: number;
  readonly consumerOwnerId?: string;
  readonly onOccurrenceClaimed?: (
    item: ClaimedOutboxItem,
  ) => OccurrenceDispatchOutcome | Promise<OccurrenceDispatchOutcome>;
  readonly onRunQueued?: (runId: string) => void | Promise<void>;
}

function hasDriverTable(db: DatabaseSync, tableName: string): boolean {
  return Boolean(
    db
      .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?")
      .get(tableName),
  );
}

export async function pollDueScheduledBotRoutines(opts: {
  readonly db: DatabaseSync;
  readonly subscriptions: SubscriptionManager;
  readonly triggerPipeline: TriggerPipeline;
  readonly nowMs: number;
  readonly isEstopped?: () => boolean;
}): Promise<number> {
  if (opts.isEstopped?.()) return 0;
  if (!hasDriverTable(opts.db, "bot_watch_cursors") || !hasDriverTable(opts.db, "bots")) {
    return 0;
  }
  const rows = opts.db
    .prepare(
      `SELECT c.watch_id, c.bot_id, c.routine_id, c.watermark_json, b.autonomy_level
         FROM bot_watch_cursors c
         JOIN bots b ON b.bot_id = c.bot_id
        WHERE b.state = 'active'
          AND c.watch_disabled = 0
        ORDER BY c.updated_at ASC
        LIMIT 100`,
    )
    .all() as unknown as Array<{
    readonly watch_id: string;
    readonly bot_id: string;
    readonly routine_id: string;
    readonly watermark_json: string;
    readonly autonomy_level: number;
  }>;
  let dispatched = 0;
  for (const row of rows) {
    if (opts.isEstopped?.()) break;
    let parsedWatermark: Record<string, unknown> = {};
    try {
      const raw = JSON.parse(row.watermark_json) as unknown;
      if (raw && typeof raw === "object" && !Array.isArray(raw)) {
        parsedWatermark = raw as Record<string, unknown>;
      }
    } catch {
      continue;
    }
    const meta =
      parsedWatermark.routineMeta &&
      typeof parsedWatermark.routineMeta === "object" &&
      !Array.isArray(parsedWatermark.routineMeta)
        ? (parsedWatermark.routineMeta as Record<string, unknown>)
        : null;
    if (!meta) continue;
    const cronRaw =
      typeof meta.cron === "string" && meta.cron.trim()
        ? meta.cron.trim()
        : typeof meta.cronExpr === "string" && meta.cronExpr.trim()
          ? meta.cronExpr.trim()
          : null;
    if (!cronRaw) continue;
    const tz =
      typeof meta.timezone === "string" && meta.timezone.trim()
        ? meta.timezone.trim()
        : "Asia/Seoul";
    if (cronError(cronRaw, tz)) continue;
    if (!isRoutineActiveForOutboxDispatch(opts.db, row.bot_id, row.routine_id)) {
      continue;
    }
    const dueAtMs =
      typeof meta.nextRunAtMs === "number" && Number.isFinite(meta.nextRunAtMs)
        ? meta.nextRunAtMs
        : (nextOccurrence(cronRaw, tz, new Date(opts.nowMs - 60_000))?.getTime() ?? null);
    if (dueAtMs === null || dueAtMs > opts.nowMs) {
      continue;
    }
    const instruction =
      typeof meta.promptMd === "string" && meta.promptMd.trim()
        ? meta.promptMd.trim()
        : typeof meta.title === "string" && meta.title.trim()
          ? meta.title.trim()
          : `Execute scheduled routine '${row.routine_id}'`;
    if (!opts.triggerPipeline.getRoutine(row.routine_id)) {
      opts.triggerPipeline.registerRoutine({
        botId: row.bot_id,
        routineId: row.routine_id,
        instruction,
        authorityCeiling: Math.min(3, Math.max(0, Number(row.autonomy_level) || 0)),
        state: "enabled",
      });
    } else if (opts.triggerPipeline.getRoutine(row.routine_id)?.state !== "enabled") {
      opts.triggerPipeline.setRoutineState(row.routine_id, "enabled");
    }
    const sub = opts.subscriptions.open({
      subscriptionId: `schedule:${row.bot_id}:${row.routine_id}`,
      botId: row.bot_id,
      routineId: row.routine_id,
      source: "schedule",
    });
    const pushRes = await sub.push({
      triggerId: `sched_${row.routine_id}_${dueAtMs}`,
      dedupKey: `sched:${row.bot_id}:${row.routine_id}:${dueAtMs}`,
      payloadText: JSON.stringify({
        routineId: row.routine_id,
        scheduledForMs: dueAtMs,
        instruction,
      }),
    });
    const nextDueMs =
      nextOccurrence(cronRaw, tz, new Date(Math.max(opts.nowMs, dueAtMs)))?.getTime() ?? null;
    runInSavepointTx(opts.db, () => {
      const nextMeta = { ...meta, nextRunAtMs: nextDueMs };
      const nextWatermarkJson = JSON.stringify({ ...parsedWatermark, routineMeta: nextMeta });
      opts.db
        .prepare(
          "UPDATE bot_watch_cursors SET watermark_json = ?, updated_at = ? WHERE watch_id = ?",
        )
        .run(nextWatermarkJson, opts.nowMs, row.watch_id);
    });
    if (pushRes.delivered && pushRes.outcome.accepted) {
      dispatched += 1;
    }
  }
  return dispatched;
}

export class P45RunDriver {
  private readonly db: DatabaseSync;
  private readonly vault?: ArtifactVault;
  private readonly botStore: BotStore;
  private readonly outbox: OccurrenceOutbox;
  private readonly handoffDispatch: HandoffDispatch;
  private readonly workflowRunner?: WorkflowRunner;
  private readonly resolveWorkflowDefinition?: (workflowId: string) => WorkflowDefinition | null;
  private readonly onHandoffDispatched?: P45RunDriverOptions["onHandoffDispatched"];
  private readonly onWorkflowHandoffDispatched?: P45RunDriverOptions["onWorkflowHandoffDispatched"];
  private readonly skillStore: SkillCatalogStore;
  private readonly skillLoader: ProgressiveSkillLoader;
  private readonly toolCatalog: LazyToolCatalog;
  private readonly runRuntime: BotRunRuntime;
  private readonly estop: EstopPort;
  private readonly clock: ClockPort;
  private readonly pollIntervalMs: number;
  private readonly consumerOwnerId: string;
  private readonly mcpTasksRuntime?: McpTasksRuntime;
  private readonly isShimAvailable?: (shimId: string) => boolean;
  private readonly subscriptions?: SubscriptionManager;
  private readonly triggerPipeline?: TriggerPipeline;
  private modelExecutorOption?:
    | BotModelExecutor
    | ((botId?: string) => BotModelExecutor | undefined);
  private readonly hasModelExecutorConfig: boolean;
  private readonly broadcaster?: BotRealtimeBroadcaster;
  private readonly delegationManager?: AfDelegationManager;
  private readonly flushShimTelemetry?: () => number | undefined;
  private readonly shimFlushIntervalMs: number;
  private lastShimFlushAtMs = 0;
  private readonly notifiedRunIds = new Set<string>();
  private readonly onOccurrenceClaimed?: (
    item: ClaimedOutboxItem,
  ) => OccurrenceDispatchOutcome | Promise<OccurrenceDispatchOutcome>;
  private readonly onRunQueued?: (runId: string) => void | Promise<void>;
  private readonly runPrefixes = new Map<string, RunDriverTurnContext>();
  private timer: ReturnType<typeof setInterval> | null = null;
  private started = false;
  private draining = false;

  constructor(opts: P45RunDriverOptions) {
    this.db = opts.db;
    this.vault = opts.vault;
    this.botStore = new BotStore(this.db, { skipSchemaInit: true });
    this.clock = opts.clock ?? { nowMs: () => Date.now() };
    this.modelExecutorOption = opts.modelExecutor;
    this.hasModelExecutorConfig = opts.modelExecutor !== undefined;
    this.broadcaster = opts.broadcaster;
    this.delegationManager = opts.delegationManager;
    this.flushShimTelemetry = opts.flushShimTelemetry;
    this.shimFlushIntervalMs = Math.max(0, opts.shimFlushIntervalMs ?? 5_000);
    this.estop = opts.estop ?? {
      isEstopped: () => {
        try {
          const row = this.db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
            | { value?: string }
            | undefined;
          return row?.value === "1";
        } catch {
          return true;
        }
      },
    };
    this.outbox = new OccurrenceOutbox(this.db);
    this.handoffDispatch = new HandoffDispatch(this.db);
    this.workflowRunner = opts.workflowRunner;
    this.resolveWorkflowDefinition = opts.resolveWorkflowDefinition;
    this.onHandoffDispatched = opts.onHandoffDispatched;
    this.onWorkflowHandoffDispatched = opts.onWorkflowHandoffDispatched;
    this.skillStore = new SkillCatalogStore(this.db, { skipSchemaInit: true });
    this.runRuntime = new BotRunRuntime(this.db, {
      vault: opts.vault ?? { get: () => null },
      now: () => this.clock.nowMs(),
      skipSchemaInit: true,
      approvalConsumer: {
        consume(req) {
          const res = consumeApprovalRecord(opts.db, {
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
    const fallbackFs: SkillTreeFsPort = {
      resolveSkillRoot: () => null,
      verifyTree: () => ({ ok: false, reason: "skill_fs_unconfigured" }),
      readFileNoFollow: () => ({ ok: false, code: "not_found" }),
    };
    const resolvedSkillFs: SkillTreeFsPort =
      opts.skillTreeFs ?? (opts.botsRoot ? createFsSkillTreeReader(opts.botsRoot) : fallbackFs);
    const approvalsPort: ApprovalsPort = opts.approvals ?? {
      consume(req) {
        const res = consumeApprovalRecord(opts.db, {
          approvalId: req.approvalId,
          botId: req.botId,
          runId: req.runId,
          actionClass: req.actionClass,
          payloadSha256: req.payloadSha256,
          policyEpoch: req.policyEpoch,
          nowMs: req.nowMs,
        });
        return res.consumed ? { ok: true } : { ok: false, code: res.reason };
      },
    };
    const policyPort: PolicyPort = opts.policy ?? {
      decide: (req) => ({
        verdict: "deny",
        policyEpoch: req.policyEpoch,
        reason: "policy_unconfigured",
      }),
    };
    const fallbackJail: JailSpawnPort = {
      run: async () => ({ exitCode: 1, stdoutRef: "", closed: true, timedOut: false }),
    };
    this.skillLoader = new ProgressiveSkillLoader({
      store: this.skillStore,
      fs: resolvedSkillFs,
      scratchRoot: opts.scratchRoot ?? join(tmpdir(), "afdesk-skill-scratch"),
      approvals: approvalsPort,
      policy: policyPort,
      jail: opts.jail ?? fallbackJail,
      estop: this.estop,
      clock: this.clock,
      secretScanner: opts.secrets,
    });
    const defaultGrants: CatalogToolGrantPort = {
      isToolGranted: (botId, toolName) => {
        try {
          const capHit = this.db
            .prepare(
              "SELECT 1 AS hit FROM bot_capabilities WHERE bot_id = ? AND (capability = ? OR capability = '*') LIMIT 1",
            )
            .get(botId, toolName);
          if (capHit) return true;
          const prefix = toolName.split(".")[0] ?? toolName;
          const connHit = this.db
            .prepare(
              "SELECT 1 AS hit FROM bot_connections WHERE bot_id = ? AND (connector_id = ? OR connector_id = ?) LIMIT 1",
            )
            .get(botId, toolName, prefix);
          return Boolean(connHit);
        } catch {
          return false;
        }
      },
    };
    this.toolCatalog = new LazyToolCatalog({
      grants: opts.grants ?? defaultGrants,
      policy: {
        decide: (req) => {
          const res = policyPort.decide({
            botId: req.botId,
            runId: req.runId,
            actionClass: req.actionClass,
            target: req.toolName,
            taint: req.taint,
            policyEpoch: req.policyEpoch,
            payloadSha256: createHash("sha256").update(req.toolName, "utf8").digest("hex"),
          });
          if (res.verdict === "allow") return { kind: "allow", rule: "p45_policy_allow" };
          if (res.verdict === "ask") return { kind: "ask", rule: res.reason ?? "p45_policy_ask" };
          return { kind: "deny", rule: res.reason ?? "p45_policy_deny" };
        },
      },
      securityContext: {
        getRunSecurityContext: (runId) => {
          const run = this.runRuntime.getRun(runId);
          return run
            ? {
                taint: run.taint ? 1 : 0,
                authorityCeiling: run.authorityCeiling,
                policyEpoch: run.policyEpoch,
              }
            : { taint: 1, authorityCeiling: 0, policyEpoch: 1 };
        },
      },
    });
    for (const tool of opts.catalogTools ?? []) {
      this.toolCatalog.registerTool(tool);
    }
    this.pollIntervalMs = opts.pollIntervalMs ?? 5_000;
    this.consumerOwnerId = opts.consumerOwnerId ?? "desk-run-driver";
    this.isShimAvailable = opts.isShimAvailable;
    this.subscriptions = opts.subscriptions;
    this.triggerPipeline = opts.triggerPipeline;
    this.mcpTasksRuntime =
      opts.mcpTasksRuntime ??
      (opts.mcpClient
        ? new McpTasksRuntime({
            db: this.db,
            mcpClient: opts.mcpClient,
            localPollIntervalMs: opts.localTaskPollIntervalMs ?? this.pollIntervalMs,
            isShimAvailable: opts.isShimAvailable,
            now: () => this.clock.nowMs(),
          })
        : undefined);
    this.onOccurrenceClaimed = opts.onOccurrenceClaimed;
    this.onRunQueued = opts.onRunQueued;
  }

  getMcpTasksRuntime(): McpTasksRuntime | undefined {
    return this.mcpTasksRuntime;
  }

  getSubscriptions(): SubscriptionManager | undefined {
    return this.subscriptions;
  }

  async handleEstop(): Promise<HandleMcpTasksEstopResult | null> {
    this.subscriptions?.abortAll("estop");
    if (!this.mcpTasksRuntime) {
      return null;
    }
    return this.mcpTasksRuntime.handleEstop();
  }

  reconcileMcpTasksOnRestore(): ReconcileRestoreMcpTasksResult | null {
    if (!this.mcpTasksRuntime) {
      return null;
    }
    return this.mcpTasksRuntime.reconcileOnRestore();
  }

  getSkillLoader(): ProgressiveSkillLoader {
    return this.skillLoader;
  }

  getToolCatalog(): LazyToolCatalog {
    return this.toolCatalog;
  }

  listQueuedRuns(limit = 50): readonly string[] {
    const rows = this.db
      .prepare("SELECT run_id FROM bot_runs WHERE state = 'QUEUED' ORDER BY created_at ASC LIMIT ?")
      .all(limit) as unknown as Array<{ readonly run_id: string }>;
    return rows.map((row) => row.run_id);
  }

  advanceQueuedRunToPrecheck(runId: string): boolean {
    if (this.estop.isEstopped()) return false;
    const run = this.runRuntime.getRun(runId);
    if (run?.state !== "QUEUED") return false;
    this.runRuntime.transitionRun(runId, "PRECHECK", { reasonCode: "outbox_dispatched" });
    return true;
  }

  isClassBEnabled(): boolean {
    return process.env.AFDESK_B_OFF !== "1";
  }

  start(): void {
    if (this.started) return;
    this.started = true;
    this.timer = setInterval(() => {
      void this.drainOnce().catch(() => undefined);
    }, this.pollIntervalMs);
    this.timer.unref?.();
  }

  stop(): void {
    if (!this.started) return;
    this.started = false;
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = null;
    }
    this.runPrefixes.clear();
  }

  isRunning(): boolean {
    return this.started;
  }

  setModelExecutor(
    executor: BotModelExecutor | ((botId?: string) => BotModelExecutor | undefined) | undefined,
  ): void {
    this.modelExecutorOption = executor;
  }

  private resolveModelExecutor(botId?: string): BotModelExecutor | undefined {
    if (typeof this.modelExecutorOption === "function") {
      return this.modelExecutorOption(botId);
    }
    return this.modelExecutorOption;
  }

  private extractOccurrencePrompt(occ: ClaimedOutboxItem["occurrence"]): string {
    try {
      const parsed = JSON.parse(occ.payloadJson) as {
        readonly turnInput?: {
          readonly instructionBlock?: unknown;
          readonly externalDataBlock?: unknown;
        };
        readonly prompt?: unknown;
        readonly instruction?: unknown;
        readonly watchId?: unknown;
        readonly delta?: unknown;
      };
      if (typeof parsed.turnInput?.instructionBlock === "string") {
        return typeof parsed.turnInput.externalDataBlock === "string" &&
          parsed.turnInput.externalDataBlock.length > 0
          ? `${parsed.turnInput.instructionBlock}\n\n${parsed.turnInput.externalDataBlock}`
          : parsed.turnInput.instructionBlock;
      }
      if (typeof parsed.prompt === "string" && parsed.prompt.trim().length > 0) {
        return parsed.prompt;
      }
      if (typeof parsed.instruction === "string" && parsed.instruction.trim().length > 0) {
        return parsed.instruction;
      }
      if (parsed.delta !== undefined) {
        const label = typeof parsed.watchId === "string" ? parsed.watchId : occ.routineId;
        const framed = frameExternalData({
          instruction: `Evaluate watch '${label}' changes`,
          source: "watch",
          trust: "untrusted",
          routineAuthorityCeiling: occ.authorityCeiling,
          payloadText: JSON.stringify(parsed.delta),
          payloadSha256: null,
        });
        return framed.externalDataBlock
          ? `${framed.instructionBlock}\n\n${framed.externalDataBlock}`
          : framed.instructionBlock;
      }
    } catch (err) {
      console.error("Failed to parse occurrence payloadJson", err);
    }
    return `Execute routine '${occ.routineId}' for source '${occ.source}'`;
  }

  private async dispatchClaimedOccurrenceDefault(
    item: ClaimedOutboxItem,
  ): Promise<OccurrenceDispatchOutcome> {
    const occ = item.occurrence;
    const existing = this.runRuntime.getRun(occ.runId);
    if (
      existing &&
      existing.state !== "QUEUED" &&
      existing.state !== "PRECHECK" &&
      existing.state !== "RUNNING"
    ) {
      return "completed";
    }
    if (!isRoutineActiveForOutboxDispatch(this.db, occ.botId, occ.routineId)) {
      return "failed";
    }
    const botRow = this.db
      .prepare("SELECT policy_epoch, state FROM bots WHERE bot_id = ?")
      .get(occ.botId) as { policy_epoch?: number; state?: string } | undefined;
    if (botRow?.state !== "active") {
      return "failed";
    }
    if (this.hasModelExecutorConfig || this.modelExecutorOption !== undefined) {
      let executor: BotModelExecutor | undefined;
      try {
        executor = this.resolveModelExecutor(occ.botId);
      } catch (err) {
        const code = (err as { readonly code?: unknown } | null)?.code;
        if (code === "runner_unavailable" || code === "no_provider_available") {
          return "retry";
        }
        return "failed";
      }
      if (!executor) {
        return "retry";
      }
      const prompt = this.extractOccurrencePrompt(occ);
      const res = await executeBotRunLive({
        db: this.db,
        botId: occ.botId,
        actorId: occ.source,
        prompt,
        runId: occ.runId,
        chainId: occ.occurrenceId,
        routineId: occ.routineId,
        occurrenceId: occ.occurrenceId,
        taint: occ.taint === 1,
        authorityCeiling: occ.authorityCeiling,
        modelExecutor: executor,
        vault: this.vault,
        broadcaster: this.broadcaster,
        now: () => this.clock.nowMs(),
      });
      if (res.ok) {
        return "completed";
      }
      if (
        res.code === "bot_busy" ||
        res.code === "bot_concurrency_limit" ||
        res.code === "no_provider_available" ||
        res.code === "runner_unavailable"
      ) {
        return "retry";
      }
      return "failed";
    }
    if (!existing) {
      this.runRuntime.createRun({
        runId: occ.runId,
        botId: occ.botId,
        domain: "custom",
        chainId: occ.occurrenceId,
        routineId: occ.routineId,
        rootPrincipal: occ.source,
        taint: occ.taint === 1,
        authorityCeiling: occ.authorityCeiling,
        policyEpoch: typeof botRow.policy_epoch === "number" ? botRow.policy_epoch : 1,
      });
    }
    if (this.onRunQueued && (!existing || existing.state === "QUEUED")) {
      await this.onRunQueued(occ.runId);
    }
    return "completed";
  }

  private async pollActiveCodingDelegations(limit: number): Promise<number> {
    if (!this.delegationManager) return 0;
    const rows = this.db
      .prepare(
        `SELECT r.run_id, r.bot_id, d.delegation_id, d.step_id
         FROM bot_runs r
         JOIN af_delegations d ON d.run_id = r.run_id
         WHERE r.state = 'WAITING_DELEGATION'
           AND (
             (d.status IN ('PENDING', 'RUNNING') AND d.af_run_id IS NOT NULL)
             OR d.status IN ('DONE_VERIFIED', 'FAILED', 'CANCELLED')
           )
         ORDER BY r.updated_at ASC
         LIMIT ?`,
      )
      .all(limit) as Array<{
      readonly run_id: string;
      readonly bot_id: string;
      readonly delegation_id: string;
      readonly step_id: string;
    }>;
    let resolved = 0;
    for (const row of rows) {
      if (this.estop.isEstopped()) break;
      try {
        const verified = await this.delegationManager.verifyCompletion(row.delegation_id);
        if (verified.status === "RUNNING") continue;
        const bot = this.botStore.getBot(row.bot_id);
        if (!bot) continue;
        const prompt = `Coding delegation ${row.delegation_id}`;
        const outcome = finalizeCodingDelegationOutcome({
          db: this.db,
          bot,
          runId: row.run_id,
          stepId: row.step_id,
          prompt,
          verified,
          vault: this.vault,
          broadcaster: this.broadcaster,
          now: () => this.clock.nowMs(),
        });
        if (outcome) {
          resolved += 1;
        }
      } catch (err) {
        console.error("Failed to poll coding delegation", row.delegation_id, err);
      }
    }
    return resolved;
  }

  private async deliverWorkflowHandoff(event: WorkflowHandoffDispatchEvent): Promise<void> {
    if (this.onHandoffDispatched) {
      await this.onHandoffDispatched(event);
    }
    if (this.onWorkflowHandoffDispatched) {
      await this.onWorkflowHandoffDispatched(event);
    }
  }

  private async dispatchPendingHandoffs(nowMs: number): Promise<number> {
    let dispatched = 0;
    const rows = this.db
      .prepare(
        `SELECT handoff_id, workflow_run_id, step_index, generation, kind
         FROM workflow_handoffs
         WHERE state = 'queued' AND deadline_at > ?
         ORDER BY created_at ASC
         LIMIT 25`,
      )
      .all(nowMs) as unknown as Array<{
      readonly handoff_id: string;
      readonly workflow_run_id: string;
      readonly step_index: number;
      readonly generation: number;
      readonly kind: HandoffKind;
    }>;
    for (const row of rows) {
      if (this.estop.isEstopped()) break;
      const moved = this.handoffDispatch.dispatchHandoff(row.handoff_id, row.generation, nowMs);
      if (moved) {
        dispatched += 1;
        const parentWorkflowRunId = row.workflow_run_id.endsWith(":exec")
          ? row.workflow_run_id.slice(0, -":exec".length)
          : undefined;
        await this.deliverWorkflowHandoff({
          handoffId: row.handoff_id,
          workflowRunId: row.workflow_run_id,
          parentWorkflowRunId,
          stepIndex: row.step_index,
          generation: row.generation,
          kind: row.kind,
        });
      }
    }
    return dispatched;
  }

  async resumeWorkflowHandoff(input: {
    readonly workflowRunId: string;
    readonly handoffId: string;
    readonly generation: number;
    readonly rawToken: string;
    readonly output: unknown;
    readonly nowMs?: number;
  }): Promise<WorkflowExecutionOutcome> {
    if (this.estop.isEstopped()) {
      throw new Error("E_ESTOP_ACTIVE");
    }
    if (!this.workflowRunner || !this.resolveWorkflowDefinition) {
      throw new Error("E_WORKFLOW_RUNNER_UNCONFIGURED");
    }
    const nowMs = input.nowMs ?? this.clock.nowMs();
    const runRow = this.db
      .prepare("SELECT workflow_id FROM workflow_runs WHERE workflow_run_id = ?")
      .get(input.workflowRunId) as { workflow_id?: string } | undefined;
    if (!runRow?.workflow_id) {
      throw new Error("E_WORKFLOW_RUN_NOT_FOUND");
    }
    const definition = this.resolveWorkflowDefinition(runRow.workflow_id);
    if (!definition) {
      throw new Error("E_WORKFLOW_DEFINITION_NOT_FOUND");
    }
    const outcome = await this.workflowRunner.resumeAfterHandoff({
      workflowRunId: input.workflowRunId,
      definition,
      handoffId: input.handoffId,
      generation: input.generation,
      rawToken: input.rawToken,
      output: input.output,
      nowMs,
    });
    const parentWorkflowRunId = input.workflowRunId.endsWith(":exec")
      ? input.workflowRunId.slice(0, -":exec".length)
      : undefined;
    if (parentWorkflowRunId) {
      syncParentWorkflowRunRow(this.db, parentWorkflowRunId, outcome.run);
    }
    if (outcome.pendingHandoff && !this.estop.isEstopped()) {
      this.handoffDispatch.dispatchHandoff(
        outcome.pendingHandoff.handoffId,
        outcome.pendingHandoff.generation,
        nowMs,
      );
      await this.deliverWorkflowHandoff({
        handoffId: outcome.pendingHandoff.handoffId,
        workflowRunId: outcome.run.workflowRunId,
        parentWorkflowRunId,
        stepIndex: outcome.run.currentStepIndex,
        generation: outcome.pendingHandoff.generation,
        kind: outcome.pendingHandoff.kind,
        rawToken: outcome.pendingHandoff.rawToken,
      });
    }
    return outcome;
  }

  private async progressPendingWorkflowRuns(nowMs: number): Promise<number> {
    if (!this.workflowRunner || !this.resolveWorkflowDefinition) return 0;
    let progressed = 0;
    const rows = this.db
      .prepare(
        `SELECT workflow_run_id, workflow_id, state_json, taint, authority_ceiling, policy_epoch
         FROM workflow_runs
         WHERE status = 'PENDING' AND workflow_run_id NOT LIKE '%:exec'
         ORDER BY created_at ASC
         LIMIT 10`,
      )
      .all() as unknown as Array<{
      readonly workflow_run_id: string;
      readonly workflow_id: string;
      readonly state_json: string;
      readonly taint: number;
      readonly authority_ceiling: number;
      readonly policy_epoch: number;
    }>;
    for (const row of rows) {
      if (this.estop.isEstopped()) break;
      const definition = this.resolveWorkflowDefinition(row.workflow_id);
      if (!definition) continue;
      const claimed = this.db
        .prepare(
          "UPDATE workflow_runs SET status = 'RUNNING', updated_at = ? WHERE workflow_run_id = ? AND status = 'PENDING'",
        )
        .run(nowMs, row.workflow_run_id);
      if (Number(claimed.changes) !== 1) continue;
      let initialState: Record<string, unknown> = {};
      try {
        const parsed = JSON.parse(row.state_json) as unknown;
        if (parsed !== null && typeof parsed === "object" && !Array.isArray(parsed)) {
          initialState = parsed as Record<string, unknown>;
        }
      } catch {
        initialState = {};
      }
      let execResult: WorkflowExecutionOutcome;
      try {
        execResult = await this.workflowRunner.startRun({
          workflowRunId: `${row.workflow_run_id}:exec`,
          definition,
          initialState,
          taint: row.taint === 1 ? 1 : 0,
          authorityCeiling: row.authority_ceiling,
          policyEpoch: row.policy_epoch,
          nowMs,
        });
      } catch (err) {
        this.db
          .prepare(
            "UPDATE workflow_runs SET status = 'FAILED', updated_at = ? WHERE workflow_run_id = ? AND status = 'RUNNING'",
          )
          .run(this.clock.nowMs(), row.workflow_run_id);
        throw err;
      }
      syncParentWorkflowRunRow(this.db, row.workflow_run_id, execResult.run);
      if (execResult.pendingHandoff && !this.estop.isEstopped()) {
        this.handoffDispatch.dispatchHandoff(
          execResult.pendingHandoff.handoffId,
          execResult.pendingHandoff.generation,
          nowMs,
        );
        await this.deliverWorkflowHandoff({
          handoffId: execResult.pendingHandoff.handoffId,
          workflowRunId: execResult.run.workflowRunId,
          parentWorkflowRunId: row.workflow_run_id,
          stepIndex: execResult.run.currentStepIndex,
          generation: execResult.pendingHandoff.generation,
          kind: execResult.pendingHandoff.kind,
          rawToken: execResult.pendingHandoff.rawToken,
        });
      }
      progressed += 1;
    }
    return progressed;
  }

  async drainOnce(): Promise<{
    readonly claimedDeliveries: number;
    readonly completedDeliveries: number;
    readonly expiredHandoffs: number;
    readonly dispatchedHandoffs: number;
    readonly advancedQueuedRuns: number;
    readonly progressedWorkflows: number;
    readonly polledMcpTasks: number;
  }> {
    if (this.draining || this.estop.isEstopped()) {
      return {
        claimedDeliveries: 0,
        completedDeliveries: 0,
        expiredHandoffs: 0,
        dispatchedHandoffs: 0,
        advancedQueuedRuns: 0,
        progressedWorkflows: 0,
        polledMcpTasks: 0,
      };
    }
    this.draining = true;
    try {
      const nowMs = this.clock.nowMs();
      let expiredCount = 0;
      this.handoffDispatch.sweepExpiredHandoffs(nowMs, () => {
        expiredCount += 1;
      });
      const dispatchedHandoffs = await this.dispatchPendingHandoffs(nowMs);
      const progressedWorkflows = await this.progressPendingWorkflowRuns(nowMs);
      if (this.subscriptions && this.triggerPipeline) {
        await pollDueScheduledBotRoutines({
          db: this.db,
          subscriptions: this.subscriptions,
          triggerPipeline: this.triggerPipeline,
          nowMs,
          isEstopped: () => this.estop.isEstopped(),
        });
      }

      const canClaimOutbox =
        this.onOccurrenceClaimed !== undefined ||
        !this.hasModelExecutorConfig ||
        this.resolveModelExecutor() !== undefined;
      const claimed = canClaimOutbox
        ? this.outbox.claimNextDue({
            consumerId: this.consumerOwnerId,
            leaseMs: 30_000,
            nowMs,
          })
        : null;

      let claimedDeliveries = 0;
      let completedDeliveries = 0;
      this.notifiedRunIds.clear();
      if (claimed) {
        claimedDeliveries = 1;
        let outcome: OccurrenceDispatchOutcome;
        try {
          if (this.onOccurrenceClaimed) {
            outcome = await this.onOccurrenceClaimed(claimed);
          } else {
            outcome = await this.dispatchClaimedOccurrenceDefault(claimed);
            this.notifiedRunIds.add(claimed.occurrence.runId);
          }
        } catch {
          outcome = "retry";
        }

        if (outcome === "completed") {
          const acked = this.outbox.completeDelivery({
            deliveryId: claimed.delivery.deliveryId,
            consumerId: this.consumerOwnerId,
            nowMs: this.clock.nowMs(),
          });
          if (acked) completedDeliveries = 1;
        } else {
          this.outbox.failDelivery({
            deliveryId: claimed.delivery.deliveryId,
            consumerId: this.consumerOwnerId,
            nowMs: this.clock.nowMs(),
            retryable: outcome === "retry",
          });
        }
      }

      let advancedQueuedRuns = 0;
      for (const queuedRunId of this.listQueuedRuns(25)) {
        if (this.estop.isEstopped()) break;
        if (this.advanceQueuedRunToPrecheck(queuedRunId)) {
          advancedQueuedRuns += 1;
          if (this.onRunQueued && !this.notifiedRunIds.has(queuedRunId)) {
            await this.onRunQueued(queuedRunId);
          }
        }
      }

      let polledMcpTasks = 0;
      if (this.mcpTasksRuntime && !this.estop.isEstopped()) {
        const mcpRes = await this.mcpTasksRuntime.pollDueTasks({
          maxBatch: 25,
          isShimAvailable: this.isShimAvailable,
        });
        polledMcpTasks = mcpRes.polled;
      }

      if (this.delegationManager && !this.estop.isEstopped()) {
        await this.pollActiveCodingDelegations(25);
      }

      if (this.flushShimTelemetry && nowMs - this.lastShimFlushAtMs >= this.shimFlushIntervalMs) {
        this.lastShimFlushAtMs = nowMs;
        this.flushShimTelemetry();
      }

      return {
        claimedDeliveries,
        completedDeliveries,
        expiredHandoffs: expiredCount,
        dispatchedHandoffs,
        advancedQueuedRuns,
        progressedWorkflows,
        polledMcpTasks,
      };
    } finally {
      this.draining = false;
    }
  }

  assembleTurnContext(opts: {
    readonly runId: string;
    readonly botId: string;
    readonly baseSystemPrompt: string;
  }): RunDriverTurnContext {
    const existing = this.runPrefixes.get(opts.runId);
    if (existing) {
      return existing;
    }
    const classBEnabled = this.isClassBEnabled();
    const discovery = this.skillLoader.buildDiscoveryIndex(opts.botId);
    const metaToolDefs = this.toolCatalog.getStaticMetaTools();
    const tools = [...PROGRESSIVE_SKILL_META_TOOLS, ...metaToolDefs.map((def) => def.name)];
    const systemPrompt = `${opts.baseSystemPrompt}\n\n${discovery.formattedIndex}`;
    const prefixSha256 = createHash("sha256")
      .update(
        stableStringify({
          systemPrompt,
          discoveryIndexSha256: discovery.indexSha256,
          tools,
        }),
        "utf8",
      )
      .digest("hex");
    const frozen: RunDriverTurnContext = Object.freeze({
      runId: opts.runId,
      botId: opts.botId,
      systemPrompt,
      discoveryIndexText: discovery.formattedIndex,
      discoveryIndexBytes: discovery.indexBytes,
      discoveryIndexSha256: discovery.indexSha256,
      tools,
      prefixSha256,
      classBEnabled,
    });
    this.runPrefixes.set(opts.runId, frozen);
    return frozen;
  }

  closeRun(runId: string): void {
    this.runPrefixes.delete(runId);
    this.toolCatalog.clearRun(runId);
  }
}

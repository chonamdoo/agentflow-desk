import { createHash } from "node:crypto";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import type { HostMode } from "@codeden/contracts";
import {
  type HandoffKind,
  MEDIA_JOB_DEADLINE_MS,
  PROGRESSIVE_SKILL_META_TOOLS,
  stableStringify,
  type WorkflowDefinition,
  type WorkflowRunRecord,
} from "@codeden/contracts/bots";
import type { BotRealtimeBroadcaster } from "../../realtime/bot-events";
import { appendInternalNonDisclosureRule } from "../../security/internal-disclosure-guard";
import {
  cronError,
  inQuietHours,
  machineTimezone,
  nextOccurrence,
} from "../../services/automations/cron";
import type { AfDelegationManager } from "../af-delegation/af-delegation";
import type { BotBrowserManager } from "../browser/manager";
import { registerBotBrowserCatalogTools } from "../browser/tools";
import type {
  MediaJobPollerPort,
  MediaJobPollReadyResult,
  MediaJobPollResult,
  MediaSlotEffectRow,
} from "../content/media-recovery";
import { isHttpMediaEffect, type MediaSlotLedger } from "../content/media-slot-ledger";
import { consumeApprovalRecord, createApprovalRequestRecord } from "../core/bot-approvals-store";
import { BotStore } from "../core/bot-store";
import type { OutboundMcpClient } from "../mcp-client";
import {
  type HandleMcpTasksEstopResult,
  McpTasksRuntime,
  type ReconcileRestoreMcpTasksResult,
} from "../mcp-tasks";
import { type ArtifactVault, MediaProbePayloadSchema } from "../receipts/receipt-validators";
import {
  type MissedPolicy,
  type PowerStateSnapshot,
  RoutinePowerGate,
} from "../routines/power-gate";
import { frameExternalData, type TriggerPipeline } from "../routines/trigger-pipeline";
import {
  type BotMediaExecutionOptions,
  type BotModelExecutor,
  executeBotRunLive,
  finalizeCodingDelegationOutcome,
} from "../runtime/bot-live-run";
import { storeDeliverableArtifact } from "../runtime/bot-run-shared";
import { BotRunRuntime, runInSavepointTx, TERMINAL_BOT_RUN_STATES } from "../runtime/run-fsm";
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

export type { MediaJobPollerPort, MediaJobPollReadyResult, MediaJobPollResult, MediaSlotEffectRow };

export type OccurrenceDispatchOutcome = "completed" | "retry" | "failed";

export interface ReconcileUncertainMediaRunsResult {
  readonly inspectedRuns: number;
  readonly transitionedRunIds: readonly string[];
}

const MEDIA_JOB_POLL_TIMEOUT_MS = 5_000;
const MEDIA_JOB_ESTOP_CANCEL_TIMEOUT_MS = 2_000;
const MEDIA_JOB_BACKOFF_BASE_MS = 2_000;
const MEDIA_JOB_BACKOFF_MAX_MS = 30_000;

const ALLOWED_MEDIA_POLL_FAILURE_CODES: ReadonlySet<string> = new Set([
  "venice_failed",
  "venice_error",
  "venice_cancelled",
  "venice_expired",
  "venice_http_4xx",
  "venice_invalid_poll_body",
  "venice_unknown_poll_status",
  "venice_completed_without_media",
  "venice_poll_unsupported_kind",
  "missing_remote_job_id",
  "media_binding_snapshot_missing",
  "media_binding_mutated",
  "media_binding_unavailable",
  "poll_exception",
  "provider_job_failed",
  "media_job_failed",
]);

function normalizeMediaPollFailureCode(rawCode: string): string {
  const normalized = rawCode.trim().toLowerCase();
  return ALLOWED_MEDIA_POLL_FAILURE_CODES.has(normalized) ? normalized : "media_job_failed";
}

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
  readonly mediaSlotLedger?: MediaSlotLedger;
  readonly mediaJobPoller?: MediaJobPollerPort;
  readonly mediaJobDeadlineMs?: number;
  readonly media?: BotMediaExecutionOptions;
  readonly flushShimTelemetry?: () => number | undefined;
  readonly shimFlushIntervalMs?: number;
  readonly consumerOwnerId?: string;
  readonly hostMode?: () => HostMode;
  readonly headlessHost?: boolean;
  readonly powerGate?: RoutinePowerGate;
  readonly powerState?: () => PowerStateSnapshot;
  readonly onOccurrenceClaimed?: (
    item: ClaimedOutboxItem,
  ) => OccurrenceDispatchOutcome | Promise<OccurrenceDispatchOutcome>;
  readonly onRunQueued?: (runId: string) => void | Promise<void>;
  readonly botBrowserManager?: BotBrowserManager;
}

function hasDriverTable(db: DatabaseSync, tableName: string): boolean {
  return Boolean(
    db
      .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?")
      .get(tableName),
  );
}

function parseMissedPolicy(raw: unknown): MissedPolicy {
  if (raw === "skip" || raw === "run_once_on_wake" || raw === "catch_up") {
    return raw;
  }
  return "run_once_on_wake";
}

function collectDueTickTimes(
  cronExpr: string,
  timezone: string,
  firstDueMs: number,
  nowMs: number,
  limit = 64,
): number[] {
  const ticks: number[] = [];
  let cursor = firstDueMs;
  while (cursor <= nowMs && ticks.length < limit) {
    ticks.push(cursor);
    const next = nextOccurrence(cronExpr, timezone, new Date(cursor));
    if (!next) break;
    const nextMs = next.getTime();
    if (nextMs <= cursor) break;
    cursor = nextMs;
  }
  return ticks;
}

export async function pollDueScheduledBotRoutines(opts: {
  readonly db: DatabaseSync;
  readonly subscriptions: SubscriptionManager;
  readonly triggerPipeline: TriggerPipeline;
  readonly nowMs: number;
  readonly isEstopped?: () => boolean;
  readonly hostMode?: () => HostMode;
  readonly headlessHost?: boolean;
  readonly powerGate?: RoutinePowerGate;
  readonly powerState?: () => PowerStateSnapshot;
}): Promise<number> {
  if (opts.isEstopped?.()) return 0;
  if (opts.hostMode && opts.hostMode() !== "normal") return 0;
  if (!hasDriverTable(opts.db, "bot_watch_cursors") || !hasDriverTable(opts.db, "bots")) {
    return 0;
  }
  const powerGate = opts.powerGate ?? new RoutinePowerGate();
  const powerSnapshot: PowerStateSnapshot = opts.powerState
    ? opts.powerState()
    : {
        profile: opts.headlessHost ? "always_on" : "laptop",
        onAcPower: true,
        batteryPercent: null,
        lowPowerMode: false,
      };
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
    if (opts.hostMode && opts.hostMode() !== "normal") break;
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
        : machineTimezone();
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
    const quietRaw =
      meta.quietHours && typeof meta.quietHours === "object" && !Array.isArray(meta.quietHours)
        ? (meta.quietHours as { start?: unknown; end?: unknown; timezone?: unknown })
        : null;
    if (
      quietRaw &&
      typeof quietRaw.start === "string" &&
      typeof quietRaw.end === "string" &&
      inQuietHours(
        {
          start: quietRaw.start,
          end: quietRaw.end,
          ...(typeof quietRaw.timezone === "string" ? { timezone: quietRaw.timezone } : {}),
        },
        new Date(opts.nowMs),
        tz,
      )
    ) {
      const nextDueMs =
        nextOccurrence(cronRaw, tz, new Date(Math.max(opts.nowMs, dueAtMs)))?.getTime() ?? null;
      runInSavepointTx(opts.db, () => {
        const nextMeta = { ...meta, nextRunAtMs: nextDueMs, lastTickResult: "quiet_hours" };
        const nextWatermarkJson = JSON.stringify({ ...parsedWatermark, routineMeta: nextMeta });
        opts.db
          .prepare(
            "UPDATE bot_watch_cursors SET watermark_json = ?, updated_at = ? WHERE watch_id = ?",
          )
          .run(nextWatermarkJson, opts.nowMs, row.watch_id);
      });
      continue;
    }
    const routinePowerSpec = {
      routineId: row.routine_id,
      missedPolicy: parseMissedPolicy(meta.missedPolicy),
      maxCatchUp:
        typeof meta.maxCatchUp === "number" && Number.isFinite(meta.maxCatchUp)
          ? Math.max(1, Math.min(10, Math.trunc(meta.maxCatchUp)))
          : 1,
      critical: meta.critical === true,
    };
    const powerDecision = powerGate.evaluateDispatch(routinePowerSpec, powerSnapshot);
    if (!powerDecision.allowDispatch) {
      continue;
    }
    const scheduledTickTimes = collectDueTickTimes(cronRaw, tz, dueAtMs, opts.nowMs);
    const wakePlan = powerGate.planWakeCoalesce({
      routine: routinePowerSpec,
      profile: powerSnapshot.profile,
      scheduledTickTimes,
      wokeAtMs: opts.nowMs,
    });
    if (wakePlan.dispatchCount === 0) {
      const nextDueMs =
        nextOccurrence(cronRaw, tz, new Date(Math.max(opts.nowMs, dueAtMs)))?.getTime() ?? null;
      runInSavepointTx(opts.db, () => {
        const nextMeta = { ...meta, nextRunAtMs: nextDueMs, lastTickResult: "missed_skipped" };
        const nextWatermarkJson = JSON.stringify({ ...parsedWatermark, routineMeta: nextMeta });
        opts.db
          .prepare(
            "UPDATE bot_watch_cursors SET watermark_json = ?, updated_at = ? WHERE watch_id = ?",
          )
          .run(nextWatermarkJson, opts.nowMs, row.watch_id);
      });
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
    let latestDispatchMs = dueAtMs;
    for (const dispatchAtMs of wakePlan.dispatchTimes) {
      if (dispatchAtMs > latestDispatchMs) latestDispatchMs = dispatchAtMs;
      const blockerRunKey = `${row.bot_id}:${row.routine_id}:${dispatchAtMs}`;
      powerGate.acquireBlocker(blockerRunKey, routinePowerSpec, powerSnapshot);
      try {
        const pushRes = await sub.push({
          triggerId: `sched_${row.routine_id}_${dispatchAtMs}`,
          dedupKey: `sched:${row.bot_id}:${row.routine_id}:${dispatchAtMs}`,
          payloadText: JSON.stringify({
            routineId: row.routine_id,
            scheduledForMs: dispatchAtMs,
            instruction,
            ...(typeof meta.workflowId === "string" ? { workflowId: meta.workflowId } : {}),
            ...(Array.isArray(meta.skillIds) ? { skillIds: meta.skillIds } : {}),
          }),
        });
        if (pushRes.delivered && pushRes.outcome.accepted) {
          dispatched += 1;
        }
      } finally {
        powerGate.releaseBlocker(blockerRunKey);
      }
    }
    const nextDueMs =
      nextOccurrence(cronRaw, tz, new Date(Math.max(opts.nowMs, latestDispatchMs)))?.getTime() ??
      null;
    runInSavepointTx(opts.db, () => {
      const nextMeta = { ...meta, nextRunAtMs: nextDueMs };
      const nextWatermarkJson = JSON.stringify({ ...parsedWatermark, routineMeta: nextMeta });
      opts.db
        .prepare(
          "UPDATE bot_watch_cursors SET watermark_json = ?, updated_at = ? WHERE watch_id = ?",
        )
        .run(nextWatermarkJson, opts.nowMs, row.watch_id);
    });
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
  private readonly mediaSlotLedger?: MediaSlotLedger;
  private readonly mediaJobPoller?: MediaJobPollerPort;
  private readonly botBrowserManager?: BotBrowserManager;
  private readonly mediaJobDeadlineMs: number;
  private readonly media?: BotMediaExecutionOptions;
  private readonly mediaJobBackoff = new Map<
    string,
    { readonly nextPollAtMs: number; readonly lastPolledAtMs: number; readonly attempts: number }
  >();
  private readonly verifiedMediaHeaders = new Map<
    string,
    { readonly vaultRef: string; readonly bytes: Buffer; readonly sha256: string } | null
  >();
  private mediaPollAbortController = new AbortController();
  private readonly flushShimTelemetry?: () => number | undefined;
  private readonly shimFlushIntervalMs: number;
  private lastShimFlushAtMs = 0;
  private readonly notifiedRunIds = new Set<string>();
  private readonly onOccurrenceClaimed?: (
    item: ClaimedOutboxItem,
  ) => OccurrenceDispatchOutcome | Promise<OccurrenceDispatchOutcome>;
  private readonly onRunQueued?: (runId: string) => void | Promise<void>;
  private readonly hostMode?: () => HostMode;
  private readonly headlessHost: boolean;
  private readonly powerGate: RoutinePowerGate;
  private readonly powerState?: () => PowerStateSnapshot;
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
    this.mediaSlotLedger = opts.mediaSlotLedger;
    this.mediaJobPoller = opts.mediaJobPoller;
    this.mediaJobDeadlineMs = Math.max(1, opts.mediaJobDeadlineMs ?? MEDIA_JOB_DEADLINE_MS);
    this.media = opts.media;
    this.flushShimTelemetry = opts.flushShimTelemetry;
    this.shimFlushIntervalMs = Math.max(0, opts.shimFlushIntervalMs ?? 5_000);
    this.hostMode = opts.hostMode;
    this.headlessHost = opts.headlessHost ?? false;
    this.powerGate = opts.powerGate ?? new RoutinePowerGate();
    this.powerState = opts.powerState;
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
    const runtimeVault: ArtifactVault = {
      get: (vaultRef: string) => {
        if (this.verifiedMediaHeaders.has(vaultRef)) {
          return this.verifiedMediaHeaders.get(vaultRef) ?? null;
        }
        return opts.vault ? opts.vault.get(vaultRef) : null;
      },
    };
    this.runRuntime = new BotRunRuntime(this.db, {
      vault: runtimeVault,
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
    this.botBrowserManager = opts.botBrowserManager;
    if (opts.botBrowserManager) {
      registerBotBrowserCatalogTools(this.toolCatalog, {
        manager: opts.botBrowserManager,
        db: this.db,
        broadcaster: opts.broadcaster,
        now: () => this.clock.nowMs(),
      });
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

  getBotBrowserManager(): BotBrowserManager | undefined {
    return this.botBrowserManager;
  }

  private abortActiveMediaPolls(reason: string): void {
    if (!this.mediaPollAbortController.signal.aborted) {
      this.mediaPollAbortController.abort(new Error(reason));
    }
    this.mediaPollAbortController = new AbortController();
    this.mediaJobBackoff.clear();
  }

  private async cancelSingleMediaEffectBounded(
    effect: MediaSlotEffectRow,
    timeoutMs: number,
  ): Promise<boolean> {
    const cancelEffect = this.mediaJobPoller?.cancelEffect;
    if (!cancelEffect) {
      return false;
    }
    let timer: ReturnType<typeof setTimeout> | null = null;
    try {
      const result = await Promise.race([
        cancelEffect(effect, { timeoutMs }).catch(() => false),
        new Promise<boolean>((resolve) => {
          timer = setTimeout(() => resolve(false), timeoutMs);
          timer.unref?.();
        }),
      ]);
      return Boolean(result);
    } catch {
      return false;
    } finally {
      if (timer !== null) {
        clearTimeout(timer);
      }
    }
  }

  async handleEstop(opts?: {
    readonly preQuarantinedMediaEffects?: readonly MediaSlotEffectRow[];
  }): Promise<HandleMcpTasksEstopResult | null> {
    this.abortActiveMediaPolls("E_ESTOP");
    this.subscriptions?.abortAll("estop");
    await this.botBrowserManager?.killAll("E_ESTOP");

    if (this.mediaSlotLedger && hasDriverTable(this.db, "bot_external_effects")) {
      const byEffectId = new Map<string, MediaSlotEffectRow>();
      for (const effect of this.mediaSlotLedger
        .listByStates(["reserved", "submitted"])
        .filter(isHttpMediaEffect)) {
        byEffectId.set(effect.effectId, effect);
      }
      for (const effect of opts?.preQuarantinedMediaEffects ?? []) {
        if (isHttpMediaEffect(effect) && !byEffectId.has(effect.effectId)) {
          byEffectId.set(effect.effectId, effect);
        }
      }
      for (const effect of byEffectId.values()) {
        if (effect.remoteJobId && effect.remoteJobId.trim().length > 0) {
          await this.cancelSingleMediaEffectBounded(effect, MEDIA_JOB_ESTOP_CANCEL_TIMEOUT_MS);
        }
        const nowMs = this.clock.nowMs();
        const transitioned = runInSavepointTx(this.db, () => {
          const current = this.mediaSlotLedger?.getEffect(effect.effectId);
          if (current && (current.state === "submitted" || current.state === "reserved")) {
            this.mediaSlotLedger?.markUncertain(effect.effectId, { nowMs });
          }
          if (!hasDriverTable(this.db, "bot_runs")) {
            return null;
          }
          const run = this.runRuntime.getRun(effect.runId);
          if (!run || TERMINAL_BOT_RUN_STATES.has(run.state)) {
            return null;
          }
          const updated = this.runRuntime.transitionRun(effect.runId, "ESTOPPED", {
            reasonCode: "E_ESTOP",
            metadata: {
              effectId: effect.effectId,
              remoteJobId: effect.remoteJobId,
            },
          });
          return { previousState: run.state, run: updated };
        });
        if (transitioned) {
          this.broadcaster?.emitBotStatusChanged({
            botId: transitioned.run.botId,
            runId: transitioned.run.runId,
            previousState: transitioned.previousState,
            state: transitioned.run.state,
            reason: "E_ESTOP",
          });
        }
      }
    }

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

  reconcileUncertainMediaRuns(): ReconcileUncertainMediaRunsResult {
    if (!hasDriverTable(this.db, "bot_runs") || !hasDriverTable(this.db, "bot_external_effects")) {
      return { inspectedRuns: 0, transitionedRunIds: [] };
    }

    const candidates = this.db
      .prepare(
        `SELECT r.run_id, r.bot_id, r.state
           FROM bot_runs r
          WHERE r.state IN ('RUNNING', 'WAITING_DELEGATION')
            AND EXISTS (
              SELECT 1
                FROM bot_external_effects e
               WHERE e.run_id = r.run_id
                 AND e.state = 'uncertain'
                 AND substr(e.target_channel, 1, 11) = 'http-media:'
            )
            AND NOT EXISTS (
              SELECT 1
                FROM bot_external_effects e
               WHERE e.run_id = r.run_id
                 AND e.state IN ('reserved', 'submitted')
                 AND substr(e.target_channel, 1, 11) = 'http-media:'
            )
          ORDER BY r.updated_at ASC, r.run_id ASC`,
      )
      .all() as unknown as Array<{
      readonly run_id: string;
      readonly bot_id: string;
      readonly state: string;
    }>;

    const transitionedRuns: Array<{
      readonly botId: string;
      readonly runId: string;
      readonly previousState: string;
    }> = [];

    runInSavepointTx(this.db, () => {
      for (const candidate of candidates) {
        const current = this.runRuntime.getRun(candidate.run_id);
        if (!current || (current.state !== "RUNNING" && current.state !== "WAITING_DELEGATION")) {
          continue;
        }
        const uncertainRows = this.mediaSlotLedger
          ? this.mediaSlotLedger
              .listUncertainEffectsForRun(candidate.run_id)
              .filter(isHttpMediaEffect)
          : (
              this.db
                .prepare(
                  `SELECT effect_id
                     FROM bot_external_effects
                    WHERE run_id = ?
                      AND state = 'uncertain'
                      AND substr(target_channel, 1, 11) = 'http-media:'
                    ORDER BY slot_index ASC, effect_id ASC`,
                )
                .all(candidate.run_id) as unknown as Array<{ readonly effect_id: string }>
            ).map((row) => ({ effectId: row.effect_id }));
        if (uncertainRows.length === 0) {
          continue;
        }
        this.runRuntime.transitionRun(candidate.run_id, "NEEDS_YOU", {
          reasonCode: "uncertain_media_effects_reconcile",
          metadata: {
            uncertainEffectIds: uncertainRows.map((row) => row.effectId),
          },
        });
        transitionedRuns.push({
          botId: current.botId,
          runId: current.runId,
          previousState: current.state,
        });
      }
    });

    for (const moved of transitionedRuns) {
      this.broadcaster?.emitBotStatusChanged({
        botId: moved.botId,
        runId: moved.runId,
        previousState: moved.previousState,
        state: "NEEDS_YOU",
        reason: "uncertain_media_effects_reconcile",
      });
    }

    return {
      inspectedRuns: candidates.length,
      transitionedRunIds: transitionedRuns.map((entry) => entry.runId),
    };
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
    this.abortActiveMediaPolls("driver_stopped");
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
        ...(this.media || this.mediaSlotLedger
          ? {
              media: {
                ...this.media,
                ...(this.mediaSlotLedger && !this.media?.ledger
                  ? { ledger: this.mediaSlotLedger }
                  : {}),
              },
            }
          : {}),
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

  private scheduleMediaJobBackoff(effectId: string, nowMs: number): void {
    const previous = this.mediaJobBackoff.get(effectId);
    const attempts = (previous?.attempts ?? 0) + 1;
    const delayMs = Math.min(
      MEDIA_JOB_BACKOFF_MAX_MS,
      MEDIA_JOB_BACKOFF_BASE_MS * 2 ** (attempts - 1),
    );
    this.mediaJobBackoff.set(effectId, {
      nextPollAtMs: nowMs + delayMs,
      lastPolledAtMs: nowMs,
      attempts,
    });
  }

  private async pollSingleMediaEffect(
    effect: MediaSlotEffectRow,
    timeoutMs: number,
    downloadTimeoutMs: number,
  ): Promise<MediaJobPollResult> {
    if (!this.mediaJobPoller) {
      throw new Error("media_job_poller_unconfigured");
    }
    const callAbort = new AbortController();
    const parentSignal = this.mediaPollAbortController.signal;
    const onParentAbort = () => {
      callAbort.abort(parentSignal.reason ?? new Error("media_poll_aborted"));
    };
    if (parentSignal.aborted) {
      onParentAbort();
    } else {
      parentSignal.addEventListener("abort", onParentAbort, { once: true });
    }
    const outerTimeoutMs = Math.max(timeoutMs, downloadTimeoutMs);
    const timer = setTimeout(() => {
      callAbort.abort(new Error("media_poll_timeout"));
    }, outerTimeoutMs);
    timer.unref?.();
    try {
      return await this.mediaJobPoller.pollEffect(effect, {
        timeoutMs,
        downloadTimeoutMs,
        signal: callAbort.signal,
      });
    } finally {
      clearTimeout(timer);
      parentSignal.removeEventListener("abort", onParentAbort);
    }
  }

  private isValidMediaProbeBlob(bytes: Buffer): boolean {
    try {
      const parsedJson = JSON.parse(bytes.toString("utf8")) as unknown;
      return MediaProbePayloadSchema.safeParse(parsedJson).success;
    } catch {
      return false;
    }
  }

  private prepareMediaDeliverableArtifact(
    ready: MediaJobPollReadyResult,
    deliverableId: string,
  ): { readonly vaultRef: string; readonly artifactSha256: string } {
    if (!this.vault) {
      return { vaultRef: ready.vaultRef, artifactSha256: ready.artifactSha256 };
    }
    const probeCandidate = MediaProbePayloadSchema.safeParse({
      mediaVaultRef: ready.vaultRef,
      mediaSha256: ready.artifactSha256,
      ...ready.payload,
    });
    if (probeCandidate.success) {
      const stored = storeDeliverableArtifact(
        this.vault,
        deliverableId,
        JSON.stringify(probeCandidate.data),
      );
      return { vaultRef: stored.vaultRef, artifactSha256: stored.sha256 };
    }
    if (ready.bytes <= 64 * 1024) {
      const existingBlob = this.vault.get(ready.vaultRef);
      if (existingBlob && this.isValidMediaProbeBlob(existingBlob.bytes)) {
        return { vaultRef: ready.vaultRef, artifactSha256: ready.artifactSha256 };
      }
    }
    return { vaultRef: ready.vaultRef, artifactSha256: ready.artifactSha256 };
  }

  private markMediaEffectUncertainAndPauseRun(
    effect: MediaSlotEffectRow,
    opts: {
      readonly nowMs: number;
      readonly reasonCode: string;
      readonly eventType: string;
      readonly eventPayload: Record<string, unknown>;
    },
  ): void {
    const ledger = this.mediaSlotLedger;
    if (!ledger) return;
    const transitioned = runInSavepointTx(this.db, () => {
      const currentEffect = ledger.getEffect(effect.effectId);
      if (
        !currentEffect ||
        (currentEffect.state !== "submitted" && currentEffect.state !== "reserved")
      ) {
        return null;
      }
      ledger.markUncertain(effect.effectId, { nowMs: opts.nowMs });
      if (!hasDriverTable(this.db, "bot_runs")) {
        return null;
      }
      const run = this.runRuntime.getRun(effect.runId);
      if (!run || TERMINAL_BOT_RUN_STATES.has(run.state)) {
        return null;
      }
      const previousState = run.state;
      const updated =
        run.state === "NEEDS_YOU"
          ? run
          : this.runRuntime.transitionRun(effect.runId, "NEEDS_YOU", {
              reasonCode: opts.reasonCode,
              metadata: opts.eventPayload,
            });
      this.runRuntime.appendEvent(effect.runId, opts.eventType, opts.eventPayload);
      return { previousState, run: updated };
    });
    this.mediaJobBackoff.delete(effect.effectId);
    if (transitioned && transitioned.previousState !== transitioned.run.state) {
      this.broadcaster?.emitBotStatusChanged({
        botId: transitioned.run.botId,
        runId: transitioned.run.runId,
        previousState: transitioned.previousState,
        state: transitioned.run.state,
        reason: opts.reasonCode,
      });
    }
  }

  private async completeReadyMediaJob(
    effect: MediaSlotEffectRow,
    ready: MediaJobPollReadyResult,
    nowMs: number,
  ): Promise<void> {
    const ledger = this.mediaSlotLedger;
    if (!ledger || this.estop.isEstopped()) {
      return;
    }
    const elapsedBeforeCommitMs = nowMs - effect.updatedAt;
    if (elapsedBeforeCommitMs >= this.mediaJobDeadlineMs) {
      this.markMediaEffectUncertainAndPauseRun(effect, {
        nowMs,
        reasonCode: "media_job_deadline_exceeded",
        eventType: "media.job_deadline_exceeded",
        eventPayload: {
          effectId: effect.effectId,
          remoteJobId: effect.remoteJobId,
          deadlineMs: this.mediaJobDeadlineMs,
          elapsedMs: elapsedBeforeCommitMs,
          autoRetryAllowed: false,
        },
      });
      return;
    }
    const deliverableId = `deliv_media_${effect.effectId.slice(0, 24)}`;
    let artifact: { readonly vaultRef: string; readonly artifactSha256: string };
    try {
      artifact = this.prepareMediaDeliverableArtifact(ready, deliverableId);
    } catch {
      this.markMediaEffectUncertainAndPauseRun(effect, {
        nowMs,
        reasonCode: "media_deliverable_preparation_failed",
        eventType: "media.deliverable_failed",
        eventPayload: {
          effectId: effect.effectId,
          remoteJobId: effect.remoteJobId,
          code: "media_deliverable_preparation_failed",
          autoRetryAllowed: false,
        },
      });
      return;
    }

    const maybeStreamingVault = this.vault as
      | (ArtifactVault & {
          verifyFile?: (vaultRef: string) => Promise<{
            readonly vaultRef: string;
            readonly sha256: string;
            readonly bytes: number;
            readonly headerBytes: Buffer;
          } | null>;
        })
      | undefined;
    let cachedMediaRef: string | null = null;
    if (typeof maybeStreamingVault?.verifyFile === "function") {
      try {
        const verified = await maybeStreamingVault.verifyFile(ready.vaultRef);
        this.verifiedMediaHeaders.set(
          ready.vaultRef,
          verified
            ? {
                vaultRef: verified.vaultRef,
                bytes: verified.headerBytes,
                sha256: verified.sha256,
              }
            : null,
        );
        cachedMediaRef = ready.vaultRef;
      } catch {
        this.verifiedMediaHeaders.set(ready.vaultRef, null);
        cachedMediaRef = ready.vaultRef;
      }
    }

    const commitCheckNowMs = this.clock.nowMs();
    const commitCheckElapsedMs = commitCheckNowMs - effect.updatedAt;
    if (commitCheckElapsedMs >= this.mediaJobDeadlineMs) {
      if (cachedMediaRef !== null) {
        this.verifiedMediaHeaders.delete(cachedMediaRef);
      }
      this.markMediaEffectUncertainAndPauseRun(effect, {
        nowMs: commitCheckNowMs,
        reasonCode: "media_job_deadline_exceeded",
        eventType: "media.job_deadline_exceeded",
        eventPayload: {
          effectId: effect.effectId,
          remoteJobId: effect.remoteJobId,
          deadlineMs: this.mediaJobDeadlineMs,
          elapsedMs: commitCheckElapsedMs,
          autoRetryAllowed: false,
        },
      });
      return;
    }

    let committedOutcome: {
      readonly previousState: string;
      readonly runState: string;
      readonly botId: string;
      readonly reason: string;
      readonly validationPassed: boolean;
      readonly signoffApproval?: {
        readonly approvalId: string;
        readonly deliverableId: string;
        readonly policyEpoch: number;
        readonly tainted: boolean;
        readonly expiresAt: number;
      };
    } | null = null;
    try {
      committedOutcome = runInSavepointTx(this.db, () => {
        const currentEffect = ledger.getEffect(effect.effectId);
        if (currentEffect?.state !== "submitted") {
          return null;
        }
        if (hasDriverTable(this.db, "bot_runs")) {
          const preRun = this.runRuntime.getRun(effect.runId);
          if (!preRun || TERMINAL_BOT_RUN_STATES.has(preRun.state)) {
            ledger.markUncertain(effect.effectId, { nowMs: commitCheckNowMs });
            return null;
          }
          if (hasDriverTable(this.db, "bots")) {
            const botBeforeCommit = this.botStore.getBot(preRun.botId);
            if (botBeforeCommit && botBeforeCommit.policyEpoch !== preRun.policyEpoch) {
              ledger.markUncertain(effect.effectId, { nowMs: commitCheckNowMs });
              const previousState = preRun.state;
              const epochPayload = {
                effectId: effect.effectId,
                remoteJobId: effect.remoteJobId,
                runPolicyEpoch: preRun.policyEpoch,
                botPolicyEpoch: botBeforeCommit.policyEpoch,
                autoRetryAllowed: false,
              };
              const paused =
                preRun.state === "NEEDS_YOU"
                  ? preRun
                  : this.runRuntime.transitionRun(effect.runId, "NEEDS_YOU", {
                      reasonCode: "policy_epoch_changed",
                      metadata: epochPayload,
                    });
              this.runRuntime.appendEvent(effect.runId, "media.policy_epoch_changed", epochPayload);
              return {
                previousState,
                runState: paused.state,
                botId: paused.botId,
                reason: "policy_epoch_changed",
                validationPassed: false,
              };
            }
          }
        }
        ledger.markCommitted(effect.effectId, {
          remoteReceiptId: ready.receiptId,
          confirmedCostMicros: ready.confirmedCostMicros,
          remoteJobId: effect.remoteJobId,
          nowMs: commitCheckNowMs,
        });
        if (!hasDriverTable(this.db, "bot_runs")) {
          return null;
        }
        const run = this.runRuntime.getRun(effect.runId);
        if (!run || TERMINAL_BOT_RUN_STATES.has(run.state)) {
          return null;
        }
        const previousState = run.state;
        if (run.state === "WAITING_DELEGATION") {
          this.runRuntime.transitionRun(effect.runId, "RUNNING", {
            reasonCode: "media_job_ready",
            metadata: {
              effectId: effect.effectId,
              receiptId: ready.receiptId,
            },
          });
        }
        const existingDeliverable = this.runRuntime.getDeliverable(deliverableId);
        const draft =
          existingDeliverable ??
          this.runRuntime.registerDeliverableDraft({
            deliverableId,
            runId: effect.runId,
            type: "media",
            vaultRef: artifact.vaultRef,
            artifactSha256: artifact.artifactSha256,
            required: true,
            signoffRequired: true,
          });
        const runningNow = this.runRuntime.requireRun(effect.runId);
        if (runningNow.state === "RUNNING") {
          this.runRuntime.transitionRun(effect.runId, "VERIFYING", {
            reasonCode: "media_deliverable_verifying",
            metadata: {
              effectId: effect.effectId,
              deliverableId: draft.deliverableId,
            },
          });
        }
        const validation =
          draft.receiptState === "DRAFT"
            ? this.runRuntime.validateDeliverable(draft.deliverableId, {
                requireAudioTrack: ready.requireAudioTrack,
                trustedProbeSha256: artifact.artifactSha256,
              })
            : null;
        if (!validation || validation.result.pass) {
          if (this.vault && hasDriverTable(this.db, "bot_run_steps")) {
            const boundStep = this.db
              .prepare(
                `SELECT step_id
                   FROM bot_run_steps
                  WHERE run_id = ?
                    AND output_ref = ?
                    AND side_effect = 1
                    AND state = 'succeeded'
                  LIMIT 1`,
              )
              .get(effect.runId, `media:${effect.effectId}`) as
              | { readonly step_id?: string }
              | undefined;
            const extReceiptId = `deliv_ext_${effect.effectId.slice(0, 24)}`;
            if (boundStep?.step_id && !this.runRuntime.getDeliverable(extReceiptId)) {
              const targetParts = effect.targetChannelOrRecipient.split(":");
              const providerId =
                targetParts.length >= 2 && targetParts[1] ? targetParts[1] : "http-media";
              const extReceiptPayload = {
                stepId: boundStep.step_id,
                receiptId: ready.receiptId,
                provider: providerId,
                consumedPayloadSha256: ready.artifactSha256,
                allowanceLedgerId: effect.effectId,
              };
              const extReceiptStored = storeDeliverableArtifact(
                this.vault,
                extReceiptId,
                JSON.stringify(extReceiptPayload),
              );
              this.runRuntime.registerDeliverableDraft({
                deliverableId: extReceiptId,
                runId: effect.runId,
                stepId: boundStep.step_id,
                issuer: "desk",
                type: "external_effect",
                vaultRef: extReceiptStored.vaultRef,
                artifactSha256: extReceiptStored.sha256,
                required: true,
                signoffRequired: false,
              });
              this.runRuntime.validateDeliverable(extReceiptId, {
                trustedCommitReceipt: extReceiptPayload,
              });
              this.runRuntime.sealDeliverable(extReceiptId, ready.receiptId);
            }
          }
          const awaiting = this.runRuntime.transitionRun(effect.runId, "AWAITING_SIGNOFF", {
            reasonCode: "media_deliverable_ready_for_signoff",
            metadata: {
              effectId: effect.effectId,
              deliverableId: draft.deliverableId,
              receiptId: ready.receiptId,
              bytes: ready.bytes,
            },
          });
          let signoffApproval:
            | {
                readonly approvalId: string;
                readonly deliverableId: string;
                readonly policyEpoch: number;
                readonly tainted: boolean;
                readonly expiresAt: number;
              }
            | undefined;
          if (hasDriverTable(this.db, "bot_approvals") && hasDriverTable(this.db, "bots")) {
            const botRecord = this.botStore.getBot(awaiting.botId);
            if (botRecord?.state === "active") {
              const existingApproval = this.db
                .prepare(
                  `SELECT approval_id
                     FROM bot_approvals
                    WHERE bot_id = ?
                      AND run_id = ?
                      AND action_class = 'deliverable_signoff'
                      AND payload_sha256 = ?
                      AND status IN ('pending', 'approved')
                    LIMIT 1`,
                )
                .get(awaiting.botId, effect.runId, draft.artifactSha256) as
                | { readonly approval_id?: string }
                | undefined;
              if (!existingApproval?.approval_id) {
                const created = createApprovalRequestRecord(
                  this.db,
                  {
                    botId: awaiting.botId,
                    runId: effect.runId,
                    actionId: draft.deliverableId,
                    actionClass: "deliverable_signoff",
                    reversible: false,
                    tainted: awaiting.taint,
                    payloadSha256: draft.artifactSha256,
                    ttlSec: 600,
                  },
                  commitCheckNowMs,
                );
                signoffApproval = {
                  approvalId: created.approvalId,
                  deliverableId: draft.deliverableId,
                  policyEpoch: created.policyEpoch,
                  tainted: awaiting.taint,
                  expiresAt: created.expiresAt,
                };
              }
            }
          }
          return {
            previousState,
            runState: awaiting.state,
            botId: awaiting.botId,
            reason: "media_deliverable_ready_for_signoff",
            validationPassed: true,
            ...(signoffApproval ? { signoffApproval } : {}),
          };
        }
        const afterValidation = this.runRuntime.requireRun(effect.runId);
        const paused =
          afterValidation.state === "NEEDS_YOU" ||
          TERMINAL_BOT_RUN_STATES.has(afterValidation.state)
            ? afterValidation
            : this.runRuntime.transitionRun(effect.runId, "NEEDS_YOU", {
                reasonCode: "media_deliverable_validation_failed",
                metadata: {
                  effectId: effect.effectId,
                  deliverableId: draft.deliverableId,
                  findings: validation.result.findings.map((finding) => finding.code),
                },
              });
        return {
          previousState,
          runState: paused.state,
          botId: paused.botId,
          reason: "media_deliverable_validation_failed",
          validationPassed: false,
        };
      });
    } catch {
      this.markMediaEffectUncertainAndPauseRun(effect, {
        nowMs: this.clock.nowMs(),
        reasonCode: "media_deliverable_registration_failed",
        eventType: "media.deliverable_failed",
        eventPayload: {
          effectId: effect.effectId,
          remoteJobId: effect.remoteJobId,
          code: "media_deliverable_registration_failed",
          autoRetryAllowed: false,
        },
      });
      return;
    } finally {
      if (cachedMediaRef !== null) {
        this.verifiedMediaHeaders.delete(cachedMediaRef);
      }
    }

    this.mediaJobBackoff.delete(effect.effectId);
    if (committedOutcome?.signoffApproval) {
      this.broadcaster?.emitApprovalCreated({
        approvalId: committedOutcome.signoffApproval.approvalId,
        botId: committedOutcome.botId,
        runId: effect.runId,
        actionId: committedOutcome.signoffApproval.deliverableId,
        actionClass: "bot_contact",
        reversible: false,
        tainted: committedOutcome.signoffApproval.tainted,
        policyEpoch: committedOutcome.signoffApproval.policyEpoch,
        expiresAt: new Date(committedOutcome.signoffApproval.expiresAt).toISOString(),
      });
    }
    if (committedOutcome && committedOutcome.previousState !== committedOutcome.runState) {
      this.broadcaster?.emitBotStatusChanged({
        botId: committedOutcome.botId,
        runId: effect.runId,
        previousState: committedOutcome.previousState,
        state: committedOutcome.runState,
        reason: committedOutcome.reason,
      });
    }

    if (
      committedOutcome?.validationPassed === true &&
      committedOutcome.runState === "AWAITING_SIGNOFF" &&
      ready.completeCleanup
    ) {
      try {
        await ready.completeCleanup();
      } catch {
        if (hasDriverTable(this.db, "bot_runs") && this.runRuntime.getRun(effect.runId)) {
          this.runRuntime.appendEvent(effect.runId, "media.cleanup_failed", {
            effectId: effect.effectId,
            remoteJobId: effect.remoteJobId,
            code: "media_cleanup_failed",
          });
        }
      }
    }
  }

  private async pollActiveMediaJobs(limit: number): Promise<number> {
    if (!this.mediaSlotLedger || !this.mediaJobPoller || this.estop.isEstopped()) {
      return 0;
    }
    if (!hasDriverTable(this.db, "bot_external_effects")) {
      return 0;
    }
    const activeEffects = this.mediaSlotLedger
      .listActiveSubmittedEffects()
      .filter(isHttpMediaEffect);
    const activeIds = new Set(activeEffects.map((item) => item.effectId));
    for (const trackedId of this.mediaJobBackoff.keys()) {
      if (!activeIds.has(trackedId)) {
        this.mediaJobBackoff.delete(trackedId);
      }
    }

    let polled = 0;
    const dueCandidates: Array<{
      readonly effect: MediaSlotEffectRow;
      readonly lastPolledAtMs: number;
    }> = [];

    for (const effect of activeEffects) {
      if (this.estop.isEstopped()) {
        break;
      }
      if (hasDriverTable(this.db, "bot_runs")) {
        const run = this.runRuntime.getRun(effect.runId);
        if (!run || TERMINAL_BOT_RUN_STATES.has(run.state)) {
          const quarantineNowMs = this.clock.nowMs();
          runInSavepointTx(this.db, () => {
            const current = this.mediaSlotLedger?.getEffect(effect.effectId);
            if (current && (current.state === "submitted" || current.state === "reserved")) {
              this.mediaSlotLedger?.markUncertain(effect.effectId, { nowMs: quarantineNowMs });
            }
          });
          this.mediaJobBackoff.delete(effect.effectId);
          continue;
        }
      }
      const nowMs = this.clock.nowMs();
      const elapsedMs = nowMs - effect.updatedAt;
      const remainingDeadlineMs = Math.max(0, effect.updatedAt + this.mediaJobDeadlineMs - nowMs);
      if (remainingDeadlineMs <= 0) {
        this.markMediaEffectUncertainAndPauseRun(effect, {
          nowMs,
          reasonCode: "media_job_deadline_exceeded",
          eventType: "media.job_deadline_exceeded",
          eventPayload: {
            effectId: effect.effectId,
            remoteJobId: effect.remoteJobId,
            deadlineMs: this.mediaJobDeadlineMs,
            elapsedMs,
            autoRetryAllowed: false,
          },
        });
        polled += 1;
        continue;
      }

      const backoff = this.mediaJobBackoff.get(effect.effectId);
      if (backoff && nowMs < backoff.nextPollAtMs) {
        continue;
      }
      dueCandidates.push({
        effect,
        lastPolledAtMs: backoff?.lastPolledAtMs ?? 0,
      });
    }

    dueCandidates.sort((a, b) => {
      if (a.lastPolledAtMs !== b.lastPolledAtMs) {
        return a.lastPolledAtMs - b.lastPolledAtMs;
      }
      if (a.effect.updatedAt !== b.effect.updatedAt) {
        return a.effect.updatedAt - b.effect.updatedAt;
      }
      return a.effect.effectId.localeCompare(b.effect.effectId);
    });

    for (const candidate of dueCandidates.slice(0, Math.max(0, limit))) {
      if (this.estop.isEstopped()) {
        break;
      }
      const effect = candidate.effect;
      const nowMs = this.clock.nowMs();
      const elapsedMs = nowMs - effect.updatedAt;
      const remainingDeadlineMs = Math.max(0, effect.updatedAt + this.mediaJobDeadlineMs - nowMs);
      if (remainingDeadlineMs <= 0) {
        this.markMediaEffectUncertainAndPauseRun(effect, {
          nowMs,
          reasonCode: "media_job_deadline_exceeded",
          eventType: "media.job_deadline_exceeded",
          eventPayload: {
            effectId: effect.effectId,
            remoteJobId: effect.remoteJobId,
            deadlineMs: this.mediaJobDeadlineMs,
            elapsedMs,
            autoRetryAllowed: false,
          },
        });
        polled += 1;
        continue;
      }

      const pollTimeoutMs = Math.min(MEDIA_JOB_POLL_TIMEOUT_MS, remainingDeadlineMs);
      let result: MediaJobPollResult;
      try {
        result = await this.pollSingleMediaEffect(effect, pollTimeoutMs, remainingDeadlineMs);
      } catch {
        if (this.estop.isEstopped()) {
          break;
        }
        this.markMediaEffectUncertainAndPauseRun(effect, {
          nowMs: this.clock.nowMs(),
          reasonCode: "media_job_poll_failed",
          eventType: "media.job_failed",
          eventPayload: {
            effectId: effect.effectId,
            remoteJobId: effect.remoteJobId,
            code: "poll_exception",
            effectState: "uncertain",
            autoRetryAllowed: false,
          },
        });
        polled += 1;
        continue;
      }

      if (this.estop.isEstopped()) {
        break;
      }
      polled += 1;

      if (result.status === "pending") {
        this.scheduleMediaJobBackoff(effect.effectId, this.clock.nowMs());
        continue;
      }
      if (result.status === "ready") {
        await this.completeReadyMediaJob(effect, result, this.clock.nowMs());
        continue;
      }
      this.markMediaEffectUncertainAndPauseRun(effect, {
        nowMs: this.clock.nowMs(),
        reasonCode: "media_job_poll_failed",
        eventType: "media.job_failed",
        eventPayload: {
          effectId: effect.effectId,
          remoteJobId: effect.remoteJobId,
          code: normalizeMediaPollFailureCode(result.code),
          effectState: "uncertain",
          autoRetryAllowed: false,
        },
      });
    }
    return polled;
  }

  private reconcileUnsubmittedCodingDelegation(row: {
    readonly run_id: string;
    readonly bot_id: string;
    readonly delegation_id: string;
    readonly step_id: string;
    readonly delegation_status: string;
  }): boolean {
    const nowFn = () => this.clock.nowMs();
    const runtime = new BotRunRuntime(this.db, {
      vault: this.vault ?? { get: () => null },
      now: nowFn,
      skipSchemaInit: true,
      approvalConsumer: {
        consume: (req) => {
          const res = consumeApprovalRecord(this.db, {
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
    const outcome = runInSavepointTx(this.db, () => {
      const current = runtime.getRun(row.run_id);
      if (!current || TERMINAL_BOT_RUN_STATES.has(current.state)) {
        return null;
      }
      if (row.delegation_status === "PENDING") {
        this.delegationManager?.markPendingUncertain(row.delegation_id);
      }
      const targetState =
        row.delegation_status === "FAILED"
          ? "FAILED"
          : row.delegation_status === "CANCELLED"
            ? "ESTOPPED"
            : "NEEDS_YOU";
      const reasonCode =
        row.delegation_status === "FAILED"
          ? "delegation_submit_failed"
          : row.delegation_status === "CANCELLED"
            ? "delegation_cancelled"
            : "delegation_submit_uncertain";
      const step = runtime.getStep(row.step_id);
      if (
        step &&
        (step.state === "executing" || step.state === "planned" || step.state === "gated")
      ) {
        if (targetState === "NEEDS_YOU") {
          runtime.markStepUncertain(row.step_id, reasonCode);
        } else {
          runtime.failStep(row.step_id, "af_delegate", reasonCode);
        }
      }
      const updated = runtime.transitionRun(row.run_id, targetState, {
        reasonCode,
        metadata: { delegationId: row.delegation_id, stepId: row.step_id },
      });
      runtime.appendEvent(row.run_id, "run.outcome", {
        state: updated.state,
        reasonCode,
        delegationId: row.delegation_id,
        stepId: row.step_id,
      });
      return { previousState: current.state, nextState: updated.state, reasonCode };
    });
    if (!outcome) return false;
    this.broadcaster?.emitBotStatusChanged({
      botId: row.bot_id,
      runId: row.run_id,
      previousState: outcome.previousState,
      state: outcome.nextState,
      reason: outcome.reasonCode,
    });
    return true;
  }

  private async pollActiveCodingDelegations(limit: number): Promise<number> {
    if (!this.delegationManager || !hasDriverTable(this.db, "af_delegations")) return 0;
    const rows = this.db
      .prepare(
        `SELECT r.run_id, r.bot_id, d.delegation_id, d.step_id, d.af_run_id, d.status AS delegation_status
         FROM bot_runs r
         JOIN af_delegations d ON d.run_id = r.run_id
         WHERE r.state = 'WAITING_DELEGATION'
           AND (
             (d.status IN ('PENDING', 'RUNNING') AND d.af_run_id IS NOT NULL)
             OR (d.status = 'PENDING' AND d.af_run_id IS NULL)
             OR d.status IN ('DONE_VERIFIED', 'FAILED', 'NEEDS_YOU', 'CANCELLED')
           )
         ORDER BY r.updated_at ASC
         LIMIT ?`,
      )
      .all(limit) as Array<{
      readonly run_id: string;
      readonly bot_id: string;
      readonly delegation_id: string;
      readonly step_id: string;
      readonly af_run_id: string | null;
      readonly delegation_status: string;
    }>;
    let resolved = 0;
    for (const row of rows) {
      if (this.estop.isEstopped()) break;
      try {
        if (row.af_run_id === null || row.af_run_id.trim().length === 0) {
          if (this.reconcileUnsubmittedCodingDelegation(row)) {
            resolved += 1;
          }
          continue;
        }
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
    readonly polledMediaJobs: number;
  }> {
    if (
      this.draining ||
      this.estop.isEstopped() ||
      (this.hostMode && this.hostMode() !== "normal")
    ) {
      return {
        claimedDeliveries: 0,
        completedDeliveries: 0,
        expiredHandoffs: 0,
        dispatchedHandoffs: 0,
        advancedQueuedRuns: 0,
        progressedWorkflows: 0,
        polledMcpTasks: 0,
        polledMediaJobs: 0,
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
          hostMode: this.hostMode,
          headlessHost: this.headlessHost,
          powerGate: this.powerGate,
          powerState: this.powerState,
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

      let polledMediaJobs = 0;
      if (this.mediaSlotLedger && this.mediaJobPoller && !this.estop.isEstopped()) {
        polledMediaJobs = await this.pollActiveMediaJobs(25);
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
        polledMediaJobs,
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
    const baseWithPolicy = appendInternalNonDisclosureRule(opts.baseSystemPrompt);
    const systemPrompt = `${baseWithPolicy}\n\n${discovery.formattedIndex}`;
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

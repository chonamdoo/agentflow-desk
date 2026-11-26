import type { DatabaseSync } from "node:sqlite";
import { type AgUiEvent, AgUiEventSchema, AgUiStreamQuerySchema } from "@codeden/contracts";
import { Hono } from "hono";
import { GENUI_ACTIVITY_TYPE } from "../bots/genui/genui-content";
import { listOpenGenUiBlocks } from "../bots/genui/genui-store";
import {
  applyBotEventToAgUiState,
  encodeAgUiComment,
  encodeAgUiSseEvent,
  mapBotEventToAgUiEvents,
  type ReviewAlphaReceiptMetadata,
  scrubAgUiValue,
} from "../realtime/ag-ui-adapter";
import type { BotRealtimeBroadcaster } from "../realtime/bot-events";
import { queryOf } from "./validate";

const DEFAULT_AG_UI_HEARTBEAT_INTERVAL_MS = 20_000;
const DEFAULT_AG_UI_HIGH_WATER_MARK = 16;
const DEFAULT_AG_UI_MAX_BACKPRESSURE_DROPS = 16;

export interface AgUiRoutesDeps {
  readonly db: DatabaseSync | null;
  readonly broadcaster: BotRealtimeBroadcaster;
  readonly heartbeatIntervalMs?: number;
  readonly highWaterMark?: number;
  readonly maxBackpressureDrops?: number;
}

interface BotRow {
  readonly bot_id: string;
  readonly slug: string;
  readonly display_name: string;
  readonly kind: string;
  readonly role: string;
  readonly autonomy_level: number;
  readonly exec_tier: number;
  readonly policy_epoch: number;
  readonly state: string;
  readonly updated_at: number;
}

interface BotRunRow {
  readonly run_id: string;
  readonly domain: string;
  readonly policy_epoch: number;
  readonly state: string;
  readonly token_budget: number;
  readonly tokens_used: number;
  readonly updated_at: number;
}

interface BotRunStepRow {
  readonly step_id: string;
  readonly seq: number;
  readonly kind: string;
  readonly state: string;
}

interface PendingApprovalRow {
  readonly approval_id: string;
  readonly bot_id: string;
  readonly run_id: string;
  readonly action_id: string;
  readonly action_class: string;
  readonly reversible: number;
  readonly tainted: number;
  readonly policy_epoch: number;
  readonly created_at: number;
  readonly expires_at: number;
}

interface SealedDeliverableRow {
  readonly deliverable_id: string;
  readonly run_id: string;
  readonly step_id: string | null;
  readonly type: string;
  readonly artifact_sha256: string;
  readonly sealed_sha256: string | null;
  readonly sealed_at: number | null;
}

interface VerificationReceiptRow {
  readonly git_sha: string;
  readonly verified_scope_json: string;
  readonly unverified_scope_json: string;
}

function hasTable(db: DatabaseSync, tableName: string): boolean {
  const row = db
    .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?")
    .get(tableName);
  return Boolean(row);
}

function isEstopActive(db: DatabaseSync): boolean {
  if (!hasTable(db, "desk_flags")) return false;
  const row = db.prepare("SELECT value FROM desk_flags WHERE key = 'estop'").get() as
    | { readonly value?: string }
    | undefined;
  return row?.value === "1";
}

function loadVerificationReceipt(
  db: DatabaseSync,
  botId: string,
  runId: string,
  deliverableId: string,
): ReviewAlphaReceiptMetadata | undefined {
  if (!hasTable(db, "bot_verification_receipts")) return undefined;
  const row = db
    .prepare(
      `SELECT git_sha, verified_scope_json, unverified_scope_json
         FROM bot_verification_receipts
        WHERE bot_id = ? AND run_id = ? AND (deliverable_id = ? OR deliverable_id IS NULL)
        ORDER BY CASE WHEN deliverable_id = ? THEN 0 ELSE 1 END, created_at DESC
        LIMIT 1`,
    )
    .get(botId, runId, deliverableId, deliverableId) as VerificationReceiptRow | undefined;
  if (!row) return undefined;

  let verifiedScope: Array<Record<string, unknown>> = [];
  let unverifiedScope: Array<Record<string, unknown>> = [];
  try {
    const parsed = JSON.parse(row.verified_scope_json);
    if (Array.isArray(parsed)) {
      verifiedScope = parsed.filter(
        (entry): entry is Record<string, unknown> =>
          typeof entry === "object" && entry !== null && !Array.isArray(entry),
      );
    }
  } catch (err) {
    console.error("Failed to parse verified_scope_json for AG-UI receipt", err);
  }
  try {
    const parsed = JSON.parse(row.unverified_scope_json);
    if (Array.isArray(parsed)) {
      unverifiedScope = parsed.filter(
        (entry): entry is Record<string, unknown> =>
          typeof entry === "object" && entry !== null && !Array.isArray(entry),
      );
    }
  } catch (err) {
    console.error("Failed to parse unverified_scope_json for AG-UI receipt", err);
  }

  return {
    gitSha: row.git_sha,
    verifiedScope,
    unverifiedScope,
  };
}

function buildInitialStreamPayload(
  db: DatabaseSync,
  bot: BotRow,
  runIdFilter: string | undefined,
  nowMs: number,
): { readonly initialState: Record<string, unknown>; readonly initialEvents: AgUiEvent[] } {
  const estopActive = isEstopActive(db);

  const latestRun = hasTable(db, "bot_runs")
    ? runIdFilter
      ? (db
          .prepare(
            `SELECT run_id, domain, policy_epoch, state, token_budget, tokens_used, updated_at
               FROM bot_runs
              WHERE bot_id = ? AND run_id = ?
              LIMIT 1`,
          )
          .get(bot.bot_id, runIdFilter) as BotRunRow | undefined)
      : (db
          .prepare(
            `SELECT run_id, domain, policy_epoch, state, token_budget, tokens_used, updated_at
               FROM bot_runs
              WHERE bot_id = ?
              ORDER BY updated_at DESC, created_at DESC
              LIMIT 1`,
          )
          .get(bot.bot_id) as BotRunRow | undefined)
    : undefined;

  const runSteps: BotRunStepRow[] =
    latestRun && hasTable(db, "bot_run_steps")
      ? (db
          .prepare(
            `SELECT step_id, seq, kind, state
               FROM bot_run_steps
              WHERE run_id = ?
              ORDER BY seq ASC
              LIMIT 200`,
          )
          .all(latestRun.run_id) as unknown as BotRunStepRow[])
      : [];

  const pendingApprovals: PendingApprovalRow[] = hasTable(db, "bot_approvals")
    ? runIdFilter
      ? (db
          .prepare(
            `SELECT approval_id, bot_id, run_id, action_id, action_class, reversible, tainted,
                    policy_epoch, created_at, expires_at
               FROM bot_approvals
              WHERE bot_id = ? AND run_id = ? AND status = 'pending'
              ORDER BY created_at DESC, approval_id DESC
              LIMIT 50`,
          )
          .all(bot.bot_id, runIdFilter) as unknown as PendingApprovalRow[])
      : (db
          .prepare(
            `SELECT approval_id, bot_id, run_id, action_id, action_class, reversible, tainted,
                    policy_epoch, created_at, expires_at
               FROM bot_approvals
              WHERE bot_id = ? AND status = 'pending'
              ORDER BY created_at DESC, approval_id DESC
              LIMIT 50`,
          )
          .all(bot.bot_id) as unknown as PendingApprovalRow[])
    : [];

  const sealedDeliverables: SealedDeliverableRow[] = hasTable(db, "bot_deliverables")
    ? runIdFilter
      ? (db
          .prepare(
            `SELECT deliverable_id, run_id, step_id, type, artifact_sha256, sealed_sha256, sealed_at
               FROM bot_deliverables
              WHERE bot_id = ? AND run_id = ? AND receipt_state = 'SEALED'
              ORDER BY COALESCE(sealed_at, 0) DESC, deliverable_id DESC
              LIMIT 50`,
          )
          .all(bot.bot_id, runIdFilter) as unknown as SealedDeliverableRow[])
      : (db
          .prepare(
            `SELECT deliverable_id, run_id, step_id, type, artifact_sha256, sealed_sha256, sealed_at
               FROM bot_deliverables
              WHERE bot_id = ? AND receipt_state = 'SEALED'
              ORDER BY COALESCE(sealed_at, 0) DESC, deliverable_id DESC
              LIMIT 50`,
          )
          .all(bot.bot_id) as unknown as SealedDeliverableRow[])
    : [];

  const initialState = scrubAgUiValue({
    bot: {
      botId: bot.bot_id,
      slug: bot.slug,
      displayName: bot.display_name,
      kind: bot.kind,
      role: bot.role,
      autonomyLevel: bot.autonomy_level,
      execTier: bot.exec_tier,
      policyEpoch: bot.policy_epoch,
      state: bot.state,
      updatedAt: bot.updated_at,
    },
    estop: {
      active: estopActive,
    },
    activeRun: latestRun
      ? {
          runId: latestRun.run_id,
          domain: latestRun.domain,
          policyEpoch: latestRun.policy_epoch,
          state: latestRun.state,
          tokenBudget: latestRun.token_budget,
          tokensUsed: latestRun.tokens_used,
          updatedAt: latestRun.updated_at,
          steps: runSteps.map((step) => ({
            stepId: step.step_id,
            seq: step.seq,
            kind: step.kind,
            state: step.state,
          })),
        }
      : null,
    pendingApprovalCount: pendingApprovals.length,
    sealedDeliverableCount: sealedDeliverables.length,
  }) as Record<string, unknown>;

  const initialEvents: AgUiEvent[] = [
    AgUiEventSchema.parse({
      type: "STATE_SNAPSHOT",
      snapshot: initialState,
      timestamp: nowMs,
    }),
  ];

  for (const approval of pendingApprovals) {
    initialEvents.push(
      AgUiEventSchema.parse({
        type: "ACTIVITY_SNAPSHOT",
        messageId: `approval:${approval.approval_id}`,
        activityType: "NEEDS_YOU",
        content: scrubAgUiValue({
          approvalId: approval.approval_id,
          botId: approval.bot_id,
          runId: approval.run_id,
          actionId: approval.action_id,
          actionClass: approval.action_class,
          reversible: approval.reversible === 1,
          tainted: approval.tainted === 1,
          policyEpoch: approval.policy_epoch,
          status: "pending",
          createdAt: new Date(approval.created_at).toISOString(),
          expiresAt: new Date(approval.expires_at).toISOString(),
        }) as Record<string, unknown>,
        replace: true,
        timestamp: nowMs,
      }),
    );
  }

  for (const deliverable of sealedDeliverables) {
    initialEvents.push(
      AgUiEventSchema.parse({
        type: "ACTIVITY_SNAPSHOT",
        messageId: `deliverable:${deliverable.deliverable_id}`,
        activityType: "DELIVERABLE_SEALED",
        content: scrubAgUiValue({
          deliverableId: deliverable.deliverable_id,
          botId: bot.bot_id,
          runId: deliverable.run_id,
          stepId: deliverable.step_id,
          type: deliverable.type,
          artifactSha256: deliverable.artifact_sha256,
          sealedSha256: deliverable.sealed_sha256,
          sealedAt:
            deliverable.sealed_at !== null ? new Date(deliverable.sealed_at).toISOString() : null,
        }) as Record<string, unknown>,
        replace: true,
        timestamp: nowMs,
      }),
    );
  }

  for (const genUi of listOpenGenUiBlocks(db, bot.bot_id)) {
    initialEvents.push(
      AgUiEventSchema.parse({
        type: "ACTIVITY_SNAPSHOT",
        messageId: `genui:${genUi.blockId}`,
        activityType: GENUI_ACTIVITY_TYPE,
        content: scrubAgUiValue(genUi.content) as Record<string, unknown>,
        replace: true,
        timestamp: nowMs,
      }),
    );
  }

  const blockedOnNeedsYou =
    pendingApprovals.length > 0 &&
    (latestRun === undefined ||
      latestRun.state === "NEEDS_YOU" ||
      latestRun.state === "WAITING_APPROVAL");

  if (blockedOnNeedsYou) {
    const blocking = pendingApprovals[0];
    if (blocking) {
      initialEvents.push(
        AgUiEventSchema.parse({
          type: "RUN_FINISHED",
          threadId: bot.bot_id,
          runId: blocking.run_id,
          timestamp: nowMs,
          outcome: "interrupt",
          interrupt: {
            id: blocking.approval_id,
            reason: `approval_required:${blocking.action_class}`,
            payload: scrubAgUiValue({
              approvalId: blocking.approval_id,
              botId: blocking.bot_id,
              runId: blocking.run_id,
              actionId: blocking.action_id,
              actionClass: blocking.action_class,
              reversible: blocking.reversible === 1,
              tainted: blocking.tainted === 1,
              policyEpoch: blocking.policy_epoch,
              expiresAt: new Date(blocking.expires_at).toISOString(),
            }) as Record<string, unknown>,
          },
        }),
      );
    }
  }

  return { initialState, initialEvents };
}

function eventMatchesStream(
  event: Parameters<Parameters<BotRealtimeBroadcaster["subscribe"]>[0]>[0],
  botId: string,
  runIdFilter: string | undefined,
): boolean {
  if (event.type === "bot.estop_changed") {
    return true;
  }
  if (event.payload.botId !== botId) {
    return false;
  }
  if (!runIdFilter) {
    return true;
  }
  if ("runId" in event.payload && event.payload.runId) {
    return event.payload.runId === runIdFilter;
  }
  return true;
}

function safeCloseController(controller: ReadableStreamDefaultController<Uint8Array>): void {
  try {
    controller.close();
  } catch (err) {
    if (!(err instanceof TypeError)) {
      console.error("Failed to close AG-UI SSE controller", err);
    }
  }
}

export function agUiRoutes(deps: AgUiRoutesDeps) {
  return new Hono().get("/bots/:botId/stream", queryOf(AgUiStreamQuerySchema), (c) => {
    const db = deps.db;
    if (!db) {
      return c.json(
        { error: { code: "bot_db_unavailable", message: "Bot database unavailable" } },
        503,
      );
    }
    const botId = c.req.param("botId");
    const query = c.req.valid("query");
    const runIdFilter = query.runId;
    const once = query.once === "1" || query.once === "true";

    const bot = hasTable(db, "bots")
      ? (db
          .prepare(
            `SELECT bot_id, slug, display_name, kind, role, autonomy_level, exec_tier,
                    policy_epoch, state, updated_at
               FROM bots
              WHERE bot_id = ?`,
          )
          .get(botId) as BotRow | undefined)
      : undefined;

    if (!bot) {
      return c.json({ error: { code: "bot_not_found", message: `Bot '${botId}' not found` } }, 404);
    }

    const { initialState, initialEvents } = buildInitialStreamPayload(
      db,
      bot,
      runIdFilter,
      Date.now(),
    );

    const encoder = new TextEncoder();
    const signal = c.req.raw.signal;
    const heartbeatIntervalMs = deps.heartbeatIntervalMs ?? DEFAULT_AG_UI_HEARTBEAT_INTERVAL_MS;
    const highWaterMark = Math.max(1, deps.highWaterMark ?? DEFAULT_AG_UI_HIGH_WATER_MARK);
    const maxBackpressureDrops = Math.max(
      1,
      deps.maxBackpressureDrops ?? DEFAULT_AG_UI_MAX_BACKPRESSURE_DROPS,
    );
    let currentState = initialState;
    const startedTextMessageIds = new Set<string>();
    let closed = false;
    let backpressureDrops = 0;
    let unsubscribe: (() => void) | null = null;
    let abortListener: (() => void) | null = null;
    let heartbeatTimer: ReturnType<typeof setInterval> | null = null;

    const cleanup = () => {
      if (closed) return;
      closed = true;
      startedTextMessageIds.clear();
      if (heartbeatTimer) {
        clearInterval(heartbeatTimer);
        heartbeatTimer = null;
      }
      if (abortListener && signal) {
        signal.removeEventListener("abort", abortListener);
        abortListener = null;
      }
      if (unsubscribe) {
        unsubscribe();
        unsubscribe = null;
      }
    };

    const stream = new ReadableStream<Uint8Array>(
      {
        start(controller) {
          const enqueueRaw = (payload: string, kind: "event" | "heartbeat"): boolean => {
            if (closed) return false;
            if (controller.desiredSize !== null && controller.desiredSize <= 0) {
              if (kind === "heartbeat") {
                backpressureDrops += 1;
                if (backpressureDrops >= maxBackpressureDrops) {
                  cleanup();
                  safeCloseController(controller);
                  return false;
                }
                return true;
              }
              cleanup();
              safeCloseController(controller);
              return false;
            }
            backpressureDrops = 0;
            try {
              controller.enqueue(encoder.encode(payload));
              return true;
            } catch (err) {
              cleanup();
              safeCloseController(controller);
              if (!(err instanceof TypeError)) {
                console.error("Failed to enqueue AG-UI SSE event", err);
              }
              return false;
            }
          };

          const enqueueEvent = (event: AgUiEvent): boolean =>
            enqueueRaw(encodeAgUiSseEvent(event), "event");

          for (const event of initialEvents) {
            if (!enqueueEvent(event)) return;
          }

          if (once) {
            cleanup();
            safeCloseController(controller);
            return;
          }

          if (signal?.aborted) {
            cleanup();
            safeCloseController(controller);
            return;
          }

          if (heartbeatIntervalMs > 0) {
            heartbeatTimer = setInterval(() => {
              if (closed) return;
              enqueueRaw(encodeAgUiComment("keepalive"), "heartbeat");
            }, heartbeatIntervalMs);
            heartbeatTimer.unref?.();
          }

          unsubscribe = deps.broadcaster.subscribe((botEvent) => {
            if (closed || !eventMatchesStream(botEvent, botId, runIdFilter)) {
              return;
            }
            const reviewAlpha =
              botEvent.type === "bot.deliverable_sealed"
                ? loadVerificationReceipt(
                    db,
                    botEvent.payload.botId,
                    botEvent.payload.runId,
                    botEvent.payload.deliverableId,
                  )
                : undefined;
            const agUiEvents = mapBotEventToAgUiEvents(botEvent, {
              botId,
              runId: runIdFilter,
              prevState: currentState,
              reviewAlpha,
              startedTextMessageIds,
            });
            let deliveredAll = true;
            for (const agUiEvent of agUiEvents) {
              if (!enqueueEvent(agUiEvent)) {
                deliveredAll = false;
                break;
              }
            }
            if (deliveredAll) {
              currentState = applyBotEventToAgUiState(currentState, botEvent);
            }
          });

          if (signal) {
            abortListener = () => {
              cleanup();
              safeCloseController(controller);
            };
            signal.addEventListener("abort", abortListener, { once: true });
          }
        },
        cancel() {
          cleanup();
        },
      },
      { highWaterMark },
    );

    return new Response(stream, {
      status: 200,
      headers: {
        "content-type": "text/event-stream; charset=utf-8",
        "cache-control": "no-cache, no-transform",
        connection: "keep-alive",
        "x-accel-buffering": "no",
      },
    });
  });
}

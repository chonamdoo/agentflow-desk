import type { DatabaseSync } from "node:sqlite";
import type { ExtensionCapability } from "@codeden/contracts";
import { createBotRunRuntime } from "../bots/runtime/bot-run-shared";
import { type BotRunRuntime, TERMINAL_BOT_RUN_STATES } from "../bots/runtime/run-fsm";
import type { LoadedExtensionDescriptor } from "./capability-gate";
import { type McpLogRedactedRecord, redactMcpTarget } from "./redact";
import type { ShimRegistry } from "./shim-registry";

export interface UnshipReconcileOptions {
  readonly db: DatabaseSync;
  readonly loadedExtensions: ReadonlyMap<ExtensionCapability, LoadedExtensionDescriptor>;
  readonly registry: ShimRegistry;
  readonly runtime?: BotRunRuntime;
  readonly nativeSkillServerIds?: ReadonlySet<string>;
  readonly now?: () => number;
  readonly log?: (record: McpLogRedactedRecord) => void;
}

export interface UnshipReconcileResult {
  readonly closedTaskIds: readonly string[];
  readonly rejectedStagingIds: readonly string[];
  readonly transitionedRunIds: readonly string[];
}

interface NonTerminalMcpTaskRow {
  readonly server_id: string;
  readonly task_id: string;
  readonly bot_id: string;
  readonly run_id: string;
  readonly shim_id: string;
}

interface NonTerminalStagingRow {
  readonly staging_id: string;
  readonly bot_id: string;
  readonly server_id: string;
  readonly files_json: string;
}

function isExtensionLoadedForShim(
  shimId: string,
  registry: ShimRegistry,
  loadedExtensions: ReadonlyMap<ExtensionCapability, LoadedExtensionDescriptor>,
): boolean {
  const entry = registry.get(shimId);
  if (!entry) return false;
  const loaded = loadedExtensions.get(entry.capability as ExtensionCapability);
  if (!loaded) return false;
  return loaded.manifest.shims.includes(shimId);
}

function extractStagingRouteInfo(filesJson: string): {
  readonly routeMode?: string;
  readonly shimId?: string;
} {
  try {
    const parsed = JSON.parse(filesJson) as {
      routeMode?: unknown;
      shimId?: unknown;
    };
    return {
      routeMode: typeof parsed.routeMode === "string" ? parsed.routeMode : undefined,
      shimId: typeof parsed.shimId === "string" ? parsed.shimId : undefined,
    };
  } catch {
    return {};
  }
}

function transitionRunToNeedsYou(
  db: DatabaseSync,
  runtime: BotRunRuntime,
  runId: string,
  reasonMeta: Record<string, unknown>,
  transitioned: Set<string>,
): void {
  const run = runtime.getRun(runId);
  if (!run) return;
  if (TERMINAL_BOT_RUN_STATES.has(run.state) || run.state === "NEEDS_YOU") {
    return;
  }
  const hasStateRow = db.prepare("SELECT state FROM bot_runs WHERE run_id = ?").get(runId) as
    | { readonly state?: string }
    | undefined;
  if (!hasStateRow?.state) return;
  runtime.transitionRun(runId, "NEEDS_YOU", {
    reasonCode: "capability_unavailable",
    metadata: reasonMeta,
  });
  transitioned.add(runId);
}

export function reconcileUnshippedExtensions(opts: UnshipReconcileOptions): UnshipReconcileResult {
  const now = opts.now ?? Date.now;
  const ts = now();
  const runtime = opts.runtime ?? createBotRunRuntime(opts.db, { get: () => null }, now);

  const closedTaskIds: string[] = [];
  const rejectedStagingIds: string[] = [];
  const transitionedRunIds = new Set<string>();

  const taskRows = opts.db
    .prepare(
      `SELECT server_id, task_id, bot_id, run_id, shim_id
         FROM bot_mcp_tasks
        WHERE terminal_at IS NULL
          AND route_mode = 'shim'
          AND shim_id IS NOT NULL`,
    )
    .all() as unknown as NonTerminalMcpTaskRow[];

  const closeTaskStmt = opts.db.prepare(
    `UPDATE bot_mcp_tasks
        SET status = 'failed',
            error_json = ?,
            updated_at = ?,
            terminal_at = ?
      WHERE server_id = ?
        AND task_id = ?
        AND terminal_at IS NULL`,
  );

  for (const task of taskRows) {
    if (isExtensionLoadedForShim(task.shim_id, opts.registry, opts.loadedExtensions)) {
      continue;
    }
    const errorPayload = JSON.stringify({
      code: "capability_unavailable",
      shimId: task.shim_id,
      reason: "extension_unshipped",
    });
    const res = closeTaskStmt.run(errorPayload, ts, ts, task.server_id, task.task_id);
    if (Number(res.changes) > 0) {
      closedTaskIds.push(task.task_id);
      transitionRunToNeedsYou(
        opts.db,
        runtime,
        task.run_id,
        {
          code: "capability_unavailable",
          shimId: task.shim_id,
          taskId: task.task_id,
          serverId: task.server_id,
        },
        transitionedRunIds,
      );
      opts.log?.(
        redactMcpTarget({
          capability: "io.modelcontextprotocol/tasks",
          event: "unship_task_needs_you",
          code: "capability_unavailable",
        }),
      );
    }
  }

  const stagingRows = opts.db
    .prepare(
      `SELECT staging_id, bot_id, server_id, files_json
         FROM bot_skill_staging
        WHERE status IN ('staged', 'verified')`,
    )
    .all() as unknown as NonTerminalStagingRow[];

  const rejectStagingStmt = opts.db.prepare(
    `UPDATE bot_skill_staging
        SET status = 'rejected',
            updated_at = ?
      WHERE staging_id = ?
        AND status IN ('staged', 'verified')`,
  );

  const listActiveBotRunsStmt = opts.db.prepare(
    `SELECT run_id
       FROM bot_runs
      WHERE bot_id = ?
        AND state NOT IN ('QUIET_SKIP', 'DONE', 'FAILED', 'CANCELLED', 'ESTOPPED', 'NEEDS_YOU')`,
  );

  const skillsExtensionLoaded = opts.loadedExtensions.has("io.modelcontextprotocol/skills");
  if (!skillsExtensionLoaded) {
    for (const staging of stagingRows) {
      const routeInfo = extractStagingRouteInfo(staging.files_json);
      const isNative =
        routeInfo.routeMode === "native" ||
        Boolean(opts.nativeSkillServerIds?.has(staging.server_id));
      if (isNative) continue;
      if (
        routeInfo.shimId &&
        isExtensionLoadedForShim(routeInfo.shimId, opts.registry, opts.loadedExtensions)
      ) {
        continue;
      }

      const res = rejectStagingStmt.run(ts, staging.staging_id);
      if (Number(res.changes) > 0) {
        rejectedStagingIds.push(staging.staging_id);
        const activeRuns = listActiveBotRunsStmt.all(staging.bot_id) as Array<{
          readonly run_id: string;
        }>;
        for (const r of activeRuns) {
          transitionRunToNeedsYou(
            opts.db,
            runtime,
            r.run_id,
            {
              code: "capability_unavailable",
              shimId: routeInfo.shimId ?? "mcp_skills_polyfill",
              stagingId: staging.staging_id,
            },
            transitionedRunIds,
          );
        }
        opts.log?.(
          redactMcpTarget({
            capability: "io.modelcontextprotocol/skills",
            event: "unship_staging_needs_you",
            code: "capability_unavailable",
          }),
        );
      }
    }
  }

  return {
    closedTaskIds,
    rejectedStagingIds,
    transitionedRunIds: [...transitionedRunIds],
  };
}

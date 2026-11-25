import type { DatabaseSync } from "node:sqlite";
import type { ExtensionCapability } from "@codeden/contracts";
import { createBotRunRuntime } from "../bots/runtime/bot-run-shared";
import {
  type BotRunRuntime,
  runInSavepointTx,
  TERMINAL_BOT_RUN_STATES,
} from "../bots/runtime/run-fsm";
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
  readonly voidedApprovalsCount: number;
}

interface NonTerminalMcpTaskRow {
  readonly server_id: string;
  readonly task_id: string;
  readonly bot_id: string;
  readonly run_id: string;
  readonly shim_id: string;
  readonly needs_you_card_id: string | null;
}

interface NonTerminalStagingRow {
  readonly staging_id: string;
  readonly bot_id: string;
  readonly server_id: string;
  readonly route_mode?: string | null;
  readonly shim_id?: string | null;
  readonly run_id?: string | null;
  readonly approval_id?: string | null;
  readonly files_json: string;
}

function hasTable(db: DatabaseSync, tableName: string): boolean {
  return Boolean(
    db
      .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?")
      .get(tableName),
  );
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

function extractStagingProvenance(filesJson: string): {
  readonly routeMode?: string;
  readonly shimId?: string;
  readonly runId?: string;
  readonly approvalId?: string;
} {
  try {
    const parsed = JSON.parse(filesJson) as unknown;
    if (Array.isArray(parsed)) {
      return { routeMode: "native" };
    }
    if (!parsed || typeof parsed !== "object") {
      return {};
    }
    const rec = parsed as Record<string, unknown>;
    return {
      routeMode: typeof rec.routeMode === "string" ? rec.routeMode : undefined,
      shimId: typeof rec.shimId === "string" ? rec.shimId : undefined,
      runId: typeof rec.runId === "string" ? rec.runId : undefined,
      approvalId: typeof rec.approvalId === "string" ? rec.approvalId : undefined,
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
  const logsToEmit: McpLogRedactedRecord[] = [];

  const result = runInSavepointTx(opts.db, () => {
    const closedTaskIds: string[] = [];
    const rejectedStagingIds: string[] = [];
    const transitionedRunIds = new Set<string>();
    let voidedApprovalsCount = 0;
    const approvalsTableExists = hasTable(opts.db, "bot_approvals");

    const voidApprovalById = (approvalId: string): void => {
      if (!approvalsTableExists) return;
      const res = opts.db
        .prepare(
          "UPDATE bot_approvals SET status = 'void' WHERE approval_id = ? AND status IN ('pending', 'approved')",
        )
        .run(approvalId);
      voidedApprovalsCount += Number(res.changes);
    };

    const voidTaskApprovals = (
      runId: string,
      serverId: string,
      taskId: string,
      needsYouCardId: string | null,
    ): void => {
      if (!approvalsTableExists) return;
      if (needsYouCardId) {
        voidApprovalById(needsYouCardId);
      }
      const res = opts.db
        .prepare(
          `UPDATE bot_approvals
              SET status = 'void'
            WHERE run_id = ?
              AND status IN ('pending', 'approved')
              AND (
                action_id LIKE ?
                OR action_id LIKE ?
              )`,
        )
        .run(runId, `mcp_task:${serverId}:${taskId}:%`, `mcp_task_prompt:${serverId}:${taskId}:%`);
      voidedApprovalsCount += Number(res.changes);
    };

    const taskRows = opts.db
      .prepare(
        `SELECT server_id, task_id, bot_id, run_id, shim_id, needs_you_card_id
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
        voidTaskApprovals(task.run_id, task.server_id, task.task_id, task.needs_you_card_id);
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
        logsToEmit.push(
          redactMcpTarget({
            capability: "io.modelcontextprotocol/tasks",
            event: "unship_task_needs_you",
            code: "capability_unavailable",
          }),
        );
      }
    }

    const partialFailedTaskRows = opts.db
      .prepare(
        `SELECT server_id, task_id, run_id, shim_id, needs_you_card_id
           FROM bot_mcp_tasks
          WHERE status = 'failed'
            AND route_mode = 'shim'
            AND shim_id IS NOT NULL
            AND error_json LIKE '%"capability_unavailable"%'`,
      )
      .all() as unknown as Array<{
      readonly server_id: string;
      readonly task_id: string;
      readonly run_id: string;
      readonly shim_id: string;
      readonly needs_you_card_id: string | null;
    }>;
    for (const partialTask of partialFailedTaskRows) {
      if (isExtensionLoadedForShim(partialTask.shim_id, opts.registry, opts.loadedExtensions)) {
        continue;
      }
      voidTaskApprovals(
        partialTask.run_id,
        partialTask.server_id,
        partialTask.task_id,
        partialTask.needs_you_card_id,
      );
      transitionRunToNeedsYou(
        opts.db,
        runtime,
        partialTask.run_id,
        {
          code: "capability_unavailable",
          shimId: partialTask.shim_id,
          taskId: partialTask.task_id,
          serverId: partialTask.server_id,
        },
        transitionedRunIds,
      );
    }

    const stagingRows = opts.db
      .prepare(
        `SELECT staging_id, bot_id, server_id, route_mode, shim_id, run_id, approval_id, files_json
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

    for (const staging of stagingRows) {
      const envProv = extractStagingProvenance(staging.files_json);
      const routeMode = staging.route_mode ?? envProv.routeMode;
      const shimId = staging.shim_id ?? envProv.shimId;
      const runId = staging.run_id ?? envProv.runId;
      const approvalId = staging.approval_id ?? envProv.approvalId;
      if (routeMode === "native" || opts.nativeSkillServerIds?.has(staging.server_id)) {
        continue;
      }
      if (routeMode !== "shim" && !shimId) {
        continue;
      }
      const targetShimId = shimId ?? "mcp_skills_polyfill";
      if (isExtensionLoadedForShim(targetShimId, opts.registry, opts.loadedExtensions)) {
        continue;
      }

      const res = rejectStagingStmt.run(ts, staging.staging_id);
      if (Number(res.changes) > 0) {
        rejectedStagingIds.push(staging.staging_id);
        if (approvalId) {
          voidApprovalById(approvalId);
        }
        if (runId) {
          transitionRunToNeedsYou(
            opts.db,
            runtime,
            runId,
            {
              code: "capability_unavailable",
              shimId: targetShimId,
              stagingId: staging.staging_id,
            },
            transitionedRunIds,
          );
        }
        logsToEmit.push(
          redactMcpTarget({
            capability: "io.modelcontextprotocol/skills",
            event: "unship_staging_needs_you",
            code: "capability_unavailable",
          }),
        );
      }
    }

    const rejectedShimStagings = opts.db
      .prepare(
        `SELECT staging_id, bot_id, server_id, route_mode, shim_id, run_id, approval_id, files_json
           FROM bot_skill_staging
          WHERE status = 'rejected'`,
      )
      .all() as unknown as NonTerminalStagingRow[];
    for (const rej of rejectedShimStagings) {
      const envProv = extractStagingProvenance(rej.files_json);
      const routeMode = rej.route_mode ?? envProv.routeMode;
      const shimId = rej.shim_id ?? envProv.shimId;
      const runId = rej.run_id ?? envProv.runId;
      const approvalId = rej.approval_id ?? envProv.approvalId;
      if (routeMode === "native" || opts.nativeSkillServerIds?.has(rej.server_id)) {
        continue;
      }
      if (routeMode !== "shim" && !shimId) continue;
      const targetShimId = shimId ?? "mcp_skills_polyfill";
      if (isExtensionLoadedForShim(targetShimId, opts.registry, opts.loadedExtensions)) {
        continue;
      }
      if (approvalId) {
        voidApprovalById(approvalId);
      }
      if (runId) {
        transitionRunToNeedsYou(
          opts.db,
          runtime,
          runId,
          {
            code: "capability_unavailable",
            shimId: targetShimId,
            stagingId: rej.staging_id,
          },
          transitionedRunIds,
        );
      }
    }

    return {
      closedTaskIds,
      rejectedStagingIds,
      transitionedRunIds: [...transitionedRunIds],
      voidedApprovalsCount,
    };
  });

  for (const record of logsToEmit) {
    opts.log?.(record);
  }
  return result;
}

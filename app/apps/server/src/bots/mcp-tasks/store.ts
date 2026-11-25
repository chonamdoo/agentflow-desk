import { createHash } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import type {
  McpProtocolVersion,
  McpSendIntentState,
  McpTaskRecord,
  McpTaskStatus,
} from "@codeden/contracts";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";
import { runInSavepointTx } from "../runtime/run-fsm";

export interface RawBotMcpTaskRow {
  readonly server_id: string;
  readonly task_id: string;
  readonly bot_id: string;
  readonly run_id: string;
  readonly step_id: string;
  readonly tool_name: string;
  readonly route_mode: "native" | "shim";
  readonly shim_id: string | null;
  readonly protocol_version: McpProtocolVersion;
  readonly status: McpTaskStatus;
  readonly status_message: string | null;
  readonly ttl_ms: number | null;
  readonly remote_poll_interval_ms: number | null;
  readonly effective_poll_interval_ms: number;
  readonly next_poll_at: number;
  readonly expires_at: number | null;
  readonly input_requests_json: string | null;
  readonly needs_you_card_id: string | null;
  readonly send_intent_id: string | null;
  readonly send_intent_state: McpSendIntentState | null;
  readonly send_intent_payload_sha256: string | null;
  readonly send_intent_input_key: string | null;
  readonly stop_requested_at: number | null;
  readonly remote_stop_confirmed_at: number | null;
  readonly result_sha256: string | null;
  readonly result_is_error: number;
  readonly error_json: string | null;
  readonly created_at: number;
  readonly updated_at: number;
  readonly terminal_at: number | null;
}

export function computeEffectivePollIntervalMs(
  remotePollIntervalMs: number | null | undefined,
  localPollIntervalMs: number,
): number {
  const remote =
    typeof remotePollIntervalMs === "number" && Number.isFinite(remotePollIntervalMs)
      ? Math.max(0, Math.floor(remotePollIntervalMs))
      : 250;
  const local = Number.isFinite(localPollIntervalMs) ? Math.floor(localPollIntervalMs) : 250;
  return Math.max(250, remote, local);
}

export function canonicalJsonSha256(value: unknown): string {
  const sortValue = (v: unknown): unknown => {
    if (v === null || typeof v !== "object") return v;
    if (Array.isArray(v)) return v.map(sortValue);
    const out: Record<string, unknown> = {};
    for (const k of Object.keys(v as Record<string, unknown>).sort()) {
      out[k] = sortValue((v as Record<string, unknown>)[k]);
    }
    return out;
  };
  return createHash("sha256")
    .update(JSON.stringify(sortValue(value)), "utf8")
    .digest("hex");
}

export type McpTaskStoreRecord = McpTaskRecord & {
  readonly sendIntentInputKey?: string | null;
  readonly remoteStopConfirmedAt?: number | null;
};

export function mapBotMcpTaskRow(row: RawBotMcpTaskRow): McpTaskStoreRecord {
  return {
    serverId: row.server_id,
    taskId: row.task_id,
    botId: row.bot_id,
    runId: row.run_id,
    stepId: row.step_id,
    toolName: row.tool_name,
    routeMode: row.route_mode,
    shimId: row.shim_id,
    protocolVersion: row.protocol_version,
    status: row.status,
    statusMessage: row.status_message,
    ttlMs: row.ttl_ms,
    remotePollIntervalMs: row.remote_poll_interval_ms,
    effectivePollIntervalMs: row.effective_poll_interval_ms,
    nextPollAt: row.next_poll_at,
    expiresAt: row.expires_at,
    inputRequestsJson: row.input_requests_json,
    needsYouCardId: row.needs_you_card_id,
    sendIntentId: row.send_intent_id,
    sendIntentState: row.send_intent_state,
    sendIntentPayloadSha256: row.send_intent_payload_sha256,
    sendIntentInputKey: row.send_intent_input_key ?? null,
    stopRequestedAt: row.stop_requested_at,
    remoteStopConfirmedAt: row.remote_stop_confirmed_at ?? null,
    resultSha256: row.result_sha256,
    resultIsError: row.result_is_error === 1,
    errorJson: row.error_json,
    createdAt: row.created_at,
    updatedAt: row.updated_at,
    terminalAt: row.terminal_at,
  };
}

export function isTerminalTaskStatus(status: McpTaskStatus): boolean {
  return status === "completed" || status === "failed" || status === "stopped";
}

export function ensureBotMcpTasksSchema(db: DatabaseSync, skipSchemaInit = false): void {
  bootstrapBotSchemaIfMissing(
    db,
    ["bot_mcp_tasks"],
    (database) => {
      database.exec(`
        CREATE TABLE IF NOT EXISTS bot_mcp_tasks (
          server_id TEXT NOT NULL,
          task_id TEXT NOT NULL,
          bot_id TEXT NOT NULL REFERENCES bots(bot_id),
          run_id TEXT NOT NULL REFERENCES bot_runs(run_id),
          step_id TEXT NOT NULL,
          tool_name TEXT NOT NULL,
          route_mode TEXT NOT NULL CHECK (route_mode IN ('native', 'shim')),
          shim_id TEXT,
          protocol_version TEXT NOT NULL CHECK (protocol_version IN ('2025-11-25', '2026-07-28')),
          status TEXT NOT NULL CHECK (status IN ('working', 'input_required', 'completed', 'failed', 'stopped')),
          status_message TEXT,
          ttl_ms INTEGER CHECK (ttl_ms IS NULL OR ttl_ms > 0),
          remote_poll_interval_ms INTEGER CHECK (remote_poll_interval_ms IS NULL OR remote_poll_interval_ms >= 0),
          effective_poll_interval_ms INTEGER NOT NULL CHECK (effective_poll_interval_ms >= 250),
          next_poll_at INTEGER NOT NULL,
          expires_at INTEGER,
          input_requests_json TEXT CHECK (input_requests_json IS NULL OR json_valid(input_requests_json)),
          needs_you_card_id TEXT,
          send_intent_id TEXT,
          send_intent_state TEXT CHECK (send_intent_state IS NULL OR send_intent_state IN ('pending', 'sent', 'acked', 'reconcile_required')),
          send_intent_payload_sha256 TEXT,
          send_intent_input_key TEXT,
          stop_requested_at INTEGER,
          remote_stop_confirmed_at INTEGER,
          result_sha256 TEXT CHECK (result_sha256 IS NULL OR (length(result_sha256) = 64 AND result_sha256 NOT GLOB '*[^0-9a-f]*')),
          result_is_error INTEGER NOT NULL DEFAULT 0 CHECK (result_is_error IN (0, 1)),
          error_json TEXT CHECK (error_json IS NULL OR json_valid(error_json)),
          created_at INTEGER NOT NULL,
          updated_at INTEGER NOT NULL,
          terminal_at INTEGER,
          PRIMARY KEY (server_id, task_id),
          CHECK ((status IN ('completed', 'failed', 'stopped')) = (terminal_at IS NOT NULL))
        );
        CREATE INDEX IF NOT EXISTS idx_bot_mcp_tasks_poll ON bot_mcp_tasks(status, next_poll_at);
        CREATE INDEX IF NOT EXISTS idx_bot_mcp_tasks_run ON bot_mcp_tasks(run_id, status);
      `);
    },
    { skipSchemaInit },
  );
}

export function taskCompositeKey(serverId: string, taskId: string): string {
  return `${serverId}\0${taskId}`;
}

export class McpTasksStore {
  readonly db: DatabaseSync;

  constructor(db: DatabaseSync, opts: { readonly skipSchemaInit?: boolean } = {}) {
    this.db = db;
    ensureBotMcpTasksSchema(db, opts.skipSchemaInit === true);
  }

  insertTaskInTx(record: McpTaskStoreRecord): McpTaskStoreRecord {
    return runInSavepointTx(this.db, () => {
      this.db
        .prepare(
          `INSERT INTO bot_mcp_tasks (
            server_id, task_id, bot_id, run_id, step_id, tool_name, route_mode, shim_id,
            protocol_version, status, status_message, ttl_ms, remote_poll_interval_ms,
            effective_poll_interval_ms, next_poll_at, expires_at, input_requests_json,
            needs_you_card_id, send_intent_id, send_intent_state, send_intent_payload_sha256,
            send_intent_input_key, stop_requested_at, remote_stop_confirmed_at,
            result_sha256, result_is_error, error_json, created_at, updated_at, terminal_at
          ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          record.serverId,
          record.taskId,
          record.botId,
          record.runId,
          record.stepId,
          record.toolName,
          record.routeMode,
          record.shimId,
          record.protocolVersion,
          record.status,
          record.statusMessage,
          record.ttlMs,
          record.remotePollIntervalMs,
          record.effectivePollIntervalMs,
          record.nextPollAt,
          record.expiresAt,
          record.inputRequestsJson,
          record.needsYouCardId,
          record.sendIntentId,
          record.sendIntentState,
          record.sendIntentPayloadSha256,
          record.sendIntentInputKey ?? null,
          record.stopRequestedAt,
          record.remoteStopConfirmedAt ?? null,
          record.resultSha256,
          record.resultIsError ? 1 : 0,
          record.errorJson,
          record.createdAt,
          record.updatedAt,
          record.terminalAt,
        );
      return record;
    });
  }

  getTask(serverId: string, taskId: string): McpTaskStoreRecord | null {
    const row = this.db
      .prepare("SELECT * FROM bot_mcp_tasks WHERE server_id = ? AND task_id = ?")
      .get(serverId, taskId) as unknown as RawBotMcpTaskRow | undefined;
    return row ? mapBotMcpTaskRow(row) : null;
  }

  findTaskByTaskId(taskId: string): McpTaskStoreRecord | null {
    const rows = this.db
      .prepare("SELECT * FROM bot_mcp_tasks WHERE task_id = ? LIMIT 2")
      .all(taskId) as unknown as RawBotMcpTaskRow[];
    if (rows.length !== 1) return null;
    const row = rows[0];
    return row ? mapBotMcpTaskRow(row) : null;
  }

  listAllTasks(serverId?: string): readonly McpTaskStoreRecord[] {
    const rows = (serverId
      ? this.db
          .prepare("SELECT * FROM bot_mcp_tasks WHERE server_id = ? ORDER BY created_at ASC")
          .all(serverId)
      : this.db
          .prepare("SELECT * FROM bot_mcp_tasks ORDER BY created_at ASC")
          .all()) as unknown as RawBotMcpTaskRow[];
    return rows.map(mapBotMcpTaskRow);
  }

  listTasksForRun(runId: string): readonly McpTaskStoreRecord[] {
    const rows = this.db
      .prepare("SELECT * FROM bot_mcp_tasks WHERE run_id = ? ORDER BY created_at ASC")
      .all(runId) as unknown as RawBotMcpTaskRow[];
    return rows.map(mapBotMcpTaskRow);
  }

  reconcileUncertainOnStartup(nowMs: number): {
    readonly movedToReconcile: number;
    readonly startupCheckKeys: readonly string[];
  } {
    const hasTasksTable = Boolean(
      this.db
        .prepare(
          "SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'bot_mcp_tasks'",
        )
        .get(),
    );
    if (!hasTasksTable) {
      return { movedToReconcile: 0, startupCheckKeys: [] };
    }
    return runInSavepointTx(this.db, () => {
      const movedRes = this.db
        .prepare(
          `UPDATE bot_mcp_tasks
           SET send_intent_state = 'reconcile_required',
               next_poll_at = MIN(next_poll_at, ?),
               updated_at = ?
           WHERE terminal_at IS NULL
             AND send_intent_state IN ('pending', 'sent')`,
        )
        .run(nowMs, nowMs);

      this.db
        .prepare(
          `UPDATE bot_mcp_tasks
           SET next_poll_at = MIN(next_poll_at, ?),
               updated_at = ?
           WHERE terminal_at IS NULL
             AND (
               status = 'input_required'
               OR ttl_ms IS NULL
               OR send_intent_state = 'reconcile_required'
               OR stop_requested_at IS NOT NULL
             )`,
        )
        .run(nowMs, nowMs);

      const rows = this.db
        .prepare(
          `SELECT server_id, task_id
           FROM bot_mcp_tasks
           WHERE terminal_at IS NULL
             AND (
               status = 'input_required'
               OR ttl_ms IS NULL
               OR send_intent_state = 'reconcile_required'
               OR stop_requested_at IS NOT NULL
             )
           ORDER BY next_poll_at ASC, created_at ASC`,
        )
        .all() as unknown as Array<{ readonly server_id: string; readonly task_id: string }>;

      return {
        movedToReconcile: Number(movedRes.changes),
        startupCheckKeys: rows.map((r) => taskCompositeKey(r.server_id, r.task_id)),
      };
    });
  }

  listDueTasks(
    nowMs: number,
    limit = 25,
    startupCheckKeys?: ReadonlySet<string>,
  ): readonly McpTaskStoreRecord[] {
    const capped = Math.max(1, Math.min(25, Math.floor(limit)));
    const dueRows = this.db
      .prepare(
        `SELECT * FROM bot_mcp_tasks
         WHERE terminal_at IS NULL
           AND (
             (stop_requested_at IS NOT NULL AND next_poll_at <= ?)
             OR (
               stop_requested_at IS NULL
               AND (
                 (status = 'working' AND next_poll_at <= ?)
                 OR (status = 'input_required' AND send_intent_state = 'acked' AND next_poll_at <= ?)
                 OR (send_intent_state = 'reconcile_required' AND next_poll_at <= ?)
                 OR (expires_at IS NOT NULL AND expires_at <= ? AND next_poll_at <= ?)
               )
             )
           )
         ORDER BY next_poll_at ASC, created_at ASC
         LIMIT ?`,
      )
      .all(nowMs, nowMs, nowMs, nowMs, nowMs, nowMs, capped) as unknown as RawBotMcpTaskRow[];

    const result: McpTaskRecord[] = dueRows.map(mapBotMcpTaskRow);
    if (!startupCheckKeys || startupCheckKeys.size === 0 || result.length >= capped) {
      return result;
    }

    const seen = new Set(result.map((r) => taskCompositeKey(r.serverId, r.taskId)));
    const nonTerminalRows = this.db
      .prepare(
        `SELECT * FROM bot_mcp_tasks
         WHERE terminal_at IS NULL
         ORDER BY next_poll_at ASC, created_at ASC`,
      )
      .all() as unknown as RawBotMcpTaskRow[];
    for (const row of nonTerminalRows) {
      if (result.length >= capped) break;
      const key = taskCompositeKey(row.server_id, row.task_id);
      if (startupCheckKeys.has(key) && !seen.has(key)) {
        seen.add(key);
        result.push(mapBotMcpTaskRow(row));
      }
    }
    return result;
  }

  listActiveForEstop(): readonly McpTaskRecord[] {
    const rows = this.db
      .prepare(
        `SELECT * FROM bot_mcp_tasks
         WHERE terminal_at IS NULL AND stop_requested_at IS NULL
         ORDER BY created_at ASC`,
      )
      .all() as unknown as RawBotMcpTaskRow[];
    return rows.map(mapBotMcpTaskRow);
  }

  listStopRequestedNonTerminal(): readonly McpTaskRecord[] {
    const rows = this.db
      .prepare(
        `SELECT * FROM bot_mcp_tasks
         WHERE terminal_at IS NULL AND stop_requested_at IS NOT NULL
         ORDER BY created_at ASC`,
      )
      .all() as unknown as RawBotMcpTaskRow[];
    return rows.map(mapBotMcpTaskRow);
  }

  markStopRequestedIfUnset(serverId: string, taskId: string, nowMs: number): boolean {
    const res = this.db
      .prepare(
        `UPDATE bot_mcp_tasks
         SET stop_requested_at = ?, updated_at = ?
         WHERE server_id = ? AND task_id = ? AND terminal_at IS NULL AND stop_requested_at IS NULL`,
      )
      .run(nowMs, nowMs, serverId, taskId);
    return Number(res.changes) === 1;
  }

  markTerminalConfirmed(
    serverId: string,
    taskId: string,
    status: "stopped" | "completed" | "failed",
    nowMs: number,
    opts: {
      readonly resultSha256?: string | null;
      readonly resultIsError?: boolean;
      readonly errorJson?: string | null;
      readonly preserveStopRequestedAt?: boolean;
      readonly confirmRemoteStop?: boolean;
    } = {},
  ): boolean {
    const stopExpr = opts.preserveStopRequestedAt
      ? "stop_requested_at"
      : "COALESCE(stop_requested_at, ?)";
    const confirmRemoteStop = opts.confirmRemoteStop === true || status === "stopped";
    const remoteConfirmExpr = confirmRemoteStop
      ? "COALESCE(remote_stop_confirmed_at, ?)"
      : "remote_stop_confirmed_at";
    const stmt = this.db.prepare(
      `UPDATE bot_mcp_tasks
       SET status = ?,
           stop_requested_at = ${stopExpr},
           remote_stop_confirmed_at = ${remoteConfirmExpr},
           result_sha256 = COALESCE(?, result_sha256),
           result_is_error = ?,
           error_json = COALESCE(?, error_json),
           terminal_at = ?,
           updated_at = ?
       WHERE server_id = ? AND task_id = ? AND terminal_at IS NULL`,
    );
    const args: Array<string | number | null> = [status];
    if (!opts.preserveStopRequestedAt) args.push(nowMs);
    if (confirmRemoteStop) args.push(nowMs);
    args.push(
      opts.resultSha256 ?? null,
      opts.resultIsError ? 1 : 0,
      opts.errorJson ?? null,
      nowMs,
      nowMs,
      serverId,
      taskId,
    );
    const res = stmt.run(...args);
    return Number(res.changes) === 1;
  }

  markStoppedIfNonTerminal(serverId: string, taskId: string, nowMs: number): boolean {
    return this.markTerminalConfirmed(serverId, taskId, "stopped", nowMs);
  }

  applyPollUpdateIfNonTerminal(input: {
    readonly serverId: string;
    readonly taskId: string;
    readonly status: McpTaskStatus;
    readonly statusMessage: string | null;
    readonly remotePollIntervalMs: number | null;
    readonly effectivePollIntervalMs: number;
    readonly nextPollAt: number;
    readonly inputRequestsJson: string | null;
    readonly needsYouCardId: string | null;
    readonly sendIntentState: McpSendIntentState | null;
    readonly resultSha256: string | null;
    readonly resultIsError: boolean;
    readonly errorJson: string | null;
    readonly nowMs: number;
  }): boolean {
    const terminalAt = isTerminalTaskStatus(input.status) ? input.nowMs : null;
    const res = this.db
      .prepare(
        `UPDATE bot_mcp_tasks
         SET status = ?,
             status_message = ?,
             remote_poll_interval_ms = ?,
             effective_poll_interval_ms = ?,
             next_poll_at = ?,
             input_requests_json = ?,
             needs_you_card_id = ?,
             send_intent_state = ?,
             result_sha256 = ?,
             result_is_error = ?,
             error_json = ?,
             updated_at = ?,
             terminal_at = ?
         WHERE server_id = ? AND task_id = ? AND terminal_at IS NULL`,
      )
      .run(
        input.status,
        input.statusMessage,
        input.remotePollIntervalMs,
        input.effectivePollIntervalMs,
        input.nextPollAt,
        input.inputRequestsJson,
        input.needsYouCardId,
        input.sendIntentState,
        input.resultSha256,
        input.resultIsError ? 1 : 0,
        input.errorJson,
        input.nowMs,
        terminalAt,
        input.serverId,
        input.taskId,
      );
    return Number(res.changes) === 1;
  }

  bumpNextPollIfNonTerminal(
    serverId: string,
    taskId: string,
    nextPollAt: number,
    nowMs: number,
  ): boolean {
    const res = this.db
      .prepare(
        `UPDATE bot_mcp_tasks
         SET next_poll_at = ?, updated_at = ?
         WHERE server_id = ? AND task_id = ? AND terminal_at IS NULL`,
      )
      .run(nextPollAt, nowMs, serverId, taskId);
    return Number(res.changes) === 1;
  }

  transitionSendIntentState(input: {
    readonly serverId: string;
    readonly taskId: string;
    readonly sendIntentId: string;
    readonly fromStates: readonly McpSendIntentState[];
    readonly toState: McpSendIntentState;
    readonly nowMs: number;
  }): boolean {
    if (input.fromStates.length === 0) return false;
    const placeholders = input.fromStates.map(() => "?").join(", ");
    const res = this.db
      .prepare(
        `UPDATE bot_mcp_tasks
         SET send_intent_state = ?, updated_at = ?
         WHERE server_id = ?
           AND task_id = ?
           AND send_intent_id = ?
           AND send_intent_state IN (${placeholders})
           AND terminal_at IS NULL`,
      )
      .run(
        input.toState,
        input.nowMs,
        input.serverId,
        input.taskId,
        input.sendIntentId,
        ...input.fromStates,
      );
    return Number(res.changes) === 1;
  }
}

import { sql } from "drizzle-orm";
import {
  check,
  index,
  integer,
  primaryKey,
  sqliteTable,
  text,
  unique,
} from "drizzle-orm/sqlite-core";
import { botRuns, bots } from "./schema-p4";

export const botMcpTasks = sqliteTable(
  "bot_mcp_tasks",
  {
    serverId: text("server_id").notNull(),
    taskId: text("task_id").notNull(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    runId: text("run_id")
      .notNull()
      .references(() => botRuns.runId),
    stepId: text("step_id").notNull(),
    toolName: text("tool_name").notNull(),
    routeMode: text("route_mode").notNull(),
    shimId: text("shim_id"),
    protocolVersion: text("protocol_version").notNull(),
    status: text("status").notNull(),
    statusMessage: text("status_message"),
    ttlMs: integer("ttl_ms"),
    remotePollIntervalMs: integer("remote_poll_interval_ms"),
    effectivePollIntervalMs: integer("effective_poll_interval_ms").notNull(),
    nextPollAt: integer("next_poll_at").notNull(),
    expiresAt: integer("expires_at"),
    inputRequestsJson: text("input_requests_json"),
    needsYouCardId: text("needs_you_card_id"),
    sendIntentId: text("send_intent_id"),
    sendIntentState: text("send_intent_state"),
    sendIntentPayloadSha256: text("send_intent_payload_sha256"),
    stopRequestedAt: integer("stop_requested_at"),
    resultSha256: text("result_sha256"),
    resultIsError: integer("result_is_error").notNull().default(0),
    errorJson: text("error_json"),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
    terminalAt: integer("terminal_at"),
  },
  (t) => [
    primaryKey({ columns: [t.serverId, t.taskId] }),
    index("idx_bot_mcp_tasks_poll").on(t.status, t.nextPollAt),
    index("idx_bot_mcp_tasks_run").on(t.runId, t.status),
    check("bot_mcp_tasks_route_mode_chk", sql`${t.routeMode} IN ('native', 'shim')`),
    check(
      "bot_mcp_tasks_protocol_version_chk",
      sql`${t.protocolVersion} IN ('2025-11-25', '2026-07-28')`,
    ),
    check(
      "bot_mcp_tasks_status_chk",
      sql`${t.status} IN ('working', 'input_required', 'completed', 'failed', 'stopped')`,
    ),
    check("bot_mcp_tasks_ttl_ms_chk", sql`${t.ttlMs} IS NULL OR ${t.ttlMs} > 0`),
    check(
      "bot_mcp_tasks_remote_poll_chk",
      sql`${t.remotePollIntervalMs} IS NULL OR ${t.remotePollIntervalMs} >= 0`,
    ),
    check("bot_mcp_tasks_effective_poll_chk", sql`${t.effectivePollIntervalMs} >= 250`),
    check(
      "bot_mcp_tasks_input_requests_json_chk",
      sql`${t.inputRequestsJson} IS NULL OR json_valid(${t.inputRequestsJson})`,
    ),
    check(
      "bot_mcp_tasks_send_intent_state_chk",
      sql`${t.sendIntentState} IS NULL OR ${t.sendIntentState} IN ('pending', 'sent', 'acked', 'reconcile_required')`,
    ),
    check(
      "bot_mcp_tasks_result_sha_chk",
      sql`${t.resultSha256} IS NULL OR (length(${t.resultSha256}) = 64 AND ${t.resultSha256} NOT GLOB '*[^0-9a-f]*')`,
    ),
    check("bot_mcp_tasks_result_is_error_chk", sql`${t.resultIsError} IN (0, 1)`),
    check(
      "bot_mcp_tasks_error_json_chk",
      sql`${t.errorJson} IS NULL OR json_valid(${t.errorJson})`,
    ),
    check(
      "bot_mcp_tasks_terminal_chk",
      sql`(${t.status} IN ('completed', 'failed', 'stopped')) = (${t.terminalAt} IS NOT NULL)`,
    ),
  ],
);

export const shimFirings = sqliteTable(
  "shim_firings",
  {
    shimId: text("shim_id").notNull(),
    bucketDay: text("bucket_day").notNull(),
    capability: text("capability").notNull(),
    category: text("category").notNull(),
    evaluations: integer("evaluations").notNull().default(0),
    bypassed: integer("bypassed").notNull().default(0),
    firings: integer("firings").notNull().default(0),
    bucketComplete: integer("bucket_complete").notNull().default(0),
    lastFiredAt: integer("last_fired_at"),
  },
  (t) => [
    primaryKey({ columns: [t.shimId, t.bucketDay] }),
    check(
      "shim_firings_category_chk",
      sql`${t.category} IN ('mcp_shim', 'prompt_shim', 'provider_quirk', 'polyfill')`,
    ),
    check("shim_firings_evaluations_chk", sql`${t.evaluations} >= 0`),
    check("shim_firings_bypassed_chk", sql`${t.bypassed} >= 0`),
    check("shim_firings_firings_chk", sql`${t.firings} >= 0`),
    check("shim_firings_bucket_complete_chk", sql`${t.bucketComplete} IN (0, 1)`),
  ],
);

export const botSkillStaging = sqliteTable(
  "bot_skill_staging",
  {
    stagingId: text("staging_id").primaryKey(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    serverId: text("server_id").notNull(),
    skillUri: text("skill_uri").notNull(),
    manifestSha256: text("manifest_sha256").notNull(),
    treeSha256: text("tree_sha256").notNull(),
    isDynamic: integer("is_dynamic").notNull().default(0),
    filesJson: text("files_json").notNull(),
    status: text("status").notNull(),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    unique("bot_skill_staging_bot_server_uri_tree_uniq").on(
      t.botId,
      t.serverId,
      t.skillUri,
      t.treeSha256,
    ),
    check("bot_skill_staging_dynamic_chk", sql`${t.isDynamic} IN (0, 1)`),
    check("bot_skill_staging_files_json_chk", sql`json_valid(${t.filesJson})`),
    check(
      "bot_skill_staging_status_chk",
      sql`${t.status} IN ('staged', 'verified', 'rejected', 'promoted')`,
    ),
  ],
);

export const botMcpFileHosts = sqliteTable(
  "bot_mcp_file_hosts",
  {
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    host: text("host").notNull(),
    createdAt: integer("created_at").notNull(),
  },
  (t) => [primaryKey({ columns: [t.botId, t.host] })],
);

export const botExecHosts = sqliteTable(
  "bot_exec_hosts",
  {
    hostId: text("host_id").primaryKey(),
    kind: text("kind").notNull(),
    label: text("label").notNull(),
    address: text("address"),
    state: text("state").notNull(),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    check("bot_exec_hosts_kind_chk", sql`${t.kind} IN ('local', 'ssh', 'remote_agentflow')`),
    check(
      "bot_exec_hosts_state_chk",
      sql`${t.state} IN ('ready', 'server_required', 'unreachable')`,
    ),
  ],
);

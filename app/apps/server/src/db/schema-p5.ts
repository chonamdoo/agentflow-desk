import { sql } from "drizzle-orm";
import {
  check,
  index,
  integer,
  primaryKey,
  sqliteTable,
  text,
  unique,
  uniqueIndex,
} from "drizzle-orm/sqlite-core";
import { botDeliverables, botRuns, bots, providerBindings } from "./schema-p4";
import { p45InstallIntents } from "./schema-p45";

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
    sendIntentInputKey: text("send_intent_input_key"),
    stopRequestedAt: integer("stop_requested_at"),
    remoteStopConfirmedAt: integer("remote_stop_confirmed_at"),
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
    routeMode: text("route_mode"),
    shimId: text("shim_id"),
    runId: text("run_id"),
    approvalId: text("approval_id"),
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
    check(
      "bot_skill_staging_route_mode_chk",
      sql`${t.routeMode} IS NULL OR ${t.routeMode} IN ('native', 'shim')`,
    ),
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

export const p45InstallIntentRaw = sqliteTable(
  "p45_install_intent_raw",
  {
    intentId: text("intent_id")
      .primaryKey()
      .references(() => p45InstallIntents.intentId, { onDelete: "cascade" }),
    policyEpoch: integer("policy_epoch").notNull(),
    packVersion: integer("pack_version"),
    rawFilesJson: text("raw_files_json").notNull(),
  },
  (t) => [
    check("p45_install_intent_raw_policy_epoch_chk", sql`${t.policyEpoch} >= 1`),
    check(
      "p45_install_intent_raw_pack_version_chk",
      sql`${t.packVersion} IS NULL OR ${t.packVersion} >= 1`,
    ),
    check("p45_install_intent_raw_files_json_chk", sql`json_valid(${t.rawFilesJson})`),
  ],
);

export const botVerificationReceipts = sqliteTable(
  "bot_verification_receipts",
  {
    receiptId: text("receipt_id").primaryKey(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    runId: text("run_id")
      .notNull()
      .references(() => botRuns.runId),
    deliverableId: text("deliverable_id").references(() => botDeliverables.deliverableId),
    gitSha: text("git_sha").notNull(),
    verifiedScopeJson: text("verified_scope_json").notNull(),
    unverifiedScopeJson: text("unverified_scope_json").notNull(),
    createdAt: integer("created_at").notNull(),
  },
  (t) => [
    index("idx_bot_verification_receipts_bot_run").on(t.botId, t.runId, t.createdAt),
    check(
      "bot_verification_receipts_git_sha_chk",
      sql`length(${t.gitSha}) BETWEEN 7 AND 40 AND ${t.gitSha} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check("bot_verification_receipts_verified_json_chk", sql`json_valid(${t.verifiedScopeJson})`),
    check(
      "bot_verification_receipts_unverified_json_chk",
      sql`json_valid(${t.unverifiedScopeJson})`,
    ),
  ],
);

export const botRouteSteps = sqliteTable(
  "bot_route_steps",
  {
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    routineKey: text("routine_key").notNull().default(""),
    seq: integer("seq").notNull(),
    stepKey: text("step_key").notNull(),
    slot: text("slot").notNull(),
    bindingId: text("binding_id")
      .notNull()
      .references(() => providerBindings.bindingId),
    requiredCapsJson: text("required_caps_json").notNull().default("[]"),
    paramsJson: text("params_json").notNull().default("{}"),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.botId, t.routineKey, t.seq] }),
    index("idx_bot_route_steps_binding").on(t.bindingId),
    check("bot_route_steps_seq_chk", sql`${t.seq} >= 1`),
    check("bot_route_steps_step_key_chk", sql`length(trim(${t.stepKey})) > 0`),
    check(
      "bot_route_steps_slot_chk",
      sql`${t.slot} IN ('bot_turn','bot_draft','bot_polish','bot_media')`,
    ),
    check("bot_route_steps_required_caps_json_chk", sql`json_valid(${t.requiredCapsJson})`),
    check("bot_route_steps_params_json_chk", sql`json_valid(${t.paramsJson})`),
  ],
);

export const botConversations = sqliteTable(
  "bot_conversations",
  {
    conversationId: text("conversation_id").primaryKey(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    title: text("title"),
    archivedAt: integer("archived_at"),
    resumeToken: text("resume_token"),
    resumeBindingHash: text("resume_binding_hash"),
    resumeEpoch: integer("resume_epoch").notNull().default(0),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    index("idx_bot_conversations_bot").on(t.botId, t.updatedAt),
    check("bot_conversations_id_chk", sql`length(trim(${t.conversationId})) > 0`),
  ],
);

export const botChatMessages = sqliteTable(
  "bot_chat_messages",
  {
    messageId: text("message_id").primaryKey(),
    conversationId: text("conversation_id")
      .notNull()
      .references(() => botConversations.conversationId),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    seq: integer("seq").notNull(),
    role: text("role").notNull(),
    content: text("content").notNull(),
    contentRevision: integer("content_revision").notNull().default(0),
    phase: text("phase").notNull().default("done"),
    clientMessageId: text("client_message_id"),
    linkedRunId: text("linked_run_id"),
    linkedApprovalId: text("linked_approval_id"),
    linkedProjectId: text("linked_project_id"),
    statusCode: text("status_code"),
    reasonCode: text("reason_code"),
    toolEventsJson: text("tool_events_json"),
    createdAt: integer("created_at").notNull(),
  },
  (t) => [
    unique("bot_chat_messages_conv_seq_uniq").on(t.conversationId, t.seq),
    uniqueIndex("bot_chat_messages_client_id_uniq")
      .on(t.conversationId, t.clientMessageId)
      .where(sql`${t.clientMessageId} IS NOT NULL`),
    index("idx_bot_chat_messages_bot_created").on(t.botId, t.createdAt),
    index("bot_chat_messages_bot_conv_seq_idx").on(t.botId, t.conversationId, t.seq),
    index("idx_bot_chat_messages_open_phase")
      .on(t.conversationId, t.seq)
      .where(sql`${t.phase} NOT IN ('done', 'failed')`),
    check("bot_chat_messages_seq_chk", sql`${t.seq} >= 1`),
    check("bot_chat_messages_role_chk", sql`${t.role} IN ('user','assistant','system','tool')`),
    check(
      "bot_chat_messages_tool_events_json_chk",
      sql`${t.toolEventsJson} IS NULL OR json_valid(${t.toolEventsJson})`,
    ),
  ],
);

export const botPage = sqliteTable(
  "bot_page",
  {
    pageSeq: integer("page_seq").primaryKey({ autoIncrement: true }),
    messageId: text("message_id")
      .notNull()
      .unique()
      .references(() => botChatMessages.messageId, { onDelete: "cascade" }),
    botId: text("bot_id").notNull(),
    conversationId: text("conversation_id").notNull(),
  },
  (t) => [
    index("bot_page_bot_seq_idx").on(t.botId, t.pageSeq),
    index("bot_page_bot_conv_seq_idx").on(t.botId, t.conversationId, t.pageSeq),
  ],
);

export const botPendingActions = sqliteTable(
  "bot_pending_actions",
  {
    actionId: text("action_id").primaryKey(),
    approvalId: text("approval_id").notNull().unique(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    runId: text("run_id")
      .notNull()
      .references(() => botRuns.runId),
    conversationId: text("conversation_id"),
    toolName: text("tool_name").notNull(),
    actionClass: text("action_class").notNull(),
    targetKind: text("target_kind").notNull(),
    targetValue: text("target_value").notNull(),
    argsJson: text("args_json").notNull(),
    payloadSha256: text("payload_sha256").notNull(),
    policyEpoch: integer("policy_epoch").notNull(),
    status: text("status").notNull(),
    resultJson: text("result_json"),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    index("idx_bot_pending_actions_bot_status").on(t.botId, t.status),
    index("idx_bot_pending_actions_run").on(t.runId),
    check("bot_pending_actions_args_json_chk", sql`json_valid(${t.argsJson})`),
    check(
      "bot_pending_actions_result_json_chk",
      sql`${t.resultJson} IS NULL OR json_valid(${t.resultJson})`,
    ),
    check(
      "bot_pending_actions_payload_sha_chk",
      sql`length(${t.payloadSha256}) = 64 AND ${t.payloadSha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check(
      "bot_pending_actions_status_chk",
      sql`${t.status} IN ('waiting','executed','denied','expired','failed','uncertain')`,
    ),
  ],
);

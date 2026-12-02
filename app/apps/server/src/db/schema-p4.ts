import { sql } from "drizzle-orm";
import {
  type AnySQLiteColumn,
  check,
  index,
  integer,
  primaryKey,
  sqliteTable,
  text,
  unique,
  uniqueIndex,
} from "drizzle-orm/sqlite-core";
import { botSkillStaging } from "./schema-p5";
import { providerAccounts } from "./schema-provider-accounts";

const GENESIS_EVENT_SHA256 = "0".repeat(64);

export const providerBindings = sqliteTable(
  "provider_bindings",
  {
    bindingId: text("binding_id").primaryKey(),
    harness: text("harness").notNull(),
    model: text("model").notNull(),
    authMode: text("auth_mode").notNull(),
    vaultRef: text("vault_ref"),
    endpoint: text("endpoint"),
    adapter: text("adapter"),
    accountId: text("account_id").references(() => providerAccounts.id),
  },
  (t) => [
    check(
      "provider_bindings_harness_chk",
      sql`${t.harness} IN ('claude-code','codex','agy','gemini','grok','ollama','lmstudio','acp','openai-compat','http-media')`,
    ),
    check(
      "provider_bindings_auth_mode_chk",
      sql`${t.authMode} IN ('host_cli_login','vault_ref','none')`,
    ),
    check(
      "provider_bindings_http_auth_mode_chk",
      sql`${t.harness} NOT IN ('openai-compat','http-media') OR ${t.authMode} != 'host_cli_login'`,
    ),
    check(
      "provider_bindings_vault_ref_mode_chk",
      sql`(${t.authMode} = 'vault_ref') = (${t.vaultRef} IS NOT NULL)`,
    ),
    check(
      "provider_bindings_vault_ref_prefix_chk",
      sql`${t.vaultRef} IS NULL OR ${t.vaultRef} GLOB 'vault:*'`,
    ),
    check(
      "provider_bindings_endpoint_harness_chk",
      sql`${t.endpoint} IS NULL OR ${t.harness} IN ('ollama','lmstudio','acp','openai-compat','http-media')`,
    ),
    check(
      "provider_bindings_endpoint_required_chk",
      sql`${t.harness} NOT IN ('openai-compat','http-media') OR ${t.endpoint} IS NOT NULL`,
    ),
    check(
      "provider_bindings_endpoint_url_chk",
      sql`${t.endpoint} IS NULL OR ((${t.endpoint} LIKE 'http:' || char(47) || char(47) || '%' OR ${t.endpoint} LIKE 'https:' || char(47) || char(47) || '%') AND instr(${t.endpoint}, '@') = 0 AND instr(${t.endpoint}, '?') = 0 AND instr(${t.endpoint}, '#') = 0)`,
    ),
    check(
      "provider_bindings_adapter_harness_chk",
      sql`(${t.harness} = 'http-media') = (${t.adapter} IS NOT NULL)`,
    ),
    check(
      "provider_bindings_adapter_slug_chk",
      sql`${t.adapter} IS NULL OR (length(${t.adapter}) BETWEEN 1 AND 63 AND substr(${t.adapter}, 1, 1) GLOB '[a-z0-9]' AND ${t.adapter} NOT GLOB '*[^a-z0-9-]*')`,
    ),
  ],
);

export const bots = sqliteTable(
  "bots",
  {
    botId: text("bot_id").primaryKey(),
    slug: text("slug").notNull().unique(),
    displayName: text("display_name").notNull(),
    kind: text("kind").notNull(),
    role: text("role").notNull(),
    soulSha256: text("soul_sha256").notNull(),
    autonomyLevel: integer("autonomy_level").notNull().default(0),
    execTier: integer("exec_tier").notNull().default(1),
    bindingId: text("binding_id").references(() => providerBindings.bindingId),
    policyEpoch: integer("policy_epoch").notNull().default(1),
    state: text("state").notNull().default("active"),
    parentBotId: text("parent_bot_id").references((): AnySQLiteColumn => bots.botId),
    expiresAt: integer("expires_at"),
    execHostId: text("exec_host_id"),
    originTemplateId: text("origin_template_id"),
    avatarSeed: text("avatar_seed"),
    bindingGeneration: integer("binding_generation").notNull().default(1),
    memoryGeneration: integer("memory_generation").notNull().default(1),
    memoryTokenCap: integer("memory_token_cap"),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    uniqueIndex("bots_one_primary")
      .on(t.kind)
      .where(sql`${t.kind} = 'primary' AND ${t.state} != 'archived'`),
    check("bots_kind_chk", sql`${t.kind} IN ('primary','specialist','ephemeral')`),
    check(
      "bots_soul_sha_chk",
      sql`length(${t.soulSha256}) = 64 AND ${t.soulSha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check("bots_autonomy_chk", sql`${t.autonomyLevel} BETWEEN 0 AND 3`),
    check("bots_exec_tier_chk", sql`${t.execTier} IN (1, 2)`),
    check("bots_policy_epoch_chk", sql`${t.policyEpoch} >= 1`),
    check("bots_binding_gen_chk", sql`${t.bindingGeneration} >= 1`),
    check("bots_memory_gen_chk", sql`${t.memoryGeneration} >= 1`),
    check(
      "bots_memory_token_cap_chk",
      sql`${t.memoryTokenCap} IS NULL OR ${t.memoryTokenCap} >= 0`,
    ),
    check("bots_state_chk", sql`${t.state} IN ('active','paused','estopped','archived')`),
    check(
      "bots_ephemeral_chk",
      sql`(${t.kind} = 'ephemeral') = (${t.parentBotId} IS NOT NULL AND ${t.expiresAt} IS NOT NULL)`,
    ),
  ],
);

export const botCapabilities = sqliteTable(
  "bot_capabilities",
  {
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    capability: text("capability").notNull(),
    scopeJson: text("scope_json").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.botId, t.capability] }),
    check("bot_capabilities_scope_json_chk", sql`json_valid(${t.scopeJson})`),
  ],
);

export const botConnections = sqliteTable(
  "bot_connections",
  {
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    connectorId: text("connector_id").notNull(),
    toolManifestSha256: text("tool_manifest_sha256").notNull(),
    verifiedReadOnly: integer("verified_read_only").notNull().default(0),
    vaultRef: text("vault_ref"),
  },
  (t) => [
    primaryKey({ columns: [t.botId, t.connectorId] }),
    check(
      "bot_connections_manifest_sha_chk",
      sql`length(${t.toolManifestSha256}) = 64 AND ${t.toolManifestSha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check("bot_connections_ro_chk", sql`${t.verifiedReadOnly} IN (0, 1)`),
    check(
      "bot_connections_vault_ref_chk",
      sql`${t.vaultRef} IS NULL OR ${t.vaultRef} GLOB 'vault:*'`,
    ),
  ],
);

export const botSkills = sqliteTable(
  "bot_skills",
  {
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    skillId: text("skill_id").notNull(),
    gitCommit: text("git_commit").notNull(),
    treeSha256: text("tree_sha256").notNull(),
    pinnedBy: text("pinned_by").notNull(),
    pinnedAt: integer("pinned_at").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.botId, t.skillId] }),
    check(
      "bot_skills_git_commit_chk",
      sql`length(${t.gitCommit}) = 40 AND ${t.gitCommit} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check(
      "bot_skills_tree_sha_chk",
      sql`length(${t.treeSha256}) = 64 AND ${t.treeSha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check("bot_skills_pinned_by_chk", sql`${t.pinnedBy} = 'owner'`),
  ],
);

export const botGuards = sqliteTable(
  "bot_guards",
  {
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    guard: text("guard").notNull(),
    mode: text("mode").notNull(),
    dailyCap: integer("daily_cap"),
    perActionCapMinor: integer("per_action_cap_minor"),
    tz: text("tz").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.botId, t.guard] }),
    check("bot_guards_lower_chk", sql`${t.guard} NOT GLOB '*[A-Z]*'`),
    check("bot_guards_mode_chk", sql`${t.mode} IN ('ask_every_time','daily_allowance','deny')`),
    check(
      "bot_guards_high_risk_chk",
      sql`(lower(${t.guard}) NOT IN ('financial','destructive') AND lower(${t.guard}) NOT LIKE 'financial:%' AND lower(${t.guard}) NOT LIKE 'destructive:%') OR ${t.mode} IN ('ask_every_time','deny')`,
    ),
    check(
      "bot_guards_daily_cap_chk",
      sql`(${t.mode} = 'daily_allowance') = (${t.dailyCap} IS NOT NULL AND ${t.dailyCap} > 0)`,
    ),
  ],
);

export const botGuardLedger = sqliteTable(
  "bot_guard_ledger",
  {
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    guard: text("guard").notNull(),
    dayKey: text("day_key").notNull(),
    used: integer("used").notNull().default(0),
  },
  (t) => [
    primaryKey({ columns: [t.botId, t.guard, t.dayKey] }),
    check("bot_guard_ledger_used_chk", sql`${t.used} >= 0`),
  ],
);

export const botApprovals = sqliteTable(
  "bot_approvals",
  {
    approvalId: text("approval_id").primaryKey(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    runId: text("run_id").notNull(),
    actionId: text("action_id").notNull(),
    actionClass: text("action_class").notNull(),
    reversible: integer("reversible").notNull().default(0),
    tainted: integer("tainted").notNull().default(1),
    payloadSha256: text("payload_sha256").notNull(),
    policyEpoch: integer("policy_epoch").notNull(),
    status: text("status").notNull(),
    createdAt: integer("created_at").notNull(),
    expiresAt: integer("expires_at").notNull(),
    approvedAt: integer("approved_at"),
    consumedAt: integer("consumed_at"),
    approvedBy: text("approved_by"),
    channel: text("channel"),
  },
  (t) => [
    index("bot_approvals_bot_status_idx").on(t.botId, t.status),
    check(
      "bot_approvals_action_class_chk",
      sql`${t.actionClass} IN ('read_local','read_remote_verified','read_remote','draft_local','write_scoped','write_external','send','financial','destructive','bot_contact','credential_fill','af_delegate','deliverable_signoff','resume_run')`,
    ),
    check("bot_approvals_rev_chk", sql`${t.reversible} IN (0, 1)`),
    check("bot_approvals_tainted_chk", sql`${t.tainted} IN (0, 1)`),
    check(
      "bot_approvals_payload_sha_chk",
      sql`length(${t.payloadSha256}) = 64 AND ${t.payloadSha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check("bot_approvals_epoch_chk", sql`${t.policyEpoch} >= 1`),
    check(
      "bot_approvals_status_chk",
      sql`${t.status} IN ('pending','approved','denied','consumed','expired','void')`,
    ),
    check("bot_approvals_exp_chk", sql`${t.expiresAt} > ${t.createdAt}`),
    check(
      "bot_approvals_consumed_chk",
      sql`(${t.status} = 'consumed') = (${t.consumedAt} IS NOT NULL)`,
    ),
  ],
);

export const deskFlags = sqliteTable("desk_flags", {
  key: text("key").primaryKey(),
  value: text("value").notNull(),
  updatedAt: integer("updated_at").notNull(),
});

export const botRuns = sqliteTable(
  "bot_runs",
  {
    runId: text("run_id").primaryKey(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    domain: text("domain").notNull(),
    parentRunId: text("parent_run_id").references((): AnySQLiteColumn => botRuns.runId),
    chainId: text("chain_id").notNull(),
    routineId: text("routine_id"),
    studioId: text("studio_id"),
    rootPrincipal: text("root_principal").notNull(),
    taint: integer("taint").notNull(),
    authorityCeiling: integer("authority_ceiling").notNull(),
    policyEpoch: integer("policy_epoch").notNull(),
    state: text("state").notNull(),
    consecutiveFailures: integer("consecutive_failures").notNull().default(0),
    tokenBudget: integer("token_budget").notNull(),
    tokensUsed: integer("tokens_used").notNull().default(0),
    lastEventSeq: integer("last_event_seq").notNull().default(0),
    lastEventSha256: text("last_event_sha256").notNull().default(GENESIS_EVENT_SHA256),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
    finishedAt: integer("finished_at"),
  },
  (t) => [
    check("bot_runs_id_chk", sql`length(trim(${t.runId})) > 0`),
    check("bot_runs_bot_id_chk", sql`length(trim(${t.botId})) > 0`),
    check(
      "bot_runs_domain_chk",
      sql`${t.domain} IN ('research','browser_ops','studio','inbox','calendar','finance','crm','hardware','custom')`,
    ),
    check("bot_runs_taint_chk", sql`${t.taint} IN (0, 1)`),
    check("bot_runs_ceiling_chk", sql`${t.authorityCeiling} BETWEEN 0 AND 3`),
    check("bot_runs_epoch_chk", sql`${t.policyEpoch} >= 1`),
    check(
      "bot_runs_state_chk",
      sql`${t.state} IN ('QUEUED','PRECHECK','QUIET_SKIP','RUNNING','WAITING_APPROVAL','WAITING_HUMAN_WALL','WAITING_DELEGATION','VERIFYING','AWAITING_SIGNOFF','DONE','NEEDS_YOU','FAILED','CANCELLED','ESTOPPED')`,
    ),
    check("bot_runs_budget_chk", sql`${t.tokenBudget} > 0 AND ${t.tokensUsed} >= 0`),
  ],
);

export const botRunSteps = sqliteTable(
  "bot_run_steps",
  {
    stepId: text("step_id").primaryKey(),
    runId: text("run_id")
      .notNull()
      .references(() => botRuns.runId),
    seq: integer("seq").notNull(),
    kind: text("kind").notNull(),
    actionClass: text("action_class"),
    sideEffect: integer("side_effect").notNull().default(0),
    idempotencyKey: text("idempotency_key").unique(),
    state: text("state").notNull(),
    inputSha256: text("input_sha256"),
    outputSha256: text("output_sha256"),
    outputRef: text("output_ref"),
    approvalId: text("approval_id"),
    memoryPackSha256: text("memory_pack_sha256"),
    startedAt: integer("started_at"),
    endedAt: integer("ended_at"),
  },
  (t) => [
    unique("bot_run_steps_run_seq_uniq").on(t.runId, t.seq),
    check("bot_run_steps_seq_chk", sql`${t.seq} >= 1`),
    check(
      "bot_run_steps_kind_chk",
      sql`${t.kind} IN ('llm_turn','tool','precheck','validate','af_delegate','wait')`,
    ),
    check("bot_run_steps_se_chk", sql`${t.sideEffect} IN (0, 1)`),
    check(
      "bot_run_steps_state_chk",
      sql`${t.state} IN ('planned','gated','executing','succeeded','failed','uncertain','skipped','blocked_wall')`,
    ),
  ],
);

export const botDeliverables = sqliteTable(
  "bot_deliverables",
  {
    deliverableId: text("deliverable_id").primaryKey(),
    runId: text("run_id")
      .notNull()
      .references(() => botRuns.runId),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    stepId: text("step_id").references(() => botRunSteps.stepId),
    issuer: text("issuer").notNull().default("bot"),
    type: text("type").notNull(),
    artifactSha256: text("artifact_sha256").notNull(),
    bytes: integer("bytes").notNull(),
    vaultRef: text("vault_ref").notNull(),
    receiptState: text("receipt_state").notNull(),
    required: integer("required").notNull().default(1),
    validatorsJson: text("validators_json"),
    validatorsSha256: text("validators_sha256"),
    signoffRequired: integer("signoff_required").notNull(),
    signoffApprovalId: text("signoff_approval_id"),
    externalEffectRef: text("external_effect_ref"),
    supersededBy: text("superseded_by").references(
      (): AnySQLiteColumn => botDeliverables.deliverableId,
    ),
    sealedSha256: text("sealed_sha256"),
    sealedAt: integer("sealed_at"),
  },
  (t) => [
    uniqueIndex("bot_deliverables_unique_step_desk")
      .on(t.runId, t.stepId)
      .where(
        sql`${t.stepId} IS NOT NULL AND ${t.issuer} = 'desk' AND ${t.receiptState} != 'INVALID'`,
      ),
    uniqueIndex("bot_deliverables_unique_effect_ref")
      .on(t.externalEffectRef)
      .where(sql`${t.externalEffectRef} IS NOT NULL`),
    check("bot_deliverables_issuer_chk", sql`${t.issuer} IN ('bot','desk')`),
    check(
      "bot_deliverables_type_chk",
      sql`${t.type} IN ('csv','pdf','media','image_set','email_draft','post_draft','research_report','ledger_entry','skill_patch','external_effect','af_run','bot_page','calendar_ics')`,
    ),
    check(
      "bot_deliverables_state_chk",
      sql`${t.receiptState} IN ('DRAFT','VALIDATED','INVALID','SIGNED_OFF','SEALED')`,
    ),
  ],
);

export const botRunEvents = sqliteTable(
  "bot_run_events",
  {
    runId: text("run_id")
      .notNull()
      .references(() => botRuns.runId),
    seq: integer("seq").notNull(),
    type: text("type").notNull(),
    payloadJson: text("payload_json").notNull(),
    prevSha256: text("prev_sha256").notNull(),
    sha256: text("sha256").notNull(),
    at: integer("at").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.runId, t.seq] }),
    check("bot_run_events_seq_chk", sql`${t.seq} >= 1`),
    check("bot_run_events_payload_chk", sql`length(CAST(${t.payloadJson} AS BLOB)) <= 8192`),
  ],
);

export const p4RoomBots = sqliteTable(
  "p4_room_bots",
  {
    botId: text("bot_id").primaryKey(),
    slug: text("slug").notNull(),
    autonomyLevel: integer("autonomy_level").notNull(),
    isPrimary: integer("is_primary").notNull(),
  },
  (t) => [
    check("p4_room_bots_autonomy_chk", sql`${t.autonomyLevel} BETWEEN 0 AND 3`),
    check("p4_room_bots_primary_chk", sql`${t.isPrimary} IN (0, 1)`),
  ],
);

export const p4Rooms = sqliteTable(
  "p4_rooms",
  {
    roomId: text("room_id").primaryKey(),
    name: text("name").notNull(),
    mode: text("mode").notNull(),
    coordinatorBotId: text("coordinator_bot_id"),
    state: text("state").notNull(),
    turnOwner: text("turn_owner"),
    turnSeq: integer("turn_seq").notNull(),
    turnDeadline: integer("turn_deadline"),
    policyEpoch: integer("policy_epoch").notNull(),
    maxHops: integer("max_hops").notNull(),
    chainTokenBudget: integer("chain_token_budget").notNull(),
    activeChainId: text("active_chain_id"),
    activeTurnBody: text("active_turn_body"),
    activeTurnEnvelopeXml: text("active_turn_envelope_xml"),
    pendingBotId: text("pending_bot_id"),
    pendingFromBotId: text("pending_from_bot_id"),
    pendingDeliveryBody: text("pending_delivery_body"),
    pendingDeliveryEnvelopeXml: text("pending_delivery_envelope_xml"),
    pendingIsLeaseRetry: integer("pending_is_lease_retry").notNull(),
    pendingPipelineTargetsJson: text("pending_pipeline_targets_json").notNull(),
    pendingPipelineIndex: integer("pending_pipeline_index").notNull(),
    standupNextIndex: integer("standup_next_index").notNull(),
    leaseRetryBotId: text("lease_retry_bot_id"),
    leaseRetryCount: integer("lease_retry_count").notNull(),
    interruptRequested: integer("interrupt_requested").notNull(),
    ingressQueueJson: text("ingress_queue_json").notNull(),
    recentRouteTimestampsJson: text("recent_route_timestamps_json").notNull(),
    hops: integer("hops").notNull().default(0),
    archivedAt: integer("archived_at"),
    createdAt: integer("created_at").notNull().default(0),
    updatedAt: integer("updated_at").notNull().default(0),
    presetId: text("preset_id"),
  },
  (t) => [
    index("p4_rooms_archived_idx")
      .on(t.archivedAt, t.roomId)
      .where(sql`${t.archivedAt} IS NOT NULL`),
    check("p4_rooms_mode_chk", sql`${t.mode} IN ('pipeline','coordinator','standup')`),
    check(
      "p4_rooms_state_chk",
      sql`${t.state} IN ('IDLE','ROUTING','TURN_ACTIVE','AWAITING_OWNER','HALTED_LOOP','HALTED_BUDGET','ESTOPPED','COMPLETED','ARCHIVED')`,
    ),
  ],
);

export const p4RoomMembers = sqliteTable(
  "p4_room_members",
  {
    roomId: text("room_id").notNull(),
    botId: text("bot_id").notNull(),
    ordinal: integer("ordinal").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.roomId, t.botId] }),
    unique("p4_room_members_ordinal_uniq").on(t.roomId, t.ordinal),
  ],
);

export const p4RoomChains = sqliteTable(
  "p4_room_chains",
  {
    chainId: text("chain_id").primaryKey(),
    roomId: text("room_id").notNull(),
    rootPrincipal: text("root_principal").notNull(),
    taint: integer("taint").notNull(),
    authorityCeiling: integer("authority_ceiling").notNull(),
    hop: integer("hop").notNull(),
    tokensUsed: integer("tokens_used").notNull(),
    status: text("status").notNull(),
    createdAt: integer("created_at").notNull(),
    maxHops: integer("max_hops").notNull(),
    tokenBudget: integer("token_budget").notNull(),
    botVisitCountsJson: text("bot_visit_counts_json").notNull(),
    seenEdgesJson: text("seen_edges_json").notNull(),
    seenBriefsJson: text("seen_briefs_json").notNull(),
  },
  (t) => [
    check("p4_room_chains_taint_ceiling_chk", sql`${t.taint} = 0 OR ${t.authorityCeiling} <= 1`),
  ],
);

export const p4RoomMessages = sqliteTable(
  "p4_room_messages",
  {
    msgId: text("msg_id").primaryKey(),
    roomId: text("room_id").notNull(),
    chainId: text("chain_id"),
    originClass: text("origin_class").notNull(),
    authorRef: text("author_ref").notNull(),
    taint: integer("taint").notNull(),
    bodyRef: text("body_ref").notNull(),
    bodyText: text("body_text").notNull(),
    bodySha256: text("body_sha256").notNull(),
    envelopeXml: text("envelope_xml"),
    createdAt: integer("created_at").notNull(),
    seqOrder: integer("seq_order").notNull(),
  },
  (t) => [
    uniqueIndex("p4_room_messages_room_seq_uniq").on(t.roomId, t.seqOrder),
    index("p4_room_messages_chain_seq_idx").on(t.roomId, t.chainId, t.seqOrder),
  ],
);

export const p4RoomHandoffs = sqliteTable(
  "p4_room_handoffs",
  {
    chainId: text("chain_id").notNull(),
    hop: integer("hop").notNull(),
    fromBot: text("from_bot").notNull(),
    toBot: text("to_bot").notNull(),
    briefSha256: text("brief_sha256").notNull(),
    normalizedBriefSha256: text("normalized_brief_sha256").notNull(),
    envelopeXml: text("envelope_xml").notNull(),
    createdAt: integer("created_at").notNull(),
  },
  (t) => [primaryKey({ columns: [t.chainId, t.hop] })],
);

export const p4RoomApprovals = sqliteTable("p4_room_approvals", {
  approvalId: text("approval_id").primaryKey(),
  roomId: text("room_id").notNull(),
  chainId: text("chain_id").notNull(),
  botId: text("bot_id").notNull(),
  actionClass: text("action_class").notNull(),
  payloadSha256: text("payload_sha256").notNull(),
  policyEpoch: integer("policy_epoch").notNull(),
  status: text("status").notNull(),
  createdAt: integer("created_at").notNull(),
  expiresAt: integer("expires_at").notNull(),
  consumedAt: integer("consumed_at"),
});

export const p4RoomOwnerCards = sqliteTable("p4_room_owner_cards", {
  cardId: text("card_id").primaryKey(),
  kind: text("kind").notNull(),
  roomId: text("room_id").notNull(),
  chainId: text("chain_id").notNull(),
  reason: text("reason").notNull(),
  botId: text("bot_id"),
  prompt: text("prompt"),
  status: text("status").notNull().default("pending"),
  optionsJson: text("options_json"),
  expiresAt: integer("expires_at"),
  committedAction: text("committed_action"),
  committedRef: text("committed_ref"),
  createdAt: integer("created_at").notNull(),
  seqOrder: integer("seq_order").notNull(),
});

export const p4RoomMeta = sqliteTable("p4_room_meta", {
  key: text("key").primaryKey(),
  value: text("value").notNull(),
});

export const p4BotMemoryNotes = sqliteTable(
  "p4_bot_memory_notes",
  {
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    noteId: text("note_id").notNull(),
    rev: integer("rev").notNull().default(1),
    title: text("title").notNull(),
    body: text("body").notNull(),
    bodySha256: text("body_sha256").notNull(),
    provenance: text("provenance").notNull(),
    status: text("status").notNull(),
    sourceRunId: text("source_run_id"),
    sourceTaint: integer("source_taint").notNull(),
    sourceRef: text("source_ref"),
    scopeRef: text("scope_ref"),
    pinned: integer("pinned").notNull(),
    priority: integer("priority").notNull(),
    expiresAt: integer("expires_at"),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
    expiryNoticeEmitted: integer("expiry_notice_emitted").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.botId, t.noteId] }),
    index("p4_mem_notes_pack_idx").on(t.botId, t.status, t.provenance),
    index("p4_mem_notes_expiry_idx")
      .on(t.expiresAt, t.botId)
      .where(sql`${t.status} = 'active' AND ${t.expiresAt} IS NOT NULL`),
    check("p4_mem_notes_rev_chk", sql`${t.rev} >= 1`),
    check("p4_mem_notes_source_taint_chk", sql`${t.sourceTaint} IN (0, 1)`),
    check(
      "p4_mem_notes_quarantined_ref_chk",
      sql`${t.status} != 'quarantined' OR ${t.sourceRef} IS NOT NULL`,
    ),
    check(
      "p4_mem_notes_bot_proposed_active_chk",
      sql`NOT (${t.provenance} = 'bot_proposed' AND ${t.status} = 'active')`,
    ),
    check(
      "p4_mem_notes_verified_exp_chk",
      sql`${t.provenance} != 'verified' OR ${t.expiresAt} IS NOT NULL`,
    ),
  ],
);

export const botMemoryTombstones = sqliteTable(
  "bot_memory_tombstones",
  {
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    noteId: text("note_id").notNull(),
    rev: integer("rev").notNull(),
    forgottenAt: integer("forgotten_at").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.botId, t.noteId] }),
    check("bot_memory_tombstones_rev_chk", sql`${t.rev} >= 1`),
    check("bot_memory_tombstones_forgotten_at_chk", sql`${t.forgottenAt} >= 0`),
  ],
);

export const botToolIntents = sqliteTable(
  "bot_tool_intents",
  {
    callId: text("call_id").primaryKey().notNull(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    turnKey: text("turn_key").notNull(),
    slot: integer("slot").notNull(),
    stepId: text("step_id")
      .unique()
      .references(() => botRunSteps.stepId),
    toolName: text("tool_name").notNull(),
    actionClass: text("action_class").notNull(),
    route: text("route").notNull(),
    schemaSha256: text("schema_sha256").notNull(),
    payloadSha256: text("payload_sha256").notNull(),
    policyEpoch: integer("policy_epoch").notNull(),
    bindingGeneration: integer("binding_generation").notNull(),
    createdAt: integer("created_at").notNull(),
  },
  (t) => [
    unique("bot_tool_intents_bot_turn_slot_uniq").on(t.botId, t.turnKey, t.slot),
    check("bot_tool_intents_slot_chk", sql`${t.slot} >= 0`),
    check(
      "bot_tool_intents_action_class_chk",
      sql`${t.actionClass} IN ('read_local','read_remote_verified','read_remote','draft_local','write_scoped','write_external','send','financial','destructive','bot_contact','credential_fill','af_delegate')`,
    ),
    check(
      "bot_tool_intents_route_chk",
      sql`${t.route} IN ('host','mcp_native','local_shim','af_delegate')`,
    ),
    check(
      "bot_tool_intents_schema_sha_chk",
      sql`length(${t.schemaSha256}) = 64 AND ${t.schemaSha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check(
      "bot_tool_intents_payload_sha_chk",
      sql`length(${t.payloadSha256}) = 64 AND ${t.payloadSha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check("bot_tool_intents_epoch_chk", sql`${t.policyEpoch} >= 1`),
    check("bot_tool_intents_binding_gen_chk", sql`${t.bindingGeneration} >= 1`),
    check(
      "bot_tool_intents_side_effect_step_chk",
      sql`${t.actionClass} NOT IN ('write_scoped','write_external','send','financial','destructive','bot_contact','credential_fill','af_delegate') OR ${t.stepId} IS NOT NULL`,
    ),
    check("bot_tool_intents_created_at_chk", sql`${t.createdAt} >= 0`),
  ],
);

export const botToolReceipts = sqliteTable(
  "bot_tool_receipts",
  {
    callId: text("call_id")
      .primaryKey()
      .notNull()
      .references(() => botToolIntents.callId),
    outcome: text("outcome").notNull(),
    resultSha256: text("result_sha256").notNull(),
    resultRef: text("result_ref"),
    externalEffectRef: text("external_effect_ref"),
    recordedAt: integer("recorded_at").notNull(),
  },
  (t) => [
    check("bot_tool_receipts_outcome_chk", sql`${t.outcome} IN ('succeeded','denied','failed')`),
    check(
      "bot_tool_receipts_result_sha_chk",
      sql`length(${t.resultSha256}) = 64 AND ${t.resultSha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check("bot_tool_receipts_recorded_at_chk", sql`${t.recordedAt} >= 0`),
  ],
);

export const botTurnContexts = sqliteTable(
  "bot_turn_contexts",
  {
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    turnKey: text("turn_key").notNull(),
    attempt: integer("attempt").notNull(),
    bindingGeneration: integer("binding_generation").notNull(),
    memoryGeneration: integer("memory_generation").notNull(),
    policyEpoch: integer("policy_epoch").notNull(),
    memoryPackSha256: text("memory_pack_sha256").notNull(),
    renderedSha256: text("rendered_sha256").notNull(),
    toolsetSha256: text("toolset_sha256").notNull(),
    skillsetSha256: text("skillset_sha256").notNull(),
    counterRevision: integer("counter_revision").notNull(),
    inputTokenBound: integer("input_token_bound").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.botId, t.turnKey, t.attempt] }),
    check("bot_turn_contexts_attempt_chk", sql`${t.attempt} >= 1`),
    check("bot_turn_contexts_binding_gen_chk", sql`${t.bindingGeneration} >= 1`),
    check("bot_turn_contexts_memory_gen_chk", sql`${t.memoryGeneration} >= 1`),
    check("bot_turn_contexts_policy_epoch_chk", sql`${t.policyEpoch} >= 1`),
    check(
      "bot_turn_contexts_memory_pack_sha_chk",
      sql`length(${t.memoryPackSha256}) = 64 AND ${t.memoryPackSha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check(
      "bot_turn_contexts_rendered_sha_chk",
      sql`length(${t.renderedSha256}) = 64 AND ${t.renderedSha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check(
      "bot_turn_contexts_toolset_sha_chk",
      sql`length(${t.toolsetSha256}) = 64 AND ${t.toolsetSha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check(
      "bot_turn_contexts_skillset_sha_chk",
      sql`length(${t.skillsetSha256}) = 64 AND ${t.skillsetSha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check("bot_turn_contexts_counter_rev_chk", sql`${t.counterRevision} >= 0`),
    check("bot_turn_contexts_token_bound_chk", sql`${t.inputTokenBound} >= 0`),
  ],
);

export const botSkillPromotionSources = sqliteTable(
  "bot_skill_promotion_sources",
  {
    stagingId: text("staging_id")
      .notNull()
      .references(() => botSkillStaging.stagingId),
    stepId: text("step_id")
      .notNull()
      .references(() => botRunSteps.stepId),
  },
  (t) => [primaryKey({ columns: [t.stagingId, t.stepId] })],
);

export const p4BotMemoryRunProposals = sqliteTable("p4_bot_memory_run_proposals", {
  sourceRunId: text("source_run_id").primaryKey(),
  botId: text("bot_id").notNull(),
  proposalCount: integer("proposal_count").notNull(),
});

export const p4BotMemoryTitleFamilies = sqliteTable("p4_bot_memory_title_families", {
  familyKey: text("family_key").primaryKey(),
  updateCount: integer("update_count").notNull(),
  promoted: integer("promoted").notNull(),
});

export const p4BotMemoryMeta = sqliteTable("p4_bot_memory_meta", {
  key: text("key").primaryKey(),
  value: text("value").notNull(),
});

export const triggerDedupKeys = sqliteTable("trigger_dedup_keys", {
  dedupKey: text("dedup_key").primaryKey(),
  expiresAt: integer("expires_at").notNull(),
});

export const triggerRoutineState = sqliteTable(
  "trigger_routine_state",
  {
    routineId: text("routine_id").primaryKey(),
    botId: text("bot_id"),
    lastPrecheckSha256: text("last_precheck_sha256"),
    consecutivePrecheckFailures: integer("consecutive_precheck_failures").notNull().default(0),
    state: text("state").notNull(),
  },
  (t) => [
    index("idx_trigger_routine_state_bot_routine").on(t.botId, t.routineId),
    check("trigger_routine_state_chk", sql`${t.state} IN ('enabled','paused','needs_you')`),
  ],
);

export const triggerTicks = sqliteTable("trigger_ticks", {
  id: integer("id").primaryKey({ autoIncrement: true }),
  routineId: text("routine_id").notNull(),
  tickId: text("tick_id").notNull(),
  at: integer("at").notNull(),
  result: text("result").notNull(),
  runId: text("run_id"),
});

export const afDelegations = sqliteTable(
  "af_delegations",
  {
    delegationId: text("delegation_id").primaryKey(),
    requestId: text("request_id").notNull().unique(),
    botId: text("bot_id").notNull(),
    runId: text("run_id").notNull(),
    stepId: text("step_id").notNull(),
    repoId: text("repo_id").notNull(),
    taskSha256: text("task_sha256").notNull(),
    repeatFailedTaskKey: text("repeat_failed_task_key").notNull(),
    taint: integer("taint").notNull(),
    afRunId: text("af_run_id"),
    status: text("status").notNull(),
    observedAt: integer("observed_at"),
    runDoneEventSha256: text("run_done_event_sha256"),
    tamperVerdictSha256: text("tamper_verdict_sha256"),
    receiptJson: text("receipt_json"),
  },
  (t) => [
    unique("af_delegations_run_step_uniq").on(t.runId, t.stepId),
    check("af_delegations_taint_chk", sql`${t.taint} IN (0, 1)`),
  ],
);

export const afDelegationFailedTasks = sqliteTable("af_delegation_failed_tasks", {
  repeatKey: text("repeat_key").primaryKey(),
});

export const afDelegationApprovals = sqliteTable("af_delegation_approvals", {
  approvalId: text("approval_id").primaryKey(),
  botId: text("bot_id").notNull(),
  runId: text("run_id"),
  stepId: text("step_id"),
  repoId: text("repo_id").notNull(),
  taskSha256: text("task_sha256").notNull(),
  expiresAt: integer("expires_at"),
  consumedAt: integer("consumed_at"),
});

export const actionTicketBotEpochs = sqliteTable(
  "action_ticket_bot_epochs",
  {
    botId: text("bot_id").primaryKey(),
    policyEpoch: integer("policy_epoch").notNull(),
  },
  (t) => [check("action_ticket_bot_epochs_chk", sql`${t.policyEpoch} >= 1`)],
);

export const actionTicketApprovals = sqliteTable(
  "action_ticket_approvals",
  {
    approvalId: text("approval_id").primaryKey(),
    cardId: text("card_id").notNull(),
    botId: text("bot_id").notNull(),
    payloadSha256: text("payload_sha256").notNull(),
    policyEpoch: integer("policy_epoch").notNull(),
    riskClass: text("risk_class").notNull(),
    status: text("status").notNull(),
  },
  (t) => [
    index("action_ticket_approvals_bot_status_idx").on(t.botId, t.status),
    check("action_ticket_approvals_status_chk", sql`${t.status} IN ('pending','consumed','void')`),
  ],
);

export const actionTickets = sqliteTable(
  "action_tickets",
  {
    ticketId: text("ticket_id").primaryKey(),
    cardId: text("card_id").notNull(),
    approvalId: text("approval_id").notNull(),
    action: text("action").notNull(),
    payloadSha256: text("payload_sha256").notNull(),
    botId: text("bot_id").notNull(),
    policyEpoch: integer("policy_epoch").notNull(),
    channel: text("channel").notNull(),
    deviceBinding: text("device_binding").notNull(),
    exp: integer("exp").notNull(),
    nonce: text("nonce").notNull().unique(),
    mac: text("mac").notNull(),
    status: text("status").notNull(),
    consumedAt: integer("consumed_at"),
  },
  (t) => [
    index("action_tickets_bot_status_idx").on(t.botId, t.status),
    check("action_tickets_status_chk", sql`${t.status} IN ('pending','consumed','void')`),
  ],
);

export const externalConnectors = sqliteTable(
  "external_connectors",
  {
    id: text("id").primaryKey(),
    kind: text("kind").notNull(),
    label: text("label").notNull(),
    transportMode: text("transport_mode").notNull(),
    state: text("state").notNull(),
    vaultRef: text("vault_ref"),
    configJsonNonsecret: text("config_json_nonsecret").notNull().default("{}"),
    cursorJson: text("cursor_json").notNull().default("{}"),
    allowlistJson: text("allowlist_json").notNull().default("{}"),
    lastInboundAt: text("last_inbound_at"),
    lastOutboundAt: text("last_outbound_at"),
    lastError: text("last_error"),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    index("external_connectors_kind_state_idx").on(t.kind, t.state),
    check(
      "external_connectors_kind_chk",
      sql`${t.kind} IN ('slack','telegram','discord','whatsapp','gmail','imap_smtp','x','threads','linkedin')`,
    ),
    check(
      "external_connectors_mode_chk",
      sql`${t.transportMode} IN ('socket','polling','webhook','oauth_polling','imap_smtp','oauth_rest')`,
    ),
    check(
      "external_connectors_state_chk",
      sql`${t.state} IN ('connected','reconnecting','paused','disconnected','error')`,
    ),
    check(
      "external_connectors_vault_ref_chk",
      sql`${t.vaultRef} IS NULL OR ${t.vaultRef} GLOB 'vault:connector.*'`,
    ),
    check("external_connectors_cfg_json_chk", sql`json_valid(${t.configJsonNonsecret})`),
    check("external_connectors_cursor_json_chk", sql`json_valid(${t.cursorJson})`),
    check("external_connectors_allowlist_json_chk", sql`json_valid(${t.allowlistJson})`),
  ],
);

export const botChannelBindings = sqliteTable(
  "bot_channel_bindings",
  {
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    connectorId: text("connector_id")
      .notNull()
      .references(() => externalConnectors.id),
    mode: text("mode").notNull().default("read_only"),
    ownerOnlyChat: integer("owner_only_chat").notNull().default(1),
    allowlistJson: text("allowlist_json").notNull().default("{}"),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.botId, t.connectorId] }),
    index("bot_channel_bindings_connector_idx").on(t.connectorId),
    check(
      "bot_channel_bindings_mode_chk",
      sql`${t.mode} IN ('read_only','draft_only','owner_chat','send_with_approval')`,
    ),
    check("bot_channel_bindings_owner_chk", sql`${t.ownerOnlyChat} IN (0, 1)`),
    check("bot_channel_bindings_allowlist_json_chk", sql`json_valid(${t.allowlistJson})`),
  ],
);

export const outboundSendApprovals = sqliteTable(
  "outbound_send_approvals",
  {
    approvalId: text("approval_id")
      .primaryKey()
      .references(() => botApprovals.approvalId),
    connectorId: text("connector_id").notNull(),
    kind: text("kind").notNull(),
    accountLabel: text("account_label").notNull(),
    recipientsJson: text("recipients_json").notNull(),
    subject: text("subject"),
    bodyPreview: text("body_preview").notNull(),
    attachmentsJson: text("attachments_json").notNull().default("[]"),
    threadId: text("thread_id"),
    payloadSha256: text("payload_sha256").notNull(),
    effectId: text("effect_id"),
    status: text("status").notNull().default("pending"),
    createdAt: integer("created_at").notNull(),
    executedAt: integer("executed_at"),
  },
  (t) => [
    index("outbound_send_approvals_connector_idx").on(t.connectorId, t.status),
    check(
      "outbound_send_approvals_kind_chk",
      sql`${t.kind} IN ('slack','telegram','discord','whatsapp','gmail','imap_smtp','x','threads','linkedin')`,
    ),
    check("outbound_send_approvals_recips_chk", sql`json_valid(${t.recipientsJson})`),
    check("outbound_send_approvals_att_chk", sql`json_valid(${t.attachmentsJson})`),
    check(
      "outbound_send_approvals_sha_chk",
      sql`length(${t.payloadSha256}) = 64 AND ${t.payloadSha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check(
      "outbound_send_approvals_status_chk",
      sql`${t.status} IN ('pending','executed','rejected','void')`,
    ),
  ],
);

export const botStream = sqliteTable(
  "bot_stream",
  {
    streamId: integer("stream_id").primaryKey({ autoIncrement: true }),
    runId: text("run_id").notNull(),
    seq: integer("seq").notNull(),
  },
  (t) => [unique("bot_stream_run_seq_uniq").on(t.runId, t.seq)],
);

export const toolOutputBlobs = sqliteTable(
  "tool_output_blobs",
  {
    blobId: text("blob_id").primaryKey(),
    ownerKind: text("owner_kind").notNull(),
    ownerId: text("owner_id").notNull(),
    sourceBytes: integer("source_bytes").notNull(),
    storedBytes: integer("stored_bytes").notNull(),
    truncated: integer("truncated").notNull().default(0),
    body: text("body").notNull(),
    bodySha256: text("body_sha256").notNull(),
    createdAt: integer("created_at").notNull(),
  },
  (t) => [
    index("tool_output_blobs_owner_idx").on(t.ownerKind, t.ownerId),
    check(
      "tool_output_blobs_owner_kind_chk",
      sql`${t.ownerKind} IN ('bot_chat_message','room_message','item')`,
    ),
    check("tool_output_blobs_source_bytes_chk", sql`${t.sourceBytes} >= 0`),
    check(
      "tool_output_blobs_stored_bytes_chk",
      sql`${t.storedBytes} >= 0 AND ${t.storedBytes} <= 65536`,
    ),
    check("tool_output_blobs_truncated_chk", sql`${t.truncated} IN (0, 1)`),
    check("tool_output_blobs_body_len_chk", sql`length(CAST(${t.body} AS BLOB)) <= 65536`),
  ],
);

export const promptCheckpoint = sqliteTable(
  "prompt_checkpoint",
  {
    kind: text("kind").notNull(),
    scopeId: text("scope_id").notNull(),
    throughSeq: integer("through_seq").notNull(),
    sourceHash: text("source_hash").notNull(),
    maskVersion: integer("mask_version").notNull().default(1),
    summary: text("summary").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.kind, t.scopeId] }),
    check("prompt_checkpoint_kind_chk", sql`${t.kind} IN ('conversation','chain')`),
    check("prompt_checkpoint_summary_len_chk", sql`length(CAST(${t.summary} AS BLOB)) <= 8192`),
    check(
      "prompt_checkpoint_chain_len_chk",
      sql`${t.kind} <> 'chain' OR length(CAST(${t.summary} AS BLOB)) <= 1536`,
    ),
  ],
);

export const chainPass = sqliteTable(
  "chain_pass",
  {
    passId: text("pass_id").primaryKey(),
    chainId: text("chain_id")
      .notNull()
      .references(() => p4RoomChains.chainId),
    reserved: integer("reserved").notNull(),
    actual: integer("actual"),
    createdAt: integer("created_at").notNull(),
    settledAt: integer("settled_at"),
  },
  (t) => [
    index("chain_pass_pending_idx")
      .on(t.chainId)
      .where(sql`${t.actual} IS NULL`),
    check("chain_pass_reserved_chk", sql`${t.reserved} >= 0`),
    check("chain_pass_actual_chk", sql`${t.actual} IS NULL OR ${t.actual} >= 0`),
  ],
);

export const projectionMark = sqliteTable(
  "projection_mark",
  {
    consumer: text("consumer").primaryKey(),
    throughSeq: integer("through_seq").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [check("projection_mark_seq_chk", sql`${t.throughSeq} >= 0`)],
);

export const sessionEventHead = sqliteTable(
  "session_event_head",
  {
    sessionId: text("session_id").primaryKey(),
    seq: integer("seq").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [check("session_event_head_seq_chk", sql`${t.seq} >= 0`)],
);

export const tempBlob = sqliteTable(
  "temp_blob",
  {
    id: text("id").primaryKey(),
    relpath: text("relpath").notNull().unique(),
    kind: text("kind").notNull(),
    expiresMs: integer("expires_ms").notNull(),
    phase: text("phase").notNull().default("live"),
    createdAt: integer("created_at").notNull(),
  },
  (t) => [
    index("temp_blob_due_idx").on(t.phase, t.expiresMs, t.id),
    check(
      "temp_blob_kind_chk",
      sql`${t.kind} IN ('chat_attachment','upload_part','bot_screenshot')`,
    ),
    check("temp_blob_phase_chk", sql`${t.phase} IN ('live','deleting','quarantined')`),
  ],
);

export const blobPin = sqliteTable(
  "blob_pin",
  {
    blobId: text("blob_id")
      .notNull()
      .references(() => tempBlob.id, { onDelete: "cascade" }),
    kind: text("kind").notNull(),
    ownerId: text("owner_id").notNull(),
    createdAt: integer("created_at").notNull(),
  },
  (t) => [primaryKey({ columns: [t.blobId, t.kind, t.ownerId] })],
);

export const historyPurge = sqliteTable(
  "history_purge",
  {
    kind: text("kind").notNull(),
    ownerId: text("owner_id").notNull(),
    cursorSeq: integer("cursor_seq").notNull().default(-1),
    requestedMs: integer("requested_ms").notNull(),
    done: integer("done").notNull().default(0),
    finishedMs: integer("finished_ms"),
  },
  (t) => [
    primaryKey({ columns: [t.kind, t.ownerId] }),
    check("history_purge_kind_chk", sql`${t.kind} IN ('room','bot_conversation')`),
    check("history_purge_done_chk", sql`${t.done} IN (0, 1)`),
  ],
);

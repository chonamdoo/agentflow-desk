import { sql } from "drizzle-orm";
import {
  check,
  foreignKey,
  index,
  integer,
  primaryKey,
  sqliteTable,
  text,
  unique,
  uniqueIndex,
} from "drizzle-orm/sqlite-core";
import { botRuns, bots } from "./schema-p4";

export const p45ScenarioPacks = sqliteTable(
  "p45_scenario_packs",
  {
    packSha256: text("pack_sha256").primaryKey(),
    packId: text("pack_id").notNull(),
    packVersion: integer("pack_version").notNull(),
    category: text("category").notNull(),
    domain: text("domain").notNull(),
    origin: text("origin").notNull(),
    packJson: text("pack_json").notNull(),
    createdAt: integer("created_at").notNull(),
  },
  (t) => [
    uniqueIndex("idx_p45_scenario_packs_builtin_ver")
      .on(t.packId, t.packVersion)
      .where(sql`${t.origin} = 'builtin'`),
    check(
      "p45_packs_sha_chk",
      sql`length(${t.packSha256}) = 64 AND ${t.packSha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check("p45_packs_origin_chk", sql`${t.origin} IN ('builtin','imported','owner_built')`),
    check(
      "p45_packs_json_chk",
      sql`json_valid(${t.packJson}) AND length(CAST(${t.packJson} AS BLOB)) <= 524288`,
    ),
  ],
);

export const p45InstallIntents = sqliteTable(
  "p45_install_intents",
  {
    intentId: text("intent_id").primaryKey(),
    ownerId: text("owner_id").notNull(),
    format: text("format").notNull(),
    importerVersion: integer("importer_version").notNull(),
    bundleSha256: text("bundle_sha256").notNull(),
    previewSha256: text("preview_sha256").notNull(),
    packSha256: text("pack_sha256"),
    packJson: text("pack_json"),
    lossReportJson: text("loss_report_json").notNull(),
    findingsJson: text("findings_json").notNull(),
    hasBlockers: integer("has_blockers").notNull(),
    state: text("state").notNull(),
    provisionedBotId: text("provisioned_bot_id").references(() => bots.botId),
    approvalId: text("approval_id"),
    expiresAt: integer("expires_at").notNull(),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    unique("p45_install_intents_owner_bundle_preview_uniq").on(
      t.ownerId,
      t.bundleSha256,
      t.previewSha256,
    ),
    check("p45_intents_state_chk", sql`${t.state} IN ('previewed','committed','rejected')`),
    check(
      "p45_intents_committed_chk",
      sql`(${t.state} = 'committed') = (${t.provisionedBotId} IS NOT NULL AND ${t.approvalId} IS NOT NULL AND ${t.packSha256} IS NOT NULL)`,
    ),
    check("p45_intents_blockers_chk", sql`${t.hasBlockers} = 0 OR ${t.state} != 'committed'`),
  ],
);

export const botSkillCatalog = sqliteTable(
  "bot_skill_catalog",
  {
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    skillId: text("skill_id").notNull(),
    gitCommit: text("git_commit").notNull(),
    treeSha256: text("tree_sha256").notNull(),
    name: text("name").notNull(),
    description: text("description").notNull(),
    triggersJson: text("triggers_json").notNull().default("[]"),
    allowedToolsJson: text("allowed_tools_json").notNull().default("[]"),
    version: text("version"),
    manifestJson: text("manifest_json").notNull(),
    instructionsBytes: integer("instructions_bytes").notNull(),
    origin: text("origin").notNull(),
    pinnedBy: text("pinned_by").notNull(),
    pinnedAt: integer("pinned_at").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.botId, t.skillId] }),
    check(
      "bot_skill_catalog_commit_chk",
      sql`length(${t.gitCommit}) = 40 AND ${t.gitCommit} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check(
      "bot_skill_catalog_tree_chk",
      sql`length(${t.treeSha256}) = 64 AND ${t.treeSha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check("bot_skill_catalog_pinned_by_chk", sql`${t.pinnedBy} = 'owner'`),
    check("bot_skill_catalog_origin_chk", sql`${t.origin} IN ('owner','imported','plugin')`),
  ],
);

export const botSkillScriptApprovals = sqliteTable(
  "bot_skill_script_approvals",
  {
    botId: text("bot_id").notNull(),
    skillId: text("skill_id").notNull(),
    relPath: text("rel_path").notNull(),
    treeSha256: text("tree_sha256").notNull(),
    scriptSha256: text("script_sha256").notNull(),
    approvalId: text("approval_id").notNull(),
    approvedBy: text("approved_by").notNull(),
    approvedAt: integer("approved_at").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.botId, t.skillId, t.relPath] }),
    foreignKey({
      columns: [t.botId, t.skillId],
      foreignColumns: [botSkillCatalog.botId, botSkillCatalog.skillId],
    }),
    check("bot_skill_script_rel_chk", sql`substr(${t.relPath}, 1, 8) = 'scripts/'`),
    check("bot_skill_script_approver_chk", sql`${t.approvedBy} = 'owner'`),
  ],
);

export const botRunSkillActivations = sqliteTable(
  "bot_run_skill_activations",
  {
    runId: text("run_id")
      .notNull()
      .references(() => botRuns.runId),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    seq: integer("seq").notNull(),
    skillId: text("skill_id").notNull(),
    treeSha256: text("tree_sha256").notNull(),
    instructionsBytes: integer("instructions_bytes").notNull(),
    activatedAt: integer("activated_at").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.runId, t.botId, t.seq] }),
    unique("bot_run_skill_activations_uniq").on(t.runId, t.botId, t.skillId),
    check("bot_run_skill_act_seq_chk", sql`${t.seq} >= 1`),
  ],
);

export const botRunSkillRefReads = sqliteTable(
  "bot_run_skill_ref_reads",
  {
    runId: text("run_id")
      .notNull()
      .references(() => botRuns.runId),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    seq: integer("seq").notNull(),
    skillId: text("skill_id").notNull(),
    relPath: text("rel_path").notNull(),
    sha256: text("sha256").notNull(),
    readAt: integer("read_at").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.runId, t.botId, t.seq] }),
    check("bot_run_skill_ref_path_chk", sql`substr(${t.relPath}, 1, 11) = 'references/'`),
  ],
);

export const botOccurrences = sqliteTable(
  "bot_occurrences",
  {
    occurrenceId: text("occurrence_id").primaryKey(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    routineId: text("routine_id").notNull(),
    routineRev: integer("routine_rev").notNull(),
    source: text("source").notNull(),
    externalKey: text("external_key").notNull(),
    taint: integer("taint").notNull(),
    authorityCeiling: integer("authority_ceiling").notNull(),
    runId: text("run_id").notNull().unique(),
    state: text("state").notNull(),
    payloadJson: text("payload_json").notNull(),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    check(
      "bot_occurrences_source_chk",
      sql`${t.source} IN ('schedule','webhook','mcp_event','email','channel','watch','manual')`,
    ),
    check(
      "bot_occurrences_state_chk",
      sql`${t.state} IN ('pending','claimed','completed','quiet_skip','failed')`,
    ),
    check(
      "bot_occurrences_watch_taint_chk",
      sql`${t.source} != 'watch' OR (${t.taint} = 1 AND ${t.authorityCeiling} <= 1)`,
    ),
    check("bot_occurrences_taint_ceiling_chk", sql`${t.taint} = 0 OR ${t.authorityCeiling} <= 1`),
  ],
);

export const botWatchCursors = sqliteTable(
  "bot_watch_cursors",
  {
    watchId: text("watch_id").primaryKey(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    routineId: text("routine_id").notNull(),
    baselineRecorded: integer("baseline_recorded").notNull(),
    changeSeq: integer("change_seq").notNull().default(0),
    lastDigestSha256: text("last_digest_sha256"),
    watermarkJson: text("watermark_json").notNull(),
    consecutiveErrors: integer("consecutive_errors").notNull().default(0),
    needsYouCardId: text("needs_you_card_id"),
    watchDisabled: integer("watch_disabled").notNull().default(0),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    check("bot_watch_cursors_baseline_chk", sql`${t.baselineRecorded} IN (0, 1)`),
    check("bot_watch_cursors_disabled_chk", sql`${t.watchDisabled} IN (0, 1)`),
    check("bot_watch_cursors_wm_json_chk", sql`json_valid(${t.watermarkJson})`),
  ],
);

export const botOutboxDeliveries = sqliteTable(
  "bot_outbox_deliveries",
  {
    deliveryId: text("delivery_id").primaryKey(),
    occurrenceId: text("occurrence_id")
      .notNull()
      .unique()
      .references(() => botOccurrences.occurrenceId),
    consumerLeaseOwner: text("consumer_lease_owner"),
    leaseUntil: integer("lease_until"),
    nextAttemptAt: integer("next_attempt_at").notNull().default(0),
    attempts: integer("attempts").notNull().default(0),
    maxAttempts: integer("max_attempts").notNull().default(5),
    state: text("state").notNull(),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    check(
      "bot_outbox_deliveries_state_chk",
      sql`${t.state} IN ('pending','claimed','completed','failed')`,
    ),
  ],
);

export const botOccurrenceTicks = sqliteTable(
  "bot_occurrence_ticks",
  {
    tickId: text("tick_id").primaryKey(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    routineId: text("routine_id").notNull(),
    occurrenceId: text("occurrence_id"),
    result: text("result").notNull(),
    at: integer("at").notNull(),
  },
  (t) => [
    check(
      "bot_occurrence_ticks_result_chk",
      sql`${t.result} IN ('quiet_skip','run','error','deduped','baseline')`,
    ),
  ],
);

export const workflowRuns = sqliteTable(
  "workflow_runs",
  {
    workflowRunId: text("workflow_run_id").primaryKey(),
    workflowId: text("workflow_id").notNull(),
    definitionVersion: integer("definition_version").notNull().default(1),
    definitionSha256: text("definition_sha256").notNull(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    status: text("status").notNull(),
    stepCount: integer("step_count").notNull(),
    completedSteps: integer("completed_steps").notNull().default(0),
    currentStepIndex: integer("current_step_index").notNull().default(0),
    stateSeq: integer("state_seq").notNull().default(0),
    stateJson: text("state_json").notNull(),
    stateSha256: text("state_sha256").notNull(),
    taint: integer("taint").notNull().default(0),
    authorityCeiling: integer("authority_ceiling").notNull().default(3),
    policyEpoch: integer("policy_epoch").notNull().default(1),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    check(
      "workflow_runs_status_chk",
      sql`${t.status} IN ('PENDING','RUNNING','WAITING_HANDOFF','SUCCEEDED','FAILED','CANCELLED','NEEDS_YOU')`,
    ),
    check(
      "workflow_runs_succeeded_chk",
      sql`${t.status} != 'SUCCEEDED' OR (${t.stepCount} >= 1 AND ${t.completedSteps} = ${t.stepCount} AND ${t.stateSeq} >= 1)`,
    ),
    check("workflow_runs_taint_ceiling_chk", sql`${t.taint} = 0 OR ${t.authorityCeiling} <= 1`),
  ],
);

export const workflowStepExecutions = sqliteTable(
  "workflow_step_executions",
  {
    workflowRunId: text("workflow_run_id")
      .notNull()
      .references(() => workflowRuns.workflowRunId),
    stepIndex: integer("step_index").notNull(),
    attempt: integer("attempt").notNull(),
    kind: text("kind").notNull(),
    status: text("status").notNull(),
    inputSha256: text("input_sha256").notNull(),
    outputSha256: text("output_sha256").notNull(),
    outputJson: text("output_json").notNull(),
    llmCalls: integer("llm_calls").notNull().default(0),
    startedAt: integer("started_at").notNull(),
    endedAt: integer("ended_at").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.workflowRunId, t.stepIndex, t.attempt] }),
    check(
      "workflow_step_exec_status_chk",
      sql`${t.status} IN ('succeeded','failed','waiting_handoff','skipped')`,
    ),
  ],
);

export const workflowHandoffs = sqliteTable(
  "workflow_handoffs",
  {
    handoffId: text("handoff_id").primaryKey(),
    workflowRunId: text("workflow_run_id")
      .notNull()
      .references(() => workflowRuns.workflowRunId),
    stepIndex: integer("step_index").notNull(),
    generation: integer("generation").notNull(),
    kind: text("kind").notNull(),
    tokenSha256: text("token_sha256").notNull(),
    goalJson: text("goal_json").notNull(),
    deadlineAt: integer("deadline_at").notNull(),
    state: text("state").notNull(),
    escalationCardId: text("escalation_card_id"),
    resultJson: text("result_json"),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    unique("workflow_handoffs_gen_uniq").on(t.workflowRunId, t.stepIndex, t.generation),
    check(
      "workflow_handoffs_state_chk",
      sql`${t.state} IN ('queued','dispatched','consumed','superseded','expired')`,
    ),
  ],
);

export const botPlaybooks = sqliteTable(
  "bot_playbooks",
  {
    playbookId: text("playbook_id").primaryKey(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    name: text("name").notNull(),
    revision: integer("revision").notNull().default(1),
    status: text("status").notNull(),
    parametersJson: text("parameters_json").notNull(),
    stepsJson: text("steps_json").notNull(),
    playbookSha256: text("playbook_sha256").notNull(),
    lastDryRunStatus: text("last_dry_run_status"),
    dryRunRevision: integer("dry_run_revision"),
    approvalId: text("approval_id"),
    supervisedFirstRunCompleted: integer("supervised_first_run_completed").notNull().default(0),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    check(
      "bot_playbooks_status_chk",
      sql`${t.status} IN ('draft','dry_run_passed','dry_run_failed','owner_approved','needs_reteach','archived')`,
    ),
    check(
      "bot_playbooks_approved_chk",
      sql`${t.status} != 'owner_approved' OR (${t.lastDryRunStatus} IS NOT NULL AND ${t.lastDryRunStatus} = 'passed' AND ${t.dryRunRevision} IS NOT NULL AND ${t.dryRunRevision} = ${t.revision} AND ${t.approvalId} IS NOT NULL AND length(trim(${t.approvalId})) > 0)`,
    ),
  ],
);

export const retiredWorktreeSlugs = sqliteTable("retired_worktree_slugs", {
  slug: text("slug").primaryKey(),
  canonicalPath: text("canonical_path").notNull().unique(),
  retiredReason: text("retired_reason").notNull(),
  retiredAt: integer("retired_at").notNull(),
});

export const botWorktrees = sqliteTable(
  "bot_worktrees",
  {
    worktreeId: text("worktree_id").primaryKey(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    runId: text("run_id")
      .notNull()
      .references(() => botRuns.runId),
    repoId: text("repo_id").notNull(),
    slug: text("slug").notNull().unique(),
    canonicalPath: text("canonical_path").notNull().unique(),
    mirrorRepoPath: text("mirror_repo_path").notNull(),
    commitSha: text("commit_sha").notNull(),
    status: text("status").notNull(),
    lockReason: text("lock_reason").notNull(),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    check("bot_worktrees_commit_chk", sql`length(${t.commitSha}) = 40`),
    check(
      "bot_worktrees_status_chk",
      sql`${t.status} IN ('PREPARING','ACTIVE','RELEASING','RELEASED','RESTORE_QUARANTINE','FAILED')`,
    ),
  ],
);

export const botWorktreeFollowups = sqliteTable(
  "bot_worktree_followups",
  {
    followUpId: text("follow_up_id").primaryKey(),
    worktreeId: text("worktree_id")
      .notNull()
      .references(() => botWorktrees.worktreeId, { onDelete: "cascade" }),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    repoId: text("repo_id").notNull(),
    rawTask: text("raw_task").notNull(),
    rawAcceptance: text("raw_acceptance").notNull(),
    briefSha256: text("brief_sha256").notNull(),
    taint: integer("taint").notNull(),
    approvalId: text("approval_id"),
    status: text("status").notNull(),
    delegatedRequestId: text("delegated_request_id"),
    createdAt: integer("created_at").notNull(),
    dispatchedAt: integer("dispatched_at"),
  },
  (t) => [
    unique("bot_worktree_followups_brief_uniq").on(t.worktreeId, t.briefSha256),
    check(
      "bot_worktree_followups_status_chk",
      sql`${t.status} IN ('queued','dispatching','dispatched','cancelled')`,
    ),
  ],
);

export const botExternalEffects = sqliteTable(
  "bot_external_effects",
  {
    effectId: text("effect_id").primaryKey(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    runId: text("run_id")
      .notNull()
      .references(() => botRuns.runId),
    slotIndex: integer("slot_index").notNull(),
    kind: text("kind").notNull(),
    state: text("state").notNull(),
    accountId: text("account_id").notNull(),
    targetChannel: text("target_channel").notNull(),
    approvedIntentSha256: text("approved_intent_sha256").notNull(),
    artifactSha256: text("artifact_sha256").notNull(),
    estimatedCostMicros: integer("estimated_cost_micros").notNull(),
    pendingCostMicros: integer("pending_cost_micros").notNull(),
    confirmedCostMicros: integer("confirmed_cost_micros").notNull(),
    remoteJobId: text("remote_job_id"),
    remoteReceiptId: text("remote_receipt_id"),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    unique("bot_external_effects_run_slot_uniq").on(t.runId, t.slotIndex),
    index("bot_external_effects_bot_state_idx").on(t.botId, t.state),
    index("bot_external_effects_run_idx").on(t.runId, t.slotIndex),
    check(
      "bot_external_effects_state_chk",
      sql`${t.state} IN ('reserved','submitted','committed','uncertain','released')`,
    ),
    check(
      "bot_external_effects_committed_chk",
      sql`${t.state} != 'committed' OR (${t.pendingCostMicros} = 0 AND ${t.remoteReceiptId} IS NOT NULL)`,
    ),
    check(
      "bot_external_effects_released_chk",
      sql`${t.state} != 'released' OR (${t.pendingCostMicros} = 0 AND ${t.confirmedCostMicros} = 0)`,
    ),
  ],
);

export const draftFenceGrants = sqliteTable(
  "draft_fence_grants",
  {
    grantId: text("grant_id").primaryKey(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    connectorId: text("connector_id").notNull(),
    accountId: text("account_id").notNull(),
    kind: text("kind").notNull(),
    allowedActionsJson: text("allowed_actions_json").notNull(),
  },
  (t) => [
    unique("draft_fence_grants_bot_acct_kind_uniq").on(t.botId, t.accountId, t.kind),
    check("draft_fence_grants_kind_chk", sql`${t.kind} IN ('email','calendar')`),
  ],
);

export const draftFenceSeenThreads = sqliteTable(
  "draft_fence_seen_threads",
  {
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    runId: text("run_id")
      .notNull()
      .references(() => botRuns.runId),
    accountId: text("account_id").notNull(),
    threadId: text("thread_id").notNull(),
    originalSendersJson: text("original_senders_json").notNull(),
    observedAt: integer("observed_at").notNull(),
  },
  (t) => [primaryKey({ columns: [t.botId, t.runId, t.accountId, t.threadId] })],
);

export const draftFenceDrafts = sqliteTable(
  "draft_fence_drafts",
  {
    draftId: text("draft_id").primaryKey(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    runId: text("run_id")
      .notNull()
      .references(() => botRuns.runId),
    accountId: text("account_id").notNull(),
    kind: text("kind").notNull(),
    threadId: text("thread_id").notNull(),
    bodySha256: text("body_sha256").notNull(),
    actionClass: text("action_class").notNull(),
    createdAt: integer("created_at").notNull(),
  },
  (t) => [
    unique("draft_fence_drafts_dedup_uniq").on(
      t.botId,
      t.accountId,
      t.runId,
      t.kind,
      t.threadId,
      t.bodySha256,
    ),
    index("draft_fence_drafts_run_idx").on(t.runId),
    check("draft_fence_drafts_action_chk", sql`${t.actionClass} = 'draft_local'`),
  ],
);

export const botPages = sqliteTable(
  "bot_pages",
  {
    pageId: text("page_id").primaryKey(),
    botId: text("bot_id")
      .notNull()
      .references(() => bots.botId),
    ownerId: text("owner_id").notNull(),
    title: text("title").notNull(),
    sourceKind: text("source_kind").notNull(),
    currentVersion: integer("current_version").notNull(),
    approvedVersion: integer("approved_version"),
    visibility: text("visibility").notNull().default("private"),
    allowedReadersJson: text("allowed_readers_json").notNull().default("[]"),
    shareApprovalId: text("share_approval_id"),
    shareApprovalDigest: text("share_approval_digest"),
    bundlePath: text("bundle_path").notNull(),
    compiledSha256: text("compiled_sha256").notNull(),
    sourceSha256: text("source_sha256").notNull(),
    dataSnapshotSha256: text("data_snapshot_sha256").notNull(),
    assetsSha256: text("assets_sha256").notNull(),
    styleSha256: text("style_sha256").notNull(),
    compilerVersion: text("compiler_version").notNull(),
    expiresAt: integer("expires_at"),
    revokedAt: integer("revoked_at"),
    createdAt: integer("created_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    index("idx_bot_pages_bot_updated").on(t.botId, t.updatedAt),
    check("bot_pages_source_kind_chk", sql`${t.sourceKind} IN ('html_subset','page_blocks_v1')`),
    check("bot_pages_visibility_chk", sql`${t.visibility} IN ('private','link','people')`),
    check(
      "bot_pages_share_approval_chk",
      sql`${t.visibility} = 'private' OR (${t.approvedVersion} IS NOT NULL AND ${t.approvedVersion} = ${t.currentVersion} AND ${t.shareApprovalId} IS NOT NULL AND length(trim(${t.shareApprovalId})) > 0 AND ${t.shareApprovalDigest} IS NOT NULL AND length(${t.shareApprovalDigest}) = 64 AND ${t.shareApprovalDigest} NOT GLOB '*[^0-9a-f]*')`,
    ),
    check(
      "bot_pages_people_readers_chk",
      sql`${t.visibility} != 'people' OR json_array_length(${t.allowedReadersJson}) >= 1`,
    ),
  ],
);

export const ownerInstallApprovals = sqliteTable(
  "owner_install_approvals",
  {
    approvalId: text("approval_id").primaryKey(),
    ownerId: text("owner_id").notNull(),
    intentId: text("intent_id")
      .notNull()
      .references(() => p45InstallIntents.intentId),
    payloadSha256: text("payload_sha256").notNull(),
    policyEpoch: integer("policy_epoch").notNull().default(1),
    status: text("status").notNull(),
    createdAt: integer("created_at").notNull(),
    expiresAt: integer("expires_at").notNull(),
    approvedAt: integer("approved_at"),
    consumedAt: integer("consumed_at"),
    approvedBy: text("approved_by"),
    channel: text("channel"),
  },
  (t) => [
    index("owner_install_approvals_owner_status_idx").on(t.ownerId, t.status),
    check("owner_install_approvals_id_chk", sql`length(trim(${t.approvalId})) > 0`),
    check("owner_install_approvals_owner_chk", sql`length(trim(${t.ownerId})) > 0`),
    check(
      "owner_install_approvals_payload_sha_chk",
      sql`length(${t.payloadSha256}) = 64 AND ${t.payloadSha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check("owner_install_approvals_epoch_chk", sql`${t.policyEpoch} >= 1`),
    check(
      "owner_install_approvals_status_chk",
      sql`${t.status} IN ('pending','approved','denied','consumed','expired','void')`,
    ),
    check("owner_install_approvals_exp_chk", sql`${t.expiresAt} > ${t.createdAt}`),
    check(
      "owner_install_approvals_consumed_chk",
      sql`(${t.status} = 'consumed') = (${t.consumedAt} IS NOT NULL)`,
    ),
  ],
);

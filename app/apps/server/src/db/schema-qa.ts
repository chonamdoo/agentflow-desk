import type {
  QaEvidenceLayer,
  QaJobCause,
  QaJobState,
  QaPlatform,
  QaRequestState,
  QaVerdict,
  QaVerdictStatus,
} from "@codeden/contracts";
import { sql } from "drizzle-orm";
import {
  check,
  foreignKey,
  index,
  integer,
  primaryKey,
  sqliteTable,
  text,
  uniqueIndex,
} from "drizzle-orm/sqlite-core";

export const qaEvidenceRecords = sqliteTable(
  "qa_evidence_records",
  {
    evidenceId: text("evidence_id").primaryKey(),
    projectId: text("project_id").notNull(),
    runId: text("run_id"),
    layer: text("layer").$type<QaEvidenceLayer>().notNull(),
    hostCli: text("host_cli").notNull(),
    externalManualHandoff: integer("external_manual_handoff", { mode: "boolean" }).notNull(),
    submittedBy: text("submitted_by").notNull(),
    submittedAt: text("submitted_at").notNull(),
    verdictStatus: text("verdict_status").$type<QaVerdictStatus>().notNull(),
    recordJson: text("record_json").notNull(),
    createdSeq: integer("created_seq").notNull(),
  },
  (t) => [
    index("idx_qa_evidence_records_project_layer").on(t.projectId, t.layer),
    index("idx_qa_evidence_records_run").on(t.runId),
    index("idx_qa_evidence_records_created_seq").on(t.createdSeq),
    check("qa_evidence_records_json_chk", sql`json_valid(${t.recordJson})`),
  ],
);

export const qaRequests = sqliteTable(
  "qa_requests",
  {
    requestId: text("request_id").primaryKey(),
    projectId: text("project_id").notNull(),
    afRun: text("af_run").notNull(),
    cardKey: text("card_key").notNull(),
    afRequestId: text("af_request_id"),
    commitSha: text("commit_sha").notNull(),
    suiteId: text("suite_id").notNull(),
    suiteVersion: text("suite_version").notNull(),
    requiredPlatformsJson: text("required_platforms_json").notNull(),
    payloadSha256: text("payload_sha256").notNull(),
    state: text("state").$type<QaRequestState>().notNull(),
    requestedBy: text("requested_by"),
    approvedBy: text("approved_by"),
    approvedAt: text("approved_at"),
    createdAt: text("created_at").notNull(),
    updatedAt: text("updated_at").notNull(),
  },
  (t) => [
    index("idx_qa_requests_af_run").on(t.afRun),
    index("idx_qa_requests_project_state").on(t.projectId, t.state),
    check("qa_requests_state_chk", sql`${t.state} IN ('draft', 'approved', 'closed')`),
    check("qa_requests_platforms_json_chk", sql`json_valid(${t.requiredPlatformsJson})`),
    check(
      "qa_requests_payload_sha_chk",
      sql`length(${t.payloadSha256}) = 64 AND ${t.payloadSha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
  ],
);

export const qaAttempts = sqliteTable(
  "qa_attempts",
  {
    requestId: text("request_id")
      .notNull()
      .references(() => qaRequests.requestId),
    platform: text("platform").$type<QaPlatform>().notNull(),
    attempt: integer("attempt").notNull(),
    cause: text("cause").$type<QaJobCause>().notNull().default("initial"),
    state: text("state").$type<QaJobState>().notNull(),
    verdict: text("verdict").$type<QaVerdict>(),
    code: text("code"),
    leaseId: text("lease_id"),
    leasedByNodeId: text("leased_by_node_id"),
    leaseGrantedAt: text("lease_granted_at"),
    leaseExpiresMonoMs: integer("lease_expires_mono_ms"),
    stopRequestedAt: text("stop_requested_at"),
    builtCommitSha: text("built_commit_sha"),
    artifactSha256: text("artifact_sha256"),
    installedSha256: text("installed_sha256"),
    appQaRunId: text("app_qa_run_id"),
    deviceId: text("device_id"),
    deviceName: text("device_name"),
    osVersion: text("os_version"),
    requiredTestIdsJson: text("required_test_ids_json"),
    testsJson: text("tests_json"),
    summaryJson: text("summary_json"),
    resultSha256: text("result_sha256"),
    failedStep: text("failed_step"),
    createdAt: text("created_at").notNull(),
    updatedAt: text("updated_at").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.requestId, t.platform, t.attempt] }),
    index("idx_qa_attempts_state_platform").on(t.state, t.platform),
    index("idx_qa_attempts_lease_id").on(t.leaseId),
    index("idx_qa_attempts_node").on(t.leasedByNodeId),
    check("qa_attempts_platform_chk", sql`${t.platform} IN ('android', 'ios')`),
    check("qa_attempts_attempt_chk", sql`${t.attempt} >= 1`),
    check("qa_attempts_cause_chk", sql`${t.cause} IN ('initial', 'human_rerun')`),
    check(
      "qa_attempts_state_chk",
      sql`${t.state} IN ('queued', 'leased', 'running', 'reported', 'unknown', 'cancelled')`,
    ),
    check(
      "qa_attempts_verdict_chk",
      sql`${t.verdict} IS NULL OR ${t.verdict} IN ('PASS', 'FAIL', 'BLOCKED', 'unknown')`,
    ),
    check(
      "qa_attempts_required_tests_json_chk",
      sql`${t.requiredTestIdsJson} IS NULL OR json_valid(${t.requiredTestIdsJson})`,
    ),
    check("qa_attempts_tests_json_chk", sql`${t.testsJson} IS NULL OR json_valid(${t.testsJson})`),
    check(
      "qa_attempts_summary_json_chk",
      sql`${t.summaryJson} IS NULL OR json_valid(${t.summaryJson})`,
    ),
  ],
);

export const qaArtifacts = sqliteTable(
  "qa_artifacts",
  {
    requestId: text("request_id").notNull(),
    platform: text("platform").$type<QaPlatform>().notNull(),
    attempt: integer("attempt").notNull(),
    artifactId: text("artifact_id").notNull(),
    kind: text("kind").notNull(),
    relativePath: text("relative_path").notNull(),
    sha256: text("sha256").notNull(),
    bytes: integer("bytes").notNull(),
    createdAt: text("created_at").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.requestId, t.platform, t.attempt, t.artifactId] }),
    foreignKey({
      columns: [t.requestId, t.platform, t.attempt],
      foreignColumns: [qaAttempts.requestId, qaAttempts.platform, qaAttempts.attempt],
      name: "fk_qa_artifacts_attempt",
    }),
    uniqueIndex("qa_artifacts_relative_path_uniq").on(t.relativePath),
    index("idx_qa_artifacts_attempt").on(t.requestId, t.platform, t.attempt),
    check("qa_artifacts_platform_chk", sql`${t.platform} IN ('android', 'ios')`),
    check("qa_artifacts_attempt_chk", sql`${t.attempt} >= 1`),
    check("qa_artifacts_bytes_chk", sql`${t.bytes} >= 0`),
    check(
      "qa_artifacts_sha_chk",
      sql`length(${t.sha256}) = 64 AND ${t.sha256} NOT GLOB '*[^0-9a-f]*'`,
    ),
  ],
);

export const qaNodes = sqliteTable(
  "qa_nodes",
  {
    nodeId: text("node_id").primaryKey(),
    sessionId: text("session_id").notNull(),
    label: text("label").notNull(),
    platformsJson: text("platforms_json").notNull(),
    projectIdsJson: text("project_ids_json").notNull().default("[]"),
    state: text("state").$type<"active" | "revoked">().notNull().default("active"),
    lastSeenAt: text("last_seen_at"),
    createdAt: text("created_at").notNull(),
    updatedAt: text("updated_at").notNull(),
  },
  (t) => [
    uniqueIndex("qa_nodes_session_id_uniq").on(t.sessionId),
    check("qa_nodes_state_chk", sql`${t.state} IN ('active', 'revoked')`),
    check("qa_nodes_platforms_json_chk", sql`json_valid(${t.platformsJson})`),
    check("qa_nodes_project_ids_json_chk", sql`json_valid(${t.projectIdsJson})`),
  ],
);

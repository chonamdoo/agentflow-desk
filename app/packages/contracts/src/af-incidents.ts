import { z } from "zod";
import { AfDiagnosticDraft } from "./af-diagnostics";

export const SafeIncidentId = z
  .string()
  .trim()
  .min(1)
  .max(128)
  .refine(
    (v) => !v.startsWith("-") && /^[A-Za-z0-9._:-]+$/.test(v) && !v.includes(".."),
    "Invalid identifier",
  );

export const SafeRepoSlug = z
  .string()
  .trim()
  .min(3)
  .max(129)
  .refine((v) => {
    const parts = v.split("/");
    if (parts.length !== 2) return false;
    return parts.every(
      (p) =>
        p.length > 0 &&
        p.length <= 64 &&
        !p.startsWith("-") &&
        p !== "." &&
        p !== ".." &&
        /^[A-Za-z0-9._-]+$/.test(p),
    );
  }, "Repository must have form <owner>/<repo>");

export const SafeIssueRef = z
  .string()
  .trim()
  .refine((v) => {
    const hashIdx = v.indexOf("#");
    if (hashIdx <= 0 || hashIdx !== v.lastIndexOf("#")) return false;
    const repo = v.slice(0, hashIdx);
    const num = v.slice(hashIdx + 1);
    return SafeRepoSlug.safeParse(repo).success && /^[1-9][0-9]*$/.test(num);
  }, "Issue reference must have form <owner>/<repo>#<number>");

export const SafeGithubPrUrl = z
  .string()
  .trim()
  .refine(
    (v) => /^https:\/\/github\.com\/[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+\/pull\/[1-9][0-9]*$/.test(v),
    "Pull request URL must be https://github.com/<owner>/<repo>/pull/<number>",
  );

export const SafeHexSha = z
  .string()
  .trim()
  .refine((v) => /^[0-9a-fA-F]{7,64}$/.test(v), "Must be a 7-64 character hex SHA");

export const SafeSha256 = z
  .string()
  .trim()
  .refine((v) => /^[0-9a-fA-F]{64}$/.test(v), "Must be a 64 character hex SHA-256");

export const AfIncidentContractId = z.enum([
  "inv1_ledger_integrity",
  "inv2_replay_determinism",
  "inv4_worker_cleanup",
  "inv9_recovery_exit",
  "hook_delivery",
  "scope_isolation",
  "verify_judge_integrity",
  "desk_projection_parity",
  "state_transition",
  "unclassified",
]);
export type AfIncidentContractId = z.infer<typeof AfIncidentContractId>;

export const AfIncidentObservationPointId = z.enum([
  "ledger_read_check",
  "recovery_exit_check",
  "hook_pending_render_check",
  "hook_spool_collection_check",
  "scope_boundary_check",
  "verify_target_check",
  "replay_determinism_check",
  "desk_surface_parity_check",
  "user_reported_unclassified",
]);
export type AfIncidentObservationPointId = z.infer<typeof AfIncidentObservationPointId>;

export const AfIncidentReasonCode = z.enum([
  "stalled_recovery",
  "replay_divergent",
  "integrity_damaged",
  "ledger_corrupt",
  "hook_not_invoked",
  "hook_error",
  "submitted_uncollected",
  "collection_rejected",
  "scope_bypass",
  "verify_tampered",
  "desk_surface_mismatch",
  "user_impact",
  "host_unobserved",
  "record_lost",
  "env_unavailable",
]);
export type AfIncidentReasonCode = z.infer<typeof AfIncidentReasonCode>;

export const AfIncidentEvidenceSource = z.enum([
  "contract_reproduction",
  "user_report",
  "confirmed_user_impact",
  "hook_observation",
  "desk_observation",
  "worker_evidence",
  "unobserved_gap",
  "env_failure",
]);
export type AfIncidentEvidenceSource = z.infer<typeof AfIncidentEvidenceSource>;

export const AfIncidentOwnerRepo = z.enum(["core", "desk", "both"]);
export type AfIncidentOwnerRepo = z.infer<typeof AfIncidentOwnerRepo>;

export const AfIncidentDraftStatus = z.enum(["confirmed", "investigating", "unclassified"]);
export type AfIncidentDraftStatus = z.infer<typeof AfIncidentDraftStatus>;

export const AfIncidentVisibility = z.enum(["shareable", "private"]);
export type AfIncidentVisibility = z.infer<typeof AfIncidentVisibility>;

export const AfIncidentPublishAction = z.enum(["create", "update", "reopen"]);
export type AfIncidentPublishAction = z.infer<typeof AfIncidentPublishAction>;

export const AfIncidentDispatchErrorKind = z.enum([
  "offline",
  "permission_denied",
  "rate_limited",
  "queue_saturated",
  "response_lost",
  "other",
]);
export type AfIncidentDispatchErrorKind = z.infer<typeof AfIncidentDispatchErrorKind>;

export const AfIncidentDispatchState = z.union([
  z.literal("pending_confirmation"),
  z.literal("confirmed"),
  z.object({ failed: AfIncidentDispatchErrorKind }),
]);
export type AfIncidentDispatchState = z.infer<typeof AfIncidentDispatchState>;

export const AfIncidentVersionSighting = z.object({
  first_seen_ts: z.string(),
  last_seen_ts: z.string(),
  unique_occurrences: z.number().int().nonnegative(),
  kit_version: z.string().nullable().optional(),
  binary_sha256: z.string().nullable().optional(),
});
export type AfIncidentVersionSighting = z.infer<typeof AfIncidentVersionSighting>;

export const AfIncidentOccurrence = z.object({
  occurrence_id: z.string(),
  source: z.string(),
  observed_repo: AfIncidentOwnerRepo,
  version: z.string(),
  kit_version: z.string().nullable().optional(),
  binary_sha256: z.string().nullable().optional(),
  observed_at: z.string(),
  run_alias: z.string().nullable().optional(),
  approved: z.boolean().default(false),
});
export type AfIncidentOccurrence = z.infer<typeof AfIncidentOccurrence>;

export const AfIncidentDraft = z.object({
  schema: z.number().int().default(1),
  draft_id: z.string().min(1),
  fingerprint: z.string().nullable().optional(),
  aliases: z.array(z.string()).default([]),
  contract_id: z.string(),
  observation_point_id: z.string(),
  reason_code: z.string(),
  owner_repo: AfIncidentOwnerRepo,
  status: AfIncidentDraftStatus,
  visibility: AfIncidentVisibility,
  unique_occurrence_count: z.number().int().nonnegative(),
  versions: z.record(z.string(), AfIncidentVersionSighting).default({}),
  occurrences: z.array(AfIncidentOccurrence).default([]),
  sources: z.array(z.string()).default([]),
  linked_issue: z.string().nullable().optional(),
  body: z.string(),
});
export type AfIncidentDraft = z.infer<typeof AfIncidentDraft>;

export const AfIncidentNonDefectRecord = z.object({
  schema: z.number().int().default(1),
  occurrence_id: z.string(),
  bucket: z.string(),
  reason_code: z.string(),
  source: z.string(),
  observed_repo: AfIncidentOwnerRepo,
  version: z.string(),
  observed_at: z.string(),
  run_alias: z.string().nullable().optional(),
});
export type AfIncidentNonDefectRecord = z.infer<typeof AfIncidentNonDefectRecord>;

export const AfIncidentListResponse = z.object({
  schema: z.number().int().default(1),
  drafts: z.array(AfIncidentDraft).default([]),
  private_drafts: z.array(AfIncidentDraft).default([]),
  unobserved: z.array(AfIncidentNonDefectRecord).default([]),
  env_only: z.array(AfIncidentNonDefectRecord).default([]),
  network_requests: z.number().int().nonnegative().default(0),
});
export type AfIncidentListResponse = z.infer<typeof AfIncidentListResponse>;

export const AfIncidentTargetRepoConfig = z.object({
  enabled: z.boolean(),
  writer_id: z.string(),
  authoritative_state_root: z.string(),
  writer_registry_dir: z.string().nullable().optional(),
  allowed_fields: z.array(z.string()).default([]),
  max_pending_queue: z.number().int().nonnegative().default(32),
  min_comment_interval_secs: z.number().int().nonnegative().default(300),
});
export type AfIncidentTargetRepoConfig = z.infer<typeof AfIncidentTargetRepoConfig>;

export const AfIncidentPublishConfig = z.object({
  schema: z.number().int().default(1),
  enabled: z.boolean().default(false),
  unattended_updates_enabled: z.boolean().default(false),
  targets: z.record(z.string(), AfIncidentTargetRepoConfig).default({}),
});
export type AfIncidentPublishConfig = z.infer<typeof AfIncidentPublishConfig>;

export const AfIncidentApprovalRecord = z.object({
  schema: z.number().int().default(1),
  approval_id: z.string().min(1),
  draft_id: z.string().min(1),
  target_repo: z.string().min(1),
  action: AfIncidentPublishAction,
  existing_issue_number: z.number().int().positive().nullable().optional(),
  visibility: AfIncidentVisibility,
  body_sha256: z.string().min(1),
  approved_by: z.string(),
  approved_at: z.string(),
  used: z.boolean().default(false),
  draft_body_snapshot: z.string().optional(),
});
export type AfIncidentApprovalRecord = z.infer<typeof AfIncidentApprovalRecord>;

export const AfIncidentDispatchRecord = z.object({
  request_marker: z.string(),
  target_repo: z.string(),
  draft_id: z.string(),
  fingerprint: z.string(),
  action: AfIncidentPublishAction,
  issue_number: z.number().int().positive().nullable().optional(),
  occurrence_ids: z.array(z.string()).default([]),
  state: AfIncidentDispatchState,
  body_sha256: z.string(),
  created_at: z.string(),
  updated_at: z.string(),
});
export type AfIncidentDispatchRecord = z.infer<typeof AfIncidentDispatchRecord>;

export const AfIncidentDispatchLedger = z.object({
  schema: z.number().int().default(1),
  records: z.array(AfIncidentDispatchRecord).default([]),
  dropped_count: z.number().int().nonnegative().default(0),
  error_counts: z.record(z.string(), z.number().int().nonnegative()).default({}),
});
export type AfIncidentDispatchLedger = z.infer<typeof AfIncidentDispatchLedger>;

export const AfIncidentPublishOutcome = z.object({
  outcome: z.string(),
  target_repo: z.string(),
  draft_id: z.string(),
  request_marker: z.string().nullable().optional(),
  issue_number: z.number().int().positive().nullable().optional(),
  state: AfIncidentDispatchState.nullable().optional(),
  external_requests_sent: z.number().int().nonnegative().default(0),
});
export type AfIncidentPublishOutcome = z.infer<typeof AfIncidentPublishOutcome>;

export const AfIncidentReopenDecision = z.enum([
  "reopen_with_approval",
  "aggregate_only",
  "link_new_issue",
  "needs_human_triage",
]);
export type AfIncidentReopenDecision = z.infer<typeof AfIncidentReopenDecision>;

export const AfIncidentRecurrenceProvenance = z.object({
  binary_version: z.string().min(1),
  binary_sha256: z.string().nullable().optional(),
  kit_version: z.string().nullable().optional(),
  kit_sha256: z.string().nullable().optional(),
  desk_version: z.string().nullable().optional(),
  desk_sha256: z.string().nullable().optional(),
  provenance_verified: z.boolean().default(false),
  binary_fix_included: z.boolean().nullable().optional(),
  kit_fix_included: z.boolean().nullable().optional(),
  desk_fix_included: z.boolean().nullable().optional(),
  same_contract_violation: z.boolean().default(true),
});
export type AfIncidentRecurrenceProvenance = z.infer<typeof AfIncidentRecurrenceProvenance>;

export const AfIncidentEvaluateReopenResponse = z.object({
  decision: AfIncidentReopenDecision,
  provenance: AfIncidentRecurrenceProvenance,
});
export type AfIncidentEvaluateReopenResponse = z.infer<typeof AfIncidentEvaluateReopenResponse>;

export const AfIncidentLifecycleStage = z.enum([
  "reported",
  "issue_linked",
  "fix_pr",
  "merged",
  "awaiting_rollout_verification",
  "rollout_verified",
]);
export type AfIncidentLifecycleStage = z.infer<typeof AfIncidentLifecycleStage>;

export const AF_INCIDENT_LIFECYCLE_LABELS: Readonly<Record<AfIncidentLifecycleStage, string>> =
  Object.freeze({
    reported: "신고",
    issue_linked: "이슈 연결",
    fix_pr: "수정 PR",
    merged: "병합",
    awaiting_rollout_verification: "배포 확인 대기",
    rollout_verified: "배포 확인 완료",
  });

export const AF_INCIDENT_REOPEN_DECISION_LABELS: Readonly<
  Record<AfIncidentReopenDecision, string>
> = Object.freeze({
  reopen_with_approval: "수정 포함 빌드 재발 — 공용 발송 승인 절차로 같은 이슈 재오픈",
  aggregate_only: "구 빌드/구 kit 늦은 보고 — 집계만 (재오픈 안 함)",
  link_new_issue: "다른 계약 위반 — 새 이슈 연결",
  needs_human_triage: "빌드 출처 미확인 — 사람 분류 필요",
});

export const AfIncidentReproduction = z.object({
  status: z.enum(["unreproduced", "reproduced"]).default("unreproduced"),
  condition: z.string().default(""),
  baseSha: z.string().nullable().default(null),
  baseFailedTest: z.string().nullable().default(null),
});
export type AfIncidentReproduction = z.infer<typeof AfIncidentReproduction>;

export const AfIncidentFixVerification = z.object({
  fixSha: z.string().nullable().default(null),
  sameTestPassed: z.boolean().default(false),
  normalControlPassed: z.boolean().default(false),
  normalControlNote: z.string().default(""),
});
export type AfIncidentFixVerification = z.infer<typeof AfIncidentFixVerification>;

export const AfIncidentIndependentReview = z.object({
  reviewer: z.string().nullable().default(null),
  verdict: z.enum(["pending", "approved", "changes_requested"]).default("pending"),
  reviewedSha: z.string().nullable().default(null),
});
export type AfIncidentIndependentReview = z.infer<typeof AfIncidentIndependentReview>;

export const AfIncidentPullRequestRef = z.object({
  url: z.string().nullable().default(null),
  author: z.string().nullable().default(null),
  approvalPolicyRef: z
    .literal("chonamdoo/agentflow-core#153")
    .default("chonamdoo/agentflow-core#153"),
  creationApprovedByHuman: z.boolean().default(false),
  merged: z.boolean().default(false),
  mergeSha: z.string().nullable().default(null),
});
export type AfIncidentPullRequestRef = z.infer<typeof AfIncidentPullRequestRef>;

export const AfIncidentRolloutEvidence = z.object({
  buildVersion: z.string().nullable().default(null),
  buildSha256: z.string().nullable().default(null),
  kitVersion: z.string().nullable().default(null),
  kitSha256: z.string().nullable().default(null),
  deskVersion: z.string().nullable().default(null),
  deskSha256: z.string().nullable().default(null),
  provenanceVerified: z.boolean().default(false),
  sampleId: z.string().nullable().default(null),
  observedBuildRef: z.string().nullable().default(null),
  contractPremiseObserved: z.boolean().default(false),
  normalResultConfirmed: z.boolean().default(false),
  verifiedAt: z.string().nullable().default(null),
});
export type AfIncidentRolloutEvidence = z.infer<typeof AfIncidentRolloutEvidence>;

export const AfIncidentRepoTrack = z.object({
  issueRef: z.string().nullable().default(null),
  pullRequest: AfIncidentPullRequestRef.default({
    url: null,
    author: null,
    approvalPolicyRef: "chonamdoo/agentflow-core#153",
    creationApprovedByHuman: false,
    merged: false,
    mergeSha: null,
  }),
  rollout: AfIncidentRolloutEvidence.default({
    buildVersion: null,
    buildSha256: null,
    kitVersion: null,
    kitSha256: null,
    deskVersion: null,
    deskSha256: null,
    provenanceVerified: false,
    sampleId: null,
    observedBuildRef: null,
    contractPremiseObserved: false,
    normalResultConfirmed: false,
    verifiedAt: null,
  }),
});
export type AfIncidentRepoTrack = z.infer<typeof AfIncidentRepoTrack>;

export const AfIncidentTrackingRecord = z.object({
  draftId: z.string().min(1),
  assigned: z.boolean().default(false),
  assignedBy: z.string().nullable().default(null),
  assignedAt: z.string().nullable().default(null),
  reproduction: AfIncidentReproduction.default({
    status: "unreproduced",
    condition: "",
    baseSha: null,
    baseFailedTest: null,
  }),
  fixVerification: AfIncidentFixVerification.default({
    fixSha: null,
    sameTestPassed: false,
    normalControlPassed: false,
    normalControlNote: "",
  }),
  independentReview: AfIncidentIndependentReview.default({
    reviewer: null,
    verdict: "pending",
    reviewedSha: null,
  }),
  pullRequest: AfIncidentPullRequestRef.default({
    url: null,
    author: null,
    approvalPolicyRef: "chonamdoo/agentflow-core#153",
    creationApprovedByHuman: false,
    merged: false,
    mergeSha: null,
  }),
  rollout: AfIncidentRolloutEvidence.default({
    buildVersion: null,
    buildSha256: null,
    kitVersion: null,
    kitSha256: null,
    deskVersion: null,
    deskSha256: null,
    provenanceVerified: false,
    sampleId: null,
    observedBuildRef: null,
    contractPremiseObserved: false,
    normalResultConfirmed: false,
    verifiedAt: null,
  }),
  coreTrack: AfIncidentRepoTrack.nullable().default(null),
  deskTrack: AfIncidentRepoTrack.nullable().default(null),
  lateOldKitReports: z.number().int().nonnegative().default(0),
  lastReopenDecision: AfIncidentReopenDecision.nullable().default(null),
  updatedAt: z.string(),
});
export type AfIncidentTrackingRecord = z.infer<typeof AfIncidentTrackingRecord>;

export const AfIncidentsOverviewResponse = z.object({
  drafts: z.array(AfIncidentDraft),
  privateDrafts: z.array(AfIncidentDraft),
  unobserved: z.array(AfIncidentNonDefectRecord),
  envOnly: z.array(AfIncidentNonDefectRecord),
  publishSupported: z.boolean(),
  publishConfig: AfIncidentPublishConfig,
  dispatchLedger: AfIncidentDispatchLedger,
  approvals: z.record(z.string(), AfIncidentApprovalRecord),
  tracking: z.record(z.string(), AfIncidentTrackingRecord),
  diagnosticDrafts: z.array(AfDiagnosticDraft),
});
export type AfIncidentsOverviewResponse = z.infer<typeof AfIncidentsOverviewResponse>;

export const AfIncidentReportRequest = z.object({
  occurrenceId: SafeIncidentId,
  contractId: AfIncidentContractId.default("unclassified"),
  observationPointId: AfIncidentObservationPointId.default("user_reported_unclassified"),
  reasonCode: AfIncidentReasonCode.default("user_impact"),
  source: AfIncidentEvidenceSource.default("user_report"),
  ownerRepo: AfIncidentOwnerRepo.default("desk"),
  cliReproduced: z.boolean().optional(),
  coreSnapshotValid: z.boolean().optional(),
  deskOnly: z.boolean().optional(),
  bothConfirmed: z.boolean().optional(),
  sensitive: z.boolean().optional(),
  version: z.string().min(1).max(64).optional(),
  kitVersion: z.string().min(1).max(64).optional(),
  binarySha256: SafeSha256.optional(),
  runAlias: SafeIncidentId.optional(),
  note: z.string().max(1000).optional(),
});
export type AfIncidentReportRequest = z.infer<typeof AfIncidentReportRequest>;

export const AfIncidentForwardDiagnosticRequest = z.object({
  diagnosticDraftId: SafeIncidentId,
});
export type AfIncidentForwardDiagnosticRequest = z.infer<typeof AfIncidentForwardDiagnosticRequest>;

export const AfIncidentReassignRequest = z.object({
  draftId: SafeIncidentId,
  ownerRepo: AfIncidentOwnerRepo,
  status: AfIncidentDraftStatus.optional(),
});
export type AfIncidentReassignRequest = z.infer<typeof AfIncidentReassignRequest>;

export const AfIncidentMergeRequest = z.object({
  targetId: SafeIncidentId,
  sourceId: SafeIncidentId,
});
export type AfIncidentMergeRequest = z.infer<typeof AfIncidentMergeRequest>;

export const AfIncidentSplitRequest = z.object({
  draftId: SafeIncidentId,
  occurrences: z.array(SafeIncidentId).min(1),
});
export type AfIncidentSplitRequest = z.infer<typeof AfIncidentSplitRequest>;

export const AfIncidentLinkRequest = z.object({
  draftId: SafeIncidentId,
  issueRef: SafeIssueRef,
});
export type AfIncidentLinkRequest = z.infer<typeof AfIncidentLinkRequest>;

export const AfIncidentPublishConfigRequest = z.object({
  targetRepo: SafeRepoSlug,
  writerId: SafeIncidentId,
  enable: z.boolean(),
});
export type AfIncidentPublishConfigRequest = z.infer<typeof AfIncidentPublishConfigRequest>;

export const AfIncidentApproveRequest = z.object({
  draftId: SafeIncidentId,
  targetRepo: SafeRepoSlug,
  action: AfIncidentPublishAction,
  issueNumber: z.number().int().positive().nullable().optional(),
});
export type AfIncidentApproveRequest = z.infer<typeof AfIncidentApproveRequest>;

export const AfIncidentPublishRequest = z.object({
  draftId: SafeIncidentId,
  targetRepo: SafeRepoSlug,
  action: AfIncidentPublishAction,
  approvalId: z
    .string()
    .trim()
    .refine((v) => /^appr-[0-9a-f]{16}$/.test(v), "Invalid approval ID"),
  issueNumber: z.number().int().positive().nullable().optional(),
});
export type AfIncidentPublishRequest = z.infer<typeof AfIncidentPublishRequest>;

export const AfIncidentEvaluateReopenRequest = z.object({
  draftId: SafeIncidentId,
  binaryVersion: z.string().trim().min(1).max(64),
  binarySha256: SafeSha256.nullable().optional(),
  kitVersion: z.string().trim().min(1).max(64).nullable().optional(),
  kitSha256: SafeSha256.nullable().optional(),
  deskVersion: z.string().trim().min(1).max(64).nullable().optional(),
  deskSha256: SafeSha256.nullable().optional(),
  provenanceVerified: z.boolean().default(false),
  binaryFixIncluded: z.boolean().nullable().optional(),
  kitFixIncluded: z.boolean().nullable().optional(),
  deskFixIncluded: z.boolean().nullable().optional(),
  sameContractViolation: z.boolean().default(true),
});
export type AfIncidentEvaluateReopenRequest = z.infer<typeof AfIncidentEvaluateReopenRequest>;

export const AfIncidentTrackingUpdateRequest = z.object({
  draftId: SafeIncidentId,
  assigned: z.boolean().optional(),
  assignedBy: z.string().trim().min(1).max(80).nullable().optional(),
  reproduction: AfIncidentReproduction.optional(),
  fixVerification: AfIncidentFixVerification.optional(),
  independentReview: AfIncidentIndependentReview.optional(),
  pullRequest: AfIncidentPullRequestRef.optional(),
  rollout: AfIncidentRolloutEvidence.optional(),
  coreTrack: AfIncidentRepoTrack.nullable().optional(),
  deskTrack: AfIncidentRepoTrack.nullable().optional(),
});
export type AfIncidentTrackingUpdateRequest = z.infer<typeof AfIncidentTrackingUpdateRequest>;

export function defaultTargetRepoForOwner(ownerRepo: AfIncidentOwnerRepo): string {
  return ownerRepo === "desk" ? "chonamdoo/agentflow-desk" : "chonamdoo/agentflow-core";
}

export function issueUrlFromRef(issueRef: string | null | undefined): string | null {
  if (!issueRef) return null;
  const hashIdx = issueRef.indexOf("#");
  if (hashIdx <= 0) return null;
  const repo = issueRef.slice(0, hashIdx);
  const num = issueRef.slice(hashIdx + 1);
  if (!SafeRepoSlug.safeParse(repo).success || !/^[1-9][0-9]*$/.test(num)) return null;
  return `https://github.com/${repo}/issues/${num}`;
}

export function issueUrlFromRepoNumber(
  targetRepo: string,
  issueNumber: number | null | undefined,
): string | null {
  if (!issueNumber || issueNumber <= 0 || !SafeRepoSlug.safeParse(targetRepo).success) return null;
  return `https://github.com/${targetRepo}/issues/${issueNumber}`;
}

export function isApprovalValidForDraft(
  approval: AfIncidentApprovalRecord | null | undefined,
  draft: AfIncidentDraft,
  targetRepo: string,
  action: AfIncidentPublishAction,
  issueNumber: number | null | undefined,
): boolean {
  if (!approval || approval.used) return false;
  if (draft.visibility !== "shareable") return false;
  if (approval.draft_id !== draft.draft_id) return false;
  if (approval.target_repo !== targetRepo) return false;
  if (approval.action !== action) return false;
  if ((approval.existing_issue_number ?? null) !== (issueNumber ?? null)) return false;
  if (approval.visibility !== draft.visibility) return false;
  if (approval.draft_body_snapshot !== undefined && approval.draft_body_snapshot !== draft.body) {
    return false;
  }
  return true;
}

export function hasValidRolloutEvidence(
  rollout: AfIncidentRolloutEvidence | null | undefined,
): boolean {
  if (!rollout) return false;
  const hasBuildProof =
    rollout.provenanceVerified &&
    Boolean(
      (rollout.buildVersion && rollout.buildSha256) || (rollout.deskVersion && rollout.deskSha256),
    );
  const expectedBuildRef = rollout.buildSha256 ?? rollout.deskSha256 ?? rollout.buildVersion;
  const hasObservationSample =
    Boolean(rollout.sampleId?.trim()) &&
    Boolean(rollout.observedBuildRef?.trim()) &&
    Boolean(expectedBuildRef) &&
    rollout.observedBuildRef?.trim().toLowerCase() === expectedBuildRef?.trim().toLowerCase() &&
    rollout.contractPremiseObserved &&
    rollout.normalResultConfirmed;
  return hasBuildProof && hasObservationSample;
}

export function computeIncidentLifecycleStage(
  draft: AfIncidentDraft,
  tracking: AfIncidentTrackingRecord | null | undefined,
  dispatchRecords: readonly AfIncidentDispatchRecord[] = [],
): AfIncidentLifecycleStage {
  const confirmedDispatch = dispatchRecords.find(
    (r) => r.draft_id === draft.draft_id && r.state === "confirmed" && r.issue_number,
  );
  const hasIssue = Boolean(
    draft.linked_issue ||
      confirmedDispatch?.issue_number ||
      tracking?.coreTrack?.issueRef ||
      tracking?.deskTrack?.issueRef,
  );

  if (draft.owner_repo === "both") {
    const corePr = tracking?.coreTrack?.pullRequest;
    const deskPr = tracking?.deskTrack?.pullRequest;
    const anyPr = Boolean(corePr?.url || deskPr?.url || tracking?.pullRequest.url);
    const bothMerged = Boolean(corePr?.merged && deskPr?.merged);
    const anyMerged = Boolean(corePr?.merged || deskPr?.merged || tracking?.pullRequest.merged);
    if (bothMerged) {
      return hasValidRolloutEvidence(tracking?.coreTrack?.rollout) &&
        hasValidRolloutEvidence(tracking?.deskTrack?.rollout)
        ? "rollout_verified"
        : "awaiting_rollout_verification";
    }
    if (anyMerged) return "merged";
    if (anyPr) return "fix_pr";
    return hasIssue ? "issue_linked" : "reported";
  }

  const pr = tracking?.pullRequest;
  if (pr?.merged) {
    return hasValidRolloutEvidence(tracking?.rollout)
      ? "rollout_verified"
      : "awaiting_rollout_verification";
  }
  if (pr?.url) return "fix_pr";
  if (hasIssue) return "issue_linked";
  return "reported";
}

export function deriveDraftExpectationSummary(draft: AfIncidentDraft): {
  expected: string;
  actual: string;
} {
  const expectedByContract: Record<string, string> = {
    inv1_ledger_integrity: "원장 체인과 해시가 손상 없이 검증되어야 함",
    inv2_replay_determinism: "동일 원장 재투영이 결정적으로 같은 상태를 내야 함",
    inv4_worker_cleanup: "중단·완료 후 작업자 프로세스와 리프가 정리되어야 함",
    inv9_recovery_exit: "복구·재개 종료 코드가 계약(0/2/4)과 일치해야 함",
    hook_delivery: "훅 알림과 스풀이 유실·거부 없이 수집되어야 함",
    scope_isolation: "실행 scope 경계 밖 동작과 격리가 유지되어야 함",
    verify_judge_integrity: "검증 판정이 위변조 없이 무결성을 유지해야 함",
    desk_projection_parity: "Core board 스냅숏 상태가 기한 내에 Nara 화면에 일치 반영되어야 함",
    state_transition: "상태 전이가 계약에 정의된 순서만 따라야 함",
    unclassified: "계약 분류 전 사용자 신고(재현·계약 매핑 필요)",
  };
  const actualByReason: Record<string, string> = {
    stalled_recovery: "복구가 정체됨 (stalled_recovery)",
    replay_divergent: "재투영 결과가 분기됨 (replay_divergent)",
    integrity_damaged: "무결성 손상 감지 (integrity_damaged)",
    ledger_corrupt: "원장 손상 감지 (ledger_corrupt)",
    hook_not_invoked: "훅이 호출되지 않음 (hook_not_invoked)",
    hook_error: "훅 실행 오류 발생 (hook_error)",
    submitted_uncollected: "제출되었으나 수집되지 않음 (submitted_uncollected)",
    collection_rejected: "수집이 거부됨 (collection_rejected)",
    scope_bypass: "scope 경계 우회 감지 (scope_bypass)",
    verify_tampered: "검증 대상 변조 감지 (verify_tampered)",
    desk_surface_mismatch: "Core board와 Nara 화면 상태 불일치/표시 지연 (desk_surface_mismatch)",
    user_impact: "사용자 영향 신고 (user_impact)",
    host_unobserved: "호스트 관측 불가 (host_unobserved)",
    record_lost: "기록 유실 (record_lost)",
    env_unavailable: "환경 미가용 (env_unavailable)",
  };
  return {
    expected: expectedByContract[draft.contract_id] ?? `계약 ${draft.contract_id} 준수`,
    actual:
      actualByReason[draft.reason_code] ?? `${draft.observation_point_id}: ${draft.reason_code}`,
  };
}

export function deriveDraftUnknowns(draft: AfIncidentDraft): string[] {
  const unknowns: string[] = [];
  if (!draft.fingerprint) {
    unknowns.push("지문 미생성 (unclassified 상태 — 계약 분류 전 외부 전송 불가)");
  }
  if (draft.status === "investigating") {
    unknowns.push("결함 미확정 (investigating — 확인된 결함만 수정 배정 가능)");
  }
  if (draft.status === "unclassified") {
    unknowns.push("원인 계약 미분류 (unclassified)");
  }
  const versions = Object.values(draft.versions);
  if (versions.length === 0 || versions.every((v) => !v.kit_version)) {
    unknowns.push("kit 버전 미확인");
  }
  if (versions.length === 0 || versions.every((v) => !v.binary_sha256)) {
    unknowns.push("바이너리 SHA-256 미확인");
  }
  if (!draft.linked_issue) {
    unknowns.push("연결된 GitHub 이슈 없음");
  }
  return unknowns;
}

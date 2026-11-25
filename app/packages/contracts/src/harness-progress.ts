import { z } from "zod";
import { isSafeRelativeEvidencePath } from "./evidence-bundle";

export const HARNESS_PROGRESS_SCHEMA_VERSION = "harness-progress/1" as const;
export const QA_EVIDENCE_SCHEMA_VERSION = "mobile-qa-evidence/1" as const;

export const MAX_HARNESS_PLAN_PHASES = 32;
export const MAX_HARNESS_PLAN_ITEMS_PER_PHASE = 128;
export const MAX_HARNESS_CHILDREN_PER_RUN = 128;
export const DEFAULT_VISIBLE_SUBAGENTS = 3;
export const MAX_QA_ARTIFACTS_PER_RECORD = 32;
export const MAX_QA_TRANSITIONS_PER_RECORD = 64;
export const MAX_MORU_FRAME_STRIP_FRAMES = 16;
export const MAX_MORU_FRAME_STRIP_DURATION_SEC = 10;
export const MAX_MORU_FRAME_STRIP_FPS = 4;

const SAFE_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:@/-]{0,127}$/;
const SAFE_SEGMENT_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$/;
const PACKAGE_NAME_RE = /^[a-zA-Z][a-zA-Z0-9_]*(\.[a-zA-Z0-9_]+)+$/;
const GIT_SHA40_RE = /^[0-9a-f]{40}$/;
const SHA256_HEX_RE = /^[0-9a-f]{64}$/;
const VIEWPORT_RE = /^\d{2,5}x\d{2,5}$/;
const ISO_UTC_RE = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,3}))?Z$/;

function hasControlOrBidiChar(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (
      code <= 0x1f ||
      (code >= 0x7f && code <= 0x9f) ||
      code === 0x061c ||
      (code >= 0x200b && code <= 0x200f) ||
      (code >= 0x2028 && code <= 0x202e) ||
      (code >= 0x2060 && code <= 0x206f) ||
      code === 0xfeff
    ) {
      return true;
    }
  }
  return false;
}

function isValidIsoUtcTimestamp(value: string): boolean {
  const match = ISO_UTC_RE.exec(value);
  if (!match) return false;
  const [year, month, day, hour, minute, second] = match.slice(1, 7).map(Number);
  if (
    year === undefined ||
    month === undefined ||
    day === undefined ||
    hour === undefined ||
    minute === undefined ||
    second === undefined ||
    month < 1 ||
    month > 12 ||
    day < 1 ||
    day > 31 ||
    hour > 23 ||
    minute > 59 ||
    second > 59
  ) {
    return false;
  }
  const date = new Date(Date.UTC(year, month - 1, day, hour, minute, second));
  return (
    date.getUTCFullYear() === year &&
    date.getUTCMonth() === month - 1 &&
    date.getUTCDate() === day &&
    date.getUTCHours() === hour &&
    date.getUTCMinutes() === minute &&
    date.getUTCSeconds() === second
  );
}

function safeTrimmedText(maxLength: number) {
  return z
    .string()
    .min(1)
    .max(maxLength)
    .refine((value) => value === value.trim() && !hasControlOrBidiChar(value), {
      message: "Must be trimmed text without control or bidirectional override characters",
    });
}

export const SafeIsoUtcTimestamp = z.string().refine(isValidIsoUtcTimestamp, {
  message: "Must be a valid ISO-8601 UTC timestamp ending in Z",
});

export const HarnessProviderKind = z.enum([
  "codex",
  "claude",
  "opencode",
  "acp",
  "omp",
  "pi",
  "agy",
]);
export type HarnessProviderKind = z.infer<typeof HarnessProviderKind>;

export const HarnessTransportAdapterKind = z.enum([
  "codex_app_server",
  "claude_agent_sdk",
  "acp_v1_standard",
  "acp_v1_opencode",
  "omp_rpc",
  "pi_rpc",
  "external_only",
]);
export type HarnessTransportAdapterKind = z.infer<typeof HarnessTransportAdapterKind>;

export const HarnessSupportState = z.enum([
  "supported",
  "unsupported",
  "not_yet_received",
  "disconnected_last_observed",
  "external_only_policy",
  "unverified_no_mapping",
  "syncing_last_observed",
]);
export type HarnessSupportState = z.infer<typeof HarnessSupportState>;

export const ManagedRunDesiredState = z.enum([
  "live",
  "paused",
  "held",
  "aborted",
  "done",
  "unknown",
]);
export type ManagedRunDesiredState = z.infer<typeof ManagedRunDesiredState>;

export const ManagedRunAuthority = z
  .object({
    runId: z.string().regex(SAFE_SEGMENT_ID_RE),
    projectId: z.string().regex(SAFE_SEGMENT_ID_RE),
    cardKey: z.string().regex(SAFE_ID_RE),
    cardState: safeTrimmedText(64),
    desired: ManagedRunDesiredState,
    runDoneVerified: z.boolean(),
    capacityCounted: z.number().int().nonnegative().max(1000),
    attempt: z
      .object({
        task: safeTrimmedText(64),
        n: z.number().int().positive(),
      })
      .strict()
      .nullable(),
  })
  .strict();
export type ManagedRunAuthority = z.infer<typeof ManagedRunAuthority>;

export const HarnessPlanItemStatus = z.enum(["pending", "in_progress", "completed", "unknown"]);
export type HarnessPlanItemStatus = z.infer<typeof HarnessPlanItemStatus>;

export const HarnessPlanItem = z
  .object({
    itemId: z.string().regex(SAFE_ID_RE).nullable(),
    label: safeTrimmedText(280),
    status: HarnessPlanItemStatus,
    rawStatus: safeTrimmedText(64).optional(),
  })
  .strict();
export type HarnessPlanItem = z.infer<typeof HarnessPlanItem>;

export const HarnessPlanPhase = z
  .object({
    phaseId: z.string().regex(SAFE_ID_RE),
    title: safeTrimmedText(200),
    completedCount: z.number().int().nonnegative(),
    totalCount: z.number().int().nonnegative(),
    active: z.boolean(),
    items: z.array(HarnessPlanItem).max(MAX_HARNESS_PLAN_ITEMS_PER_PHASE),
  })
  .strict();
export type HarnessPlanPhase = z.infer<typeof HarnessPlanPhase>;

export const HarnessPlanProjection = z
  .object({
    supportState: HarnessSupportState,
    authoritativeEmpty: z.boolean(),
    planId: z.string().regex(SAFE_ID_RE).nullable(),
    turnId: z.string().regex(SAFE_ID_RE).nullable(),
    replacementMode: z.enum(["whole_list", "by_plan_id", "item_delta"]),
    completedCount: z.number().int().nonnegative().nullable(),
    totalCount: z.number().int().nonnegative().nullable(),
    phases: z.array(HarnessPlanPhase).max(MAX_HARNESS_PLAN_PHASES),
    lastObservedAt: SafeIsoUtcTimestamp.nullable(),
  })
  .strict();
export type HarnessPlanProjection = z.infer<typeof HarnessPlanProjection>;

export const HarnessChildStatus = z.enum([
  "running",
  "idle",
  "discovered",
  "completed",
  "failed",
  "interrupted",
  "last_observed",
  "previous_connection",
  "order_uncertain",
  "unknown",
]);
export type HarnessChildStatus = z.infer<typeof HarnessChildStatus>;

export const HarnessChildIdentityScope = z.enum(["session_stable", "connection_scoped"]);
export type HarnessChildIdentityScope = z.infer<typeof HarnessChildIdentityScope>;

export const HarnessChildEntry = z
  .object({
    key: safeTrimmedText(320),
    childId: z.string().regex(SAFE_ID_RE),
    shortIdTag: safeTrimmedText(24),
    displayName: safeTrimmedText(200),
    role: safeTrimmedText(96).nullable(),
    status: HarnessChildStatus,
    rawStatus: safeTrimmedText(64).optional(),
    observedRunning: z.boolean(),
    identityScope: HarnessChildIdentityScope,
    epoch: z.number().int().positive(),
    firstObservedSeq: z.number().int().nonnegative(),
    firstObservedAt: SafeIsoUtcTimestamp,
    lastObservedAt: SafeIsoUtcTimestamp,
    providerVersion: safeTrimmedText(64).nullable(),
    parentId: z.string().regex(SAFE_ID_RE).nullable(),
    depth: z.number().int().nonnegative().max(32).nullable(),
    spawnRequestOnly: z.boolean(),
  })
  .strict();
export type HarnessChildEntry = z.infer<typeof HarnessChildEntry>;

export const HarnessChildrenProjection = z
  .object({
    supportState: HarnessSupportState,
    authoritativeEmpty: z.boolean(),
    runningCount: z.number().int().nonnegative().nullable(),
    unconfirmedCount: z.number().int().nonnegative(),
    previousConnectionCount: z.number().int().nonnegative(),
    entries: z.array(HarnessChildEntry).max(MAX_HARNESS_CHILDREN_PER_RUN),
    lastObservedAt: SafeIsoUtcTimestamp.nullable(),
  })
  .strict();
export type HarnessChildrenProjection = z.infer<typeof HarnessChildrenProjection>;

export const HarnessCompositeModelMeta = z
  .object({
    requestedModel: safeTrimmedText(128).nullable(),
    isCompositeOrchestrator: z.boolean(),
    independentReviewSlotsSatisfied: z.literal(0),
    effortEditable: z.boolean(),
  })
  .strict();
export type HarnessCompositeModelMeta = z.infer<typeof HarnessCompositeModelMeta>;

export const HarnessRunProgressSnapshot = z
  .object({
    schema: z.literal(HARNESS_PROGRESS_SCHEMA_VERSION),
    runId: z.string().regex(SAFE_SEGMENT_ID_RE),
    projectId: z.string().regex(SAFE_SEGMENT_ID_RE),
    cardKey: z.string().regex(SAFE_ID_RE),
    provider: HarnessProviderKind,
    adapter: HarnessTransportAdapterKind,
    providerVersion: safeTrimmedText(64).nullable(),
    providerSessionId: z.string().regex(SAFE_ID_RE).nullable(),
    epoch: z.number().int().positive(),
    connected: z.boolean(),
    supportState: HarnessSupportState,
    readOnly: z.literal(true),
    managedRun: ManagedRunAuthority,
    plan: HarnessPlanProjection,
    children: HarnessChildrenProjection,
    compositeModel: HarnessCompositeModelMeta.nullable(),
    lastObservedAt: SafeIsoUtcTimestamp.nullable(),
    droppedSensitiveFieldCount: z.number().int().nonnegative(),
  })
  .strict();
export type HarnessRunProgressSnapshot = z.infer<typeof HarnessRunProgressSnapshot>;

export const HarnessProgressSummary = z
  .object({
    managedRunCount: z.number().int().nonnegative(),
    managedCapacityCounted: z.number().int().nonnegative(),
    observedRunningChildren: z.number().int().nonnegative(),
    unconfirmedChildren: z.number().int().nonnegative(),
    externalOnlyRuns: z.number().int().nonnegative(),
  })
  .strict();
export type HarnessProgressSummary = z.infer<typeof HarnessProgressSummary>;

export const HarnessProgressListResponse = z
  .object({
    schema: z.literal(HARNESS_PROGRESS_SCHEMA_VERSION),
    generatedAt: SafeIsoUtcTimestamp,
    runs: z.array(HarnessRunProgressSnapshot),
    summary: HarnessProgressSummary,
  })
  .strict();
export type HarnessProgressListResponse = z.infer<typeof HarnessProgressListResponse>;

export const HarnessProgressListQuery = z
  .object({
    projectId: z.string().regex(SAFE_SEGMENT_ID_RE).optional(),
    provider: HarnessProviderKind.optional(),
  })
  .strict();
export type HarnessProgressListQuery = z.infer<typeof HarnessProgressListQuery>;

export const QaEvidenceLayer = z.enum([
  "release_build",
  "android_qa_observation",
  "static_preflight",
  "manual_verification",
  "store_decision",
]);
export type QaEvidenceLayer = z.infer<typeof QaEvidenceLayer>;

export const QaPlatformKind = z.enum(["android", "ios", "web", "unknown"]);
export type QaPlatformKind = z.infer<typeof QaPlatformKind>;

export const QaBuildVariant = z.enum(["debug", "release", "internal_test", "unknown"]);
export type QaBuildVariant = z.infer<typeof QaBuildVariant>;

export const QaBuildIdentity = z
  .object({
    platform: QaPlatformKind,
    packageName: z.string().regex(PACKAGE_NAME_RE),
    sourceCommitSha: z.string().regex(GIT_SHA40_RE).nullable(),
    artifactSha256: z.string().regex(SHA256_HEX_RE).nullable(),
    versionCode: z.number().int().positive().nullable(),
    versionName: safeTrimmedText(64).nullable(),
    buildVariant: QaBuildVariant,
    producer: safeTrimmedText(128).nullable(),
  })
  .strict();
export type QaBuildIdentity = z.infer<typeof QaBuildIdentity>;

export const QaDeviceResetStatus = z.enum([
  "not_applicable",
  "pending_human_reset",
  "reset_confirmed",
]);
export type QaDeviceResetStatus = z.infer<typeof QaDeviceResetStatus>;

export const QaDeviceContext = z
  .object({
    deviceAlias: safeTrimmedText(96),
    deviceSerialHash: z.string().regex(SHA256_HEX_RE).nullable(),
    dedicatedTestDevice: z.boolean(),
    dedicatedTestAccount: z.boolean(),
    notificationsDisabled: z.boolean(),
    preCaptureConsentRecorded: z.boolean(),
    screenWidthPx: z.number().int().positive().max(16384).nullable(),
    screenHeightPx: z.number().int().positive().max(16384).nullable(),
    resetAfterRunStatus: QaDeviceResetStatus,
  })
  .strict();
export type QaDeviceContext = z.infer<typeof QaDeviceContext>;

export const QaArtifactKind = z.enum([
  "moru_screenshot_jpeg",
  "moru_record_frames_png_strip",
  "moru_ui_hierarchy_json",
  "moru_perf_gfxinfo_json",
  "moru_baseline_compare_json",
  "static_guard_summary_json",
  "play_sentry_triage_json",
  "manual_checklist_note",
]);
export type QaArtifactKind = z.infer<typeof QaArtifactKind>;

export const QaArtifactMimeType = z.enum([
  "image/png",
  "image/jpeg",
  "image/webp",
  "application/json",
  "text/plain",
]);
export type QaArtifactMimeType = z.infer<typeof QaArtifactMimeType>;

const QA_ARTIFACT_ALLOWED_MIMES: Readonly<Record<QaArtifactKind, ReadonlySet<QaArtifactMimeType>>> =
  {
    moru_screenshot_jpeg: new Set(["image/jpeg", "image/png", "image/webp"]),
    moru_record_frames_png_strip: new Set(["image/png"]),
    moru_ui_hierarchy_json: new Set(["application/json"]),
    moru_perf_gfxinfo_json: new Set(["application/json"]),
    moru_baseline_compare_json: new Set(["application/json"]),
    static_guard_summary_json: new Set(["application/json"]),
    play_sentry_triage_json: new Set(["application/json"]),
    manual_checklist_note: new Set(["text/plain", "application/json"]),
  };

const QA_MIME_EXTENSIONS: Readonly<Record<QaArtifactMimeType, readonly string[]>> = {
  "image/png": [".png"],
  "image/jpeg": [".jpg", ".jpeg"],
  "image/webp": [".webp"],
  "application/json": [".json"],
  "text/plain": [".txt", ".log"],
};

export const QaArtifactRef = z
  .object({
    artifactId: z.string().regex(SAFE_SEGMENT_ID_RE),
    kind: QaArtifactKind,
    relativePath: z.string().refine(isSafeRelativeEvidencePath, {
      message: "Invalid or unsafe relative QA evidence path",
    }),
    mimeType: QaArtifactMimeType,
    sha256: z.string().regex(SHA256_HEX_RE),
    sizeBytes: z
      .number()
      .int()
      .nonnegative()
      .max(250 * 1024 * 1024),
    capturedAt: SafeIsoUtcTimestamp,
    humanExportApproved: z.boolean(),
    frameCount: z.number().int().min(1).max(MAX_MORU_FRAME_STRIP_FRAMES).optional(),
    durationSec: z.number().min(1).max(MAX_MORU_FRAME_STRIP_DURATION_SEC).optional(),
    fps: z.number().min(1).max(MAX_MORU_FRAME_STRIP_FPS).optional(),
  })
  .strict()
  .superRefine((artifact, ctx) => {
    if (!QA_ARTIFACT_ALLOWED_MIMES[artifact.kind].has(artifact.mimeType)) {
      ctx.addIssue({
        code: "custom",
        path: ["mimeType"],
        message: `MIME type ${artifact.mimeType} is not allowed for ${artifact.kind}`,
      });
    }
    const lowerPath = artifact.relativePath.toLowerCase();
    if (!QA_MIME_EXTENSIONS[artifact.mimeType].some((ext) => lowerPath.endsWith(ext))) {
      ctx.addIssue({
        code: "custom",
        path: ["relativePath"],
        message: `File extension does not match MIME type ${artifact.mimeType}`,
      });
    }
  });
export type QaArtifactRef = z.infer<typeof QaArtifactRef>;

export const QaActionTransition = z
  .object({
    stepId: z.string().regex(SAFE_SEGMENT_ID_RE),
    actionSent: z.boolean(),
    conditionPreexistingTrue: z.boolean(),
    verificationMatched: z.boolean(),
    observedBehaviorConfirmed: z.boolean(),
    uiNodesAvailable: z.boolean(),
    baselinePresent: z.boolean(),
    baselineSerialHash: z.string().regex(SHA256_HEX_RE).nullable(),
    candidateSerialHash: z.string().regex(SHA256_HEX_RE).nullable(),
    baselineViewport: z.string().regex(VIEWPORT_RE).nullable(),
    candidateViewport: z.string().regex(VIEWPORT_RE).nullable(),
    note: safeTrimmedText(280).optional(),
  })
  .strict();
export type QaActionTransition = z.infer<typeof QaActionTransition>;

export const QaTriageCorrelation = z
  .object({
    playTrack: safeTrimmedText(64).nullable(),
    playReleaseStatus: safeTrimmedText(64).nullable(),
    playVersionCodes: z.array(z.number().int().positive()).max(32),
    sentryRelease: safeTrimmedText(160).nullable(),
    sentryOverriddenName: z.boolean(),
    accessStatus: z.enum([
      "matched",
      "ambiguous_multiple_builds",
      "unmatched",
      "unauthorized",
      "unavailable",
    ]),
  })
  .strict();
export type QaTriageCorrelation = z.infer<typeof QaTriageCorrelation>;

export const QaStaticPreflightSummary = z
  .object({
    toolName: safeTrimmedText(96),
    toolVersion: safeTrimmedText(64),
    invocationMode: z.enum(["standalone_guard", "hook", "release_audit", "fleet_sweep", "other"]),
    appDirId: safeTrimmedText(128),
    expectedPlatform: z.enum(["android", "ios", "both"]),
    actualPlatform: z.enum(["android", "ios", "both", "web_only", "unknown"]),
    exitCode: z.number().int().min(0).max(255),
    blockingCount: z.number().int().nonnegative(),
    highSeverityRemaining: z.number().int().nonnegative(),
    uncheckedCount: z.number().int().nonnegative(),
    exceptionCount: z.number().int().nonnegative(),
    coverageComplete: z.boolean(),
    executedAt: SafeIsoUtcTimestamp,
    excludeFromModelMemoryAndRag: z.literal(true),
  })
  .strict();
export type QaStaticPreflightSummary = z.infer<typeof QaStaticPreflightSummary>;

export const QaManualVerificationItem = z
  .object({
    checkKind: z.enum([
      "in_app_account_deletion",
      "play_external_web_deletion",
      "data_collection_disclosure_match",
      "reviewer_feature_access",
    ]),
    checkedAt: SafeIsoUtcTimestamp,
    targetBuildSha: z.string().regex(GIT_SHA40_RE).nullable(),
    targetBuildArtifactSha256: z.string().regex(SHA256_HEX_RE).nullable(),
    declarationVersion: safeTrimmedText(64).nullable(),
    deviceAlias: safeTrimmedText(96).nullable(),
    webUrl: z.string().url().max(512).nullable(),
    verifiedByHuman: z.boolean(),
    summary: safeTrimmedText(400),
  })
  .strict();
export type QaManualVerificationItem = z.infer<typeof QaManualVerificationItem>;

export const QaStoreDecisionRecord = z
  .object({
    store: z.enum(["google_play", "apple_app_store"]),
    track: safeTrimmedText(64),
    decision: z.enum(["approved", "rejected", "in_review", "pending", "unknown"]),
    officialNoticeRef: safeTrimmedText(160).nullable(),
    noticeDate: SafeIsoUtcTimestamp.nullable(),
    attribution: z.enum(["official_notice_verified", "user_reported_unverified"]),
  })
  .strict();
export type QaStoreDecisionRecord = z.infer<typeof QaStoreDecisionRecord>;

export const QaVerdictStatus = z.enum([
  "observed_valid",
  "transition_unconfirmed",
  "not_comparable",
  "build_unverified",
  "blocked_or_incomplete",
  "human_play_required",
  "superseded_previous_build",
  "device_policy_rejected",
  "unverified_source",
  "user_reported_unverified",
]);
export type QaVerdictStatus = z.infer<typeof QaVerdictStatus>;

export const QaComputedVerdict = z
  .object({
    status: QaVerdictStatus,
    reasons: z.array(safeTrimmedText(200)).max(32),
    blockingAndIncompleteCoexist: z.boolean(),
    isStoreApproval: z.literal(false),
    isAfRunDone: z.literal(false),
    isM6ObserveGate: z.literal(false),
  })
  .strict();
export type QaComputedVerdict = z.infer<typeof QaComputedVerdict>;

export const QaEvidenceSubmitRequest = z
  .object({
    projectId: z.string().regex(SAFE_SEGMENT_ID_RE),
    runId: z.string().regex(SAFE_SEGMENT_ID_RE).nullable().default(null),
    layer: QaEvidenceLayer,
    hostCli: z.enum(["codex", "claude", "manual_external", "agy_standalone_manual"]),
    externalManualHandoff: z.boolean().default(true),
    build: QaBuildIdentity,
    device: QaDeviceContext.nullable().default(null),
    rawDeviceSerial: safeTrimmedText(128).optional(),
    triage: QaTriageCorrelation.nullable().default(null),
    transitions: z.array(QaActionTransition).max(MAX_QA_TRANSITIONS_PER_RECORD).default([]),
    staticPreflight: QaStaticPreflightSummary.nullable().default(null),
    manualVerification: QaManualVerificationItem.nullable().default(null),
    storeDecision: QaStoreDecisionRecord.nullable().default(null),
    artifacts: z.array(QaArtifactRef).max(MAX_QA_ARTIFACTS_PER_RECORD).default([]),
    unverifiedScopeNote: safeTrimmedText(400).nullable().default(null),
  })
  .strict();
export type QaEvidenceSubmitRequest = z.infer<typeof QaEvidenceSubmitRequest>;

export const QaEvidenceRecord = z
  .object({
    schema: z.literal(QA_EVIDENCE_SCHEMA_VERSION),
    evidenceId: z.string().regex(SAFE_SEGMENT_ID_RE),
    projectId: z.string().regex(SAFE_SEGMENT_ID_RE),
    runId: z.string().regex(SAFE_SEGMENT_ID_RE).nullable(),
    layer: QaEvidenceLayer,
    hostCli: z.enum(["codex", "claude", "manual_external", "agy_standalone_manual"]),
    externalManualHandoff: z.boolean(),
    submittedBy: safeTrimmedText(96),
    submittedAt: SafeIsoUtcTimestamp,
    build: QaBuildIdentity,
    device: QaDeviceContext.nullable(),
    triage: QaTriageCorrelation.nullable(),
    transitions: z.array(QaActionTransition).max(MAX_QA_TRANSITIONS_PER_RECORD),
    staticPreflight: QaStaticPreflightSummary.nullable(),
    manualVerification: QaManualVerificationItem.nullable(),
    storeDecision: QaStoreDecisionRecord.nullable(),
    artifacts: z.array(QaArtifactRef).max(MAX_QA_ARTIFACTS_PER_RECORD),
    unverifiedScopeNote: safeTrimmedText(400).nullable(),
    verdict: QaComputedVerdict,
  })
  .strict();
export type QaEvidenceRecord = z.infer<typeof QaEvidenceRecord>;

export const QaEvidenceListQuery = z
  .object({
    projectId: z.string().regex(SAFE_SEGMENT_ID_RE).optional(),
    runId: z.string().regex(SAFE_SEGMENT_ID_RE).optional(),
    layer: QaEvidenceLayer.optional(),
    currentBuildSha: z.string().regex(GIT_SHA40_RE).optional(),
    currentDeclarationVersion: safeTrimmedText(64).optional(),
  })
  .strict();
export type QaEvidenceListQuery = z.infer<typeof QaEvidenceListQuery>;

export const QaEvidenceListResponse = z
  .object({
    schema: z.literal(QA_EVIDENCE_SCHEMA_VERSION),
    generatedAt: SafeIsoUtcTimestamp,
    records: z.array(QaEvidenceRecord),
    countsByLayer: z
      .object({
        release_build: z.number().int().nonnegative(),
        android_qa_observation: z.number().int().nonnegative(),
        static_preflight: z.number().int().nonnegative(),
        manual_verification: z.number().int().nonnegative(),
        store_decision: z.number().int().nonnegative(),
      })
      .strict(),
  })
  .strict();
export type QaEvidenceListResponse = z.infer<typeof QaEvidenceListResponse>;

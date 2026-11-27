import { z } from "zod";

/** Core cancellation lifecycle stage inferred strictly from `af-board/1` state. */
export const AfCancellationStage = z.enum([
  "not_accepted",
  "accepted_not_promoted",
  "promoted_cleaning",
  "cleanup_done",
  "cancelled_before_start",
  "unknown",
]);
export type AfCancellationStage = z.infer<typeof AfCancellationStage>;

/** Localized display labels for Core cancellation stages. */
export const AF_CANCELLATION_STAGE_LABEL: Readonly<Record<AfCancellationStage, string>> =
  Object.freeze({
    not_accepted: "취소 미접수",
    accepted_not_promoted: "접수·미승격",
    promoted_cleaning: "승격·정리 중",
    cleanup_done: "정리 완료",
    cancelled_before_start: "시작 전 취소",
    unknown: "미확인",
  });

/** Classification distinguishing Core non-reflection, Desk UI lag, normal display, and missing clues. */
export const AfDiagnosisVerdict = z.enum([
  "core_not_reflected",
  "desk_display_delayed",
  "normal_display",
  "insufficient_evidence",
]);
export type AfDiagnosisVerdict = z.infer<typeof AfDiagnosisVerdict>;

/** Localized display labels for diagnosis verdicts. */
export const AF_DIAGNOSIS_VERDICT_LABEL: Readonly<Record<AfDiagnosisVerdict, string>> =
  Object.freeze({
    core_not_reflected: "Core 미반영",
    desk_display_delayed: "Desk 표시 지연",
    normal_display: "정상 표시",
    insufficient_evidence: "근거 부족",
  });

/** Origin of the cancellation action under diagnosis. */
export const AfTriggerSource = z.enum(["ui_button", "terminal"]);
export type AfTriggerSource = z.infer<typeof AfTriggerSource>;

/** Mechanism through which Desk observed the board snapshot update. */
export const AfBoardObservationSource = z.enum(["startup", "watch", "poll", "manual"]);
export type AfBoardObservationSource = z.infer<typeof AfBoardObservationSource>;

/** Default monotonic budget (ms) for Desk UI to reflect an already-projected board state. */
export const DEFAULT_UI_REFLECT_DEADLINE_MS = 2_000;

/** Monotonic per-stage duration breakdown without cross-machine wall-clock arithmetic. */
export const AfDiagnosticTimings = z.object({
  buttonToAfResponseMs: z.number().nonnegative().nullable(),
  afResponseToBoardSnapshotMs: z.number().nonnegative().nullable(),
  watchNotifiedAtObserved: z.boolean(),
  watchToBoardSnapshotMs: z.number().nonnegative().nullable(),
  boardSnapshotToUiRenderMs: z.number().nonnegative().nullable(),
  elapsedSinceBoardSnapshotMs: z.number().nonnegative().nullable(),
  observationSource: AfBoardObservationSource.nullable(),
});
export type AfDiagnosticTimings = z.infer<typeof AfDiagnosticTimings>;

/** Confirmed Desk-only local defect draft queued prior to Core shared intake integration. */
export const AfDiagnosticDraft = z.object({
  schema: z.literal("afdesk-defect-draft/1"),
  id: z.string().min(1),
  fingerprint: z.string().min(1),
  target: z.literal("desk"),
  reasonCode: z.string().min(1),
  projectId: z.string().min(1),
  runId: z.string().nullable(),
  requestId: z.string().nullable(),
  origin: z.string().nullable(),
  coreStage: AfCancellationStage,
  coreCardState: z.string().nullable(),
  uiCardState: z.string().nullable(),
  verdict: AfDiagnosisVerdict,
  uiDeadlineMs: z.number().nonnegative(),
  elapsedSinceBoardMs: z.number().nonnegative(),
  count: z.number().int().positive(),
});
export type AfDiagnosticDraft = z.infer<typeof AfDiagnosticDraft>;

/** Core board snapshot evidence extracted from `af status --board` without reading ledgers directly. */
export const AfCoreComparisonEvidence = z.object({
  found: z.boolean(),
  coreCardState: z.string().nullable(),
  desired: z.string().nullable(),
  intentPending: z.boolean().nullable(),
  cleanupPendingCount: z.number().int().nonnegative().nullable(),
  requestState: z.string().nullable(),
});
export type AfCoreComparisonEvidence = z.infer<typeof AfCoreComparisonEvidence>;

/** Validated non-flag project identifier for diagnostics payloads. */
export const SafeDiagnosticProjectId = z
  .string()
  .trim()
  .min(1)
  .refine((v) => !v.startsWith("-") && !/[\s\0]/.test(v), "Invalid projectId");

/** Request payload to compare fresh `af status --board` against rendered Desk UI state. */
export const AfCompareDiagnosticsRequest = z.object({
  projectId: SafeDiagnosticProjectId,
  runId: z.string().min(1).nullable().optional(),
  requestId: z.string().min(1).nullable().optional(),
  origin: z.string().min(1).nullable().optional(),
  triggerSource: AfTriggerSource.optional(),
  uiCardState: z.string().min(1).nullable(),
  buttonToAfResponseMs: z.number().nonnegative().nullable().optional(),
  afResponseToBoardSnapshotMs: z.number().nonnegative().nullable().optional(),
  boardSnapshotToUiRenderMs: z.number().nonnegative().nullable().optional(),
  uiDeadlineMs: z.number().nonnegative().optional(),
});
export type AfCompareDiagnosticsRequest = z.infer<typeof AfCompareDiagnosticsRequest>;

/** Response returned from a Core-vs-Desk diagnostic comparison. */
export const AfCompareDiagnosticsResponse = z.object({
  enabled: z.boolean(),
  targetKey: z.string().min(1),
  triggerSource: AfTriggerSource,
  stage: AfCancellationStage,
  stageLabel: z.string().min(1),
  verdict: AfDiagnosisVerdict,
  verdictLabel: z.string().min(1),
  reasonCode: z.string().min(1),
  coreCardState: z.string().nullable(),
  uiCardState: z.string().nullable(),
  timings: AfDiagnosticTimings,
  uiDeadlineMs: z.number().nonnegative(),
  deskDraftsCreated: z.number().int().nonnegative(),
  coreDraftsCreated: z.literal(0),
  draft: AfDiagnosticDraft.nullable(),
  coreEvidence: AfCoreComparisonEvidence,
});
export type AfCompareDiagnosticsResponse = z.infer<typeof AfCompareDiagnosticsResponse>;

/** Monotonic render telemetry posted by the Desk UI when card state commits. */
export const AfRecordUiRenderRequest = z.object({
  projectId: SafeDiagnosticProjectId,
  runId: z.string().min(1).nullable().optional(),
  requestId: z.string().min(1).nullable().optional(),
  origin: z.string().min(1).nullable().optional(),
  uiCardState: z.string().min(1),
  buttonToAfResponseMs: z.number().nonnegative().nullable().optional(),
  afResponseToBoardSnapshotMs: z.number().nonnegative().nullable().optional(),
  boardSnapshotToUiRenderMs: z.number().nonnegative(),
});
export type AfRecordUiRenderRequest = z.infer<typeof AfRecordUiRenderRequest>;

/** Recorded per-target monotonic latency trace in Desk memory. */
export const AfDiagnosticTrace = z.object({
  key: z.string().min(1),
  projectId: z.string().min(1),
  runId: z.string().nullable(),
  requestId: z.string().nullable(),
  origin: z.string().nullable(),
  triggerSource: AfTriggerSource,
  afOp: z.string().nullable(),
  afExitCode: z.number().int().nullable(),
  afAccepted: z.boolean(),
  stage: AfCancellationStage,
  verdict: AfDiagnosisVerdict,
  reasonCode: z.string().min(1),
  uiCardState: z.string().nullable(),
  timings: AfDiagnosticTimings,
  updatedMonoMs: z.number().nonnegative(),
});
export type AfDiagnosticTrace = z.infer<typeof AfDiagnosticTrace>;

/** Full diagnostics state returned by `/api/af/diagnostics`. */
export const AfDiagnosticsStateResponse = z.object({
  enabled: z.boolean(),
  defaultUiDeadlineMs: z.number().nonnegative(),
  traces: z.array(AfDiagnosticTrace),
  drafts: z.array(AfDiagnosticDraft),
  summary: z.object({
    deskDrafts: z.number().int().nonnegative(),
    coreDrafts: z.literal(0),
  }),
});
export type AfDiagnosticsStateResponse = z.infer<typeof AfDiagnosticsStateResponse>;

/** Request/response body to enable or disable Desk diagnostics observation. */
export const AfDiagnosticsToggle = z.object({
  enabled: z.boolean(),
});
export type AfDiagnosticsToggle = z.infer<typeof AfDiagnosticsToggle>;

/** Structured pre-genesis start refusal codes surfaced by `af start` (`CONTRACTS.md` §3.4, §11, §25.4). */
export const AfStartRefusalCode = z.enum([
  "composition_invalid",
  "kit_too_old",
  "kit_upgrade_blocked",
]);
export type AfStartRefusalCode = z.infer<typeof AfStartRefusalCode>;

/** Structured refusal metadata passed through from `af start` without failing sessions. */
export const AfStartRefusalDiagnostic = z.object({
  code: AfStartRefusalCode,
  exitCode: z.union([z.literal(2), z.literal(78)]),
  hint: z.string().min(1),
  errors: z.array(z.unknown()).optional(),
});
export type AfStartRefusalDiagnostic = z.infer<typeof AfStartRefusalDiagnostic>;

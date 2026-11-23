import { randomUUID } from "node:crypto";
import {
  AF_CANCELLATION_STAGE_LABEL,
  AF_DIAGNOSIS_VERDICT_LABEL,
  type AfCancellationStage,
  type AfCompareDiagnosticsResponse,
  type AfCoreComparisonEvidence,
  type AfDiagnosisVerdict,
  type AfDiagnosticDraft,
  type AfDiagnosticTimings,
  type AfTriggerSource,
} from "@codeden/contracts";
import { asProjectBoardMap, type DiagnosticTargetRef } from "./diagnostics-classify";
import type { AfBoardProjectBoard } from "./projection-db";
import type { AfInvokeFn } from "./routes-table";

export function emptyTimings(): AfDiagnosticTimings {
  return {
    buttonToAfResponseMs: null,
    afResponseToBoardSnapshotMs: null,
    watchNotifiedAtObserved: false,
    watchToBoardSnapshotMs: null,
    boardSnapshotToUiRenderMs: null,
    elapsedSinceBoardSnapshotMs: null,
    observationSource: null,
  };
}

export function isAbortState(state: string | null): boolean {
  return state === "ABORTING" || state === "CANCELLED";
}

export function normalizeState(value: string | null | undefined): string | null {
  const trimmed = value?.trim();
  return trimmed ? trimmed.toUpperCase() : null;
}

export function createDefectDraft(params: {
  reasonCode: string;
  target: DiagnosticTargetRef;
  coreStage: AfCancellationStage;
  coreCardState: string | null;
  uiCardState: string | null;
  verdict: AfDiagnosisVerdict;
  uiDeadlineMs: number;
  elapsedSinceBoardMs: number;
}): AfDiagnosticDraft {
  const targetId =
    params.target.runId ?? params.target.requestId ?? params.target.origin ?? "unknown";
  const fingerprint = [
    "afdesk-defect-draft/1",
    "desk",
    params.reasonCode,
    params.target.projectId,
    targetId,
  ].join(":");
  return {
    schema: "afdesk-defect-draft/1",
    id: `draft-${randomUUID().slice(0, 8)}`,
    fingerprint,
    target: "desk",
    reasonCode: params.reasonCode,
    projectId: params.target.projectId,
    runId: params.target.runId ?? null,
    requestId: params.target.requestId ?? null,
    origin: params.target.origin ?? null,
    coreStage: params.coreStage,
    coreCardState: params.coreCardState,
    uiCardState: params.uiCardState,
    verdict: params.verdict,
    uiDeadlineMs: params.uiDeadlineMs,
    elapsedSinceBoardMs: params.elapsedSinceBoardMs,
    count: 1,
  };
}

export function evaluateCancellationVerdict(params: {
  boardReadable: boolean;
  stage: AfCancellationStage;
  evidence: AfCoreComparisonEvidence;
  uiCardState: string | null;
  triggerSource: AfTriggerSource;
  afOp: string | null;
  afAccepted: boolean;
  afExitCode: number | null;
  boardSnapshotToUiRenderMs: number | null;
  elapsedSinceBoardMs: number;
  uiDeadlineMs: number;
}): { verdict: AfDiagnosisVerdict; reasonCode: string; emitDeskDraft: boolean } {
  if (!params.boardReadable) {
    return {
      verdict: "insufficient_evidence",
      reasonCode: "board_snapshot_unavailable",
      emitDeskDraft: false,
    };
  }
  if (!params.evidence.found) {
    return {
      verdict: "insufficient_evidence",
      reasonCode: "target_not_found_on_board",
      emitDeskDraft: false,
    };
  }
  if (params.stage === "not_accepted") {
    const isAbortOp = params.afOp === "abort" || params.afOp === "abort-run";
    const cancelExpected =
      isAbortOp ||
      isAbortState(params.uiCardState) ||
      (params.triggerSource === "ui_button" && params.afOp !== "start");
    if (!cancelExpected) {
      return {
        verdict: "insufficient_evidence",
        reasonCode: "no_cancel_signal",
        emitDeskDraft: false,
      };
    }
    if (isAbortOp && !params.afAccepted && params.afExitCode !== null) {
      return {
        verdict: "core_not_reflected",
        reasonCode: "af_cancel_rejected",
        emitDeskDraft: false,
      };
    }
    return {
      verdict: "core_not_reflected",
      reasonCode: "core_cancel_not_accepted",
      emitDeskDraft: false,
    };
  }
  if (!params.uiCardState) {
    return {
      verdict: "insufficient_evidence",
      reasonCode: "ui_state_missing",
      emitDeskDraft: false,
    };
  }

  if (params.stage === "accepted_not_promoted" || params.stage === "promoted_cleaning") {
    if (isAbortState(params.uiCardState)) {
      if (
        params.boardSnapshotToUiRenderMs !== null &&
        params.boardSnapshotToUiRenderMs > params.uiDeadlineMs
      ) {
        return {
          verdict: "desk_display_delayed",
          reasonCode: "ui_render_exceeded_deadline",
          emitDeskDraft: true,
        };
      }
      return {
        verdict: "normal_display",
        reasonCode: "matched_aborting_display",
        emitDeskDraft: false,
      };
    }
    if (params.elapsedSinceBoardMs > params.uiDeadlineMs) {
      return {
        verdict: "desk_display_delayed",
        reasonCode: "ui_stale_while_aborting",
        emitDeskDraft: true,
      };
    }
    return {
      verdict: "insufficient_evidence",
      reasonCode: "within_ui_reflect_deadline",
      emitDeskDraft: false,
    };
  }

  if (params.uiCardState === "CANCELLED") {
    if (
      params.boardSnapshotToUiRenderMs !== null &&
      params.boardSnapshotToUiRenderMs > params.uiDeadlineMs
    ) {
      return {
        verdict: "desk_display_delayed",
        reasonCode: "ui_render_exceeded_deadline",
        emitDeskDraft: true,
      };
    }
    return {
      verdict: "normal_display",
      reasonCode: "matched_cancelled_display",
      emitDeskDraft: false,
    };
  }

  if (params.elapsedSinceBoardMs > params.uiDeadlineMs) {
    return {
      verdict: "desk_display_delayed",
      reasonCode: "board_cancelled_ui_stale",
      emitDeskDraft: true,
    };
  }
  return {
    verdict: "insufficient_evidence",
    reasonCode: "within_ui_reflect_deadline",
    emitDeskDraft: false,
  };
}

export async function loadFreshProjectBoard(
  projectId: string,
  invoke: AfInvokeFn,
  cwd: string,
  singleProject: boolean,
): Promise<AfBoardProjectBoard | undefined> {
  const argv = singleProject ? ["status", "--board"] : ["status", "--all", "--board"];
  const res = await invoke({ argv, cwd, kind: "read", human: false });
  if (res.timedOut || res.code !== 0) return undefined;
  try {
    const parsed = JSON.parse(res.stdout.trim()) as unknown;
    return asProjectBoardMap(parsed, projectId).get(projectId);
  } catch {
    return undefined;
  }
}

export function buildDisabledComparison(
  targetKey: string,
  triggerSource: AfTriggerSource,
  normalizedUiState: string | null,
  uiDeadlineMs: number,
): AfCompareDiagnosticsResponse {
  return {
    enabled: false,
    targetKey,
    triggerSource,
    stage: "unknown",
    stageLabel: AF_CANCELLATION_STAGE_LABEL.unknown,
    verdict: "insufficient_evidence",
    verdictLabel: AF_DIAGNOSIS_VERDICT_LABEL.insufficient_evidence,
    reasonCode: "diagnostics_disabled",
    coreCardState: null,
    uiCardState: normalizedUiState,
    timings: emptyTimings(),
    uiDeadlineMs,
    deskDraftsCreated: 0,
    coreDraftsCreated: 0,
    draft: null,
    coreEvidence: {
      found: false,
      coreCardState: null,
      desired: null,
      intentPending: null,
      cleanupPendingCount: null,
      requestState: null,
    },
  };
}

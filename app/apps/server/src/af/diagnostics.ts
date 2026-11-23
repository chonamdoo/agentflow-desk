import {
  AF_CANCELLATION_STAGE_LABEL,
  AF_DIAGNOSIS_VERDICT_LABEL,
  type AfBoardObservationSource,
  type AfCompareDiagnosticsRequest,
  type AfCompareDiagnosticsResponse,
  type AfDiagnosticDraft,
  type AfDiagnosticsStateResponse,
  type AfDiagnosticTimings,
  type AfDiagnosticTrace,
  type AfRecordUiRenderRequest,
  type AfTriggerSource,
  DEFAULT_UI_REFLECT_DEADLINE_MS,
} from "@codeden/contracts";
import {
  type DiagnosticDraftSink,
  MemoryDiagnosticDraftStore,
} from "../services/diagnostics/draft-store";
import {
  type ClassifiedCoreBoardState,
  classifyCancellationStage,
  type DiagnosticTargetRef,
  diagnosticTargetKey,
} from "./diagnostics-classify";
import { DiagnosticTraceStore, mergeTraceTarget } from "./diagnostics-traces";
import {
  buildDisabledComparison,
  createDefectDraft,
  evaluateCancellationVerdict,
  loadFreshProjectBoard,
  normalizeState,
} from "./diagnostics-verdict";
import type { AfBoardAllSnapshot } from "./projection-db";
import type { ProjectorSnapshotMeta } from "./projector";
import type { AfInvokeFn } from "./routes-table";

export {
  type ClassifiedCoreBoardState,
  classifyCancellationStage,
  type DiagnosticTargetRef,
  diagnosticTargetKey,
};

export interface AfDiagnosticsOptions {
  enabled?: boolean;
  monoNow?: () => number;
  uiDeadlineMs?: number;
  draftSink?: DiagnosticDraftSink;
  maxTraces?: number;
}

export class AfDiagnosticsTracker {
  private enabled: boolean;
  private readonly monoNow: () => number;
  private readonly defaultUiDeadlineMs: number;
  private readonly draftSink: DiagnosticDraftSink;
  private readonly store: DiagnosticTraceStore;

  constructor(options: AfDiagnosticsOptions = {}) {
    this.enabled = options.enabled ?? true;
    this.monoNow = options.monoNow ?? (() => performance.now());
    this.defaultUiDeadlineMs = options.uiDeadlineMs ?? DEFAULT_UI_REFLECT_DEADLINE_MS;
    this.draftSink = options.draftSink ?? new MemoryDiagnosticDraftStore();
    this.store = new DiagnosticTraceStore(this.monoNow, options.maxTraces ?? 200);
  }

  isEnabled(): boolean {
    return this.enabled;
  }

  setEnabled(enabled: boolean): void {
    this.enabled = enabled;
  }

  recordButtonPress(
    target: DiagnosticTargetRef,
    op: string,
  ): { key: string; buttonPressedMono: number } | null {
    if (!this.enabled) return null;
    const now = this.monoNow();
    const trace = this.store.find(target) ?? this.store.getOrCreate(target, "ui_button");
    mergeTraceTarget(trace, target);
    trace.triggerSource = "ui_button";
    trace.afOp = op;
    trace.buttonPressedMono = now;
    trace.afResponseMono = null;
    trace.buttonToAfResponseMs = null;
    trace.afResponseToBoardSnapshotMs = null;
    trace.boardObservedMono = null;
    trace.stageObservedMono = null;
    trace.watchNotifiedMono = null;
    trace.watchNotifiedAtObserved = false;
    trace.watchToBoardSnapshotMs = null;
    trace.boardSnapshotToUiRenderMs = null;
    trace.updatedMonoMs = now;
    return { key: trace.key, buttonPressedMono: now };
  }

  recordAfCommandResult(
    target: DiagnosticTargetRef,
    result: { op: string; code: number; timedOut: boolean; buttonPressedMono?: number | null },
  ): void {
    if (!this.enabled) return;
    const now = this.monoNow();
    const trace = this.store.find(target) ?? this.store.getOrCreate(target, "ui_button");
    mergeTraceTarget(trace, target);
    trace.afOp = result.op;
    trace.afExitCode = result.code;
    trace.afAccepted = !result.timedOut && (result.code === 0 || result.code === 4);
    trace.afResponseMono = now;
    const startMono = result.buttonPressedMono ?? trace.buttonPressedMono;
    if (startMono !== null) {
      trace.triggerSource = "ui_button";
      trace.buttonToAfResponseMs = Math.max(0, now - startMono);
    }
    trace.updatedMonoMs = now;
  }

  onProjectorSnapshot(snapshot: AfBoardAllSnapshot, meta: ProjectorSnapshotMeta): void {
    if (!this.enabled) return;
    const obsSource: AfBoardObservationSource = meta.source;
    for (const proj of snapshot.projects) {
      for (const runRow of proj.board.runs ?? []) {
        const ref: DiagnosticTargetRef = {
          projectId: proj.id,
          runId: runRow.run,
          requestId: runRow.request_id,
          origin: runRow.origin,
        };
        const isCancelState =
          runRow.intent_pending ||
          runRow.desired === "aborted" ||
          runRow.card_state === "ABORTING" ||
          runRow.card_state === "CANCELLED";
        const isActiveStartup =
          meta.source === "startup" && (runRow.intent_pending || runRow.card_state === "ABORTING");
        const existing = this.store.find(ref);
        if (!existing && (meta.source === "startup" ? !isActiveStartup : !isCancelState)) {
          continue;
        }
        const trace = existing ?? this.store.getOrCreate(ref, "terminal");
        mergeTraceTarget(trace, ref);
        const prevStage = trace.stage;
        const { stage } = classifyCancellationStage(proj.board, ref);
        trace.stage = stage;
        this.store.applySnapshotTiming(trace, prevStage, stage, meta, obsSource, isCancelState);
      }
      for (const reqRow of proj.board.requests ?? []) {
        const ref: DiagnosticTargetRef = {
          projectId: proj.id,
          runId: reqRow.run,
          requestId: reqRow.request_id,
          origin: reqRow.origin,
        };
        const isCancelled = reqRow.state === "cancelled";
        const existing = this.store.find(ref);
        if (!existing && (meta.source === "startup" || !isCancelled)) continue;
        const trace = existing ?? this.store.getOrCreate(ref, "terminal");
        mergeTraceTarget(trace, ref);
        const prevStage = trace.stage;
        const { stage } = classifyCancellationStage(proj.board, ref);
        trace.stage = stage;
        this.store.applySnapshotTiming(trace, prevStage, stage, meta, obsSource, isCancelled);
      }
    }
  }

  recordUiRender(input: AfRecordUiRenderRequest): AfDiagnosticTrace | null {
    if (!this.enabled) return null;
    const now = this.monoNow();
    const target: DiagnosticTargetRef = {
      projectId: input.projectId,
      runId: input.runId,
      requestId: input.requestId,
      origin: input.origin,
    };
    const trace = this.store.find(target) ?? this.store.getOrCreate(target, "ui_button");
    mergeTraceTarget(trace, target);
    trace.uiCardState = normalizeState(input.uiCardState);
    if (input.buttonToAfResponseMs !== undefined && input.buttonToAfResponseMs !== null) {
      trace.buttonToAfResponseMs = input.buttonToAfResponseMs;
      trace.triggerSource = "ui_button";
    }
    if (
      input.afResponseToBoardSnapshotMs !== undefined &&
      input.afResponseToBoardSnapshotMs !== null
    ) {
      trace.afResponseToBoardSnapshotMs = input.afResponseToBoardSnapshotMs;
    }
    trace.boardSnapshotToUiRenderMs = input.boardSnapshotToUiRenderMs;
    trace.updatedMonoMs = now;
    return this.store.serialize(trace);
  }

  async compareWithFreshBoard(
    input: AfCompareDiagnosticsRequest,
    invoke: AfInvokeFn,
    cwd: string,
    singleProject = false,
  ): Promise<AfCompareDiagnosticsResponse> {
    const target: DiagnosticTargetRef = {
      projectId: input.projectId,
      runId: input.runId,
      requestId: input.requestId,
      origin: input.origin,
    };
    const uiDeadlineMs = input.uiDeadlineMs ?? this.defaultUiDeadlineMs;
    const triggerSource: AfTriggerSource =
      input.triggerSource ?? this.store.find(target)?.triggerSource ?? "terminal";
    const normalizedUiState = normalizeState(input.uiCardState);
    if (!this.enabled) {
      return buildDisabledComparison(
        diagnosticTargetKey(target),
        triggerSource,
        normalizedUiState,
        uiDeadlineMs,
      );
    }

    const projectBoard = await loadFreshProjectBoard(input.projectId, invoke, cwd, singleProject);
    const compareMono = this.monoNow();
    const classified = classifyCancellationStage(projectBoard, target);
    const enrichedTarget: DiagnosticTargetRef = {
      projectId: input.projectId,
      runId: target.runId ?? classified.matchedRunId ?? null,
      requestId: target.requestId ?? classified.matchedRequestId ?? null,
      origin: target.origin ?? classified.matchedOrigin ?? null,
    };

    const trace =
      this.store.find(enrichedTarget) ?? this.store.getOrCreate(enrichedTarget, triggerSource);
    mergeTraceTarget(trace, enrichedTarget);
    trace.triggerSource = input.triggerSource ?? trace.triggerSource;
    if (normalizedUiState !== null) trace.uiCardState = normalizedUiState;
    if (input.buttonToAfResponseMs !== undefined) {
      trace.buttonToAfResponseMs = input.buttonToAfResponseMs;
    }
    if (input.afResponseToBoardSnapshotMs !== undefined) {
      trace.afResponseToBoardSnapshotMs = input.afResponseToBoardSnapshotMs;
    }
    if (input.boardSnapshotToUiRenderMs !== undefined) {
      trace.boardSnapshotToUiRenderMs = input.boardSnapshotToUiRenderMs;
    }

    const prevStage = trace.stage;
    const { stage, evidence } = classified;
    if (evidence.found && stage !== "not_accepted") {
      if (trace.boardObservedMono === null) {
        trace.boardObservedMono = compareMono;
        trace.observationSource = trace.observationSource ?? "manual";
        trace.watchNotifiedAtObserved = false;
        trace.watchToBoardSnapshotMs = null;
      }
      if (trace.stageObservedMono === null || prevStage !== stage) {
        trace.stageObservedMono = compareMono;
        this.store.applyObservationAttribution(
          trace,
          { boardObservedAtMono: compareMono, source: "manual", watchNotifiedAtMono: null },
          "manual",
        );
      }
    }

    const sinceMono = trace.stageObservedMono ?? trace.boardObservedMono;
    const elapsedSinceBoardMs = sinceMono !== null ? Math.max(0, compareMono - sinceMono) : 0;
    const timings: AfDiagnosticTimings = {
      buttonToAfResponseMs: trace.buttonToAfResponseMs,
      afResponseToBoardSnapshotMs: trace.afResponseToBoardSnapshotMs,
      watchNotifiedAtObserved: trace.watchNotifiedAtObserved,
      watchToBoardSnapshotMs: trace.watchToBoardSnapshotMs,
      boardSnapshotToUiRenderMs: trace.boardSnapshotToUiRenderMs,
      elapsedSinceBoardSnapshotMs: sinceMono !== null ? elapsedSinceBoardMs : null,
      observationSource: trace.observationSource,
    };

    const evaluation = evaluateCancellationVerdict({
      boardReadable: projectBoard !== undefined,
      stage,
      evidence,
      uiCardState: normalizedUiState ?? trace.uiCardState,
      triggerSource: trace.triggerSource,
      afOp: trace.afOp,
      afAccepted: trace.afAccepted,
      afExitCode: trace.afExitCode,
      boardSnapshotToUiRenderMs: trace.boardSnapshotToUiRenderMs,
      elapsedSinceBoardMs,
      uiDeadlineMs,
    });

    trace.stage = stage;
    trace.verdict = evaluation.verdict;
    trace.reasonCode = evaluation.reasonCode;
    trace.updatedMonoMs = compareMono;

    let draft: AfDiagnosticDraft | null = null;
    let deskDraftsCreated = 0;
    if (evaluation.emitDeskDraft) {
      const stored = this.draftSink.record(
        createDefectDraft({
          reasonCode: evaluation.reasonCode,
          target: enrichedTarget,
          coreStage: stage,
          coreCardState: evidence.coreCardState,
          uiCardState: normalizedUiState ?? trace.uiCardState,
          verdict: evaluation.verdict,
          uiDeadlineMs,
          elapsedSinceBoardMs,
        }),
      );
      draft = stored.draft;
      deskDraftsCreated = stored.created ? 1 : 0;
    }

    return {
      enabled: true,
      targetKey: trace.key,
      triggerSource: trace.triggerSource,
      stage,
      stageLabel: AF_CANCELLATION_STAGE_LABEL[stage],
      verdict: evaluation.verdict,
      verdictLabel: AF_DIAGNOSIS_VERDICT_LABEL[evaluation.verdict],
      reasonCode: evaluation.reasonCode,
      coreCardState: evidence.coreCardState,
      uiCardState: normalizedUiState ?? trace.uiCardState,
      timings,
      uiDeadlineMs,
      deskDraftsCreated,
      coreDraftsCreated: 0,
      draft,
      coreEvidence: evidence,
    };
  }

  getState(): AfDiagnosticsStateResponse {
    const drafts = this.draftSink.list();
    return {
      enabled: this.enabled,
      defaultUiDeadlineMs: this.defaultUiDeadlineMs,
      traces: this.store.listSerialized(),
      drafts,
      summary: {
        deskDrafts: drafts.length,
        coreDrafts: 0,
      },
    };
  }
}

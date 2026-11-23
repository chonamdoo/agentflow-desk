import type {
  AfBoardObservationSource,
  AfCancellationStage,
  AfDiagnosisVerdict,
  AfDiagnosticTrace,
  AfTriggerSource,
} from "@codeden/contracts";
import { type DiagnosticTargetRef, diagnosticTargetKey } from "./diagnostics-classify";
import type { ProjectorSnapshotMeta } from "./projector";

export interface InternalDiagnosticTrace {
  key: string;
  projectId: string;
  runId: string | null;
  requestId: string | null;
  origin: string | null;
  triggerSource: AfTriggerSource;
  afOp: string | null;
  afExitCode: number | null;
  afAccepted: boolean;
  buttonPressedMono: number | null;
  afResponseMono: number | null;
  buttonToAfResponseMs: number | null;
  watchNotifiedMono: number | null;
  watchNotifiedAtObserved: boolean;
  boardObservedMono: number | null;
  stageObservedMono: number | null;
  afResponseToBoardSnapshotMs: number | null;
  watchToBoardSnapshotMs: number | null;
  boardSnapshotToUiRenderMs: number | null;
  observationSource: AfBoardObservationSource | null;
  uiCardState: string | null;
  stage: AfCancellationStage;
  verdict: AfDiagnosisVerdict;
  reasonCode: string;
  updatedMonoMs: number;
}

export function mergeTraceTarget(
  trace: InternalDiagnosticTrace,
  target: DiagnosticTargetRef,
): void {
  if (target.runId && !trace.runId) trace.runId = target.runId;
  if (target.requestId && !trace.requestId) trace.requestId = target.requestId;
  if (target.origin && !trace.origin) trace.origin = target.origin;
}

export class DiagnosticTraceStore {
  private readonly traces = new Map<string, InternalDiagnosticTrace>();

  constructor(
    private readonly monoNow: () => number,
    private readonly maxTraces: number,
  ) {}

  find(target: DiagnosticTargetRef): InternalDiagnosticTrace | undefined {
    const direct = this.traces.get(diagnosticTargetKey(target));
    if (direct) {
      const conflictsRun = target.runId && direct.runId && direct.runId !== target.runId;
      const conflictsReq =
        target.requestId && direct.requestId && direct.requestId !== target.requestId;
      const conflictsOrigin = target.origin && direct.origin && direct.origin !== target.origin;
      if (!conflictsRun && !conflictsReq && !conflictsOrigin) {
        return direct;
      }
    }
    const list = Array.from(this.traces.values());
    for (let i = list.length - 1; i >= 0; i -= 1) {
      const trace = list[i];
      if (!trace || trace.projectId !== target.projectId) continue;
      if (target.runId && trace.runId && trace.runId !== target.runId) continue;
      if (target.requestId && trace.requestId && trace.requestId !== target.requestId) continue;
      if (target.origin && trace.origin && trace.origin !== target.origin) continue;
      if (target.runId && trace.runId === target.runId) return trace;
      if (target.requestId && trace.requestId === target.requestId) return trace;
      if (target.origin && trace.origin === target.origin) return trace;
    }
    return undefined;
  }

  getOrCreate(
    target: DiagnosticTargetRef,
    triggerSource?: AfTriggerSource,
  ): InternalDiagnosticTrace {
    const key = diagnosticTargetKey(target);
    const existing = this.traces.get(key);
    if (existing) {
      mergeTraceTarget(existing, target);
      return existing;
    }
    const created: InternalDiagnosticTrace = {
      key,
      projectId: target.projectId,
      runId: target.runId ?? null,
      requestId: target.requestId ?? null,
      origin: target.origin ?? null,
      triggerSource: triggerSource ?? "terminal",
      afOp: null,
      afExitCode: null,
      afAccepted: false,
      buttonPressedMono: null,
      afResponseMono: null,
      buttonToAfResponseMs: null,
      watchNotifiedMono: null,
      watchNotifiedAtObserved: false,
      boardObservedMono: null,
      stageObservedMono: null,
      afResponseToBoardSnapshotMs: null,
      watchToBoardSnapshotMs: null,
      boardSnapshotToUiRenderMs: null,
      observationSource: null,
      uiCardState: null,
      stage: "unknown",
      verdict: "insufficient_evidence",
      reasonCode: "unverified",
      updatedMonoMs: this.monoNow(),
    };
    this.traces.set(key, created);
    while (this.traces.size > this.maxTraces) {
      const oldest = this.traces.keys().next().value;
      if (oldest !== undefined) this.traces.delete(oldest);
    }
    return created;
  }

  applyObservationAttribution(
    trace: InternalDiagnosticTrace,
    meta: ProjectorSnapshotMeta,
    obsSource: AfBoardObservationSource,
  ): void {
    trace.observationSource = obsSource;
    if (obsSource === "watch" && meta.watchNotifiedAtMono !== null) {
      trace.watchNotifiedMono = meta.watchNotifiedAtMono;
      trace.watchNotifiedAtObserved = true;
      trace.watchToBoardSnapshotMs = Math.max(
        0,
        meta.boardObservedAtMono - meta.watchNotifiedAtMono,
      );
      return;
    }
    trace.watchNotifiedMono = null;
    trace.watchNotifiedAtObserved = false;
    trace.watchToBoardSnapshotMs = null;
  }

  applySnapshotTiming(
    trace: InternalDiagnosticTrace,
    prevStage: AfCancellationStage,
    stage: AfCancellationStage,
    meta: ProjectorSnapshotMeta,
    obsSource: AfBoardObservationSource,
    hasCancelSignal: boolean,
  ): void {
    if (!hasCancelSignal) return;
    if (trace.stageObservedMono === null || prevStage !== stage) {
      trace.stageObservedMono = meta.boardObservedAtMono;
      this.applyObservationAttribution(trace, meta, obsSource);
    }
    if (trace.boardObservedMono === null) {
      trace.boardObservedMono = meta.boardObservedAtMono;
      if (trace.triggerSource === "ui_button" && trace.afResponseMono !== null) {
        trace.afResponseToBoardSnapshotMs = Math.max(
          0,
          meta.boardObservedAtMono - trace.afResponseMono,
        );
      }
    }
    trace.updatedMonoMs = meta.boardObservedAtMono;
  }

  serialize(trace: InternalDiagnosticTrace): AfDiagnosticTrace {
    const baseMono = trace.stageObservedMono ?? trace.boardObservedMono;
    return {
      key: trace.key,
      projectId: trace.projectId,
      runId: trace.runId,
      requestId: trace.requestId,
      origin: trace.origin,
      triggerSource: trace.triggerSource,
      afOp: trace.afOp,
      afExitCode: trace.afExitCode,
      afAccepted: trace.afAccepted,
      stage: trace.stage,
      verdict: trace.verdict,
      reasonCode: trace.reasonCode,
      uiCardState: trace.uiCardState,
      timings: {
        buttonToAfResponseMs: trace.buttonToAfResponseMs,
        afResponseToBoardSnapshotMs: trace.afResponseToBoardSnapshotMs,
        watchNotifiedAtObserved: trace.watchNotifiedAtObserved,
        watchToBoardSnapshotMs: trace.watchToBoardSnapshotMs,
        boardSnapshotToUiRenderMs: trace.boardSnapshotToUiRenderMs,
        elapsedSinceBoardSnapshotMs:
          baseMono !== null ? Math.max(0, this.monoNow() - baseMono) : null,
        observationSource: trace.observationSource,
      },
      updatedMonoMs: trace.updatedMonoMs,
    };
  }

  listSerialized(): AfDiagnosticTrace[] {
    return Array.from(this.traces.values(), (t) => this.serialize(t));
  }
}

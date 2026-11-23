import type { AfCancellationStage, AfCoreComparisonEvidence } from "@codeden/contracts";
import type {
  AfBoardCardRow,
  AfBoardProjectBoard,
  AfBoardRequestRow,
  AfBoardRunRow,
} from "./projection-db";

export interface DiagnosticTargetRef {
  projectId: string;
  runId?: string | null;
  requestId?: string | null;
  origin?: string | null;
}

export interface ClassifiedCoreBoardState {
  stage: AfCancellationStage;
  evidence: AfCoreComparisonEvidence;
  matchedRunId?: string | null;
  matchedRequestId?: string | null;
  matchedOrigin?: string | null;
}

export function diagnosticTargetKey(target: DiagnosticTargetRef): string {
  if (target.runId) return `${target.projectId}:run:${target.runId}`;
  if (target.requestId) return `${target.projectId}:req:${target.requestId}`;
  if (target.origin) return `${target.projectId}:origin:${target.origin}`;
  return `${target.projectId}:unknown`;
}

export function asProjectBoardMap(
  raw: unknown,
  fallbackProjectId: string,
): Map<string, AfBoardProjectBoard> {
  const boards = new Map<string, AfBoardProjectBoard>();
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return boards;
  const obj = raw as Record<string, unknown>;
  if (obj.schema !== "af-board/1") return boards;
  if (Array.isArray(obj.projects)) {
    for (const entry of obj.projects) {
      if (!entry || typeof entry !== "object") continue;
      const item = entry as { id?: unknown; board?: unknown };
      if (typeof item.id === "string" && item.board && typeof item.board === "object") {
        boards.set(item.id, item.board as AfBoardProjectBoard);
      }
    }
    return boards;
  }
  const projObj = obj.project as { id?: unknown } | undefined;
  const projectId = typeof projObj?.id === "string" ? projObj.id : fallbackProjectId;
  if (Array.isArray(obj.runs) || Array.isArray(obj.cards) || Array.isArray(obj.requests)) {
    boards.set(projectId, obj as unknown as AfBoardProjectBoard);
  }
  return boards;
}

export function findMatchedEntities(
  board: AfBoardProjectBoard,
  target: DiagnosticTargetRef,
): {
  runRow: AfBoardRunRow | undefined;
  reqRow: AfBoardRequestRow | undefined;
  cardRow: AfBoardCardRow | undefined;
} {
  const runs = Array.isArray(board.runs) ? board.runs : [];
  const requests = Array.isArray(board.requests) ? board.requests : [];
  const cards = Array.isArray(board.cards) ? board.cards : [];

  const cardByAny = cards.find(
    (c) =>
      (target.runId && c.run === target.runId) ||
      (target.requestId && c.request_id === target.requestId) ||
      (target.origin && c.origin === target.origin),
  );
  const effectiveRunId = target.runId ?? cardByAny?.run ?? null;
  const effectiveRequestId = target.requestId ?? cardByAny?.request_id ?? null;
  const effectiveOrigin = target.origin ?? cardByAny?.origin ?? null;

  const runRow = runs.find(
    (r) =>
      (effectiveRunId && r.run === effectiveRunId) ||
      (effectiveRequestId && r.request_id === effectiveRequestId) ||
      (effectiveOrigin && r.origin === effectiveOrigin),
  );
  const reqRow = requests.find(
    (req) =>
      (effectiveRequestId && req.request_id === effectiveRequestId) ||
      (effectiveRunId && req.run === effectiveRunId) ||
      (runRow?.request_id && req.request_id === runRow.request_id) ||
      (effectiveOrigin && req.origin === effectiveOrigin),
  );
  const cardRow =
    cardByAny ??
    cards.find(
      (c) =>
        (runRow?.run && c.run === runRow.run) ||
        (reqRow?.request_id && c.request_id === reqRow.request_id) ||
        (runRow?.origin && c.origin === runRow.origin),
    );

  return { runRow, reqRow, cardRow };
}

function unknownClassification(): ClassifiedCoreBoardState {
  return {
    stage: "unknown",
    evidence: {
      found: false,
      coreCardState: null,
      desired: null,
      intentPending: null,
      cleanupPendingCount: null,
      requestState: null,
    },
  };
}

export function classifyCancellationStage(
  board: AfBoardProjectBoard | undefined,
  target: DiagnosticTargetRef,
): ClassifiedCoreBoardState {
  if (!board) return unknownClassification();
  const { runRow, reqRow, cardRow } = findMatchedEntities(board, target);
  if (!runRow && !reqRow && !cardRow) return unknownClassification();

  const matchedRunId = runRow?.run ?? reqRow?.run ?? cardRow?.run ?? null;
  const matchedRequestId = runRow?.request_id ?? reqRow?.request_id ?? cardRow?.request_id ?? null;
  const matchedOrigin = runRow?.origin ?? reqRow?.origin ?? cardRow?.origin ?? null;
  const pendingCount = runRow
    ? Array.isArray(runRow.cleanup?.pending)
      ? runRow.cleanup.pending.length
      : 0
    : reqRow && Array.isArray(reqRow.cleanup?.pending)
      ? reqRow.cleanup.pending.length
      : 0;

  if (!runRow && reqRow?.state === "cancelled") {
    return {
      stage: "cancelled_before_start",
      matchedRunId,
      matchedRequestId,
      matchedOrigin,
      evidence: {
        found: true,
        coreCardState: cardRow?.card_state ?? "CANCELLED",
        desired: null,
        intentPending: null,
        cleanupPendingCount: pendingCount,
        requestState: reqRow.state,
      },
    };
  }

  if (!runRow && !reqRow && cardRow && !cardRow.run && cardRow.card_state === "CANCELLED") {
    return {
      stage: "cancelled_before_start",
      matchedRunId,
      matchedRequestId,
      matchedOrigin,
      evidence: {
        found: true,
        coreCardState: "CANCELLED",
        desired: null,
        intentPending: null,
        cleanupPendingCount: 0,
        requestState: null,
      },
    };
  }

  if (runRow) {
    const coreCardState = runRow.card_state || cardRow?.card_state || null;
    let stage: AfCancellationStage;
    if (runRow.intent_pending === true) {
      stage = "accepted_not_promoted";
    } else if (runRow.desired === "aborted") {
      stage =
        pendingCount > 0 || runRow.card_state === "ABORTING" ? "promoted_cleaning" : "cleanup_done";
    } else if (runRow.card_state === "CANCELLED") {
      stage = "cleanup_done";
    } else if (reqRow?.state === "cancelled") {
      stage = "cancelled_before_start";
    } else {
      stage = "not_accepted";
    }
    return {
      stage,
      matchedRunId,
      matchedRequestId,
      matchedOrigin,
      evidence: {
        found: true,
        coreCardState,
        desired: runRow.desired,
        intentPending: runRow.intent_pending,
        cleanupPendingCount: pendingCount,
        requestState: reqRow?.state ?? null,
      },
    };
  }

  return {
    stage: "not_accepted",
    matchedRunId,
    matchedRequestId,
    matchedOrigin,
    evidence: {
      found: true,
      coreCardState: cardRow?.card_state ?? (reqRow?.state === "queued" ? "QUEUED" : null),
      desired: null,
      intentPending: null,
      cleanupPendingCount: pendingCount,
      requestState: reqRow?.state ?? null,
    },
  };
}

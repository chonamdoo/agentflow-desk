import type { Item, ItemOf, Session, StopSubagentStatus } from "@codeden/contracts";
import { ApiRequestError } from "@/lib/api/http";
import type { TranscriptState } from "./reducer";

export type SubagentStopPhase = "stopping" | StopSubagentStatus;

export interface SubagentStopFeedback {
  readonly tone: "info" | "warning" | "error";
  readonly message: string;
  readonly invalidateControl: boolean;
  readonly refreshTranscript: boolean;
}

export function stripSubagentControl<T extends Item>(item: T): T {
  if (item.kind !== "subagent") return item;
  if (item.controllable === undefined && item.controlId === undefined) return item;
  const { controllable: _controllable, controlId: _controlId, ...rest } = item;
  return rest as T;
}

export function sanitizeSubagentItem<T extends Item>(item: T): T {
  if (item.kind !== "subagent") return item;
  if (item.status !== "in_progress") {
    return stripSubagentControl(item);
  }
  return item;
}

export function validateSubagentControlId(
  item: ItemOf<"subagent">,
  sessionId: string,
): string | null {
  if (item.status !== "in_progress") return null;
  if (item.controllable !== true) return null;
  if (typeof item.controlId !== "string") return null;
  const raw = item.controlId;
  const trimmed = raw.trim();
  if (raw.length === 0 || trimmed !== raw) return null;
  if (trimmed === sessionId.trim()) return null;
  return raw;
}

export function hasDuplicateSubagentControlId(
  transcript: TranscriptState | undefined,
  itemId: string,
  controlId: string,
): boolean {
  if (!transcript) return false;
  for (const [id, entry] of Object.entries(transcript.items)) {
    if (id === itemId) continue;
    if (entry.item.kind !== "subagent") continue;
    if (entry.item.status !== "in_progress") continue;
    if (entry.item.controlId === controlId) return true;
  }
  return false;
}

export function resolveControllableSubagentId(params: {
  readonly item: ItemOf<"subagent">;
  readonly sessionId: string;
  readonly transcript: TranscriptState | undefined;
  readonly session: Pick<Session, "archivedAt" | "autonomy"> | undefined;
  readonly archived: boolean;
  readonly connected: boolean;
  readonly viewOnly: boolean;
  readonly stopPhase: SubagentStopPhase | undefined;
}): string | null {
  const { item, sessionId, transcript, session, archived, connected, viewOnly, stopPhase } = params;
  if (!connected || viewOnly || archived) return null;
  if (session?.archivedAt != null || session?.autonomy === "read_only") return null;
  if (stopPhase !== undefined) return null;
  const controlId = validateSubagentControlId(item, sessionId);
  if (!controlId) return null;
  if (hasDuplicateSubagentControlId(transcript, item.id, controlId)) return null;
  return controlId;
}

export function subagentStopSuccessFeedback(status: StopSubagentStatus): SubagentStopFeedback {
  if (status === "requested") {
    return {
      tone: "info",
      message: "하위 작업 멈춤을 요청했습니다. 다른 작업과 부모 대화는 계속 진행됩니다.",
      invalidateControl: true,
      refreshTranscript: false,
    };
  }
  return {
    tone: "warning",
    message: "멈춤 요청 결과를 확정하지 못했습니다. 하위 작업 상태를 다시 확인해 주세요.",
    invalidateControl: true,
    refreshTranscript: true,
  };
}

export function subagentStopErrorFeedback(error: unknown): SubagentStopFeedback {
  if (error instanceof ApiRequestError) {
    if (error.status === 409 && error.code === "subagent_stale") {
      return {
        tone: "warning",
        message: "이미 끝났거나 만료된 하위 작업입니다. 최신 상태를 다시 확인합니다.",
        invalidateControl: true,
        refreshTranscript: true,
      };
    }
    if (error.status === 409 && error.code === "subagent_not_controllable") {
      return {
        tone: "warning",
        message: "이 하위 작업은 개별 멈춤을 지원하지 않아 관찰 전용입니다.",
        invalidateControl: true,
        refreshTranscript: false,
      };
    }
    if (error.status === 503 && error.code === "runner_unavailable") {
      return {
        tone: "error",
        message:
          "실행기 연결이 일시적으로 끊겨 멈춤을 보내지 못했습니다. 연결이 복구되면 다시 시도해 주세요.",
        invalidateControl: false,
        refreshTranscript: false,
      };
    }
    if (error.status === 403 || error.code === "forbidden") {
      return {
        tone: "error",
        message: "읽기 전용이거나 권한이 없어 하위 작업을 멈출 수 없습니다.",
        invalidateControl: true,
        refreshTranscript: false,
      };
    }
    if (error.status === 401 || error.code === "unauthorized") {
      return {
        tone: "error",
        message: "인증이 만료되어 하위 작업을 멈출 수 없습니다.",
        invalidateControl: true,
        refreshTranscript: false,
      };
    }
    if (error.status === 404 || error.code === "subagent_not_found") {
      return {
        tone: "warning",
        message: "대상 하위 작업을 찾지 못했습니다.",
        invalidateControl: true,
        refreshTranscript: true,
      };
    }
    if (error.status === 400 || error.code === "invalid_request") {
      return {
        tone: "error",
        message: "하위 작업 멈춤 요청 형식이 올바르지 않습니다.",
        invalidateControl: true,
        refreshTranscript: false,
      };
    }
    if (error.status === 0 || error.code === "network") {
      return {
        tone: "error",
        message: "서버 연결이 끊겨 하위 작업 멈춤을 보내지 못했습니다.",
        invalidateControl: true,
        refreshTranscript: false,
      };
    }
  }
  return {
    tone: "error",
    message: "하위 작업 멈춤 요청 중 오류가 발생했습니다. 잠시 후 다시 확인해 주세요.",
    invalidateControl: false,
    refreshTranscript: false,
  };
}

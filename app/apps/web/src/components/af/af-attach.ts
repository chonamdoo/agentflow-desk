import {
  AF_INBOX_READ_ONLY_CODE,
  type AfAttachBlocked,
  type AfAttachRetryCleared,
  type AfAttachRetryRequest,
  type AfAttachState,
  type AfCard,
  type InboxItem,
} from "@codeden/contracts";
import { ApiRequestError } from "@/lib/api/http";
import { isAfInboxItem } from "@/lib/inbox";

export function extractAttachRetryTarget(item: InboxItem): AfAttachRetryRequest | null {
  if (!isAfInboxItem(item)) return null;
  if (item.kind !== "attach_stalled" && item.kind !== "attach_failed") return null;

  const afPayload = (item.resolution as unknown as { af?: Record<string, unknown> })?.af;
  const payloadProject =
    typeof afPayload?.project === "string" && afPayload.project.trim().length > 0
      ? afPayload.project.trim()
      : null;
  const payloadCard =
    typeof afPayload?.cardKey === "string" && afPayload.cardKey.trim().length > 0
      ? afPayload.cardKey.trim()
      : typeof afPayload?.card === "string" && afPayload.card.trim().length > 0
        ? afPayload.card.trim()
        : null;

  if (payloadProject && payloadCard) {
    return { project: payloadProject, card: payloadCard };
  }

  const suffix = `:${item.kind}`;
  if (item.id.startsWith("af:") && item.id.endsWith(suffix)) {
    const middle = item.id.slice("af:".length, -suffix.length);
    const project = payloadProject ?? item.projectId;
    if (project && middle.startsWith(`${project}:`)) {
      const card = middle.slice(project.length + 1);
      if (card.length > 0) return { project, card };
    }
    const sep = middle.indexOf(":");
    if (sep > 0 && sep < middle.length - 1) {
      return {
        project: payloadProject ?? middle.slice(0, sep),
        card: payloadCard ?? middle.slice(sep + 1),
      };
    }
  }

  return null;
}

function formatAttachRetryClearedLabel(code: AfAttachRetryCleared): string {
  return code === "stalled" ? "정체 멈춤" : "재시도 대기";
}

export function formatAttachRetryCleared(cleared: readonly AfAttachRetryCleared[]): string {
  if (cleared.length === 0) {
    return "다시 붙이기를 요청했습니다. 해제할 제한이 없었습니다.";
  }
  const labels = cleared.map(formatAttachRetryClearedLabel).join(", ");
  return `다시 붙이기를 요청했습니다. 해제됨: ${labels}`;
}

export function formatAttachRetryError(error: unknown): { title: string; description: string } {
  if (error instanceof ApiRequestError) {
    if (error.code === AF_INBOX_READ_ONLY_CODE) {
      return {
        title: "읽기 전용 작업 항목입니다",
        description: error.message || "검증된 작업 항목은 직접 닫거나 해결할 수 없습니다.",
      };
    }
    if (error.code === "host_boot_hold") {
      return {
        title: "호스트 보류 중입니다",
        description: error.message || "보류를 해제한 뒤 다시 붙여 주세요.",
      };
    }
    if (error.code === "attach_loop_not_running") {
      return {
        title: "붙이기 루프가 실행 중이 아닙니다",
        description: error.message || "서버 붙이기 루프 상태를 확인해 주세요.",
      };
    }
    return {
      title: "다시 붙이기 실패",
      description: error.message,
    };
  }
  return {
    title: "다시 붙이기 실패",
    description: error instanceof Error ? error.message : String(error),
  };
}

export function findCardAttachBlocked(
  attach: AfAttachState | undefined,
  projectId: string,
  card: Pick<AfCard, "key" | "origin">,
): AfAttachBlocked | undefined {
  if (!attach) return undefined;
  const originCard = card.origin?.startsWith("card:")
    ? card.origin.slice("card:".length)
    : undefined;
  return attach.blocked.find(
    (entry) =>
      entry.project === projectId &&
      (entry.card === card.key || (originCard !== undefined && entry.card === originCard)),
  );
}

export function formatAttachBlockedReason(blocked: AfAttachBlocked): string {
  switch (blocked.code) {
    case "no_scope":
      return "실행 범위가 없어 워커를 붙일 수 없습니다. 실행 범위를 초기화한 뒤 새로 시작해 주세요.";
    case "unsupported":
      return "자동 연결을 지원하지 않는 프로바이더입니다.";
    case "needs_interactive_session":
      return "비대화형 권한 방식이 없어 대화형 세션이 필요합니다.";
    case "provider_not_locked":
      return "프로바이더 잠금 목록에 없어 워커를 붙일 수 없습니다.";
    case "backed_off": {
      const parts = ["빠른 종료가 반복되어 잠시 쉬는 중입니다"];
      if (blocked.count !== null) parts.push(`${blocked.count}회`);
      if (blocked.until) parts.push(`재시도 예정: ${blocked.until}`);
      return parts.join(" · ");
    }
    case "stalled":
      return blocked.count !== null
        ? `진전 없는 턴이 이어져 연결이 멈췄습니다 · ${blocked.count}턴`
        : "진전 없는 턴이 이어져 연결이 멈췄습니다";
    default:
      return "붙이지 못함";
  }
}

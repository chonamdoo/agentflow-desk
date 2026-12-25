import {
  AF_INBOX_READ_ONLY_CODE,
  type AfAttachBlocked,
  type AfAttachRetryCleared,
  type AfAttachRetryRequest,
  type AfAttachState,
  type AfCard,
  type InboxItem,
  type UiLanguage,
} from "@codeden/contracts";
import { ApiRequestError } from "@/lib/api/http";
import { until } from "@/lib/format";
import { type MessageKey, translate } from "@/lib/i18n";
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
      : null;

  if (payloadProject && payloadCard) {
    return { project: payloadProject, card: payloadCard };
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
  const rawOrigin = typeof card.origin === "string" ? card.origin : undefined;
  const originCard = rawOrigin?.startsWith("card:") ? rawOrigin.slice("card:".length) : undefined;
  return attach.blocked.find(
    (entry) =>
      entry.project === projectId &&
      (entry.card === card.key ||
        (rawOrigin !== undefined && entry.card === rawOrigin) ||
        (originCard !== undefined && entry.card === originCard)),
  );
}

export function attachBlockedNextKey(code: AfAttachBlocked["code"]): MessageKey {
  switch (code) {
    case "no_scope":
      return "af.attach.noScopeNext";
    case "unsupported":
      return "af.attach.unsupportedNext";
    case "needs_interactive_session":
      return "af.attach.needsPersonNext";
    case "provider_not_locked":
      return "af.attach.providerNotLockedNext";
    case "backed_off":
      return "af.attach.backedOffNext";
    case "stalled":
      return "af.attach.stalledNext";
    default:
      return "af.attach.otherNext";
  }
}

export function formatAttachBlockedReason(
  blocked: AfAttachBlocked,
  lang: UiLanguage,
  now?: number,
): string {
  switch (blocked.code) {
    case "no_scope":
      return translate(lang, "af.attach.noScope");
    case "unsupported":
      return translate(lang, "af.attach.unsupported");
    case "needs_interactive_session":
      return translate(lang, "af.attach.needsPerson");
    case "provider_not_locked":
      return translate(lang, "af.attach.providerNotLocked");
    case "backed_off": {
      const parts = [translate(lang, "af.attach.backedOff")];
      if (blocked.count !== null) {
        parts.push(translate(lang, "af.attach.exits", { count: blocked.count }));
      }
      if (blocked.until) {
        const target = Date.parse(blocked.until);
        if (target - (now ?? Date.now()) < 30_000) {
          parts.push(translate(lang, "af.attach.retrySoon"));
        } else {
          const time = Number.isFinite(target) ? until(blocked.until, lang, now) : blocked.until;
          parts.push(translate(lang, "af.attach.retryAt", { time }));
        }
      }
      return parts.join(" · ");
    }
    case "stalled": {
      const parts = [translate(lang, "af.attach.stalled")];
      if (blocked.count !== null) {
        parts.push(translate(lang, "af.attach.turns", { count: blocked.count }));
      }
      return parts.join(" · ");
    }
    default:
      return translate(lang, "af.attach.other");
  }
}

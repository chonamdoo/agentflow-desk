import type { ProviderFailoverPayload } from "@codeden/contracts";

export interface FailoverToastView {
  readonly id: string;
  readonly tone: "info" | "warning";
  readonly title: string;
  readonly description: string;
}

function endpointText(ep: ProviderFailoverPayload["from"]): string {
  const label = ep.accountLabel?.trim() || ep.provider;
  return ep.model ? `${label} (${ep.model})` : label;
}

export function describeProviderFailover(payload: ProviderFailoverPayload): FailoverToastView {
  const fromText = endpointText(payload.from);
  const resetText = payload.resetsAt
    ? new Date(payload.resetsAt).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })
    : null;
  if (payload.reason === "all_exhausted" || !payload.to) {
    return {
      id: `failover:${payload.targetId}:${payload.from.accountId ?? payload.from.provider}:exhausted`,
      tone: "warning",
      title: "사용량 한도 도달 · 대체 계정 모두 소진됨",
      description: resetText
        ? `${fromText} 한도에 도달했으며 전환 가능한 다른 계정이 없습니다. 예상 초기화: ${resetText}`
        : `${fromText} 한도에 도달했으며 전환 가능한 다른 계정이 없습니다.`,
    };
  }
  const toText = endpointText(payload.to);
  return {
    id: `failover:${payload.targetId}:${payload.from.accountId ?? payload.from.provider}->${payload.to.accountId ?? payload.to.provider}`,
    tone: "info",
    title: "사용량 한도로 자동 전환됨",
    description: resetText
      ? `${fromText} → ${toText} (초기화: ${resetText})`
      : `${fromText} → ${toText}`,
  };
}

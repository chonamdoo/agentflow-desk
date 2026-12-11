import type { FactoryStartThrottle } from "@codeden/contracts";
import { AlertTriangle } from "lucide-react";

export const START_THROTTLE_TITLE = "비용을 확인하지 못해 새 실행 시작을 멈춤";

export const SPEND_UNVERIFIED = "비용 미확인";

const START_THROTTLE_REASON_LABEL: Readonly<Record<FactoryStartThrottle["reason"], string>> = {
  cost_unknown: "오늘 비용 합계를 알 수 없음",
  cost_read_failed: "오늘 비용을 읽지 못함",
};

export function StartThrottleNotice({
  throttle,
  testId,
}: {
  throttle: FactoryStartThrottle;
  testId: string;
}) {
  return (
    <div
      role="status"
      data-testid={testId}
      data-reason={throttle.reason}
      className="flex items-start gap-2 rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--needs)_40%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] px-3 py-2 text-2xs text-[var(--fg2)]"
    >
      <AlertTriangle className="mt-0.5 size-3.5 shrink-0 text-[var(--needs)]" />
      <div className="min-w-0 flex-1 space-y-0.5">
        <p className="font-medium text-[var(--fg)]">{START_THROTTLE_TITLE}</p>
        <p>
          {START_THROTTLE_REASON_LABEL[throttle.reason]}{" "}
          <span className="font-mono text-[var(--fg3)]">({throttle.reason})</span>
        </p>
        {throttle.detail && (
          <p className="font-mono break-all text-[var(--fg3)]" data-testid={`${testId}-detail`}>
            {throttle.detail}
          </p>
        )}
        <p className="text-[var(--fg3)]">오늘 비용은 확인된 값이 아닙니다.</p>
      </div>
    </div>
  );
}

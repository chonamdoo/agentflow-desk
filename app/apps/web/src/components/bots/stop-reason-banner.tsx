import type { StopReason } from "@codeden/contracts";
import { ToneBadge, toneSurfaceStyle } from "./bot-design-tokens";

export interface StopReasonBannerProps {
  readonly reason: StopReason;
  readonly asOf?: number;
}

const BANNER_CLASS =
  "flex flex-wrap items-center gap-x-2 gap-y-1 rounded-[var(--r-lg)] px-3 py-2 text-xs";
const BANNER_TEXT_CLASS = "min-w-0 flex-[1_1_14rem] break-keep wrap-anywhere text-foreground";

function normalizeEpochMs(value: number): number {
  if (value > 0 && value < 1e11) return Math.round(value * 1000);
  return Math.round(value);
}

function formatRetryWindow(retryAt: number | null, asOf?: number): string {
  if (retryAt === null) return "수동 재시도 필요";
  const retryAtMs = normalizeEpochMs(retryAt);
  if (typeof asOf === "number") {
    const asOfMs = normalizeEpochMs(asOf);
    const sec = Math.max(0, Math.ceil((retryAtMs - asOfMs) / 1000));
    return sec > 0 ? `${sec}초 후 자동 재시도 가능` : "재시도 대기 완료";
  }
  return new Date(retryAtMs).toLocaleTimeString("ko-KR", { hour: "2-digit", minute: "2-digit" });
}

export function StopReasonBanner({ reason, asOf }: StopReasonBannerProps) {
  if (reason.kind === "estop") {
    return (
      <div
        role="alert"
        data-testid="stop-reason-estop"
        style={toneSurfaceStyle("failed")}
        className={BANNER_CLASS}
      >
        <ToneBadge tone="failed" glyph="cancelled" className="text-foreground">
          전체 봇 멈춤
        </ToneBadge>
        <span className={`${BANNER_TEXT_CLASS} font-medium`}>
          전체 봇 멈춤 상태입니다. 해제 전까지 모든 봇 실행과 예약 작업이 멈춥니다.
        </span>
      </div>
    );
  }

  if (reason.kind === "budget_halt") {
    return (
      <div
        role="status"
        data-testid="stop-reason-budget-halt"
        style={toneSurfaceStyle("failed")}
        className={BANNER_CLASS}
      >
        <ToneBadge tone="failed" glyph="alert" className="text-foreground">
          예산 한도 도달
        </ToneBadge>
        <span className={BANNER_TEXT_CLASS}>{reason.messageKo}</span>
      </div>
    );
  }

  if (reason.kind === "provider_backoff") {
    return (
      <div
        role="status"
        data-testid="stop-reason-provider-backoff"
        style={toneSurfaceStyle("needs")}
        className={BANNER_CLASS}
      >
        <ToneBadge tone="needs" glyph="queued" className="text-foreground">
          {reason.autoResumeEligible ? "자동 재시도 대기" : "모델 응답 지연"}
        </ToneBadge>
        <span className={BANNER_TEXT_CLASS}>
          모델 제공자 속도 제한으로 잠시 멈췄습니다 ({formatRetryWindow(reason.retryAt, asOf)}).
        </span>
      </div>
    );
  }

  if (reason.kind === "capability_unavailable") {
    return (
      <div
        role="status"
        data-testid="stop-reason-capability-unavailable"
        style={toneSurfaceStyle("needs")}
        className={BANNER_CLASS}
      >
        <ToneBadge tone="needs" glyph="alert" className="text-foreground">
          도구 비활성
        </ToneBadge>
        <span className={BANNER_TEXT_CLASS}>
          필요한 기능({reason.capability})이 아직 연결되지 않아 대기 중입니다.
        </span>
      </div>
    );
  }

  return (
    <div
      role="status"
      data-testid="stop-reason-human-hold"
      style={toneSurfaceStyle("idle")}
      className={BANNER_CLASS}
    >
      <ToneBadge tone="idle" glyph="paused" className="text-foreground">
        {reason.mode === "held" ? "사람이 제어 중" : "멈춤"}
      </ToneBadge>
      <span className={BANNER_TEXT_CLASS}>
        {reason.mode === "held"
          ? "직접 브라우저를 조작하고 있습니다. 끝난 뒤 봇에게 돌려줄 수 있습니다."
          : "사용자가 이 봇을 멈췄습니다."}
      </span>
    </div>
  );
}

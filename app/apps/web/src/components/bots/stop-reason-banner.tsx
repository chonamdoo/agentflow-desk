import type { StopReason } from "@codeden/contracts";
import { TONE_VARS, ToneBadge, toneSurfaceStyle } from "./bot-design-tokens";

export interface StopReasonBannerProps {
  readonly reason: StopReason;
  readonly asOf?: number;
}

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
        className="flex flex-wrap items-center justify-between gap-2 rounded-[12px] px-3 py-2 text-xs"
      >
        <div className="flex items-center gap-2">
          <ToneBadge tone="failed" glyph="cancelled">
            긴급 정지됨
          </ToneBadge>
          <span className="font-medium text-foreground">
            안전 정지 상태입니다. 해제 전까지 모든 봇 실행과 예약 작업이 멈춥니다.
          </span>
        </div>
        <span className="font-mono text-[10px]" style={{ color: TONE_VARS.failed }}>
          epoch {reason.estopEpoch}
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
        className="flex flex-wrap items-center justify-between gap-2 rounded-[12px] px-3 py-2 text-xs"
      >
        <div className="flex items-center gap-2">
          <ToneBadge tone="failed" glyph="alert">
            예산 한도 도달
          </ToneBadge>
          <span className="text-foreground">{reason.messageKo}</span>
        </div>
      </div>
    );
  }

  if (reason.kind === "provider_backoff") {
    return (
      <div
        role="status"
        data-testid="stop-reason-provider-backoff"
        style={toneSurfaceStyle("needs")}
        className="flex flex-wrap items-center justify-between gap-2 rounded-[12px] px-3 py-2 text-xs"
      >
        <div className="flex items-center gap-2">
          <ToneBadge tone="needs" glyph="queued">
            {reason.autoResumeEligible ? "자동 재시도 대기" : "모델 응답 지연"}
          </ToneBadge>
          <span className="text-foreground">
            모델 제공자 속도 제한으로 잠시 멈췄습니다 ({formatRetryWindow(reason.retryAt, asOf)}).
          </span>
        </div>
      </div>
    );
  }

  if (reason.kind === "capability_unavailable") {
    return (
      <div
        role="status"
        data-testid="stop-reason-capability-unavailable"
        style={toneSurfaceStyle("needs")}
        className="flex flex-wrap items-center justify-between gap-2 rounded-[12px] px-3 py-2 text-xs"
      >
        <div className="flex items-center gap-2">
          <ToneBadge tone="needs" glyph="alert">
            도구 비활성
          </ToneBadge>
          <span className="text-foreground">
            필요한 기능({reason.capability})이 아직 연결되지 않아 대기 중입니다.
          </span>
        </div>
      </div>
    );
  }

  return (
    <div
      role="status"
      data-testid="stop-reason-human-hold"
      style={toneSurfaceStyle("idle")}
      className="flex flex-wrap items-center justify-between gap-2 rounded-[12px] px-3 py-2 text-xs"
    >
      <div className="flex items-center gap-2">
        <ToneBadge tone="idle" glyph="paused">
          {reason.mode === "held" ? "사람이 제어 중" : "일시 정지"}
        </ToneBadge>
        <span className="text-foreground">
          {reason.mode === "held"
            ? "직접 브라우저를 조작하고 있습니다. 끝난 뒤 봇에게 돌려줄 수 있습니다."
            : "사용자가 봇 실행을 일시 정지했습니다."}
        </span>
      </div>
    </div>
  );
}

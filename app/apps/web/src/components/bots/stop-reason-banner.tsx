import type { StopReason } from "@codeden/contracts";
import { useI18n } from "@/lib/i18n";
import { TONE_VARS, ToneBadge, toneSurfaceStyle } from "./bot-design-tokens";

export interface StopReasonBannerProps {
  readonly reason: StopReason;
  readonly asOf?: number;
  readonly hideEpoch?: boolean;
}

const BANNER_CLASS =
  "flex flex-wrap items-center gap-x-2 gap-y-1 rounded-[var(--r-lg)] px-3 py-2 text-xs";
const BANNER_TEXT_CLASS = "min-w-0 flex-[1_1_14rem] break-keep wrap-anywhere text-foreground";

function normalizeEpochMs(value: number): number {
  if (value > 0 && value < 1e11) return Math.round(value * 1000);
  return Math.round(value);
}

function formatRetryWindow(
  { t, lang }: ReturnType<typeof useI18n>,
  retryAt: number | null,
  asOf?: number,
): string {
  if (retryAt === null) return t("bots.stopReason.backoff.manual");
  const retryAtMs = normalizeEpochMs(retryAt);
  if (typeof asOf === "number") {
    const asOfMs = normalizeEpochMs(asOf);
    const sec = Math.max(0, Math.ceil((retryAtMs - asOfMs) / 1000));
    return sec > 0
      ? t("bots.stopReason.backoff.seconds", { count: sec })
      : t("bots.stopReason.backoff.ready");
  }
  return new Date(retryAtMs).toLocaleTimeString(lang, { hour: "2-digit", minute: "2-digit" });
}

export function StopReasonBanner({ reason, asOf, hideEpoch = false }: StopReasonBannerProps) {
  const translator = useI18n();
  const { t } = translator;
  if (reason.kind === "estop") {
    return (
      <div
        role="alert"
        data-testid="stop-reason-estop"
        style={toneSurfaceStyle("failed")}
        className={BANNER_CLASS}
      >
        <ToneBadge tone="failed" glyph="cancelled" className="text-foreground">
          {t("bots.stopReason.estop.label")}
        </ToneBadge>
        <span className={`${BANNER_TEXT_CLASS} font-medium`}>
          {t("bots.stopReason.estop.text")}
        </span>
        {hideEpoch ? null : (
          <span
            className="font-mono text-[length:var(--t-3xs)]"
            style={{ color: TONE_VARS.failed }}
          >
            epoch {reason.estopEpoch}
          </span>
        )}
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
          {t("bots.stopReason.budget.label")}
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
          {t(
            reason.autoResumeEligible
              ? "bots.stopReason.backoff.autoLabel"
              : "bots.stopReason.backoff.label",
          )}
        </ToneBadge>
        <span className={BANNER_TEXT_CLASS}>
          {t("bots.stopReason.backoff.text", {
            when: formatRetryWindow(translator, reason.retryAt, asOf),
          })}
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
          {t("bots.stopReason.capability.label")}
        </ToneBadge>
        <span className={BANNER_TEXT_CLASS}>
          {t("bots.stopReason.capability.text", { capability: reason.capability })}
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
        {t(reason.mode === "held" ? "bots.stopReason.held.label" : "bots.stopReason.paused.label")}
      </ToneBadge>
      <span className={BANNER_TEXT_CLASS}>
        {t(reason.mode === "held" ? "bots.stopReason.held.text" : "bots.stopReason.paused.text")}
      </span>
    </div>
  );
}

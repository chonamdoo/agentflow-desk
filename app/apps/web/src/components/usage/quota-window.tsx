import type { RateLimitWindow } from "@codeden/contracts";
import { Meter } from "@/components/ui/card";
import { ago } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { quotaHeading, remainingLimit, resetCountdown } from "./format";

export function QuotaWindowRow({
  window,
  owner,
  now,
}: {
  window: RateLimitWindow;
  owner: string;
  now: number;
}) {
  const { t, lang } = useI18n();
  const period = quotaHeading(window, lang);
  const pct = remainingLimit(window);
  const expired = window.status === "expired";
  const stale = window.stale || expired || window.status === "stale";
  const limited =
    !stale && (pct === 0 || window.status === "limited" || window.status === "restricted");
  const value =
    pct !== null
      ? t("subscriptions.remaining", { pct })
      : expired
        ? t("usage.limits.expired")
        : stale
          ? t("subscriptions.stale")
          : limited
            ? t("subscriptions.limited")
            : t("subscriptions.unknown");
  const reset =
    window.resetsAt === null
      ? t("time.resetUnknown")
      : Date.parse(window.resetsAt) <= now
        ? t("time.resetDone", { time: ago(window.resetsAt, lang, now) })
        : t("time.resetIn", { time: resetCountdown(window.resetsAt, lang, now) });
  const measuredAt =
    (window.usedPercent !== null ? window.usedPercentAt : null) ?? window.observedAt;
  return (
    <div
      className="space-y-[var(--s1u)]"
      data-testid="limit-window"
      data-tone={stale ? "stale" : limited ? "limited" : "ok"}
    >
      <p className="text-ui text-fg3 tabular-nums">
        {period} ·{" "}
        <b
          className={cn("font-semibold", limited ? "text-failed" : stale ? "text-fg3" : "text-fg")}
        >
          {value}
        </b>{" "}
        · {reset}
      </p>
      {pct !== null && (
        <Meter
          value={pct}
          tone={limited ? "failed" : undefined}
          aria-label={`${owner} · ${period}`}
          aria-valuetext={value}
        />
      )}
      <p className="text-2xs text-fg3" title={new Date(measuredAt).toLocaleString(lang)}>
        {t("time.asOf", { ago: ago(measuredAt, lang, now) })}
      </p>
    </div>
  );
}

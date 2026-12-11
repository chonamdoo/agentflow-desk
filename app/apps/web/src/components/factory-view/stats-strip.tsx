import type { FactoryStatus } from "@codeden/contracts";
import type { CSSProperties } from "react";
import { StartThrottleNotice } from "@/components/factory/start-throttle-notice";
import { cn } from "@/lib/utils";
import { type StatTile, viewStats } from "./view-stats";

function Bar({ bar }: { bar: NonNullable<StatTile["bar"]> }) {
  const pct = bar.max > 0 ? Math.min(100, (bar.value / bar.max) * 100) : 0;
  const tone = !bar.warn
    ? "var(--running)"
    : pct > 85
      ? "var(--failed)"
      : pct > 60
        ? "var(--needs)"
        : "var(--done)";
  return (
    <span className="meter mt-2 block w-full" aria-hidden>
      <i style={{ width: `${pct}%`, "--tone": tone } as CSSProperties} />
    </span>
  );
}

export function StatsStrip({ f }: { f: FactoryStatus }) {
  const tiles = viewStats(f);
  return (
    <>
      {f.startThrottle && (
        <StartThrottleNotice throttle={f.startThrottle} testId="factory-view-start-throttle" />
      )}
      <dl
        className="grid grid-cols-2 gap-2.5 sm:grid-cols-3 xl:grid-cols-6"
        aria-label="Factory figures"
        data-testid="factory-view-stats"
      >
        {tiles.map((t) => (
          <div key={t.id} className="stat min-w-0 px-3.5 py-2.5" data-stat={t.id}>
            <dt className="l truncate">{t.label}</dt>
            <dd className="v mt-1.5 flex items-baseline gap-1.5 text-[22px] leading-7">
              <span className={cn("shrink-0 whitespace-nowrap", t.alert && "text-[var(--failed)]")}>
                {t.value}
              </span>
              {t.detail && (
                <span className="min-w-0 truncate text-2xs font-normal text-fg3" title={t.detail}>
                  {t.detail}
                </span>
              )}
            </dd>
            {t.note && (
              <p className="d truncate" title={t.note}>
                {t.note}
              </p>
            )}
            {t.bar && <Bar bar={t.bar} />}
          </div>
        ))}
      </dl>
    </>
  );
}

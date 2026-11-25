import type { FactoryStatus } from "@codeden/contracts";
import { cn } from "@/lib/utils";
import { type StatTile, viewStats } from "./view-stats";

function Bar({ bar }: { bar: NonNullable<StatTile["bar"]> }) {
  const pct = bar.max > 0 ? Math.min(100, (bar.value / bar.max) * 100) : 0;
  const tone = !bar.warn
    ? "bg-[var(--running,var(--status-running))]"
    : pct > 85
      ? "bg-[var(--failed,var(--status-failed))]"
      : pct > 60
        ? "bg-[var(--needs,var(--status-waiting))]"
        : "bg-[var(--done,var(--status-done))]";
  return (
    <span
      className="mt-1.5 block h-1.5 w-full overflow-hidden rounded-full bg-[var(--sunk,var(--muted))]"
      aria-hidden
    >
      <span className={cn("block h-full rounded-full", tone)} style={{ width: `${pct}%` }} />
    </span>
  );
}

export function StatsStrip({ f }: { f: FactoryStatus }) {
  const tiles = viewStats(f);
  return (
    <dl
      className="grid grid-cols-2 gap-2.5 sm:grid-cols-3 xl:grid-cols-6"
      aria-label="Factory figures"
      data-testid="factory-view-stats"
    >
      {tiles.map((t) => (
        <div
          key={t.id}
          className="min-w-0 rounded-xl border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3.5 py-2.5 shadow-[var(--lift-1,inset_0_1px_0_oklch(1_0_0/7%),0_1px_2px_oklch(0_0_0/24%))]"
          data-stat={t.id}
        >
          <dt className="truncate text-3xs font-semibold tracking-[0.06em] text-[var(--fg4,var(--muted-foreground))] uppercase">
            {t.label}
          </dt>
          <dd className="mt-1 flex items-baseline gap-1.5">
            <span
              className={cn(
                "shrink-0 text-[22px] leading-7 font-semibold tracking-[-0.02em] whitespace-nowrap tabular-nums text-[var(--fg,var(--foreground))]",
                t.alert && "text-[var(--failed,var(--status-failed))]",
              )}
            >
              {t.value}
            </span>
            {t.detail && (
              <span
                className="min-w-0 truncate text-2xs text-[var(--fg3,var(--muted-foreground))]"
                title={t.detail}
              >
                {t.detail}
              </span>
            )}
          </dd>
          {t.note && (
            <p
              className="truncate text-3xs text-[var(--fg4,var(--muted-foreground))]"
              title={t.note}
            >
              {t.note}
            </p>
          )}
          {t.bar && <Bar bar={t.bar} />}
        </div>
      ))}
    </dl>
  );
}

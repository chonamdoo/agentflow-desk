import type { UsageDimension, UsageReport } from "@codeden/contracts";
import { useState } from "react";
import { useCachedProviders } from "@/lib/queries";
import { useResolvedTheme } from "@/stores/theme";
import { longDay, money, shortDay, tokens } from "./format";
import { colorSlots, OTHER_COLOR, SERIES_COLORS } from "./palette";

export type ChartMetric = "cost" | "tokens";

export interface DrillTarget {
  day: string;
  dimension: UsageDimension;
  key: string;
  label: string;
}

function tickLabelFor(days: readonly string[], index: number): string {
  const count = days.length;
  if (count <= 7) return shortDay(days[index] ?? "");
  const stride = count > 31 ? Math.ceil(count / 8) : count > 14 ? Math.ceil(count / 7) : 2;
  if (index === 0 || index === count - 1 || index % stride === 0) {
    return shortDay(days[index] ?? "");
  }
  return "";
}

export function DailyChart({
  report,
  dimension,
  metric,
  onDrill,
}: {
  report: UsageReport;
  dimension: UsageDimension;
  metric: ChartMetric;
  onDrill?: (target: DrillTarget) => void;
}) {
  const theme = useResolvedTheme();
  const providers = useCachedProviders();
  const [hoveredDay, setHoveredDay] = useState<string | null>(null);
  const series = report.series[dimension];
  const slots = colorSlots(
    series.map((s) => s.key),
    dimension === "provider"
      ? { stable: true, orderedIds: providers?.map((p) => p.id) }
      : undefined,
  );
  const colorOf = (key: string): string => {
    const slot = slots.get(key);
    return key === "__other" || slot === undefined
      ? OTHER_COLOR[theme]
      : (SERIES_COLORS[slot]?.[theme] ?? OTHER_COLOR[theme]);
  };
  const format = metric === "cost" ? (v: number) => money(v) : (v: number) => tokens(v);

  const dayStacks = report.days.map((day, dayIndex) => {
    const segments = series
      .map((s) => ({
        key: s.key,
        label: s.label,
        color: colorOf(s.key),
        value: metric === "cost" ? (s.dailyCostUsd[dayIndex] ?? 0) : (s.dailyTokens[dayIndex] ?? 0),
      }))
      .filter((seg) => seg.value > 0);
    const total = segments.reduce((sum, seg) => sum + seg.value, 0);
    return { day, segments, total };
  });

  const maxTotal = dayStacks.reduce((max, entry) => Math.max(max, entry.total), 0);
  const activeDay = hoveredDay ? (dayStacks.find((d) => d.day === hoveredDay) ?? null) : null;

  return (
    <div data-testid="daily-chart" className="w-full">
      <div className="chart" role="img" aria-label={`Daily ${metric} by ${dimension}`}>
        {dayStacks.map((entry) => (
          <div
            key={entry.day}
            className="b"
            data-testid="chart-day"
            data-day={entry.day}
            title={entry.total > 0 ? `${longDay(entry.day)} · ${format(entry.total)}` : undefined}
          >
            {maxTotal > 0 &&
              entry.segments.map((seg, idx) => {
                const heightPct = Math.max((seg.value / maxTotal) * 100, 2);
                const radiusClass =
                  entry.segments.length === 1
                    ? "rounded-[var(--r-xs)]"
                    : idx === 0
                      ? "rounded-t-[var(--r-xs)]"
                      : idx === entry.segments.length - 1
                        ? "rounded-b-[var(--r-xs)]"
                        : "rounded-none";
                return (
                  <button
                    key={seg.key}
                    type="button"
                    data-testid="chart-bar-segment"
                    data-day={entry.day}
                    data-series={seg.key}
                    aria-label={`${longDay(entry.day)} · ${seg.label}: ${format(seg.value)}`}
                    title={`${longDay(entry.day)} · ${seg.label}: ${format(seg.value)}`}
                    className={`nara-focus-inset block w-full border-0 p-0 transition-opacity hover:opacity-100 ${radiusClass} ${onDrill ? "cursor-pointer" : "cursor-default"}`}
                    style={{
                      blockSize: `${heightPct}%`,
                      background: seg.color,
                      opacity: idx === 0 ? 1 : 0.88,
                    }}
                    onMouseEnter={() => setHoveredDay(entry.day)}
                    onMouseLeave={() => setHoveredDay(null)}
                    onFocus={() => setHoveredDay(entry.day)}
                    onBlur={() => setHoveredDay(null)}
                    onClick={() =>
                      onDrill?.({
                        day: entry.day,
                        dimension,
                        key: seg.key,
                        label: seg.label,
                      })
                    }
                  />
                );
              })}
          </div>
        ))}
      </div>

      <div className="xax" aria-hidden="true">
        {report.days.map((day, index) => (
          <span key={day}>{tickLabelFor(report.days, index)}</span>
        ))}
      </div>

      {activeDay && activeDay.total > 0 && (
        <div
          data-testid="daily-chart-readout"
          className="mt-3 flex flex-wrap items-center justify-end gap-2 font-mono text-3xs text-fg2 tabular-nums"
        >
          <span className="text-fg3">{longDay(activeDay.day)}</span>
          <span className="font-semibold text-fg">{format(activeDay.total)}</span>
        </div>
      )}
    </div>
  );
}

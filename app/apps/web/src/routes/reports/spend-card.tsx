import type { UsageDimension, UsageReport } from "@codeden/contracts";
import { BreakdownTable, DIMENSION_LABELS } from "@/components/usage/breakdown";
import { type ChartMetric, DailyChart, type DrillTarget } from "@/components/usage/daily-chart";
import { cn } from "@/lib/utils";

const DIMENSIONS: UsageDimension[] = ["provider", "model", "project", "role", "source"];

function Segmented<T extends string>({
  value,
  options,
  onChange,
  label,
}: {
  value: T;
  options: { id: T; label: string }[];
  onChange: (v: T) => void;
  label: string;
}) {
  return (
    <div
      role="tablist"
      aria-label={label}
      className="inline-flex items-center gap-0.5 rounded-full bg-[var(--sunk,var(--muted))] p-[3px] text-xs shadow-[inset_0_0_0_1px_var(--line,var(--border))]"
    >
      {options.map((o) => (
        <button
          key={o.id}
          type="button"
          role="tab"
          aria-selected={value === o.id}
          onClick={() => onChange(o.id)}
          className={cn(
            "h-[26px] rounded-full px-2.5 whitespace-nowrap text-muted-foreground transition-colors hover:text-foreground",
            value === o.id &&
              "bg-[var(--s2,var(--card))] font-medium text-foreground shadow-[inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%)),0_1px_2px_oklch(0_0_0/24%)]",
          )}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

/** The daily stacked chart and its breakdown table, sharing one dimension picker. */
export function SpendCard({
  report,
  dimension,
  metric,
  onDimension,
  onMetric,
  onDrill,
  onPick,
}: {
  report: UsageReport;
  dimension: UsageDimension;
  metric: ChartMetric;
  onDimension: (d: UsageDimension) => void;
  onMetric: (m: ChartMetric) => void;
  onDrill: (t: DrillTarget) => void;
  onPick: (key: string) => void;
}) {
  return (
    <section className="rounded-[var(--r-xl,16px)] border border-border bg-card shadow-[var(--lift-1,inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/18%))]">
      <div className="flex flex-wrap items-center gap-2 border-b border-border px-4 py-3">
        <div className="mr-auto min-w-0">
          <h2 className="text-[15.5px] font-semibold tracking-[-0.012em]">
            {metric === "cost" ? "Daily spend" : "Daily tokens"}
            <span className="ml-2 text-2xs font-normal tracking-normal text-muted-foreground">
              by {DIMENSION_LABELS[dimension].toLowerCase()} · click a bar for its sessions
            </span>
          </h2>
        </div>
        <Segmented
          label="Break down by"
          value={dimension}
          onChange={onDimension}
          options={DIMENSIONS.map((d) => ({ id: d, label: DIMENSION_LABELS[d] }))}
        />
        <Segmented
          label="Measure"
          value={metric}
          onChange={onMetric}
          options={[
            { id: "cost", label: "Cost" },
            { id: "tokens", label: "Tokens" },
          ]}
        />
      </div>
      <div className="px-3 pt-4 pb-2">
        <DailyChart report={report} dimension={dimension} metric={metric} onDrill={onDrill} />
      </div>
      <div className="border-t border-border px-2 pb-1">
        <BreakdownTable report={report} dimension={dimension} onPick={onPick} />
      </div>
    </section>
  );
}

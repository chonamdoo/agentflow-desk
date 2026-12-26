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
    <div role="tablist" aria-label={label} className="seg max-w-full overflow-x-auto scroll-thin">
      {options.map((o) => {
        const active = value === o.id;
        return (
          <button
            key={o.id}
            type="button"
            role="tab"
            aria-selected={active}
            onClick={() => onChange(o.id)}
            className={cn(
              "nara-focus-inset shrink-0 transition-colors hover:bg-[var(--hov)] hover:text-[var(--fg)]",
              active &&
                "bg-[var(--sel)] font-semibold text-[var(--fg)] shadow-[inset_0_1px_0_var(--hl)]",
            )}
          >
            {o.label}
          </button>
        );
      })}
    </div>
  );
}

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
    <section className="card overflow-hidden">
      <div className="flex flex-wrap items-center gap-2 border-b border-line px-5 py-3.5">
        <div className="mr-auto min-w-0">
          <h2 className="t-title text-fg">
            {metric === "cost" ? "Daily spend" : "Daily tokens"}
            <span className="ml-2 text-2xs font-normal tracking-normal text-fg4">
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
      <div className="px-5 pt-4 pb-4">
        <DailyChart report={report} dimension={dimension} metric={metric} onDrill={onDrill} />
      </div>
      <div className="overflow-x-auto border-t border-line">
        <BreakdownTable report={report} dimension={dimension} onPick={onPick} />
      </div>
    </section>
  );
}

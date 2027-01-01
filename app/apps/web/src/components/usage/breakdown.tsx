import type { UsageDimension, UsageReport } from "@codeden/contracts";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { useCachedProviders } from "@/lib/queries";
import { useResolvedTheme } from "@/stores/theme";
import { money, percent, tokensOrUnknown } from "./format";
import { colorSlots, OTHER_COLOR, SERIES_COLORS } from "./palette";

export const DIMENSION_LABELS: Record<UsageDimension, string> = {
  provider: "Provider",
  model: "Model",
  project: "Project",
  role: "Role",
  source: "Started by",
};

/** A table of one dimension's values with their share of spend; rows can narrow the report. */
export function BreakdownTable({
  report,
  dimension,
  onPick,
}: {
  report: UsageReport;
  dimension: UsageDimension;
  onPick?: (key: string) => void;
}) {
  const theme = useResolvedTheme();
  const providers = useCachedProviders();
  const series = report.series[dimension];
  const slots = colorSlots(
    series.map((s) => s.key),
    dimension === "provider"
      ? { stable: true, orderedIds: providers?.map((p) => p.id) }
      : undefined,
  );
  const total = report.totals.costUsd;
  if (series.length === 0) {
    return (
      <p className="py-8 text-center text-xs text-muted-foreground">No usage in this range.</p>
    );
  }
  return (
    <Table className="dt">
      <TableHeader>
        <TableRow className="hover:bg-transparent">
          <TableHead>{DIMENSION_LABELS[dimension]}</TableHead>
          <TableHead className="w-[28%]">Share of spend</TableHead>
          <TableHead className="text-right">Cost</TableHead>
          <TableHead className="text-right">Tokens</TableHead>
          <TableHead className="text-right">Turns</TableHead>
          <TableHead className="text-right">Sessions</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {series.map((s) => {
          const slot = slots.get(s.key);
          const color =
            s.key === "__other" || slot === undefined
              ? OTHER_COLOR[theme]
              : (SERIES_COLORS[slot]?.[theme] ?? OTHER_COLOR[theme]);
          const share = total > 0 ? s.costUsd / total : 0;
          const pickable = Boolean(onPick) && s.key !== "__other" && s.key !== "";
          return (
            <TableRow
              key={s.key}
              className={
                pickable ? "nara-focus-inset cursor-pointer hover:bg-[var(--hov)]" : undefined
              }
              onClick={pickable ? () => onPick?.(s.key) : undefined}
              title={pickable ? `Show only ${s.label}` : undefined}
            >
              <TableCell className="max-w-56">
                <span className="flex items-center gap-2">
                  <span
                    className="size-2.5 shrink-0 rounded-[var(--r-xs)]"
                    style={{ background: color }}
                  />
                  <span className="truncate font-mono text-fg">{s.label}</span>
                </span>
              </TableCell>
              <TableCell>
                <span className="flex items-center gap-2.5">
                  <span className="meter max-w-30 flex-1">
                    <i
                      style={{
                        width: `${Math.max(share * 100, share > 0 ? 1.5 : 0)}%`,
                        background: color,
                      }}
                    />
                  </span>
                  <span className="w-9 text-right font-mono text-2xs text-fg3 tabular-nums">
                    {percent(share)}
                  </span>
                </span>
              </TableCell>
              <TableCell className="num font-medium">
                {money(s.costUsd, s.estimatedCostUsd > 0)}
              </TableCell>
              <TableCell className="num text-fg2">
                {tokensOrUnknown(s.tokens, s.unknownTokenTurns)}
              </TableCell>
              <TableCell className="num text-fg2">{s.turns.toLocaleString("en-US")}</TableCell>
              <TableCell className="num text-fg2">{s.sessions.toLocaleString("en-US")}</TableCell>
            </TableRow>
          );
        })}
      </TableBody>
    </Table>
  );
}

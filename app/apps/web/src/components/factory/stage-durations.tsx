import type {
  FactoryItemStage,
  FactoryScorecardStageDuration,
  FactoryStageDuration,
} from "@codeden/contracts";
import { SectionLabel } from "@/components/common/bits";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { duration, type Tone } from "@/lib/format";
import { cn } from "@/lib/utils";
import { STAGE_LABEL } from "./meta";

const EXTRA_STAGE_LABELS: Record<string, { label: string; tone: Tone }> = {
  queued: { label: "Queued", tone: "idle" },
  ready: { label: "Ready to merge", tone: "waiting" },
  held: { label: "Needs you", tone: "waiting" },
};

function factoryDurationStageMeta(stage: string): { label: string; tone: Tone } {
  const normalized = stage.trim().toLowerCase();
  const extra = EXTRA_STAGE_LABELS[normalized];
  if (extra) return extra;
  if (normalized in STAGE_LABEL) return STAGE_LABEL[normalized as FactoryItemStage];
  return { label: stage, tone: "idle" };
}

function barToneVar(tone: Tone): string {
  switch (tone) {
    case "running":
      return "var(--running)";
    case "waiting":
      return "var(--needs)";
    case "done":
      return "var(--done)";
    case "failed":
      return "var(--failed)";
    default:
      return "var(--fg3)";
  }
}

export function ItemStageDurationsSection({
  stageDurations,
  totalDurationMs,
}: {
  stageDurations: readonly FactoryStageDuration[];
  totalDurationMs: number | null;
}) {
  if (stageDurations.length === 0) return null;
  const maxDuration = Math.max(1, ...stageDurations.map((entry) => Math.max(0, entry.durationMs)));
  const resolvedTotal =
    totalDurationMs ??
    stageDurations.reduce((sum, entry) => sum + Math.max(0, entry.durationMs), 0);

  return (
    <section data-testid="factory-item-stage-durations">
      <div className="mb-1.5 flex items-center justify-between gap-2">
        <SectionLabel>Stage durations</SectionLabel>
        <span className="font-mono text-3xs text-fg3 tabular-nums">
          Total {duration(resolvedTotal, "en")}
        </span>
      </div>
      <div className="card space-y-2 p-3">
        {stageDurations.map((entry) => {
          const meta = factoryDurationStageMeta(entry.stage);
          const pct = Math.max(4, Math.round((entry.durationMs / maxDuration) * 100));
          return (
            <div
              key={entry.stage}
              className="space-y-1"
              data-testid={`stage-duration-${entry.stage}`}
            >
              <div className="flex items-center justify-between gap-2 text-2xs">
                <span className="flex min-w-0 items-center gap-1.5 font-medium text-fg">
                  <span className="truncate">{meta.label}</span>
                  {entry.visits > 1 && (
                    <span className="chip px-1.5 py-0 text-3xs tabular-nums">{entry.visits}x</span>
                  )}
                  {entry.active && <span className="text-3xs font-normal text-fg3">current</span>}
                </span>
                <span className="shrink-0 font-mono text-fg2 tabular-nums">
                  {duration(entry.durationMs, "en")}
                </span>
              </div>
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--s2)]">
                <div
                  className={cn("h-full rounded-full transition-all")}
                  style={{
                    width: `${pct}%`,
                    backgroundColor: barToneVar(meta.tone),
                  }}
                />
              </div>
            </div>
          );
        })}
      </div>
    </section>
  );
}

export function ScorecardStageDurationsSection({
  stageDurations,
}: {
  stageDurations: readonly FactoryScorecardStageDuration[];
}) {
  if (stageDurations.length === 0) return null;
  const maxMedian = Math.max(
    1,
    ...stageDurations.map((entry) => Math.max(0, entry.medianDurationMs)),
  );

  return (
    <div
      className="space-y-1.5 border-t border-border pt-2"
      data-testid="factory-scorecard-stage-durations"
    >
      <div className="px-1 text-2xs font-medium text-muted-foreground">
        Stage-by-stage duration report
      </div>
      <Table className="text-xs" data-testid="factory-scorecard-stage-durations-table">
        <TableHeader>
          <TableRow className="hover:bg-transparent">
            <TableHead className="h-7 text-2xs">Stage</TableHead>
            <TableHead className="h-7 text-right text-2xs">Items</TableHead>
            <TableHead className="h-7 text-right text-2xs">Median</TableHead>
            <TableHead className="h-7 text-right text-2xs">Avg</TableHead>
            <TableHead className="h-7 text-right text-2xs">Max</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {stageDurations.map((entry) => {
            const meta = factoryDurationStageMeta(entry.stage);
            const barWidth = Math.max(6, Math.round((entry.medianDurationMs / maxMedian) * 100));
            return (
              <TableRow key={entry.stage} data-testid={`scorecard-stage-row-${entry.stage}`}>
                <TableCell className="py-1.5">
                  <div className="flex flex-col gap-1">
                    <span className="font-medium text-fg">{meta.label}</span>
                    <div className="h-1 w-24 overflow-hidden rounded-full bg-[var(--s2)]">
                      <div
                        className="h-full rounded-full"
                        style={{
                          width: `${barWidth}%`,
                          backgroundColor: barToneVar(meta.tone),
                        }}
                      />
                    </div>
                  </div>
                </TableCell>
                <TableCell className="py-1.5 text-right font-mono tabular-nums">
                  {entry.itemCount}
                </TableCell>
                <TableCell className="py-1.5 text-right font-mono tabular-nums">
                  {duration(entry.medianDurationMs, "en")}
                </TableCell>
                <TableCell className="py-1.5 text-right font-mono tabular-nums text-muted-foreground">
                  {duration(entry.avgDurationMs, "en")}
                </TableCell>
                <TableCell className="py-1.5 text-right font-mono tabular-nums text-muted-foreground">
                  {duration(entry.maxDurationMs, "en")}
                </TableCell>
              </TableRow>
            );
          })}
        </TableBody>
      </Table>
    </div>
  );
}

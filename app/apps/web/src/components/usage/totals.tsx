import type { UsageReport } from "@codeden/contracts";
import { ArrowDownRight, ArrowUpRight } from "lucide-react";
import { NaraNum } from "@/components/nara";
import { cn } from "@/lib/utils";
import {
  areTokensUnknown,
  isApiEquivalent,
  money,
  percent,
  tokens,
  tokensOrUnknown,
  trend,
} from "./format";

function Tile({
  label,
  value,
  sub,
  delta,
  testId,
  badge,
}: {
  label: string;
  value: string;
  sub: string;
  delta?: { text: string; up: boolean } | null;
  testId?: string;
  badge?: { text: string; title: string };
}) {
  return (
    <div className="min-w-0 rounded-[var(--r-lg)] bg-[var(--card)] p-4 shadow-[var(--lift-1)] first:col-span-full sm:first:col-span-1">
      {(badge || delta) && (
        <div className="mb-1 flex flex-wrap items-center justify-between gap-1.5">
          {badge && (
            <span
              className="rounded-[var(--r-sm)] bg-[var(--hov)] px-1.5 py-0.5 text-[length:var(--t-3xs)] font-medium text-[var(--fg3)]"
              title={badge.title}
            >
              {badge.text}
            </span>
          )}
          {delta && (
            <span
              title="Compared with the previous period of the same length"
              className={cn(
                "ml-auto inline-flex items-center text-[length:var(--t-2xs)] font-semibold tabular-nums",
                delta.up ? "text-[var(--needs)]" : "text-[var(--done)]",
              )}
            >
              {delta.up ? (
                <ArrowUpRight className="size-3" />
              ) : (
                <ArrowDownRight className="size-3" />
              )}
              {delta.text}
            </span>
          )}
        </div>
      )}
      <div data-testid={testId}>
        <NaraNum label={label} value={value} compareLabel={sub} />
      </div>
    </div>
  );
}

export function UsageTotals({ report }: { report: UsageReport }) {
  const t = report.totals;
  const p = report.previousTotals;
  const estimated = t.estimatedCostUsd > 0;
  const apiEquivalent = isApiEquivalent(report.billing);
  const perDay = t.costUsd / Math.max(1, report.days.length);
  const tokensUnknown = areTokensUnknown(t.totalTokens, t.unknownTokenTurns);
  return (
    <div className="grid grid-cols-2 gap-3 md:grid-cols-3 xl:grid-cols-5">
      <Tile
        testId="usage-total"
        label={apiEquivalent ? "API-equivalent cost" : "Spend"}
        badge={
          apiEquivalent
            ? {
                text: "subscription",
                title:
                  "You use a subscription login: this is what the same work would cost on API credits, not your bill.",
              }
            : undefined
        }
        value={money(t.costUsd, estimated)}
        delta={trend(t.costUsd, p.costUsd)}
        sub={
          estimated
            ? `${money(perDay)}/day · ${money(t.estimatedCostUsd)} estimated`
            : `${money(perDay)} a day on average`
        }
      />
      <Tile
        testId="usage-tokens"
        label="Tokens"
        value={tokensOrUnknown(t.totalTokens, t.unknownTokenTurns)}
        delta={tokensUnknown ? null : trend(t.totalTokens, p.totalTokens)}
        sub={
          tokensUnknown
            ? "Token counts not reported"
            : `${tokens(t.inputTokens)} in · ${tokens(t.displayOutputTokens)} out · ${tokens(t.cacheReadTokens)} cached`
        }
      />
      <Tile
        label="Cache hit rate"
        value={percent(t.cacheHitRate)}
        sub={
          tokensUnknown
            ? "Token counts not reported"
            : `${tokens(t.cacheWriteTokens)} written to cache`
        }
      />
      <Tile
        label="Per session"
        value={
          report.averages.perSessionUsd === null
            ? "—"
            : money(report.averages.perSessionUsd, estimated)
        }
        sub={`${t.sessions.toLocaleString("en-US")} sessions · ${t.turns.toLocaleString("en-US")} turns`}
      />
      <Tile
        label="Per merged PR"
        value={
          report.averages.perMergedPrUsd === null ? "—" : money(report.averages.perMergedPrUsd)
        }
        sub={
          report.averages.mergedPrs > 0
            ? `${report.averages.mergedPrs} merged PRs`
            : "No merged PRs in range"
        }
      />
    </div>
  );
}

export function UnpricedNote({ report, className }: { report: UsageReport; className?: string }) {
  if (report.totals.unpricedTurns === 0) return null;
  return (
    <p className={cn("text-[length:var(--t-2xs)] text-[var(--fg3)]", className)}>
      {report.totals.unpricedTurns} turns ran on models with no price and no reported cost; their
      tokens are counted but cost $0. Add a price under Prices.
    </p>
  );
}

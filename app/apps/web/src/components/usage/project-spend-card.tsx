import type { BudgetStatus } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { ArrowRight, Coins } from "lucide-react";
import { formatTodayUsageCost } from "@/components/shell/ambient-bar";
import { Meter } from "@/components/ui/design-system";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { useBudgets, useProjectSpend } from "./api";
import { isApiEquivalent, longDay, money } from "./format";

function budgetSpentText(
  { costStatus, spentUsd }: BudgetStatus,
  t: ReturnType<typeof useI18n>["t"],
): string {
  if (costStatus === "unknown") return t("ambient.todayCostUnknown");
  const known = money(spentUsd);
  return costStatus === "partial" ? t("ambient.todayCostPartial", { cost: known }) : known;
}

export function ProjectSpendCard({ projectId }: { projectId: string }) {
  const { t } = useI18n();
  const { data } = useProjectSpend(projectId);
  const budgets = useBudgets().data?.budgets.filter((b) => b.budget.projectId === projectId) ?? [];
  if (!data) return null;
  const max = Math.max(...data.days.map((d) => d.totals.costUsd), 0.01);
  const stats = [
    { label: "Today", totals: data.today },
    { label: "7 days", totals: data.last7Days },
    { label: "This month", totals: data.month },
  ];
  return (
    <section className="card px-4 py-3.5" data-testid="project-spend">
      <div className="flex items-center gap-2">
        <Coins className="size-4 text-fg4" />
        <h2 className="t-ui font-semibold text-fg">
          {isApiEquivalent(data.billing) ? "API-equivalent spend" : "Spend"}
        </h2>
        {data.topModel && (
          <span className="text-2xs text-fg3">
            mostly <span className="font-mono">{data.topModel}</span>
          </span>
        )}
        <Link
          to="/reports"
          search={{ project: projectId }}
          className="ml-auto inline-flex items-center gap-1 text-2xs text-fg3 hover:text-fg"
        >
          Full report <ArrowRight className="size-3" />
        </Link>
      </div>
      <div className="mt-3 flex flex-wrap items-end gap-x-8 gap-y-3">
        {stats.map((s) => {
          const { costText, costStatus } = formatTodayUsageCost(s.totals, t);
          return (
            <div key={s.label} data-cost-status={costStatus}>
              <div className="caps text-3xs font-semibold text-fg4">{s.label}</div>
              <div className="text-lg font-semibold text-fg tabular-nums">{costText}</div>
            </div>
          );
        })}
        <div
          className="chart ml-auto flex-1 sm:max-w-72"
          style={{ blockSize: "40px", minInlineSize: "min(10rem, 100%)", paddingTop: 0 }}
          role="img"
          aria-label="Daily spend over the last 14 days"
        >
          {data.days.map(({ day, totals }) => {
            const { costText, costStatus } = formatTodayUsageCost(totals, t);
            return (
              <div key={day} className="b">
                {costStatus !== "no_data" && (
                  <i
                    title={`${longDay(day)}: ${costText}`}
                    data-cost-status={costStatus}
                    className={cn(
                      "block rounded-t-[var(--r-xs)]",
                      costStatus === "unknown" ? "bg-[var(--line-2)]" : "bg-[var(--running)]",
                    )}
                    style={{ blockSize: `${Math.max(10, (totals.costUsd / max) * 100)}%` }}
                  />
                )}
              </div>
            );
          })}
        </div>
      </div>
      {budgets.length > 0 && (
        <div className="mt-3 space-y-1.5 border-t border-line pt-2.5 text-2xs text-fg3">
          {budgets.map((b) => (
            <div key={b.budget.id} className="flex flex-wrap items-center gap-2 tabular-nums">
              <span>{b.budget.period === "daily" ? "Daily" : "Monthly"} budget</span>
              <Meter
                value={Math.min(100, Math.round(b.percent))}
                max={100}
                tone={b.state === "exceeded" ? "failed" : b.state === "warning" ? "needs" : "done"}
                className="flex-1"
              />
              <span className="font-mono text-fg2">
                {budgetSpentText(b, t)} / {money(b.budget.limitUsd)}
              </span>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}

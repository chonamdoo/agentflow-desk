import type { BudgetStatus } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { ArrowRight, Coins } from "lucide-react";
import { formatTodayUsageCost } from "@/components/shell/ambient-bar";
import { Meter } from "@/components/ui/design-system";
import { useI18n } from "@/lib/i18n";
import { useProjectSpend } from "./api";
import { isApiEquivalent, longDay, money } from "./format";

export function ProjectSpendCard({ projectId }: { projectId: string }) {
  const { data } = useProjectSpend(projectId);
  const { t } = useI18n();
  if (!data) return null;
  const max = Math.max(...data.days.map((d) => d.costUsd), 0.01);
  const stats = [
    { label: t("usage.spend.today"), totals: data.today },
    { label: t("usage.spend.week"), totals: data.week },
    { label: t("usage.spend.month"), totals: data.month },
  ];
  const spent = ({ costStatus, spentUsd }: BudgetStatus) =>
    costStatus === "unknown"
      ? t("ambient.todayCostUnknown")
      : costStatus === "partial"
        ? t("ambient.todayCostPartial", { cost: money(spentUsd) })
        : money(spentUsd);
  return (
    <section className="card px-4 py-3.5" data-testid="project-spend">
      <div className="flex flex-wrap items-center gap-2">
        <Coins className="size-4 text-fg4" />
        <h2 className="t-ui font-semibold text-fg">
          {t(isApiEquivalent(data.billing) ? "usage.spend.titleApi" : "usage.spend.title")}
        </h2>
        {data.topModel && (
          <span className="text-2xs text-fg3">
            {t("usage.spend.mostly", { model: data.topModel })}
          </span>
        )}
        <Link
          to="/reports"
          search={{ project: projectId }}
          className="ml-auto inline-flex items-center gap-1 text-2xs text-fg3 hover:text-fg"
        >
          {t("usage.spend.report")} <ArrowRight className="size-3" />
        </Link>
      </div>
      <div className="mt-3 flex flex-wrap items-end gap-x-8 gap-y-3">
        {stats.map((s) => (
          <div key={s.label}>
            <div className="caps text-3xs font-semibold text-fg4">{s.label}</div>
            <div className="text-lg font-semibold text-fg tabular-nums">
              {formatTodayUsageCost(s.totals, t).costText}
            </div>
          </div>
        ))}
        <div
          className="chart ml-auto flex-1 sm:max-w-72"
          style={{ blockSize: "40px", minInlineSize: "min(10rem, 100%)", paddingTop: 0 }}
          role="img"
          aria-label={t("usage.spend.chart")}
        >
          {data.days.map(({ day, costUsd }) => (
            <div key={day} className="b">
              {costUsd > 0 && (
                <i
                  title={`${longDay(day)}: ${money(costUsd)}`}
                  className="block rounded-t-[var(--r-xs)] bg-[var(--running)]"
                  style={{ blockSize: `${Math.max(10, (costUsd / max) * 100)}%` }}
                />
              )}
            </div>
          ))}
        </div>
      </div>
      {data.budgets.length > 0 && (
        <div className="mt-3 space-y-1.5 border-t border-line pt-2.5 text-2xs text-fg3">
          {data.budgets.map((b) => (
            <div key={b.budget.id} className="flex flex-wrap items-center gap-2 tabular-nums">
              <span>
                {t(
                  b.budget.period === "daily"
                    ? "usage.spend.budgetDaily"
                    : "usage.spend.budgetMonthly",
                )}
              </span>
              <Meter
                value={Math.min(100, Math.round(b.percent))}
                max={100}
                tone={b.state === "exceeded" ? "failed" : b.state === "warning" ? "needs" : "done"}
                className="flex-1"
              />
              <span className="font-mono text-fg2">
                {spent(b)} / {money(b.budget.limitUsd)}
              </span>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}

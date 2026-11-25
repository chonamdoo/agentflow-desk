import { Link } from "@tanstack/react-router";
import { ArrowRight, Coins } from "lucide-react";
import { Meter } from "@/components/ui/design-system";
import { useProjectSpend } from "./api";
import { isApiEquivalent, localToday, longDay, money, shiftDay } from "./format";

export function ProjectSpendCard({ projectId }: { projectId: string }) {
  const { data } = useProjectSpend(projectId);
  if (!data) return null;
  const max = Math.max(...data.dailyUsd, 0.01);
  const first = shiftDay(localToday(), -13);
  const stats = [
    { label: "Today", value: data.todayUsd },
    { label: "7 days", value: data.last7Usd },
    { label: "This month", value: data.monthUsd },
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
        {stats.map((s) => (
          <div key={s.label}>
            <div className="caps text-3xs font-semibold text-fg4">{s.label}</div>
            <div className="text-lg font-semibold text-fg tabular-nums">
              {money(s.value, data.estimated)}
            </div>
          </div>
        ))}
        <div
          className="chart ml-auto min-w-40 flex-1 sm:max-w-72"
          style={{ blockSize: "40px", paddingTop: 0 }}
          role="img"
          aria-label="Daily spend over the last 14 days"
        >
          {data.dailyUsd.map((v, i) => {
            const day = shiftDay(first, i);
            return (
              <div key={day} className="b">
                {v > 0 && (
                  <i
                    title={`${longDay(day)}: ${money(v)}`}
                    className="block rounded-t-[3px] bg-[var(--running)]"
                    style={{ blockSize: `${Math.max(10, (v / max) * 100)}%` }}
                  />
                )}
              </div>
            );
          })}
        </div>
      </div>
      {data.budgets.length > 0 && (
        <div className="mt-3 space-y-1.5 border-t border-line pt-2.5 text-2xs text-fg3">
          {data.budgets.map((b) => (
            <div key={b.budget.id} className="flex items-center gap-2 tabular-nums">
              <span>{b.budget.period === "daily" ? "Daily" : "Monthly"} budget</span>
              <Meter
                value={Math.min(100, Math.round(b.percent))}
                max={100}
                tone={b.state === "exceeded" ? "failed" : b.state === "warning" ? "needs" : "done"}
                className="flex-1"
              />
              <span className="font-mono text-fg2">
                {money(b.spentUsd)} / {money(b.budget.limitUsd)}
              </span>
            </div>
          ))}
        </div>
      )}
    </section>
  );
}

import type { UsageDimension, UsageQuery } from "@codeden/contracts";
import { useNavigate, useRouter } from "@tanstack/react-router";
import { ChartColumnBig, Download, X } from "lucide-react";
import { useState } from "react";
import { EmptyState } from "@/components/common/bits";
import { Button } from "@/components/ui/button";
import { DsIcon } from "@/components/ui/design-system";
import { Skeleton } from "@/components/ui/skeleton";
import { AfRunBreakdownCard, type AfRunGroupBy } from "@/components/usage/af-run-breakdown";
import {
  useRateLimits,
  useUsageApi,
  useUsageBreakdown,
  useUsageReport,
} from "@/components/usage/api";
import { AutomationSpend } from "@/components/usage/automation-spend";
import { BudgetsPanel } from "@/components/usage/budgets";
import type { ChartMetric, DrillTarget } from "@/components/usage/daily-chart";
import { isApiEquivalent, longDay, shortDay } from "@/components/usage/format";
import { PricesDialog } from "@/components/usage/prices-dialog";
import { presetRange, RangePicker, type UsageRange } from "@/components/usage/range-picker";
import { RateLimitMeters } from "@/components/usage/rate-limits";
import { TopSessionsTable } from "@/components/usage/top-sessions";
import { UnpricedNote, UsageTotals } from "@/components/usage/totals";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useSnapshotData } from "@/lib/queries";
import { PageHeader } from "../page-header";
import { SpendCard } from "./spend-card";

type Filters = Pick<UsageQuery, "projectId" | "provider" | "model" | "role" | "source">;
type Filter = { field: keyof Filters; value: string; label: string };

const FIELD_OF: Record<UsageDimension, keyof Filters> = {
  provider: "provider",
  model: "model",
  project: "projectId",
  role: "role",
  source: "source",
};
const FIELD_NAME_KEYS: Record<keyof Filters, MessageKey> = {
  provider: "reports.field.provider",
  model: "reports.field.model",
  projectId: "reports.field.projectId",
  role: "reports.field.role",
  source: "reports.field.source",
};

function toQuery(range: UsageRange, filters: Filter[]): UsageQuery {
  const extra: Record<string, string> = {};
  for (const f of filters) extra[f.field] = f.value;
  return { from: range.from, to: range.to, ...(extra as Filters) };
}

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section className="space-y-3">
      <h2 className="t-title text-fg">{title}</h2>
      {children}
    </section>
  );
}

/** Usage and cost reports (§12.6): totals, daily charts, breakdowns, limits and budgets. */
export function ReportsPage({ projectId }: { projectId?: string }) {
  const api = useUsageApi();
  const { t } = useI18n();
  const router = useRouter({ warn: false });
  const navigate = useNavigate();
  const projectName = useSnapshotData(
    (s) => s.projects.find((p) => p.id === projectId)?.name,
    undefined,
  );
  const [range, setRange] = useState<UsageRange>(() => presetRange("30d"));
  const [filters, setFilters] = useState<Filter[]>(() =>
    projectId
      ? [
          {
            field: "projectId",
            value: projectId,
            label: projectName ?? t("reports.field.projectId"),
          },
        ]
      : [],
  );
  const [dimension, setDimension] = useState<UsageDimension>("model");
  const [metric, setMetric] = useState<ChartMetric>("cost");
  const [drill, setDrill] = useState<DrillTarget | null>(null);
  const [runGroup, setRunGroup] = useState<AfRunGroupBy>("af_run");
  const query = toQuery(range, filters);
  const report = useUsageReport(query);
  const breakdown = useUsageBreakdown({
    ...query,
    groupBy: runGroup,
  });
  const drillQuery = drill
    ? {
        ...query,
        from: drill.day,
        to: drill.day,
        ...(drill.key && drill.key !== "__other" ? { [FIELD_OF[drill.dimension]]: drill.key } : {}),
      }
    : null;
  const drilled = useUsageReport(drillQuery);
  const limits = useRateLimits();
  const data = report.data;

  const pick = (key: string) => {
    const series = data?.series[dimension].find((s) => s.key === key);
    const field = FIELD_OF[dimension];
    setFilters((fs) => [
      ...fs.filter((f) => f.field !== field),
      { field, value: key, label: series?.label ?? key },
    ]);
    setDrill(null);
  };

  const handleBack = () => {
    if (router?.history.canGoBack()) {
      router.history.back();
      return;
    }
    if (projectId) {
      void navigate({ to: "/projects/$projectId", params: { projectId } });
      return;
    }
    void navigate({ to: "/" });
  };

  return (
    <>
      <PageHeader
        onBack={handleBack}
        icon={<ChartColumnBig />}
        title={t("reports.title")}
        meta={
          data ? `${shortDay(range.from)} – ${shortDay(range.to)} · ${data.timezone}` : undefined
        }
        actions={
          <>
            <PricesDialog />
            <Button
              variant="outline"
              size="sm"
              className="h-8 gap-1.5 text-xs max-sm:size-11 max-sm:px-0"
              asChild
            >
              <a href={api.csvUrl(query)} download aria-label={t("reports.exportCsv")}>
                <Download className="size-3.5" aria-hidden="true" />
                <span className="max-sm:sr-only">{t("reports.exportCsv")}</span>
              </a>
            </Button>
          </>
        }
      />
      <div className="min-h-0 flex-1 overflow-y-auto scroll-pb-14 scroll-thin">
        <div
          className="mx-auto w-full max-w-280 space-y-6 px-6 pt-6 pb-[var(--s8u)]"
          data-testid="reports-page"
        >
          <div className="flex flex-wrap items-center gap-2">
            <RangePicker
              value={range}
              onChange={(r) => {
                setRange(r);
                setDrill(null);
              }}
            />
            {filters.map((f) => {
              const fieldName = t(FIELD_NAME_KEYS[f.field]);
              return (
                <button
                  key={f.field}
                  type="button"
                  onClick={() => setFilters((fs) => fs.filter((x) => x.field !== f.field))}
                  aria-label={t("reports.removeFilter", { field: fieldName, label: f.label })}
                  className="chip h-7 pr-2 pl-3"
                >
                  <span className="text-fg4">{fieldName}</span>
                  <span className="font-semibold text-fg">{f.label}</span>
                  <X className="size-3 text-fg3" />
                </button>
              );
            })}
          </div>

          {data && isApiEquivalent(data.billing) && (
            <div
              data-testid="usage-api-equivalent-banner"
              className="card flex items-start gap-2.5 px-4 py-3 text-xs text-fg2 shadow-[inset_0_1px_0_var(--hl),inset_0_0_0_1px_color-mix(in_oklch,var(--running)_28%,transparent)]"
            >
              <DsIcon name="info" size={15} className="mt-0.5 shrink-0 text-[var(--running)]" />
              <p>
                {t("reports.apiEqBefore")}{" "}
                <strong className="font-semibold text-fg">{t("reports.apiEqStrong")}</strong>
                {t("reports.apiEqAfter")}
              </p>
            </div>
          )}

          {!data ? (
            report.isError ? (
              <EmptyState
                icon={<ChartColumnBig />}
                title={t("reports.loadError")}
                className="py-20"
              >
                {report.error.message}
              </EmptyState>
            ) : (
              <div className="space-y-3">
                <div className="grid grid-cols-2 gap-3 md:grid-cols-5">
                  {[0, 1, 2, 3, 4].map((i) => (
                    <Skeleton key={i} className="h-22 rounded-xl" />
                  ))}
                </div>
                <Skeleton className="h-96 rounded-xl" />
              </div>
            )
          ) : (
            <div className={report.isPlaceholderData ? "space-y-6 opacity-60" : "space-y-6"}>
              <UsageTotals report={data} />
              <UnpricedNote report={data} />
              <SpendCard
                report={data}
                dimension={dimension}
                metric={metric}
                onDimension={setDimension}
                onMetric={setMetric}
                onDrill={setDrill}
                onPick={pick}
              />
              <AfRunBreakdownCard
                breakdown={breakdown.data}
                groupBy={runGroup}
                onGroupBy={setRunGroup}
                isError={breakdown.isError}
                errorMessage={
                  breakdown.error instanceof Error ? breakdown.error.message : undefined
                }
              />
              {drill && (
                <section className="card overflow-hidden border-[color-mix(in_oklch,var(--running)_40%,var(--line))]">
                  <div className="flex items-center gap-2 border-b border-line px-4 py-3">
                    <h2 className="t-ui font-semibold text-fg">
                      {t("reports.sessionsBehind", { day: longDay(drill.day), label: drill.label })}
                    </h2>
                    <Button
                      variant="ghost"
                      size="icon-xs"
                      className="ml-auto"
                      aria-label={t("reports.close")}
                      onClick={() => setDrill(null)}
                    >
                      <X />
                    </Button>
                  </div>
                  <div className="overflow-x-auto">
                    <TopSessionsTable sessions={drilled.data?.topSessions ?? []} limit={25} />
                  </div>
                </section>
              )}
              <Section title={t("reports.subscriptionLimits")}>
                <RateLimitMeters data={limits.data} />
              </Section>
              <div className="grid grid-cols-[minmax(0,1fr)] gap-6 lg:grid-cols-[minmax(0,1.7fr)_minmax(0,1fr)]">
                <Section title={t("reports.topSessions")}>
                  <div className="card overflow-x-auto">
                    <TopSessionsTable sessions={data.topSessions} />
                  </div>
                </Section>
                <div className="space-y-6">
                  <Section title={t("reports.backgroundWork")}>
                    <AutomationSpend report={data} />
                  </Section>
                  <BudgetsPanel />
                </div>
              </div>
            </div>
          )}
        </div>
      </div>
    </>
  );
}

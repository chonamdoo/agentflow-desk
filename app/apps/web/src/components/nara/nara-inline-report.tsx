import type { AssistantGenuiBlock } from "@codeden/contracts";
import { useMemo } from "react";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { NaraNum } from "./nara-num";
import {
  barBpsPercent,
  formatReportDelta,
  formatReportDeltaPct,
  formatReportNumber,
  type ParsedReportEntry,
  parseReportEntry,
  REPORT_BAR_BPS_MAX,
  type ReportTableData,
  type ReportV1ComparisonData,
  type ReportV1KpiData,
  type ReportV1ProgressData,
} from "./report-v1";

const SCALE_TICKS = [25, 50, 75] as const;

interface ReportLabels {
  readonly region: string;
  readonly keyMetrics: string;
  readonly comparison: string;
  readonly progress: string;
  readonly table: string;
  readonly fallbackMeta: string;
  readonly sourcePrefix: string;
  readonly asOfPrefix: string;
  readonly unitPrefix: string;
  readonly baselinePrefix: string;
  readonly relativeSize: string;
  readonly maxReference: string;
}

const REPORT_LABELS: Record<"ko" | "en", ReportLabels> = {
  ko: {
    region: "보고서",
    keyMetrics: "핵심 수치",
    comparison: "항목 비교",
    progress: "진행률",
    table: "표",
    fallbackMeta: "기본 표로 표시",
    sourcePrefix: "출처",
    asOfPrefix: "기준",
    unitPrefix: "단위",
    baselinePrefix: "기준",
    relativeSize: "상대 크기",
    maxReference: "최대값 기준선",
  },
  en: {
    region: "Report",
    keyMetrics: "Key metrics",
    comparison: "Comparison",
    progress: "Progress",
    table: "Table",
    fallbackMeta: "Shown as table",
    sourcePrefix: "Source",
    asOfPrefix: "As of",
    unitPrefix: "Unit",
    baselinePrefix: "Baseline",
    relativeSize: "Relative size",
    maxReference: "Max reference",
  },
};

function uniqueKeys(items: readonly string[]): string[] {
  const seen = new Map<string, number>();
  return items.map((raw) => {
    const count = (seen.get(raw) ?? 0) + 1;
    seen.set(raw, count);
    return count === 1 ? raw : `${raw}#${count}`;
  });
}

function formatAsOfText(asOf: string, lang: "ko" | "en"): string {
  const parsed = Date.parse(asOf);
  if (Number.isNaN(parsed)) return asOf;
  try {
    return new Intl.DateTimeFormat(lang === "en" ? "en-US" : "ko-KR", {
      year: "numeric",
      month: "numeric",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
      hour12: false,
    }).format(new Date(parsed));
  } catch {
    return asOf;
  }
}

function ReportHeader({ title, meta }: { title: string; meta?: string }) {
  if (!title && !meta) return null;
  return (
    <div className="mb-2.5 flex min-w-0 flex-wrap items-baseline justify-between gap-x-2 gap-y-0.5">
      {title && (
        <h3 className="min-w-0 break-words text-[length:var(--t-ui)] font-semibold text-[var(--fg)]">
          {title}
        </h3>
      )}
      {meta && (
        <span className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg3)]">{meta}</span>
      )}
    </div>
  );
}

function ReportSourceFooter({
  source,
  asOf,
  lang,
  labels,
}: {
  source: string;
  asOf?: string;
  lang: "ko" | "en";
  labels: ReportLabels;
}) {
  return (
    <div className="mt-2.5 flex min-w-0 flex-wrap items-center justify-between gap-x-3 gap-y-0.5 border-t border-[var(--line)] pt-2 text-[length:var(--t-2xs)] text-[var(--fg3)]">
      <span className="min-w-0 break-words">
        {labels.sourcePrefix}: {source}
      </span>
      {asOf && (
        <time dateTime={asOf} title={asOf} className="shrink-0 tabular-nums text-[var(--fg4)]">
          {labels.asOfPrefix} {formatAsOfText(asOf, lang)}
        </time>
      )}
    </div>
  );
}

function ReportKpiSection({
  blockId,
  title,
  data,
  labels,
}: {
  blockId: string;
  title: string;
  data: ReportV1KpiData;
  labels: ReportLabels;
}) {
  const itemKeys = uniqueKeys(data.items.map((item) => item.label));
  const gridCols =
    data.items.length === 1
      ? "grid-cols-1"
      : data.items.length === 2
        ? "grid-cols-2"
        : data.items.length === 3
          ? "grid-cols-2 lg:grid-cols-3"
          : "grid-cols-2 lg:grid-cols-4";

  return (
    <section
      data-testid="nara-report-kpi"
      data-report-block-id={blockId}
      data-report-role="kpi"
      aria-label={title || labels.keyMetrics}
      className="min-w-0 max-w-full rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--card)] p-3"
    >
      <ReportHeader title={title} />
      <div className={cn("grid min-w-0 gap-2", gridCols)}>
        {data.items.map((item, idx) => {
          const compareParts: string[] = [];
          if (item.baseline !== undefined) {
            compareParts.push(
              `${labels.baselinePrefix} ${formatReportNumber(item.baseline)} ${item.unit}`,
            );
          }
          if (item.delta !== undefined) {
            compareParts.push(formatReportDelta(item.delta, item.unit));
          }
          if (item.deltaPct !== undefined) {
            compareParts.push(formatReportDeltaPct(item.deltaPct));
          }
          return (
            <NaraNum
              key={itemKeys[idx]}
              label={item.label}
              value={formatReportNumber(item.value)}
              unit={item.unit}
              compareLabel={compareParts.length > 0 ? compareParts.join(" · ") : undefined}
              className="rounded-[var(--r-md)] bg-[var(--s2)] p-2.5 [overflow-wrap:anywhere]"
            />
          );
        })}
      </div>
    </section>
  );
}

function ReportComparisonSection({
  blockId,
  title,
  data,
  labels,
}: {
  blockId: string;
  title: string;
  data: ReportV1ComparisonData;
  labels: ReportLabels;
}) {
  const itemKeys = uniqueKeys(data.items.map((item) => item.label));

  return (
    <section
      data-testid="nara-report-comparison"
      data-report-block-id={blockId}
      data-report-role="comparison"
      aria-label={title || labels.comparison}
      className="min-w-0 max-w-full rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--card)] p-3"
    >
      <ReportHeader title={title} meta={`${labels.unitPrefix}: ${data.unit}`} />
      <ul className="grid min-w-0 gap-2.5">
        {data.items.map((item, idx) => {
          const widthPct = barBpsPercent(item.barBps);
          const valueText = `${formatReportNumber(item.value)} ${data.unit}`;
          return (
            <li key={itemKeys[idx]} className="min-w-0">
              <div className="mb-1 flex min-w-0 flex-wrap items-baseline justify-between gap-x-2 gap-y-0.5 text-[length:var(--t-ui)]">
                <span className="min-w-0 break-words text-[var(--fg2)]">{item.label}</span>
                <span className="shrink-0 font-semibold tabular-nums text-[var(--fg)]">
                  {valueText}
                </span>
              </div>
              <div
                aria-hidden="true"
                className="relative h-2.5 w-full overflow-hidden rounded-[var(--r-pill)] bg-[var(--s3)]"
              >
                {SCALE_TICKS.map((tick) => (
                  <span
                    key={tick}
                    className="pointer-events-none absolute inset-y-0 w-px bg-[var(--line-2)] opacity-50"
                    style={{ left: `${tick}%` }}
                  />
                ))}
                <span
                  className="pointer-events-none absolute inset-y-0 right-0 w-0.5 bg-[var(--fg3)] opacity-60"
                  data-report-target-marker="true"
                />
                <div
                  className="relative h-full rounded-[var(--r-pill)] bg-[var(--fg2)]"
                  style={{ width: `${widthPct}%` }}
                  data-bar-bps={item.barBps}
                />
              </div>
            </li>
          );
        })}
      </ul>
      <div className="mt-2 flex min-w-0 flex-wrap items-center justify-between gap-x-2 gap-y-1 text-[length:var(--t-2xs)] text-[var(--fg4)] tabular-nums">
        <span>0 {data.unit}</span>
        <span className="inline-flex items-center gap-1.5">
          <span
            className="inline-block h-2 w-3 rounded-[var(--r-xs)] bg-[var(--fg2)]"
            aria-hidden="true"
          />
          <span>{labels.relativeSize}</span>
          <span className="inline-block h-2.5 w-0.5 bg-[var(--fg3)]" aria-hidden="true" />
          <span>{labels.maxReference}</span>
        </span>
      </div>
    </section>
  );
}

function ReportProgressSection({
  blockId,
  title,
  data,
  labels,
}: {
  blockId: string;
  title: string;
  data: ReportV1ProgressData;
  labels: ReportLabels;
}) {
  const itemKeys = uniqueKeys(data.items.map((item) => item.label));

  return (
    <section
      data-testid="nara-report-progress"
      data-report-block-id={blockId}
      data-report-role="progress"
      aria-label={title || labels.progress}
      className="min-w-0 max-w-full rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--card)] p-3"
    >
      <ReportHeader title={title} />
      <ul className="grid min-w-0 gap-2.5">
        {data.items.map((item, idx) => {
          const widthPct = barBpsPercent(item.barBps);
          return (
            <li key={itemKeys[idx]} className="min-w-0">
              <div className="mb-1 flex min-w-0 flex-wrap items-baseline justify-between gap-x-2 gap-y-0.5 text-[length:var(--t-ui)]">
                <span className="min-w-0 break-words text-[var(--fg2)]">{item.label}</span>
                <span className="shrink-0 font-semibold tabular-nums text-[var(--fg)]">
                  {item.display}
                </span>
              </div>
              <div
                role="progressbar"
                aria-label={item.label}
                aria-valuemin={0}
                aria-valuemax={REPORT_BAR_BPS_MAX}
                aria-valuenow={item.barBps}
                aria-valuetext={item.display}
                className="h-2 w-full overflow-hidden rounded-[var(--r-pill)] bg-[var(--s3)]"
              >
                <div
                  className="h-full rounded-[var(--r-pill)] bg-[var(--fg2)]"
                  style={{ width: `${widthPct}%` }}
                  data-bar-bps={item.barBps}
                />
              </div>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

function ReportTableView({
  testId,
  blockId,
  reportRole,
  table,
  meta,
  labels,
}: {
  testId: string;
  blockId: string;
  reportRole: string;
  table: ReportTableData;
  meta?: string;
  labels: ReportLabels;
}) {
  const columnKeys = uniqueKeys(table.columns);
  const rowKeys = uniqueKeys(table.rows.map((row) => row.join("\u001f")));

  return (
    <section
      data-testid={testId}
      data-report-block-id={blockId}
      data-report-role={reportRole}
      aria-label={table.title || labels.table}
      className="min-w-0 max-w-full rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--card)] p-3"
    >
      <ReportHeader title={table.title} meta={meta} />
      <div className="min-w-0 max-w-full overflow-x-auto rounded-[var(--r-md)] border border-[var(--line)]">
        <table className="w-max min-w-full border-collapse text-left text-[length:var(--t-ui)]">
          <thead>
            <tr className="bg-[var(--s2)] text-[var(--fg2)]">
              {table.columns.map((column, colIdx) => (
                <th
                  key={columnKeys[colIdx]}
                  scope="col"
                  className="whitespace-nowrap px-2.5 py-2 font-semibold"
                >
                  {column}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {table.rows.map((row, rowIdx) => (
              <tr key={rowKeys[rowIdx]} className="border-t border-[var(--line)] text-[var(--fg)]">
                {row.map((cell, colIdx) => {
                  const isLongCell = cell.length > 20;
                  return (
                    <td
                      key={`${rowKeys[rowIdx]}:${columnKeys[colIdx]}`}
                      className={cn(
                        "px-2.5 py-2 align-top tabular-nums",
                        isLongCell
                          ? "min-w-[14rem] max-w-[22rem] whitespace-normal [overflow-wrap:anywhere]"
                          : "whitespace-nowrap",
                      )}
                    >
                      {cell}
                    </td>
                  );
                })}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}

function renderParsedEntry(
  entry: ParsedReportEntry,
  showFooter: boolean,
  lang: "ko" | "en",
  labels: ReportLabels,
) {
  if (entry.kind === "fallback_table") {
    return (
      <ReportTableView
        key={entry.blockId}
        testId="nara-report-fallback-table"
        blockId={entry.blockId}
        reportRole="fallback_table"
        table={{ title: entry.title, columns: entry.columns, rows: entry.rows }}
        meta={labels.fallbackMeta}
        labels={labels}
      />
    );
  }
  const body = (() => {
    switch (entry.report.role) {
      case "kpi":
        return (
          <ReportKpiSection
            blockId={entry.blockId}
            title={entry.title}
            data={entry.report}
            labels={labels}
          />
        );
      case "comparison":
        return (
          <ReportComparisonSection
            blockId={entry.blockId}
            title={entry.title}
            data={entry.report}
            labels={labels}
          />
        );
      case "progress":
        return (
          <ReportProgressSection
            blockId={entry.blockId}
            title={entry.title}
            data={entry.report}
            labels={labels}
          />
        );
      case "table":
        if (!entry.table) return null;
        return (
          <ReportTableView
            testId="nara-report-table"
            blockId={entry.blockId}
            reportRole="table"
            table={entry.table}
            labels={labels}
          />
        );
    }
  })();
  if (!body) return null;
  if (!showFooter) {
    return <div key={entry.blockId}>{body}</div>;
  }
  return (
    <div key={entry.blockId} className="min-w-0">
      {body}
      <ReportSourceFooter
        source={entry.report.source}
        asOf={entry.report.asOf}
        lang={lang}
        labels={labels}
      />
    </div>
  );
}

export function NaraInlineReportGroup({
  blocks,
  className,
}: {
  blocks: readonly AssistantGenuiBlock[];
  className?: string;
}) {
  const { lang } = useI18n();
  const locale: "ko" | "en" = lang === "en" ? "en" : "ko";
  const labels = REPORT_LABELS[locale];

  const parsed = useMemo(
    () =>
      blocks
        .map((block) => parseReportEntry(block))
        .filter((item): item is ParsedReportEntry => item !== null),
    [blocks],
  );

  if (parsed.length === 0) return null;

  const reportItems = parsed.filter(
    (p): p is Extract<ParsedReportEntry, { kind: "report" }> => p.kind === "report",
  );
  const sources = Array.from(new Set(reportItems.map((p) => p.report.source)));
  const asOfValues = Array.from(
    new Set(
      reportItems.map((p) => p.report.asOf).filter((value): value is string => Boolean(value)),
    ),
  );
  const useSharedFooter = reportItems.length > 0 && sources.length === 1 && asOfValues.length <= 1;
  const sharedSource = useSharedFooter ? sources[0] : undefined;
  const sharedAsOf = useSharedFooter ? asOfValues[0] : undefined;

  return (
    <section
      data-testid="nara-inline-report-group"
      data-report-count={parsed.length}
      aria-label={labels.region}
      className={cn("mb-3 flex min-w-0 max-w-full flex-col gap-2.5", className)}
    >
      {parsed.map((entry) => renderParsedEntry(entry, !useSharedFooter, locale, labels))}
      {sharedSource && (
        <ReportSourceFooter source={sharedSource} asOf={sharedAsOf} lang={locale} labels={labels} />
      )}
    </section>
  );
}

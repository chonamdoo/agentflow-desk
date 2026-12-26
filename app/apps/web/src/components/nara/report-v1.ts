import type { AssistantGenuiBlock } from "@codeden/contracts";
import { z } from "zod";

const REPORT_V1_PRESENTATION = "report.v1";
const REPORT_PRESENTATION_PREFIX = "report.";
export const REPORT_BAR_BPS_MAX = 10_000;
const REPORT_KPI_MAX_ABS = 1_000_000_000_000;
const REPORT_PROGRESS_MAX_TOTAL = 1_000_000_000;
const REPORT_CATALOG_ID = "agentflow.a2ui.v1";
const REPORT_A2UI_VERSION = "1.0";

const BarBpsSchema = z.int().min(0).max(REPORT_BAR_BPS_MAX);

const ReportCommonShape = {
  source: z.string().min(1).max(120),
  asOf: z.string().min(1).max(35).optional(),
};

const KpiItemSchema = z
  .object({
    label: z.string().min(1).max(40),
    value: z.number().finite().min(-REPORT_KPI_MAX_ABS).max(REPORT_KPI_MAX_ABS),
    unit: z.string().min(1).max(16),
    baseline: z.number().finite().min(-REPORT_KPI_MAX_ABS).max(REPORT_KPI_MAX_ABS).optional(),
    delta: z.number().finite().optional(),
    deltaPct: z.number().finite().optional(),
  })
  .strict()
  .superRefine((item, ctx) => {
    if (item.baseline === undefined) {
      if (item.delta !== undefined || item.deltaPct !== undefined) {
        ctx.addIssue({
          code: "custom",
          message: "delta and deltaPct must be omitted when baseline is missing",
        });
      }
      return;
    }
    if (item.baseline <= 0 && item.deltaPct !== undefined) {
      ctx.addIssue({
        code: "custom",
        message: "deltaPct must be omitted when baseline is non-positive",
      });
    }
  });

const ComparisonItemSchema = z
  .object({
    label: z.string().min(1).max(40),
    value: z.number().finite().min(0).max(REPORT_KPI_MAX_ABS),
    barBps: BarBpsSchema,
  })
  .strict();

function computeProgressBarBps(current: number, total: number): number {
  if (current === total) return REPORT_BAR_BPS_MAX;
  const floored = Number((BigInt(current) * BigInt(REPORT_BAR_BPS_MAX)) / BigInt(total));
  return Math.min(REPORT_BAR_BPS_MAX - 1, Math.max(0, floored));
}

function formatProgressPercent(barBps: number): string {
  const whole = Math.floor(barBps / 100);
  const frac = barBps % 100;
  if (frac === 0) return `${whole}%`;
  const fracText = String(frac).padStart(2, "0").replace(/0+$/, "");
  return `${whole}.${fracText}%`;
}

function computeComparisonBarBps(value: number, maxValue: number): number {
  if (maxValue <= 0) return 0;
  return Math.floor((value * REPORT_BAR_BPS_MAX) / maxValue + 0.5);
}

const ProgressItemSchema = z
  .object({
    label: z.string().min(1).max(40),
    current: z.int().min(0).max(REPORT_PROGRESS_MAX_TOTAL),
    total: z.int().min(1).max(REPORT_PROGRESS_MAX_TOTAL),
    barBps: BarBpsSchema,
    display: z.string().min(1).max(80),
    isComplete: z.boolean(),
  })
  .strict()
  .superRefine((item, ctx) => {
    if (item.current > item.total) {
      ctx.addIssue({ code: "custom", message: "progress current exceeds total" });
      return;
    }
    const expectedBarBps = computeProgressBarBps(item.current, item.total);
    if (item.barBps !== expectedBarBps) {
      ctx.addIssue({ code: "custom", message: "progress barBps mismatch" });
      return;
    }
    const expectedComplete = item.current === item.total;
    if (item.isComplete !== expectedComplete) {
      ctx.addIssue({ code: "custom", message: "progress isComplete mismatch" });
      return;
    }
    const expectedDisplay = `${item.current}/${item.total} · ${formatProgressPercent(expectedBarBps)}`;
    if (item.display !== expectedDisplay) {
      ctx.addIssue({ code: "custom", message: "progress display mismatch" });
    }
  });

const ReportV1KpiSchema = z
  .object({
    role: z.literal("kpi"),
    ...ReportCommonShape,
    items: z.array(KpiItemSchema).min(1).max(4),
  })
  .strict();

const ReportV1ComparisonSchema = z
  .object({
    role: z.literal("comparison"),
    ...ReportCommonShape,
    unit: z.string().min(1).max(16),
    barBps: z.array(BarBpsSchema).min(2).max(8),
    items: z.array(ComparisonItemSchema).min(2).max(8),
  })
  .strict()
  .superRefine((data, ctx) => {
    if (data.barBps.length !== data.items.length) {
      ctx.addIssue({ code: "custom", message: "comparison barBps length mismatch" });
      return;
    }
    const labels = new Set<string>();
    const maxValue = Math.max(...data.items.map((item) => item.value));
    for (const [index, item] of data.items.entries()) {
      if (data.barBps[index] !== item.barBps) {
        ctx.addIssue({ code: "custom", message: "comparison barBps value mismatch" });
        return;
      }
      const expectedBarBps = computeComparisonBarBps(item.value, maxValue);
      if (Math.abs(item.barBps - expectedBarBps) > 1) {
        ctx.addIssue({ code: "custom", message: "comparison barBps formula mismatch" });
        return;
      }
      if (labels.has(item.label)) {
        ctx.addIssue({ code: "custom", message: "duplicate comparison label" });
        return;
      }
      labels.add(item.label);
    }
  });

const ReportV1ProgressSchema = z
  .object({
    role: z.literal("progress"),
    ...ReportCommonShape,
    barBps: z.array(BarBpsSchema).min(1).max(6),
    items: z.array(ProgressItemSchema).min(1).max(6),
  })
  .strict()
  .superRefine((data, ctx) => {
    if (data.barBps.length !== data.items.length) {
      ctx.addIssue({ code: "custom", message: "progress barBps length mismatch" });
      return;
    }
    for (const [index, item] of data.items.entries()) {
      if (data.barBps[index] !== item.barBps) {
        ctx.addIssue({ code: "custom", message: "progress barBps value mismatch" });
        return;
      }
    }
  });

const ReportV1TableSchema = z
  .object({
    role: z.literal("table"),
    ...ReportCommonShape,
  })
  .strict();

const ReportV1DataSchema = z.discriminatedUnion("role", [
  ReportV1KpiSchema,
  ReportV1ComparisonSchema,
  ReportV1ProgressSchema,
  ReportV1TableSchema,
]);

export type ReportV1Data = z.infer<typeof ReportV1DataSchema>;
export type ReportV1KpiData = z.infer<typeof ReportV1KpiSchema>;
export type ReportV1ComparisonData = z.infer<typeof ReportV1ComparisonSchema>;
export type ReportV1ProgressData = z.infer<typeof ReportV1ProgressSchema>;
export type ReportV1TableMeta = z.infer<typeof ReportV1TableSchema>;

const FallbackTableBlockSchema = z.object({
  kind: z.literal("table"),
  title: z.string().optional(),
  columns: z.array(z.string()).min(1),
  rows: z.array(z.array(z.string())).min(1),
});

const StrictReportTableBlockSchema = z
  .object({
    kind: z.literal("table"),
    title: z.string().max(120).optional(),
    columns: z.array(z.string().min(1).max(24)).min(1).max(6),
    rows: z
      .array(z.array(z.string().max(96)))
      .min(1)
      .max(12),
  })
  .superRefine((table, ctx) => {
    if (new Set(table.columns).size !== table.columns.length) {
      ctx.addIssue({ code: "custom", message: "duplicate table column" });
      return;
    }
    for (const row of table.rows) {
      if (row.length !== table.columns.length) {
        ctx.addIssue({ code: "custom", message: "table row length mismatch" });
        return;
      }
    }
  });

export interface ReportTableData {
  readonly title: string;
  readonly columns: readonly string[];
  readonly rows: readonly (readonly string[])[];
}

export type ParsedReportEntry =
  | {
      readonly kind: "report";
      readonly blockId: string;
      readonly fenceIndex: number;
      readonly title: string;
      readonly report: ReportV1Data;
      readonly table: ReportTableData | null;
    }
  | {
      readonly kind: "fallback_table";
      readonly blockId: string;
      readonly fenceIndex: number;
      readonly presentation: string;
      readonly title: string;
      readonly columns: readonly string[];
      readonly rows: readonly (readonly string[])[];
      readonly reason: "unknown_presentation" | "unknown_role" | "invalid_report";
    };

const KNOWN_REPORT_ROLES = new Set(["kpi", "comparison", "progress", "table"]);

function isReportPresentation(entry: AssistantGenuiBlock): boolean {
  return (
    typeof entry.presentation === "string" &&
    entry.presentation.startsWith(REPORT_PRESENTATION_PREFIX)
  );
}

export function clampBarBps(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.min(REPORT_BAR_BPS_MAX, Math.max(0, Math.round(value)));
}

export function barBpsPercent(value: number): number {
  return clampBarBps(value) / 100;
}

export function formatReportNumber(value: number): string {
  if (!Number.isFinite(value)) return "—";
  return Object.is(value, -0) ? "0" : String(value);
}

export function formatReportDelta(value: number, unit: string): string {
  const normalized = Object.is(value, -0) ? 0 : value;
  const sign = normalized > 0 ? "+" : "";
  return `${sign}${formatReportNumber(normalized)} ${unit}`;
}

export function formatReportDeltaPct(value: number): string {
  const normalized = Object.is(value, -0) ? 0 : value;
  const sign = normalized > 0 ? "+" : "";
  return `${sign}${normalized.toFixed(1)}%`;
}

export function partitionAssistantGenuiBlocks(blocks: readonly AssistantGenuiBlock[] | undefined): {
  readonly reportBlocks: readonly AssistantGenuiBlock[];
  readonly decisionBlocks: readonly AssistantGenuiBlock[];
} {
  const reportBlocks: AssistantGenuiBlock[] = [];
  const decisionBlocks: AssistantGenuiBlock[] = [];
  const seenReportIds = new Set<string>();
  for (const entry of blocks ?? []) {
    if (isReportPresentation(entry)) {
      if (!seenReportIds.has(entry.blockId)) {
        seenReportIds.add(entry.blockId);
        reportBlocks.push(entry);
      }
      continue;
    }
    decisionBlocks.push(entry);
  }
  return { reportBlocks, decisionBlocks };
}

function readDataModelTitle(entry: AssistantGenuiBlock): string {
  const model = entry.a2ui?.dataModel;
  if (model && typeof model === "object" && !Array.isArray(model)) {
    const title = (model as Record<string, unknown>).title;
    if (typeof title === "string" && title.trim().length > 0) {
      return title.trim();
    }
  }
  const blockTitle = entry.block.title;
  return typeof blockTitle === "string" ? blockTitle.trim() : "";
}

function toFallbackTable(
  entry: AssistantGenuiBlock,
  reason: "unknown_presentation" | "unknown_role" | "invalid_report",
): ParsedReportEntry | null {
  const parsedTable = FallbackTableBlockSchema.safeParse(entry.block);
  if (!parsedTable.success) return null;
  const columnCount = parsedTable.data.columns.length;
  const rows = parsedTable.data.rows.map((row) => {
    if (row.length === columnCount) return row;
    if (row.length > columnCount) return row.slice(0, columnCount);
    return [...row, ...Array<string>(columnCount - row.length).fill("")];
  });
  return {
    kind: "fallback_table",
    blockId: entry.blockId,
    fenceIndex: entry.fenceIndex,
    presentation: entry.presentation ?? "",
    title: parsedTable.data.title?.trim() || readDataModelTitle(entry),
    columns: parsedTable.data.columns,
    rows,
    reason,
  };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}

export function parseReportEntry(entry: AssistantGenuiBlock): ParsedReportEntry | null {
  if (!isReportPresentation(entry)) return null;
  if (entry.presentation !== REPORT_V1_PRESENTATION) {
    return toFallbackTable(entry, "unknown_presentation");
  }
  const a2ui = entry.a2ui;
  if (
    !isRecord(a2ui) ||
    a2ui.catalogId !== REPORT_CATALOG_ID ||
    a2ui.version !== REPORT_A2UI_VERSION
  ) {
    return toFallbackTable(entry, "invalid_report");
  }
  const dataModel = a2ui.dataModel;
  const rawReport = isRecord(dataModel) ? dataModel.report : undefined;
  if (!isRecord(rawReport)) {
    return toFallbackTable(entry, "invalid_report");
  }
  const rawRole = rawReport.role;
  if (typeof rawRole !== "string" || !KNOWN_REPORT_ROLES.has(rawRole)) {
    return toFallbackTable(entry, "unknown_role");
  }
  const parsedReport = ReportV1DataSchema.safeParse(rawReport);
  if (!parsedReport.success) {
    return toFallbackTable(entry, "invalid_report");
  }
  const report = parsedReport.data;
  const title = readDataModelTitle(entry);
  if (report.role === "table") {
    const strictTable = StrictReportTableBlockSchema.safeParse(entry.block);
    if (!strictTable.success) {
      return toFallbackTable(entry, "invalid_report");
    }
    return {
      kind: "report",
      blockId: entry.blockId,
      fenceIndex: entry.fenceIndex,
      title: strictTable.data.title?.trim() || title,
      report,
      table: {
        title: strictTable.data.title?.trim() || title,
        columns: strictTable.data.columns,
        rows: strictTable.data.rows,
      },
    };
  }
  return {
    kind: "report",
    blockId: entry.blockId,
    fenceIndex: entry.fenceIndex,
    title,
    report,
    table: null,
  };
}

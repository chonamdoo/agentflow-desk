import type { HtmlResultPreview } from "@codeden/contracts";
import {
  AlertTriangle,
  Check,
  ChevronDown,
  ChevronRight,
  ChevronUp,
  Copy,
  Download,
  File as FileIcon,
  FileText,
  Grid2x2,
  ImageOff,
  List,
  Maximize2,
  Minus,
  Plus,
  RefreshCw,
  Search,
  ShieldAlert,
  X,
} from "lucide-react";
import { type ReactNode, useCallback, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { SafeHtmlPreviewBody } from "@/components/ui/html-preview-body";
import { Input } from "@/components/ui/input";
import type { FileMetaResponse, GalleryItem, ViewerKind } from "@/lib/file-viewer-api";
import {
  analyzeJsonText,
  buildSafeSvgDataUrl,
  buildSandboxedHtmlSrcDoc,
  findLineMatches,
  formatCellValue,
  formatFileSize,
  isNotebookPath,
  isTsvFile,
  parseCsvRfc4180,
  parseSafeChartDocument,
  parseSafeMarkdownBlocks,
  parseSafeNotebook,
  type SafeChartDocument,
  type SafeNotebookDocument,
  tokenizeSafeMarkdownInline,
} from "@/lib/file-viewer-parsers";
import { useFileViewerI18n } from "@/lib/i18n/messages/file-viewer-messages";
import { cn } from "@/lib/utils";
import { useResolvedTheme } from "@/stores/theme";

export interface FileViewerProps {
  readonly status:
    | "idle"
    | "loading"
    | "executable_gate"
    | "ready"
    | "forbidden"
    | "changed"
    | "not_found"
    | "too_large"
    | "unsupported"
    | "error";
  readonly meta?: FileMetaResponse | null;
  readonly textContent?: string | null;
  readonly previewMarkup?: string | null;
  readonly htmlPreview?: HtmlResultPreview | null;
  readonly objectUrl?: string | null;
  readonly verifiedMime?: string | null;
  readonly errorMessage?: string | null;
  readonly galleryItems?: readonly GalleryItem[];
  readonly galleryTruncated?: boolean;
  readonly galleryViewMode?: "list" | "grid";
  readonly onGalleryViewModeChange?: (mode: "list" | "grid") => void;
  readonly onSelectGalleryItem?: (item: GalleryItem) => void;
  readonly onOpenLightbox?: (index: number) => void;
  readonly onReload?: () => void;
  readonly onCancelExecutable?: () => void;
  readonly onAllowExecutable?: () => void;
  readonly onDownload?: () => void;
  readonly allowDownload?: boolean;
  readonly allowExpand?: boolean;
  readonly hideHeader?: boolean;
  readonly theme?: "light" | "dark";
  readonly className?: string;
  readonly headerSlot?: ReactNode;
}

type DisplayKind = ViewerKind | "chart" | "notebook";

const BREAKDOWN_FILL_VARS = [
  "var(--a1)",
  "var(--green)",
  "var(--a5)",
  "var(--a4)",
  "var(--a3)",
] as const;
const SVG_ZOOM_MIN = 50;
const SVG_ZOOM_MAX = 200;
const SVG_ZOOM_STEP = 25;

function NoticeBar({
  children,
  tone = "neutral",
  testId = "file-viewer-notice",
}: {
  readonly children: ReactNode;
  readonly tone?: "neutral" | "warn";
  readonly testId?: string;
}) {
  return (
    <div
      role="status"
      data-testid={testId}
      className={cn(
        "flex shrink-0 items-center gap-2 border-b border-[var(--line)] px-3 py-1.5 text-[length:var(--t-2xs)]",
        tone === "warn" ? "bg-[var(--ambs)] text-[var(--amb)]" : "bg-[var(--s2)] text-[var(--fg3)]",
      )}
    >
      <AlertTriangle className="size-3.5 shrink-0" aria-hidden="true" />
      <span className="min-w-0 flex-1">{children}</span>
    </div>
  );
}

function EmptyPreviewNotice({ message }: { readonly message: string }) {
  return (
    <div
      data-testid="file-viewer-empty"
      role="status"
      className="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center text-[length:var(--t-ui)] text-[var(--fg3)]"
    >
      <FileText className="size-5 shrink-0" aria-hidden="true" />
      <span>{message}</span>
    </div>
  );
}

function keyedList<T>(items: readonly T[], labelOf: (item: T) => string) {
  const seen = new Map<string, number>();
  return items.map((item) => {
    const base = labelOf(item);
    const count = seen.get(base) ?? 0;
    seen.set(base, count + 1);
    return { key: `${base}#${count}`, item };
  });
}

function renderMarkdownHeading(level: number, text: string, className: string, key: string) {
  switch (level) {
    case 1:
      return (
        <h1 key={key} className={className}>
          <InlineMarkdownText text={text} />
        </h1>
      );
    case 2:
      return (
        <h2 key={key} className={className}>
          <InlineMarkdownText text={text} />
        </h2>
      );
    case 3:
      return (
        <h3 key={key} className={className}>
          <InlineMarkdownText text={text} />
        </h3>
      );
    case 4:
      return (
        <h4 key={key} className={className}>
          <InlineMarkdownText text={text} />
        </h4>
      );
    case 5:
      return (
        <h5 key={key} className={className}>
          <InlineMarkdownText text={text} />
        </h5>
      );
    default:
      return (
        <h6 key={key} className={className}>
          <InlineMarkdownText text={text} />
        </h6>
      );
  }
}

function InlineMarkdownText({ text }: { readonly text: string }) {
  const { t } = useFileViewerI18n();
  const tokens = useMemo(() => tokenizeSafeMarkdownInline(text), [text]);
  const entries = useMemo(
    () =>
      keyedList(tokens, (token) =>
        token.type === "link"
          ? `link:${token.href}:${token.label}`
          : token.type === "blocked_image"
            ? `img:${token.alt}`
            : `${token.type}:${token.value.slice(0, 24)}`,
      ),
    [tokens],
  );
  return (
    <>
      {entries.map(({ key, item: token }) => {
        if (token.type === "strong") {
          return (
            <strong key={key} className="font-semibold">
              {token.value}
            </strong>
          );
        }
        if (token.type === "em") {
          return <em key={key}>{token.value}</em>;
        }
        if (token.type === "code") {
          return (
            <code
              key={key}
              className="rounded-[var(--r-xs)] bg-[var(--s2)] px-1 py-0.5 font-mono text-[length:var(--t-2xs)]"
            >
              {token.value}
            </code>
          );
        }
        if (token.type === "link") {
          return (
            <a
              key={key}
              href={token.href}
              target="_blank"
              rel="noopener noreferrer"
              className="underline decoration-[var(--fg3)] underline-offset-2 hover:text-[var(--needs)]"
            >
              {token.label}
            </a>
          );
        }
        if (token.type === "blocked_image") {
          return (
            <span
              key={key}
              data-testid="md-blocked-image"
              className="inline-flex items-center gap-1 rounded-[var(--r-sm)] border border-[var(--line)] bg-[var(--s2)] px-2 py-0.5 align-middle text-[length:var(--t-2xs)] text-[var(--fg3)]"
            >
              <ImageOff className="size-3 shrink-0" aria-hidden="true" />
              <span>{token.alt || t("remoteImageBlocked")}</span>
            </span>
          );
        }
        return <span key={key}>{token.value}</span>;
      })}
    </>
  );
}

function SafeMarkdownBlocks({ content }: { readonly content: string }) {
  const blocks = useMemo(() => parseSafeMarkdownBlocks(content), [content]);
  const entries = useMemo(
    () =>
      keyedList(blocks, (block) => {
        if (block.type === "heading") return `h${block.level}:${block.text.slice(0, 24)}`;
        if (block.type === "code") return `code:${block.lang}:${block.code.slice(0, 24)}`;
        if (block.type === "list") return `list:${block.ordered ? "o" : "u"}:${block.items.length}`;
        if (block.type === "hr") return "hr";
        return `${block.type}:${block.text.slice(0, 24)}`;
      }),
    [blocks],
  );
  return (
    <div className="space-y-3 text-[length:var(--t-body)] leading-relaxed text-[var(--fg)]">
      {entries.map(({ key, item: block }) => {
        if (block.type === "heading") {
          const cls =
            block.level === 1
              ? "text-[length:var(--t-h2)] font-semibold"
              : block.level === 2
                ? "text-[length:var(--t-title)] font-semibold"
                : "text-[length:var(--t-body)] font-semibold";
          return renderMarkdownHeading(block.level, block.text, cls, key);
        }
        if (block.type === "code") {
          return (
            <pre
              key={key}
              className="overflow-x-auto rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] p-3 font-mono text-[length:var(--t-ui)] text-[var(--fg)]"
            >
              <code>{block.code}</code>
            </pre>
          );
        }
        if (block.type === "blockquote") {
          return (
            <blockquote
              key={key}
              className="border-l-2 border-[var(--line-2)] pl-3 text-[var(--fg2)]"
            >
              <InlineMarkdownText text={block.text} />
            </blockquote>
          );
        }
        if (block.type === "hr") {
          return <hr key={key} className="border-[var(--line)]" />;
        }
        if (block.type === "list") {
          const ListTag = block.ordered ? "ol" : "ul";
          const listEntries = keyedList(block.items, (item) => item.slice(0, 24));
          return (
            <ListTag
              key={key}
              className={cn("space-y-1 pl-5", block.ordered ? "list-decimal" : "list-disc")}
            >
              {listEntries.map(({ key: itemKey, item }) => (
                <li key={`${key}:${itemKey}`}>
                  <InlineMarkdownText text={item} />
                </li>
              ))}
            </ListTag>
          );
        }
        return (
          <p key={key}>
            <InlineMarkdownText text={block.text} />
          </p>
        );
      })}
    </div>
  );
}

function SafeMarkdownView({ content }: { readonly content: string }) {
  const { t } = useFileViewerI18n();
  if (!content.trim()) {
    return <EmptyPreviewNotice message={t("emptyOutput")} />;
  }
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <NoticeBar>{t("markdownNotice")}</NoticeBar>
      <div data-testid="file-viewer-markdown" className="min-h-0 flex-1 overflow-auto p-4">
        <SafeMarkdownBlocks content={content} />
      </div>
    </div>
  );
}

function SafeChartView({
  chart,
  selectedIndex,
  onSelectIndex,
}: {
  readonly chart: SafeChartDocument;
  readonly selectedIndex: number;
  readonly onSelectIndex: (idx: number) => void;
}) {
  const { t } = useFileViewerI18n();
  const safeSelected =
    chart.series.length > 0 ? Math.min(selectedIndex, chart.series.length - 1) : 0;
  const activeItem = chart.series[safeSelected] ?? null;
  const kpiEntries = useMemo(() => keyedList(chart.kpis, (kpi) => kpi.label), [chart.kpis]);
  const seriesEntries = useMemo(
    () => keyedList(chart.series, (item) => item.label),
    [chart.series],
  );
  const breakdownSegments = useMemo(() => {
    const total = chart.breakdown.reduce((sum, item) => sum + item.sharePct, 0) || 100;
    let cursor = 0;
    const raw = chart.breakdown.map((item, idx) => {
      const width = Math.max(0, (item.sharePct / total) * 460);
      const x = cursor;
      cursor += width;
      return {
        item,
        x,
        width: Math.max(0, width - (idx < chart.breakdown.length - 1 ? 2 : 0)),
        fill: BREAKDOWN_FILL_VARS[idx % BREAKDOWN_FILL_VARS.length],
      };
    });
    return keyedList(raw, (seg) => seg.item.label);
  }, [chart.breakdown]);

  return (
    <div data-testid="file-viewer-chart" className="flex min-h-0 flex-1 flex-col">
      <NoticeBar>{t("chartNotice")}</NoticeBar>
      <div className="min-h-0 flex-1 space-y-4 overflow-auto p-4">
        <div className="flex flex-wrap items-baseline justify-between gap-2">
          <h3 className="text-[length:var(--t-title)] font-semibold text-[var(--fg)]">
            {chart.title}
          </h3>
          {chart.asOf && (
            <span className="font-mono text-[length:var(--t-2xs)] text-[var(--fg4)] tabular-nums">
              {chart.asOf}
            </span>
          )}
        </div>

        {kpiEntries.length > 0 && (
          <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
            {kpiEntries.map(({ key, item: kpi }) => (
              <div
                key={key}
                className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-3"
              >
                <div className="text-[length:var(--t-2xs)] text-[var(--fg3)]">{kpi.label}</div>
                <div className="mt-1 text-[length:var(--t-h2)] font-semibold text-[var(--fg)] tabular-nums">
                  {kpi.value}
                  {kpi.unit}
                </div>
                {kpi.note && (
                  <div className="mt-0.5 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                    {kpi.note}
                  </div>
                )}
              </div>
            ))}
          </div>
        )}

        {seriesEntries.length > 0 && (
          <section
            aria-label={chart.title}
            className="space-y-3 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] p-3"
          >
            <div className="flex flex-wrap items-baseline justify-between gap-2">
              <span className="text-[length:var(--t-ui)] font-medium text-[var(--fg)]">
                {chart.title}
              </span>
              <span className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {t("chartSelectHint")}
              </span>
            </div>
            <ul className="space-y-2">
              {seriesEntries.map(({ key, item }, idx) => {
                const pressed = idx === safeSelected;
                return (
                  <li key={key}>
                    <button
                      type="button"
                      aria-pressed={pressed}
                      onClick={() => onSelectIndex(idx)}
                      className={cn(
                        "w-full rounded-[var(--r-md)] p-2 text-left transition-colors hover:bg-[var(--hov)]",
                        pressed && "bg-[var(--sel)]",
                      )}
                    >
                      <div className="mb-1 flex items-baseline justify-between gap-2 text-[length:var(--t-ui)]">
                        <span className="min-w-0 truncate text-[var(--fg2)]">{item.label}</span>
                        <strong className="shrink-0 font-semibold text-[var(--fg)] tabular-nums">
                          {item.value}
                          {chart.unit}
                          {item.sharePct !== null ? ` (${item.sharePct}%)` : ""}
                        </strong>
                      </div>
                      <div
                        aria-hidden="true"
                        className="relative h-2.5 w-full overflow-hidden rounded-[var(--r-pill)] bg-[var(--s3)]"
                      >
                        <div
                          className="h-full rounded-[var(--r-pill)] bg-[var(--fg2)]"
                          style={{ width: `${item.pctOfMax}%` }}
                        />
                      </div>
                    </button>
                  </li>
                );
              })}
            </ul>
            {activeItem && (
              <div
                data-testid="file-viewer-chart-note"
                className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--line)] pt-2 text-[length:var(--t-2xs)] text-[var(--fg3)]"
              >
                <span>
                  <strong className="font-medium text-[var(--fg)]">{activeItem.label}</strong> ·{" "}
                  {activeItem.value}
                  {chart.unit}
                  {activeItem.sharePct !== null ? ` (${activeItem.sharePct}%)` : ""}
                </span>
                {activeItem.details.length > 0 && <span>{activeItem.details.join(" · ")}</span>}
              </div>
            )}
          </section>
        )}

        {breakdownSegments.length > 0 && (
          <section className="space-y-3 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] p-3">
            <svg viewBox="0 0 460 28" role="img" aria-label={chart.title} className="h-7 w-full">
              <rect x={0} y={5} width={460} height={18} rx={9} fill="var(--s3)" />
              {breakdownSegments.map(({ key, item: seg }) => (
                <rect
                  key={key}
                  x={seg.x}
                  y={5}
                  width={seg.width}
                  height={18}
                  rx={4}
                  fill={seg.fill}
                />
              ))}
            </svg>
            <ul className="space-y-1.5 text-[length:var(--t-2xs)]">
              {breakdownSegments.map(({ key, item: seg }) => (
                <li key={key} className="flex items-center justify-between gap-2">
                  <span className="flex min-w-0 items-center gap-2 text-[var(--fg2)]">
                    <span
                      aria-hidden="true"
                      className="size-2.5 shrink-0 rounded-full"
                      style={{ backgroundColor: seg.fill }}
                    />
                    <span className="truncate">{seg.item.label}</span>
                  </span>
                  <span className="shrink-0 font-mono font-medium text-[var(--fg)] tabular-nums">
                    {seg.item.value} ({seg.item.sharePct}%)
                  </span>
                </li>
              ))}
            </ul>
          </section>
        )}
      </div>
    </div>
  );
}

function SafeNotebookView({ notebook }: { readonly notebook: SafeNotebookDocument }) {
  const { t } = useFileViewerI18n();
  const cellEntries = useMemo(
    () => keyedList(notebook.cells, (cell) => `${cell.cellType}:${cell.source.slice(0, 24)}`),
    [notebook.cells],
  );
  return (
    <div data-testid="file-viewer-notebook" className="flex min-h-0 flex-1 flex-col">
      <NoticeBar>{t("notebookNotice")}</NoticeBar>
      {notebook.strippedActiveOutputCount > 0 && (
        <NoticeBar tone="warn" testId="notebook-stripped-output-notice">
          {t("notebookStrippedOutput", { count: notebook.strippedActiveOutputCount })}
        </NoticeBar>
      )}
      {notebook.truncated && <NoticeBar tone="warn">{t("structuredFallback")}</NoticeBar>}
      <div className="min-h-0 flex-1 space-y-3 overflow-auto p-4">
        {cellEntries.map(({ key: cellKey, item: cell }, idx) => {
          if (cell.cellType === "markdown") {
            return (
              <div
                key={cellKey}
                className="rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] p-3"
              >
                <div className="mb-2 flex items-center justify-between gap-2 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                  <span className="rounded-[var(--r-sm)] bg-[var(--s2)] px-1.5 py-0.5 font-mono">
                    Markdown
                  </span>
                  <span className="tabular-nums">
                    {idx + 1} / {notebook.cells.length}
                  </span>
                </div>
                <SafeMarkdownBlocks content={cell.source} />
              </div>
            );
          }

          if (cell.cellType === "raw") {
            return (
              <div
                key={cellKey}
                className="rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] p-3"
              >
                <div className="mb-2 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                  {t("notebookRawCell")}
                </div>
                <pre className="overflow-x-auto whitespace-pre-wrap rounded-[var(--r-md)] bg-[var(--sunk)] p-2.5 font-mono text-[length:var(--t-2xs)] text-[var(--fg)]">
                  {cell.source}
                </pre>
              </div>
            );
          }

          const countLabel = cell.executionCount !== null ? String(cell.executionCount) : " ";
          const outEntries = keyedList(cell.outputs, (out) =>
            out.kind === "stream"
              ? `stream:${out.name}:${out.text.slice(0, 24)}`
              : out.kind === "text"
                ? `text:${out.text.slice(0, 24)}`
                : out.kind === "error"
                  ? `error:${out.ename}:${out.evalue.slice(0, 24)}`
                  : `${out.kind}:${out.dataUrl.slice(0, 32)}`,
          );
          return (
            <div
              key={cellKey}
              className="space-y-2 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] p-3"
            >
              <div className="flex items-center justify-between gap-2 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                <span className="rounded-[var(--r-sm)] bg-[var(--s2)] px-1.5 py-0.5 font-mono text-[var(--fg2)]">
                  In [{countLabel}]
                </span>
                <span>
                  {notebook.language} · {t("notebookReadOnlyCode")}
                </span>
              </div>
              <pre className="overflow-x-auto rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] p-2.5 font-mono text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg)]">
                <code>{cell.source}</code>
              </pre>
              {outEntries.length > 0 && (
                <div className="space-y-2 border-t border-[var(--line)] pt-2">
                  <div className="font-mono text-[length:var(--t-2xs)] text-[var(--fg3)]">
                    Out [{countLabel}] · {t("notebookSavedOutput")}
                  </div>
                  {outEntries.map(({ key: outKey, item: out }) => {
                    if (out.kind === "stream" || out.kind === "text") {
                      return (
                        <pre
                          key={`${cellKey}:${outKey}`}
                          className={cn(
                            "overflow-x-auto whitespace-pre-wrap rounded-[var(--r-md)] bg-[var(--s2)] p-2.5 font-mono text-[length:var(--t-2xs)]",
                            out.kind === "stream" && out.name === "stderr"
                              ? "text-[var(--amb)]"
                              : "text-[var(--fg2)]",
                          )}
                        >
                          {out.text}
                        </pre>
                      );
                    }
                    if (out.kind === "error") {
                      return (
                        <pre
                          key={`${cellKey}:${outKey}`}
                          className="overflow-x-auto whitespace-pre-wrap rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--ambs)] p-2.5 font-mono text-[length:var(--t-2xs)] text-[var(--amb)]"
                        >
                          {`${out.ename}: ${out.evalue}${out.traceback ? `\n${out.traceback}` : ""}`}
                        </pre>
                      );
                    }
                    return (
                      <div
                        key={`${cellKey}:${outKey}`}
                        className="flex items-center justify-center overflow-auto rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] p-2"
                      >
                        <img
                          src={out.dataUrl}
                          alt={`${t("notebookSavedOutput")} ${idx + 1}`}
                          className="max-h-72 max-w-full object-contain"
                        />
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}

function SourceCodeView({
  content,
  showInlineCopy,
  query,
  onQueryChange,
  activeMatchIdx,
  onActiveMatchIdxChange,
}: {
  readonly content: string;
  readonly showInlineCopy: boolean;
  readonly query: string;
  readonly onQueryChange: (next: string) => void;
  readonly activeMatchIdx: number;
  readonly onActiveMatchIdxChange: (next: number) => void;
}) {
  const { t } = useFileViewerI18n();
  const [copiedContent, setCopiedContent] = useState<string | null>(null);
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const attachSourceRoot = useCallback((node: HTMLDivElement | null) => {
    if (!node) return;
    return () => {
      if (copyTimerRef.current !== null) {
        clearTimeout(copyTimerRef.current);
        copyTimerRef.current = null;
      }
    };
  }, []);

  const lines = useMemo(() => content.split("\n"), [content]);
  const matches = useMemo(() => findLineMatches(content, query), [content, query]);
  const boundedMatchIdx = matches.length > 0 ? activeMatchIdx % matches.length : 0;
  const activeLine = matches[boundedMatchIdx] ?? null;
  const copied = copiedContent === content;

  const handleCopy = async () => {
    const targetContent = content;
    let ok = false;
    if (navigator.clipboard?.writeText) {
      try {
        await navigator.clipboard.writeText(targetContent);
        ok = true;
      } catch {
        ok = false;
      }
    }
    if (!ok && typeof document !== "undefined") {
      ok = fallbackCopyText(targetContent, document.body);
    }
    if (!ok) return;
    setCopiedContent(targetContent);
    if (copyTimerRef.current !== null) clearTimeout(copyTimerRef.current);
    copyTimerRef.current = setTimeout(() => {
      setCopiedContent((prev) => (prev === targetContent ? null : prev));
    }, 1_500);
  };

  return (
    <div
      ref={attachSourceRoot}
      data-testid="file-viewer-source"
      className="flex min-h-0 flex-1 flex-col"
    >
      <div className="flex shrink-0 items-center gap-2 border-b border-[var(--line)] bg-[var(--s1)] px-3 py-1.5">
        <div className="relative min-w-0 flex-1">
          <Search
            className="pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-[var(--fg4)]"
            aria-hidden="true"
          />
          <Input
            data-testid="file-viewer-find-input"
            value={query}
            onChange={(event) => {
              onQueryChange(event.target.value);
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter" && !event.nativeEvent.isComposing && matches.length > 0) {
                event.preventDefault();
                const step = event.shiftKey ? -1 : 1;
                onActiveMatchIdxChange((boundedMatchIdx + step + matches.length) % matches.length);
              }
            }}
            placeholder={t("findPlaceholder")}
            aria-label={t("findPlaceholder")}
            className="h-[var(--sz-control-sm)] bg-[var(--sunk)] pr-2 pl-8 text-[length:var(--t-2xs)]"
          />
        </div>
        {query.trim() && (
          <div className="flex shrink-0 items-center gap-1">
            <span
              data-testid="file-viewer-find-count"
              className="font-mono text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums"
            >
              {matches.length > 0
                ? t("findCount", { current: boundedMatchIdx + 1, total: matches.length })
                : t("findNoMatches")}
            </span>
            <Button
              type="button"
              variant="ghost"
              size="icon-xs"
              aria-label={t("findPrev")}
              disabled={matches.length === 0}
              onClick={() =>
                onActiveMatchIdxChange(
                  (boundedMatchIdx - 1 + matches.length) % Math.max(1, matches.length),
                )
              }
            >
              <ChevronUp className="size-3.5" aria-hidden="true" />
            </Button>
            <Button
              type="button"
              variant="ghost"
              size="icon-xs"
              aria-label={t("findNext")}
              disabled={matches.length === 0}
              onClick={() =>
                onActiveMatchIdxChange((boundedMatchIdx + 1) % Math.max(1, matches.length))
              }
            >
              <ChevronDown className="size-3.5" aria-hidden="true" />
            </Button>
          </div>
        )}
        <span className="hidden shrink-0 font-mono text-[length:var(--t-2xs)] text-[var(--fg4)] tabular-nums sm:inline">
          {t("lineCount", { count: lines.length })}
        </span>
        {showInlineCopy && (
          <Button
            type="button"
            variant="ghost"
            size="xs"
            onClick={() => void handleCopy()}
            className="shrink-0"
          >
            <Copy className="size-3.5" aria-hidden="true" />
            <span>{copied ? t("copied") : t("copySource")}</span>
          </Button>
        )}
      </div>
      <div className="min-h-0 flex-1 overflow-auto bg-[var(--sunk)] font-mono text-[length:var(--t-ui)] leading-relaxed">
        <table className="w-full border-collapse">
          <tbody>
            {lines.map((line, idx) => {
              const lineNumber = idx + 1;
              const isMatch = activeLine === lineNumber;
              return (
                <tr
                  key={lineNumber}
                  data-line={lineNumber}
                  data-match={isMatch ? "true" : undefined}
                  className={cn(isMatch && "bg-[var(--sel)]")}
                >
                  <td className="w-12 shrink-0 select-none border-r border-[var(--line)] px-2 text-right align-top text-[length:var(--t-2xs)] text-[var(--fg4)] tabular-nums">
                    {lineNumber}
                  </td>
                  <td className="whitespace-pre px-3 align-top text-[var(--fg)]">
                    {line.length > 0 ? line : " "}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </div>
  );
}

function JsonTreeNode({
  name,
  value,
  depth = 0,
}: {
  readonly name?: string;
  readonly value: unknown;
  readonly depth?: number;
}) {
  const [expanded, setExpanded] = useState(depth < 2);
  const isArray = Array.isArray(value);
  const isObject = value !== null && typeof value === "object" && !isArray;

  if (!isArray && !isObject) {
    return (
      <div className="flex items-baseline gap-1.5 py-0.5 font-mono text-[length:var(--t-2xs)]">
        {name !== undefined && <span className="text-[var(--needs)]">{name}:</span>}
        <span className="break-all text-[var(--fg)]">
          {typeof value === "string" ? `"${value}"` : formatCellValue(value)}
        </span>
      </div>
    );
  }

  const entries = isArray
    ? value.map((item, idx) => [String(idx), item] as const)
    : Object.entries(value as Record<string, unknown>);
  const summary = isArray ? `[${entries.length}]` : `{${entries.length}}`;

  return (
    <div className="font-mono text-[length:var(--t-2xs)]">
      <button
        type="button"
        onClick={() => setExpanded((prev) => !prev)}
        className="flex items-center gap-1 rounded-[var(--r-xs)] py-0.5 text-left text-[var(--fg)] hover:bg-[var(--hov)]"
      >
        {expanded ? (
          <ChevronDown className="size-3 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
        ) : (
          <ChevronRight className="size-3 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
        )}
        {name !== undefined && <span className="text-[var(--needs)]">{name}:</span>}
        <span className="text-[var(--fg3)]">{summary}</span>
      </button>
      {expanded && (
        <div className="ml-4 border-l border-[var(--line)] pl-2">
          {entries.map(([key, child]) => (
            <JsonTreeNode key={key} name={key} value={child} depth={depth + 1} />
          ))}
        </div>
      )}
    </div>
  );
}

function JsonStructuredView({
  content,
  sourceProps,
}: {
  readonly content: string;
  readonly sourceProps: {
    readonly showInlineCopy: boolean;
    readonly query: string;
    readonly onQueryChange: (next: string) => void;
    readonly activeMatchIdx: number;
    readonly onActiveMatchIdxChange: (next: number) => void;
  };
}) {
  const { t } = useFileViewerI18n();
  const analysis = useMemo(() => analyzeJsonText(content), [content]);
  const [subMode, setSubMode] = useState<"tree" | "table">("tree");

  if (!content.trim()) {
    return <EmptyPreviewNotice message={t("emptyOutput")} />;
  }

  if (!analysis.ok) {
    return (
      <div className="flex min-h-0 flex-1 flex-col">
        {analysis.reason === "limit_exceeded" ? (
          <NoticeBar tone="warn">{t("structuredFallback")}</NoticeBar>
        ) : (
          <NoticeBar tone="warn" testId="file-viewer-damaged-notice">
            {t("damagedOutput")}
          </NoticeBar>
        )}
        <SourceCodeView content={content} {...sourceProps} />
      </div>
    );
  }

  const hasTable = analysis.tableColumns !== null && analysis.tableRows !== null;
  const showTable = hasTable && subMode === "table";

  return (
    <div data-testid="file-viewer-json" className="flex min-h-0 flex-1 flex-col">
      {hasTable && (
        <div className="flex shrink-0 items-center gap-1 border-b border-[var(--line)] bg-[var(--s1)] px-3 py-1">
          <Button
            type="button"
            variant={subMode === "tree" ? "secondary" : "ghost"}
            size="xs"
            onClick={() => setSubMode("tree")}
          >
            {t("structuredTree")}
          </Button>
          <Button
            type="button"
            variant={subMode === "table" ? "secondary" : "ghost"}
            size="xs"
            onClick={() => setSubMode("table")}
          >
            {t("structuredTable")}
          </Button>
        </div>
      )}
      {showTable && analysis.tableColumns && analysis.tableRows ? (
        <div className="min-h-0 flex-1 overflow-auto p-3">
          <table className="w-full border-collapse text-left text-[length:var(--t-2xs)]">
            <thead>
              <tr className="border-b border-[var(--line)] bg-[var(--s2)]">
                {analysis.tableColumns.map((col) => (
                  <th
                    key={col}
                    className="whitespace-nowrap px-2.5 py-1.5 font-semibold text-[var(--fg)]"
                  >
                    {col}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {keyedList(analysis.tableRows, (row) => JSON.stringify(row).slice(0, 48)).map(
                ({ key: rowKey, item: row }) => (
                  <tr key={rowKey} className="border-b border-[var(--line)] hover:bg-[var(--hov)]">
                    {analysis.tableColumns?.map((col) => (
                      <td
                        key={`${rowKey}:${col}`}
                        className="whitespace-pre-wrap break-words px-2.5 py-1.5 font-mono text-[var(--fg2)]"
                      >
                        {formatCellValue(row[col])}
                      </td>
                    ))}
                  </tr>
                ),
              )}
            </tbody>
          </table>
        </div>
      ) : (
        <div className="min-h-0 flex-1 overflow-auto p-3">
          <JsonTreeNode value={analysis.value} />
        </div>
      )}
    </div>
  );
}

function CsvStructuredView({
  content,
  mimeType,
  path,
  sourceProps,
}: {
  readonly content: string;
  readonly mimeType: string;
  readonly path?: string | null;
  readonly sourceProps: {
    readonly showInlineCopy: boolean;
    readonly query: string;
    readonly onQueryChange: (next: string) => void;
    readonly activeMatchIdx: number;
    readonly onActiveMatchIdxChange: (next: number) => void;
  };
}) {
  const { t } = useFileViewerI18n();
  const delimiter = isTsvFile(mimeType, path) ? "\t" : ",";
  const parsed = useMemo(() => parseCsvRfc4180(content, delimiter), [content, delimiter]);

  if (!content.trim()) {
    return <EmptyPreviewNotice message={t("emptyOutput")} />;
  }

  if (!parsed.ok) {
    return (
      <div className="flex min-h-0 flex-1 flex-col">
        {parsed.reason === "limit_exceeded" ? (
          <NoticeBar tone="warn">{t("structuredFallback")}</NoticeBar>
        ) : (
          <NoticeBar tone="warn" testId="file-viewer-damaged-notice">
            {t("damagedOutput")}
          </NoticeBar>
        )}
        <SourceCodeView content={content} {...sourceProps} />
      </div>
    );
  }

  if (parsed.headers.length === 0 && parsed.rows.length === 0) {
    return <EmptyPreviewNotice message={t("emptyOutput")} />;
  }

  return (
    <div data-testid="file-viewer-csv" className="flex min-h-0 flex-1 flex-col">
      <NoticeBar>{t("csvNotice")}</NoticeBar>
      <div className="min-h-0 flex-1 overflow-auto p-3">
        <table className="w-full border-collapse text-left text-[length:var(--t-2xs)]">
          <thead>
            <tr className="border-b border-[var(--line)] bg-[var(--s2)]">
              {keyedList(parsed.headers, (header) => header).map(
                ({ key: colKey, item: header }) => (
                  <th
                    key={colKey}
                    className="whitespace-nowrap px-2.5 py-1.5 font-semibold text-[var(--fg)]"
                  >
                    {header}
                  </th>
                ),
              )}
            </tr>
          </thead>
          <tbody>
            {keyedList(parsed.rows, (row) => row.join("\u001f").slice(0, 48)).map(
              ({ key: rowKey, item: row }) => (
                <tr key={rowKey} className="border-b border-[var(--line)] hover:bg-[var(--hov)]">
                  {keyedList(row, (cell) => cell.slice(0, 24)).map(
                    ({ key: cellKey, item: cell }) => (
                      <td
                        key={`${rowKey}:${cellKey}`}
                        className="whitespace-pre-wrap break-words px-2.5 py-1.5 font-mono text-[var(--fg2)]"
                      >
                        {cell}
                      </td>
                    ),
                  )}
                </tr>
              ),
            )}
          </tbody>
        </table>
      </div>
    </div>
  );
}

function supportsPreviewSourceToggle(kind: DisplayKind): boolean {
  return (
    kind === "html" ||
    kind === "chart" ||
    kind === "svg" ||
    kind === "markdown" ||
    kind === "notebook" ||
    kind === "json" ||
    kind === "csv"
  );
}

function supportsExpandDialog(kind: DisplayKind): boolean {
  return (
    kind === "html" ||
    kind === "chart" ||
    kind === "svg" ||
    kind === "markdown" ||
    kind === "notebook" ||
    kind === "json" ||
    kind === "csv" ||
    kind === "code"
  );
}

function fallbackCopyText(text: string, host: HTMLElement): boolean {
  const prevActive = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const textarea = document.createElement("textarea");
  textarea.value = text;
  textarea.setAttribute("readonly", "");
  textarea.style.position = "fixed";
  textarea.style.opacity = "0";
  host.appendChild(textarea);
  textarea.focus({ preventScroll: true });
  textarea.select();
  let ok = false;
  try {
    ok = Boolean(document.execCommand("copy"));
  } catch {
    ok = false;
  }
  textarea.remove();
  if (prevActive?.isConnected) {
    prevActive.focus({ preventScroll: true });
  }
  return ok;
}

export function FileViewer({
  status,
  meta,
  textContent,
  previewMarkup,
  htmlPreview,
  objectUrl,
  verifiedMime,
  errorMessage,
  galleryItems,
  galleryTruncated = false,
  galleryViewMode = "list",
  onGalleryViewModeChange,
  onSelectGalleryItem,
  onOpenLightbox,
  onReload,
  onCancelExecutable,
  onAllowExecutable,
  onDownload,
  allowDownload = true,
  allowExpand = true,
  hideHeader = false,
  theme,
  className,
  headerSlot,
}: FileViewerProps) {
  const { lang, t } = useFileViewerI18n();
  const ko = lang !== "en";
  const storeTheme = useResolvedTheme();
  const resolvedTheme = theme ?? storeTheme;
  const [modeByPath, setModeByPath] = useState<{
    readonly path: string;
    readonly mode: "preview" | "source";
  } | null>(null);
  const [findByPath, setFindByPath] = useState<{
    readonly path: string;
    readonly query: string;
    readonly matchIdx: number;
  } | null>(null);
  const [svgZoomByPath, setSvgZoomByPath] = useState<{
    readonly path: string;
    readonly zoom: number;
  } | null>(null);
  const [chartIdxByPath, setChartIdxByPath] = useState<{
    readonly path: string;
    readonly index: number;
  } | null>(null);
  const [copiedPath, setCopiedPath] = useState<string | null>(null);
  const [expandedPath, setExpandedPath] = useState<string | null>(null);
  const [failedObjectUrl, setFailedObjectUrl] = useState<string | null>(null);

  const dialogRef = useRef<HTMLDialogElement>(null);
  const expandTriggerRef = useRef<HTMLButtonElement>(null);
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const attachViewerRoot = useCallback((node: HTMLElement | null) => {
    if (!node) return;
    return () => {
      if (copyTimerRef.current !== null) {
        clearTimeout(copyTimerRef.current);
        copyTimerRef.current = null;
      }
    };
  }, []);

  const rawKind = meta?.viewerKind ?? "code";
  const isNotebook = Boolean(
    meta &&
      !meta.isExecutable &&
      (rawKind === "code" || rawKind === "json") &&
      (isNotebookPath(meta.path) || isNotebookPath(meta.name)),
  );
  const chartAnalysis = useMemo(() => {
    if (
      !meta ||
      meta.isExecutable ||
      isNotebook ||
      rawKind !== "json" ||
      typeof textContent !== "string"
    ) {
      return null;
    }
    return parseSafeChartDocument(textContent);
  }, [meta, isNotebook, rawKind, textContent]);
  const notebookAnalysis = useMemo(() => {
    if (!isNotebook || typeof textContent !== "string") return null;
    return parseSafeNotebook(textContent);
  }, [isNotebook, textContent]);

  const displayKind: DisplayKind = isNotebook ? "notebook" : chartAnalysis?.ok ? "chart" : rawKind;

  const activePath = meta?.path ?? "";
  const mode = meta && modeByPath?.path === activePath ? modeByPath.mode : "preview";
  const setMode = (nextMode: "preview" | "source") => {
    if (meta) setModeByPath({ path: meta.path, mode: nextMode });
  };
  const findQuery = meta && findByPath?.path === activePath ? findByPath.query : "";
  const findMatchIdx = meta && findByPath?.path === activePath ? findByPath.matchIdx : 0;
  const setFindQuery = (nextQuery: string) => {
    if (meta) setFindByPath({ path: meta.path, query: nextQuery, matchIdx: 0 });
  };
  const setFindMatchIdx = (nextIdx: number) => {
    if (meta) {
      setFindByPath((prev) => ({
        path: meta.path,
        query: prev?.path === meta.path ? prev.query : "",
        matchIdx: nextIdx,
      }));
    }
  };
  const svgZoom = meta && svgZoomByPath?.path === activePath ? svgZoomByPath.zoom : 100;
  const setSvgZoom = (nextZoom: number) => {
    if (meta) {
      setSvgZoomByPath({
        path: meta.path,
        zoom: Math.max(SVG_ZOOM_MIN, Math.min(SVG_ZOOM_MAX, nextZoom)),
      });
    }
  };
  const selectedChartIdx = meta && chartIdxByPath?.path === activePath ? chartIdxByPath.index : 0;
  const setSelectedChartIdx = (nextIdx: number) => {
    if (meta) setChartIdxByPath({ path: meta.path, index: nextIdx });
  };

  const mediaError = Boolean(objectUrl && failedObjectUrl === objectUrl);
  const effectiveMime = verifiedMime ?? meta?.mimeType ?? "application/octet-stream";
  const canToggle = Boolean(
    meta &&
      status !== "executable_gate" &&
      !meta.isExecutable &&
      supportsPreviewSourceToggle(displayKind),
  );
  const hasCopyableText = Boolean(
    meta &&
      status === "ready" &&
      !meta.isExecutable &&
      typeof textContent === "string" &&
      displayKind !== "image" &&
      displayKind !== "audio" &&
      displayKind !== "video" &&
      displayKind !== "pdf" &&
      displayKind !== "binary",
  );
  const canExpand = Boolean(
    allowExpand &&
      meta &&
      status === "ready" &&
      !meta.isExecutable &&
      supportsExpandDialog(displayKind),
  );
  const isExpanded = Boolean(canExpand && meta && expandedPath === meta.path);
  if (expandedPath !== null && !isExpanded) setExpandedPath(null);
  const isCopied = Boolean(meta && copiedPath === meta.path);
  const showGallery = status === "idle" && galleryItems !== undefined;

  const closeExpanded = () => {
    const dialog = dialogRef.current;
    if (dialog?.open && typeof dialog.close === "function") {
      dialog.close();
    } else {
      setExpandedPath(null);
      expandTriggerRef.current?.focus({ preventScroll: true });
    }
  };

  const attachDialog = (el: HTMLDialogElement | null) => {
    dialogRef.current = el;
    if (el && !el.open && typeof el.showModal === "function") {
      el.showModal();
    }
  };

  const handleCopySource = async () => {
    if (!hasCopyableText || typeof textContent !== "string" || !meta) return;
    const targetPath = meta.path;
    let copied = false;
    if (navigator.clipboard?.writeText) {
      try {
        await navigator.clipboard.writeText(textContent);
        copied = true;
      } catch {
        copied = false;
      }
    }
    if (!copied && typeof document !== "undefined") {
      const host = dialogRef.current?.open ? dialogRef.current : document.body;
      copied = fallbackCopyText(textContent, host);
    }
    if (!copied) return;
    setCopiedPath(targetPath);
    if (copyTimerRef.current !== null) clearTimeout(copyTimerRef.current);
    copyTimerRef.current = setTimeout(() => {
      setCopiedPath((prev) => (prev === targetPath ? null : prev));
    }, 1_500);
  };

  const sourceProps = {
    showInlineCopy: hideHeader,
    query: findQuery,
    onQueryChange: setFindQuery,
    activeMatchIdx: findMatchIdx,
    onActiveMatchIdxChange: setFindMatchIdx,
  };

  const renderGallery = () => {
    const items = galleryItems ?? [];
    return (
      <div data-testid="file-viewer-gallery" className="flex min-h-0 flex-1 flex-col">
        <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[var(--line)] bg-[var(--s1)] px-3 py-2">
          <span className="text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]">
            {galleryTruncated ? t("galleryTruncated") : t("viewerLabel")}
          </span>
          {onGalleryViewModeChange && (
            <div className="flex items-center gap-1">
              <Button
                type="button"
                variant={galleryViewMode === "list" ? "secondary" : "ghost"}
                size="icon-xs"
                aria-label={t("listView")}
                aria-pressed={galleryViewMode === "list"}
                onClick={() => onGalleryViewModeChange("list")}
              >
                <List className="size-3.5" aria-hidden="true" />
              </Button>
              <Button
                type="button"
                variant={galleryViewMode === "grid" ? "secondary" : "ghost"}
                size="icon-xs"
                aria-label={t("gridView")}
                aria-pressed={galleryViewMode === "grid"}
                onClick={() => onGalleryViewModeChange("grid")}
              >
                <Grid2x2 className="size-3.5" aria-hidden="true" />
              </Button>
            </div>
          )}
        </div>
        {items.length === 0 ? (
          <div className="flex flex-1 items-center justify-center p-6 text-[length:var(--t-ui)] text-[var(--fg3)]">
            {t("galleryEmpty")}
          </div>
        ) : galleryViewMode === "grid" ? (
          <div
            data-testid="file-viewer-media-grid"
            className="grid min-h-0 flex-1 grid-cols-2 content-start gap-3 overflow-auto p-4 pb-6"
          >
            {items.map((item) => (
              <button
                key={item.path}
                type="button"
                data-testid="gallery-grid-tile"
                onClick={() => onSelectGalleryItem?.(item)}
                className="flex min-w-0 flex-col gap-1.5 rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--lift)] p-2 text-left transition-colors hover:bg-[var(--hov)]"
              >
                <div className="flex aspect-square w-full items-center justify-center overflow-hidden rounded-[var(--r-sm)] bg-[var(--sunk)]">
                  <FileIcon className="size-6 text-[var(--fg3)]" aria-hidden="true" />
                </div>
                <span className="w-full truncate text-[length:var(--t-2xs)] font-medium text-[var(--fg)]">
                  {item.name}
                </span>
              </button>
            ))}
          </div>
        ) : (
          <div className="min-h-0 flex-1 divide-y divide-[var(--line)] overflow-auto">
            {items.map((item) => (
              <button
                key={item.path}
                type="button"
                data-testid="gallery-list-row"
                onClick={() => onSelectGalleryItem?.(item)}
                className="flex min-h-[var(--sz-control-md)] w-full items-center gap-2 px-3 py-2 text-left hover:bg-[var(--hov)]"
              >
                <FileText className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
                <span className="min-w-0 flex-1 truncate text-[length:var(--t-ui)] text-[var(--fg)]">
                  {item.name}
                </span>
                <span className="shrink-0 font-mono text-[length:var(--t-2xs)] text-[var(--fg4)] tabular-nums">
                  {formatFileSize(item.sizeBytes)}
                </span>
              </button>
            ))}
          </div>
        )}
      </div>
    );
  };

  const renderStateBanner = (
    title: string,
    description?: string | null,
    action?: ReactNode,
    testId?: string,
  ) => (
    <div
      data-testid={testId}
      className="flex flex-1 flex-col items-center justify-center gap-3 p-6 text-center"
    >
      <FileIcon className="size-6 text-[var(--fg3)]" aria-hidden="true" />
      <div className="text-[length:var(--t-title)] font-medium text-[var(--fg)]">{title}</div>
      {description && (
        <div className="max-w-sm text-[length:var(--t-2xs)] text-[var(--fg3)]">{description}</div>
      )}
      {action}
    </div>
  );

  const renderBody = (expandedView: boolean) => {
    if (showGallery) return renderGallery();
    if (status === "idle") return renderStateBanner(t("viewerLabel"));
    if (status === "loading") {
      return renderStateBanner(t("loading"), undefined, undefined, "file-viewer-loading");
    }
    if (status === "forbidden") {
      return renderStateBanner(
        t("permissionDenied"),
        undefined,
        undefined,
        "file-viewer-forbidden",
      );
    }
    if (status === "changed") {
      return renderStateBanner(
        t("fileChanged"),
        undefined,
        onReload ? (
          <Button type="button" variant="secondary" size="sm" onClick={onReload}>
            <RefreshCw className="size-3.5" aria-hidden="true" />
            <span>{t("reload")}</span>
          </Button>
        ) : null,
        "file-viewer-changed",
      );
    }
    if (status === "not_found") {
      return renderStateBanner(t("fileNotFound"), undefined, undefined, "file-viewer-not-found");
    }
    if (status === "too_large") {
      return renderStateBanner(
        t("fileTooLarge"),
        meta ? formatFileSize(meta.sizeBytes) : null,
        allowDownload && onDownload ? (
          <Button type="button" variant="secondary" size="sm" onClick={onDownload}>
            <Download className="size-3.5" aria-hidden="true" />
            <span>{t("download")}</span>
          </Button>
        ) : null,
        "file-viewer-too-large",
      );
    }
    if (status === "unsupported") {
      return renderStateBanner(
        t("unsupportedFormat"),
        effectiveMime,
        allowDownload && onDownload ? (
          <Button type="button" variant="secondary" size="sm" onClick={onDownload}>
            <Download className="size-3.5" aria-hidden="true" />
            <span>{t("download")}</span>
          </Button>
        ) : null,
        "file-viewer-unsupported",
      );
    }
    if (status === "error") {
      return renderStateBanner(
        t("loadFailed"),
        errorMessage,
        onReload ? (
          <Button type="button" variant="secondary" size="sm" onClick={onReload}>
            <RefreshCw className="size-3.5" aria-hidden="true" />
            <span>{t("reload")}</span>
          </Button>
        ) : null,
        "file-viewer-error",
      );
    }

    if (status === "executable_gate") {
      return (
        <div
          data-testid="file-viewer-executable-gate"
          className="flex flex-1 flex-col items-center justify-center gap-4 p-6 text-center"
        >
          <ShieldAlert className="size-8 text-[var(--amb)]" aria-hidden="true" />
          <div className="space-y-1">
            <div className="text-[length:var(--t-title)] font-semibold text-[var(--fg)]">
              {t("executableTitle")}
            </div>
            <p className="text-[length:var(--t-body)] font-medium text-[var(--fg)]">
              {t("executableWarning")}
            </p>
            <p className="max-w-sm text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {t("executableNote")}
            </p>
          </div>
          <div className="flex flex-wrap items-center justify-center gap-2">
            <Button
              type="button"
              variant="default"
              size="sm"
              data-testid="exec-cancel-btn"
              onClick={onCancelExecutable}
            >
              {t("cancel")}
            </Button>
            {onAllowExecutable && (
              <Button
                type="button"
                variant="secondary"
                size="sm"
                data-testid="exec-view-source-btn"
                onClick={onAllowExecutable}
              >
                {t("viewSourceReadOnly")}
              </Button>
            )}
          </div>
        </div>
      );
    }

    if (!meta) return renderStateBanner(t("viewerLabel"));

    if (displayKind === "html") {
      if (mode === "source") return <SourceCodeView content={textContent ?? ""} {...sourceProps} />;
      if (htmlPreview !== undefined) {
        return (
          <div className="flex min-h-0 flex-1 flex-col">
            <NoticeBar tone="warn">{t("htmlNotice")}</NoticeBar>
            <div
              data-testid="file-viewer-html-structured"
              className="min-h-0 flex-1 space-y-3 overflow-auto p-4"
            >
              <SafeHtmlPreviewBody htmlPreview={htmlPreview} ko={ko} />
            </div>
          </div>
        );
      }
      if (!previewMarkup?.trim()) {
        return <EmptyPreviewNotice message={t("emptyOutput")} />;
      }
      return (
        <div className="flex min-h-0 flex-1 flex-col">
          <NoticeBar tone="warn">{t("htmlNotice")}</NoticeBar>
          <iframe
            data-testid="file-viewer-html-iframe"
            title={meta.name}
            sandbox=""
            referrerPolicy="no-referrer"
            srcDoc={buildSandboxedHtmlSrcDoc(previewMarkup, resolvedTheme)}
            className="min-h-0 w-full flex-1 border-0 bg-[var(--bg)]"
          />
        </div>
      );
    }

    if (displayKind === "chart") {
      if (mode === "source") return <SourceCodeView content={textContent ?? ""} {...sourceProps} />;
      if (chartAnalysis?.ok) {
        return (
          <SafeChartView
            chart={chartAnalysis.chart}
            selectedIndex={selectedChartIdx}
            onSelectIndex={setSelectedChartIdx}
          />
        );
      }
      return <SourceCodeView content={textContent ?? ""} {...sourceProps} />;
    }

    if (displayKind === "notebook") {
      if (mode === "source") return <SourceCodeView content={textContent ?? ""} {...sourceProps} />;
      if (!notebookAnalysis || (!notebookAnalysis.ok && notebookAnalysis.reason === "empty")) {
        return <EmptyPreviewNotice message={t("emptyOutput")} />;
      }
      if (!notebookAnalysis.ok) {
        return (
          <div className="flex min-h-0 flex-1 flex-col">
            {notebookAnalysis.reason === "limit_exceeded" ? (
              <NoticeBar tone="warn">{t("structuredFallback")}</NoticeBar>
            ) : (
              <NoticeBar tone="warn" testId="file-viewer-damaged-notice">
                {t("damagedOutput")}
              </NoticeBar>
            )}
            <SourceCodeView content={textContent ?? ""} {...sourceProps} />
          </div>
        );
      }
      return <SafeNotebookView notebook={notebookAnalysis.notebook} />;
    }

    if (displayKind === "svg") {
      if (mode === "source") return <SourceCodeView content={textContent ?? ""} {...sourceProps} />;
      if (!previewMarkup?.trim()) {
        return <EmptyPreviewNotice message={t("emptyOutput")} />;
      }
      const svgSrc = buildSafeSvgDataUrl(previewMarkup);
      const baseWidth = expandedView ? 420 : 280;
      const widthPx = Math.round((baseWidth * svgZoom) / 100);
      return (
        <div className="flex min-h-0 flex-1 flex-col">
          <NoticeBar>{t("svgNotice")}</NoticeBar>
          <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[var(--line)] bg-[var(--s1)] px-3 py-1.5">
            <span className="truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {meta.name}
            </span>
            <div className="flex shrink-0 items-center gap-1">
              <Button
                type="button"
                variant="ghost"
                size="icon-xs"
                data-testid="file-viewer-svg-zoom-out"
                aria-label={t("zoomOut")}
                disabled={svgZoom <= SVG_ZOOM_MIN}
                onClick={() => setSvgZoom(svgZoom - SVG_ZOOM_STEP)}
              >
                <Minus className="size-3.5" aria-hidden="true" />
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="xs"
                data-testid="file-viewer-svg-zoom-reset"
                aria-label={t("zoomReset")}
                onClick={() => setSvgZoom(100)}
                className="font-mono text-[length:var(--t-2xs)] tabular-nums"
              >
                {svgZoom}% · {t("fit")}
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="icon-xs"
                data-testid="file-viewer-svg-zoom-in"
                aria-label={t("zoomIn")}
                disabled={svgZoom >= SVG_ZOOM_MAX}
                onClick={() => setSvgZoom(svgZoom + SVG_ZOOM_STEP)}
              >
                <Plus className="size-3.5" aria-hidden="true" />
              </Button>
            </div>
          </div>
          <div className="flex min-h-0 flex-1 items-center justify-center overflow-auto bg-[var(--sunk)] p-4">
            <div style={{ width: `${widthPx}px` }} className="max-w-full shrink-0">
              <img
                data-testid="file-viewer-svg-img"
                src={svgSrc}
                alt={meta.name}
                className="block h-auto w-full object-contain"
              />
            </div>
          </div>
        </div>
      );
    }

    if (displayKind === "markdown") {
      if (mode === "source") return <SourceCodeView content={textContent ?? ""} {...sourceProps} />;
      return <SafeMarkdownView content={textContent ?? ""} />;
    }

    if (displayKind === "json") {
      if (mode === "source") return <SourceCodeView content={textContent ?? ""} {...sourceProps} />;
      return <JsonStructuredView content={textContent ?? ""} sourceProps={sourceProps} />;
    }

    if (displayKind === "csv") {
      if (mode === "source") return <SourceCodeView content={textContent ?? ""} {...sourceProps} />;
      return (
        <CsvStructuredView
          content={textContent ?? ""}
          mimeType={effectiveMime}
          path={meta.path || meta.name}
          sourceProps={sourceProps}
        />
      );
    }

    if (displayKind === "image") {
      return (
        <div
          data-testid="file-viewer-image"
          className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 overflow-auto bg-[var(--sunk)] p-4"
        >
          {objectUrl && (
            <button
              type="button"
              onClick={() => onOpenLightbox?.(0)}
              className="max-h-full max-w-full cursor-zoom-in rounded-[var(--r-md)] outline-none focus-visible:ring-2 focus-visible:ring-[var(--ring)]"
            >
              <img
                src={objectUrl}
                alt={meta.name}
                className="max-h-full max-w-full rounded-[var(--r-md)] object-contain"
              />
            </button>
          )}
          {onOpenLightbox && (
            <Button
              type="button"
              variant="secondary"
              size="sm"
              data-testid="file-viewer-open-lightbox"
              onClick={() => onOpenLightbox(0)}
            >
              <Maximize2 className="size-3.5" aria-hidden="true" />
              <span>{t("openFullScreen")}</span>
            </Button>
          )}
        </div>
      );
    }

    if (displayKind === "audio") {
      return (
        <div
          data-testid="file-viewer-audio"
          className="flex flex-1 flex-col items-center justify-center gap-3 p-6"
        >
          {objectUrl && !mediaError ? (
            <audio
              data-testid="file-viewer-audio-el"
              src={objectUrl}
              controls
              preload="metadata"
              onError={() => setFailedObjectUrl(objectUrl)}
              className="w-full max-w-md"
            >
              <track kind="captions" />
            </audio>
          ) : (
            <div className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {t("mediaCodecFallback")}
            </div>
          )}
          <div className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {meta.name} · {formatFileSize(meta.sizeBytes)} · {effectiveMime}
          </div>
          {allowDownload && onDownload && (
            <Button type="button" variant="secondary" size="sm" onClick={onDownload}>
              <Download className="size-3.5" aria-hidden="true" />
              <span>{t("download")}</span>
            </Button>
          )}
        </div>
      );
    }

    if (displayKind === "video") {
      return (
        <div
          data-testid="file-viewer-video"
          className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 bg-[var(--sunk)] p-4"
        >
          {objectUrl && !mediaError ? (
            <video
              data-testid="file-viewer-video-el"
              src={objectUrl}
              controls
              preload="metadata"
              playsInline
              onError={() => setFailedObjectUrl(objectUrl)}
              className="max-h-full max-w-full rounded-[var(--r-md)]"
            >
              <track kind="captions" />
            </video>
          ) : (
            <div className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {t("mediaCodecFallback")}
            </div>
          )}
          <div className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
            {meta.name} · {formatFileSize(meta.sizeBytes)} · {effectiveMime}
          </div>
          {allowDownload && onDownload && (
            <Button type="button" variant="secondary" size="sm" onClick={onDownload}>
              <Download className="size-3.5" aria-hidden="true" />
              <span>{t("download")}</span>
            </Button>
          )}
        </div>
      );
    }

    if (displayKind === "pdf") {
      return (
        <div data-testid="file-viewer-pdf" className="flex min-h-0 flex-1 flex-col">
          <NoticeBar>{t("pdfFallback")}</NoticeBar>
          <div className="flex flex-1 flex-col items-center justify-center gap-4 p-6">
            <dl className="grid w-full max-w-sm grid-cols-2 gap-x-4 gap-y-2 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--lift)] p-4 text-[length:var(--t-2xs)]">
              <dt className="text-[var(--fg3)]">{t("metadataName")}</dt>
              <dd className="truncate text-right font-medium text-[var(--fg)]">{meta.name}</dd>
              <dt className="text-[var(--fg3)]">{t("metadataSize")}</dt>
              <dd className="text-right font-mono text-[var(--fg)] tabular-nums">
                {formatFileSize(meta.sizeBytes)}
              </dd>
              <dt className="text-[var(--fg3)]">{t("metadataMime")}</dt>
              <dd className="truncate text-right font-mono text-[var(--fg)]">{effectiveMime}</dd>
            </dl>
            {allowDownload && onDownload && (
              <Button type="button" variant="secondary" size="sm" onClick={onDownload}>
                <Download className="size-3.5" aria-hidden="true" />
                <span>{t("download")}</span>
              </Button>
            )}
          </div>
        </div>
      );
    }

    if (displayKind === "binary" || (displayKind === "executable" && textContent === null)) {
      return (
        <div
          data-testid="file-viewer-binary"
          className="flex flex-1 flex-col items-center justify-center gap-4 p-6"
        >
          <dl className="grid w-full max-w-sm grid-cols-2 gap-x-4 gap-y-2 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--lift)] p-4 text-[length:var(--t-2xs)]">
            <dt className="text-[var(--fg3)]">{t("metadataName")}</dt>
            <dd className="truncate text-right font-medium text-[var(--fg)]">{meta.name}</dd>
            <dt className="text-[var(--fg3)]">{t("metadataSize")}</dt>
            <dd className="text-right font-mono text-[var(--fg)] tabular-nums">
              {formatFileSize(meta.sizeBytes)}
            </dd>
            <dt className="text-[var(--fg3)]">{t("metadataMime")}</dt>
            <dd className="truncate text-right font-mono text-[var(--fg)]">{effectiveMime}</dd>
            <dt className="text-[var(--fg3)]">{t("metadataStatus")}</dt>
            <dd className="text-right text-[var(--fg)]">
              {meta.isExecutable ? t("metadataExecutableYes") : t("metadataExecutableNo")}
            </dd>
          </dl>
          {allowDownload && onDownload && (
            <Button type="button" variant="secondary" size="sm" onClick={onDownload}>
              <Download className="size-3.5" aria-hidden="true" />
              <span>{t("download")}</span>
            </Button>
          )}
        </div>
      );
    }

    return <SourceCodeView content={textContent ?? ""} {...sourceProps} />;
  };

  const renderHeader = (expandedView: boolean) => {
    if (!meta || (!expandedView && hideHeader)) return null;
    return (
      <header className="flex shrink-0 flex-wrap items-center gap-1.5 border-b border-[var(--line)] bg-[var(--s1)] px-3 py-2">
        <span
          data-testid={expandedView ? "file-viewer-expanded-title" : "file-viewer-title"}
          className="min-w-0 flex-1 truncate font-mono text-[length:var(--t-2xs)] font-medium text-[var(--fg)]"
          title={meta.path}
        >
          {meta.name}
        </span>
        {!expandedView && headerSlot}
        {canToggle && (
          <fieldset
            aria-label={meta.name}
            className="inline-flex shrink-0 items-center rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] p-0.5"
          >
            <button
              type="button"
              data-testid={
                expandedView ? "file-viewer-expanded-mode-preview" : "file-viewer-mode-preview"
              }
              aria-pressed={mode === "preview"}
              onClick={() => setMode("preview")}
              className={cn(
                "rounded-[var(--r-sm)] px-2 py-0.5 text-[length:var(--t-2xs)] font-medium transition-colors",
                mode === "preview"
                  ? "bg-[var(--bg)] text-[var(--fg)] shadow-[var(--lift-1)]"
                  : "text-[var(--fg3)] hover:text-[var(--fg)]",
              )}
            >
              {t("preview")}
            </button>
            <button
              type="button"
              data-testid={
                expandedView ? "file-viewer-expanded-mode-source" : "file-viewer-mode-source"
              }
              aria-pressed={mode === "source"}
              onClick={() => setMode("source")}
              className={cn(
                "rounded-[var(--r-sm)] px-2 py-0.5 text-[length:var(--t-2xs)] font-medium transition-colors",
                mode === "source"
                  ? "bg-[var(--bg)] text-[var(--fg)] shadow-[var(--lift-1)]"
                  : "text-[var(--fg3)] hover:text-[var(--fg)]",
              )}
            >
              {t("source")}
            </button>
          </fieldset>
        )}
        {hasCopyableText && (
          <Button
            type="button"
            variant="ghost"
            size="xs"
            data-testid={expandedView ? "file-viewer-expanded-copy" : "file-viewer-copy"}
            aria-label={t("copySource")}
            onClick={() => void handleCopySource()}
            className="shrink-0"
          >
            {isCopied ? (
              <Check className="size-3.5" aria-hidden="true" />
            ) : (
              <Copy className="size-3.5" aria-hidden="true" />
            )}
            <span>{isCopied ? t("copied") : t("copySource")}</span>
          </Button>
        )}
        {canExpand &&
          (expandedView ? (
            <Button
              type="button"
              variant="ghost"
              size="xs"
              data-testid="file-viewer-restore"
              aria-label={t("restore")}
              onClick={closeExpanded}
              className="shrink-0"
            >
              <X className="size-3.5" aria-hidden="true" />
              <span>{t("restore")}</span>
            </Button>
          ) : (
            <Button
              ref={expandTriggerRef}
              type="button"
              variant="ghost"
              size="xs"
              data-testid="file-viewer-expand"
              aria-label={t("expand")}
              onClick={() => setExpandedPath(meta.path)}
              className="shrink-0"
            >
              <Maximize2 className="size-3.5" aria-hidden="true" />
              <span>{t("expand")}</span>
            </Button>
          ))}
        {allowDownload && onDownload && status !== "executable_gate" && (
          <Button
            type="button"
            variant="ghost"
            size="icon-xs"
            data-testid={expandedView ? "file-viewer-expanded-download" : "file-viewer-download"}
            aria-label={t("download")}
            onClick={onDownload}
            className="shrink-0"
          >
            <Download className="size-3.5" aria-hidden="true" />
          </Button>
        )}
      </header>
    );
  };

  return (
    <>
      <section
        ref={attachViewerRoot}
        data-testid="file-viewer"
        data-format={displayKind}
        aria-label={t("viewerLabel")}
        className={cn("flex min-h-0 flex-1 flex-col bg-[var(--bg)] text-[var(--fg)]", className)}
      >
        {renderHeader(false)}
        {renderBody(false)}
      </section>
      {isExpanded && meta && (
        <dialog
          ref={attachDialog}
          data-testid="file-viewer-expand-dialog"
          aria-label={t("expandedLabel", { name: meta.name })}
          onCancel={(event) => {
            event.preventDefault();
            closeExpanded();
          }}
          onClick={(event) => {
            if (event.target === event.currentTarget) closeExpanded();
          }}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.preventDefault();
              event.stopPropagation();
              closeExpanded();
            }
          }}
          onClose={() => {
            setExpandedPath(null);
            expandTriggerRef.current?.focus({ preventScroll: true });
          }}
          className="m-auto flex h-[min(90vh,860px)] w-[min(96vw,1080px)] max-w-none flex-col overflow-hidden rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--bg)] p-0 text-[var(--fg)] shadow-[var(--lift-3)] backdrop:bg-[var(--scrim)]"
        >
          <div className="flex min-h-0 flex-1 flex-col">
            {renderHeader(true)}
            {renderBody(true)}
          </div>
        </dialog>
      )}
    </>
  );
}

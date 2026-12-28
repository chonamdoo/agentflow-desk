import {
  AlertTriangle,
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
  RefreshCw,
  Search,
  ShieldAlert,
} from "lucide-react";
import { type ReactNode, useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import type { FileMetaResponse, GalleryItem, ViewerKind } from "@/lib/file-viewer-api";
import {
  analyzeJsonText,
  buildSafeSvgDataUrl,
  buildSandboxedHtmlSrcDoc,
  findLineMatches,
  formatCellValue,
  formatFileSize,
  parseCsvRfc4180,
  parseSafeMarkdownBlocks,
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
  readonly hideHeader?: boolean;
  readonly theme?: "light" | "dark";
  readonly className?: string;
  readonly headerSlot?: ReactNode;
}

function NoticeBar({ children, tone = "neutral" }: { children: ReactNode; tone?: "neutral" | "warn" }) {
  return (
    <div
      role="status"
      data-testid="file-viewer-notice"
      className={cn(
        "flex shrink-0 items-center gap-2 border-b border-[var(--line)] px-3 py-1.5 text-[length:var(--t-2xs)]",
        tone === "warn"
          ? "bg-[var(--ambs)] text-[var(--amb)]"
          : "bg-[var(--s2)] text-[var(--fg3)]",
      )}
    >
      <AlertTriangle className="size-3.5 shrink-0" aria-hidden="true" />
      <span className="min-w-0 flex-1">{children}</span>
    </div>
  );
}

function InlineMarkdownText({ text }: { text: string }) {
  const { t } = useFileViewerI18n();
  const tokens = useMemo(() => tokenizeSafeMarkdownInline(text), [text]);
  return (
    <>
      {tokens.map((token, idx) => {
        if (token.type === "strong") {
          return (
            <strong key={idx} className="font-semibold">
              {token.value}
            </strong>
          );
        }
        if (token.type === "em") {
          return <em key={idx}>{token.value}</em>;
        }
        if (token.type === "code") {
          return (
            <code
              key={idx}
              className="rounded-[var(--r-xs)] bg-[var(--s2)] px-1 py-0.5 font-mono text-[length:var(--t-2xs)]"
            >
              {token.value}
            </code>
          );
        }
        if (token.type === "link") {
          return (
            <a
              key={idx}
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
              key={idx}
              data-testid="md-blocked-image"
              className="inline-flex items-center gap-1 rounded-[var(--r-sm)] border border-[var(--line)] bg-[var(--s2)] px-2 py-0.5 align-middle text-[length:var(--t-2xs)] text-[var(--fg3)]"
            >
              <ImageOff className="size-3 shrink-0" aria-hidden="true" />
              <span>{token.alt || t("remoteImageBlocked")}</span>
            </span>
          );
        }
        return <span key={idx}>{token.value}</span>;
      })}
    </>
  );
}

function SafeMarkdownView({ content }: { content: string }) {
  const { t } = useFileViewerI18n();
  const blocks = useMemo(() => parseSafeMarkdownBlocks(content), [content]);
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <NoticeBar>{t("markdownNotice")}</NoticeBar>
      <div
        data-testid="file-viewer-markdown"
        className="min-h-0 flex-1 space-y-3 overflow-auto p-4 text-[length:var(--t-body)] leading-relaxed text-[var(--fg)]"
      >
        {blocks.map((block, idx) => {
          if (block.type === "heading") {
            const cls =
              block.level === 1
                ? "text-[length:var(--t-h2)] font-semibold"
                : block.level === 2
                  ? "text-[length:var(--t-title)] font-semibold"
                  : "text-[length:var(--t-body)] font-semibold";
            return (
              <div key={idx} role="heading" aria-level={block.level} className={cls}>
                <InlineMarkdownText text={block.text} />
              </div>
            );
          }
          if (block.type === "code") {
            return (
              <pre
                key={idx}
                className="overflow-x-auto rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] p-3 font-mono text-[length:var(--t-ui)] text-[var(--fg)]"
              >
                <code>{block.code}</code>
              </pre>
            );
          }
          if (block.type === "blockquote") {
            return (
              <blockquote
                key={idx}
                className="border-l-2 border-[var(--line-2)] pl-3 text-[var(--fg2)]"
              >
                <InlineMarkdownText text={block.text} />
              </blockquote>
            );
          }
          if (block.type === "hr") {
            return <hr key={idx} className="border-[var(--line)]" />;
          }
          if (block.type === "list") {
            const ListTag = block.ordered ? "ol" : "ul";
            return (
              <ListTag
                key={idx}
                className={cn("space-y-1 pl-5", block.ordered ? "list-decimal" : "list-disc")}
              >
                {block.items.map((item, itemIdx) => (
                  <li key={itemIdx}>
                    <InlineMarkdownText text={item} />
                  </li>
                ))}
              </ListTag>
            );
          }
          return (
            <p key={idx}>
              <InlineMarkdownText text={block.text} />
            </p>
          );
        })}
      </div>
    </div>
  );
}

function SourceCodeView({ content }: { content: string }) {
  const { t } = useFileViewerI18n();
  const [query, setQuery] = useState("");
  const [activeMatchIdx, setActiveMatchIdx] = useState(0);
  const [copied, setCopied] = useState(false);

  const lines = useMemo(() => content.split("\n"), [content]);
  const matches = useMemo(() => findLineMatches(content, query), [content, query]);
  const boundedMatchIdx = matches.length > 0 ? activeMatchIdx % matches.length : 0;
  const activeLine = matches[boundedMatchIdx] ?? null;

  const handleCopy = async () => {
    if (!navigator.clipboard?.writeText) return;
    await navigator.clipboard.writeText(content).catch(() => {});
    setCopied(true);
    setTimeout(() => setCopied(false), 1_500);
  };

  return (
    <div data-testid="file-viewer-source" className="flex min-h-0 flex-1 flex-col">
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
              setQuery(event.target.value);
              setActiveMatchIdx(0);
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
                setActiveMatchIdx((prev) => (prev - 1 + matches.length) % Math.max(1, matches.length))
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
              onClick={() => setActiveMatchIdx((prev) => (prev + 1) % Math.max(1, matches.length))}
            >
              <ChevronDown className="size-3.5" aria-hidden="true" />
            </Button>
          </div>
        )}
        <span className="hidden shrink-0 font-mono text-[length:var(--t-2xs)] text-[var(--fg4)] tabular-nums sm:inline">
          {t("lineCount", { count: lines.length })}
        </span>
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

function JsonStructuredView({ content }: { content: string }) {
  const { t } = useFileViewerI18n();
  const analysis = useMemo(() => analyzeJsonText(content), [content]);
  const [subMode, setSubMode] = useState<"tree" | "table">("tree");

  if (!analysis.ok) {
    return (
      <div className="flex min-h-0 flex-1 flex-col">
        {analysis.reason === "limit_exceeded" && (
          <NoticeBar tone="warn">{t("structuredFallback")}</NoticeBar>
        )}
        <SourceCodeView content={content} />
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
                  <th key={col} className="whitespace-nowrap px-2.5 py-1.5 font-semibold text-[var(--fg)]">
                    {col}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {analysis.tableRows.map((row, rowIdx) => (
                <tr key={rowIdx} className="border-b border-[var(--line)] hover:bg-[var(--hov)]">
                  {analysis.tableColumns?.map((col) => (
                    <td
                      key={col}
                      className="whitespace-pre-wrap break-words px-2.5 py-1.5 font-mono text-[var(--fg2)]"
                    >
                      {formatCellValue(row[col])}
                    </td>
                  ))}
                </tr>
              ))}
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

function CsvStructuredView({ content, mimeType }: { content: string; mimeType: string }) {
  const { t } = useFileViewerI18n();
  const normalizedMime = mimeType.split(";")[0]?.trim().toLowerCase() ?? "";
  const delimiter = normalizedMime === "text/tab-separated-values" ? "\t" : ",";
  const parsed = useMemo(() => parseCsvRfc4180(content, delimiter), [content, delimiter]);

  if (!parsed.ok) {
    return (
      <div className="flex min-h-0 flex-1 flex-col">
        {parsed.reason === "limit_exceeded" && (
          <NoticeBar tone="warn">{t("structuredFallback")}</NoticeBar>
        )}
        <SourceCodeView content={content} />
      </div>
    );
  }

  return (
    <div data-testid="file-viewer-csv" className="flex min-h-0 flex-1 flex-col">
      <NoticeBar>{t("csvNotice")}</NoticeBar>
      <div className="min-h-0 flex-1 overflow-auto p-3">
        <table className="w-full border-collapse text-left text-[length:var(--t-2xs)]">
          <thead>
            <tr className="border-b border-[var(--line)] bg-[var(--s2)]">
              {parsed.headers.map((header, colIdx) => (
                <th key={colIdx} className="whitespace-nowrap px-2.5 py-1.5 font-semibold text-[var(--fg)]">
                  {header}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {parsed.rows.map((row, rowIdx) => (
              <tr key={rowIdx} className="border-b border-[var(--line)] hover:bg-[var(--hov)]">
                {row.map((cell, colIdx) => (
                  <td
                    key={colIdx}
                    className="whitespace-pre-wrap break-words px-2.5 py-1.5 font-mono text-[var(--fg2)]"
                  >
                    {cell}
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}

function supportsPreviewSourceToggle(kind: ViewerKind): boolean {
  return kind === "html" || kind === "svg" || kind === "markdown" || kind === "json" || kind === "csv";
}

export function FileViewer({
  status,
  meta,
  textContent,
  previewMarkup,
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
  hideHeader = false,
  theme,
  className,
  headerSlot,
}: FileViewerProps) {
  const { t } = useFileViewerI18n();
  const storeTheme = useResolvedTheme();
  const resolvedTheme = theme ?? storeTheme;
  const [modeByPath, setModeByPath] = useState<{
    readonly path: string;
    readonly mode: "preview" | "source";
  } | null>(null);
  const [failedObjectUrl, setFailedObjectUrl] = useState<string | null>(null);

  const kind = meta?.viewerKind ?? "code";
  const mode = meta && modeByPath?.path === meta.path ? modeByPath.mode : "preview";
  const setMode = (nextMode: "preview" | "source") => {
    if (meta) setModeByPath({ path: meta.path, mode: nextMode });
  };
  const mediaError = Boolean(objectUrl && failedObjectUrl === objectUrl);
  const effectiveMime = verifiedMime ?? meta?.mimeType ?? "application/octet-stream";
  const canToggle = Boolean(
    meta && status !== "executable_gate" && !meta.isExecutable && supportsPreviewSourceToggle(kind),
  );
  const showGallery =
    status === "idle" && galleryItems !== undefined;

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

  const renderBody = () => {
    if (showGallery) return renderGallery();
    if (status === "idle") return renderStateBanner(t("viewerLabel"));
    if (status === "loading") return renderStateBanner(t("loading"), undefined, undefined, "file-viewer-loading");
    if (status === "forbidden") {
      return renderStateBanner(t("permissionDenied"), undefined, undefined, "file-viewer-forbidden");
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

    if (kind === "html") {
      if (mode === "source") return <SourceCodeView content={textContent ?? ""} />;
      return (
        <div className="flex min-h-0 flex-1 flex-col">
          <NoticeBar tone="warn">{t("htmlNotice")}</NoticeBar>
          <iframe
            data-testid="file-viewer-html-iframe"
            title={meta.name}
            sandbox=""
            referrerPolicy="no-referrer"
            srcDoc={buildSandboxedHtmlSrcDoc(previewMarkup ?? "", resolvedTheme)}
            className="min-h-0 w-full flex-1 border-0 bg-[var(--bg)]"
          />
        </div>
      );
    }

    if (kind === "svg") {
      if (mode === "source") return <SourceCodeView content={textContent ?? ""} />;
      const svgSrc = buildSafeSvgDataUrl(previewMarkup ?? "");
      return (
        <div className="flex min-h-0 flex-1 flex-col">
          <NoticeBar>{t("svgNotice")}</NoticeBar>
          <div className="flex min-h-0 flex-1 items-center justify-center overflow-auto bg-[var(--sunk)] p-4">
            <img
              data-testid="file-viewer-svg-img"
              src={svgSrc}
              alt={meta.name}
              className="max-h-full max-w-full object-contain"
            />
          </div>
        </div>
      );
    }

    if (kind === "markdown") {
      if (mode === "source") return <SourceCodeView content={textContent ?? ""} />;
      return <SafeMarkdownView content={textContent ?? ""} />;
    }

    if (kind === "json") {
      if (mode === "source") return <SourceCodeView content={textContent ?? ""} />;
      return <JsonStructuredView content={textContent ?? ""} />;
    }

    if (kind === "csv") {
      if (mode === "source") return <SourceCodeView content={textContent ?? ""} />;
      return <CsvStructuredView content={textContent ?? ""} mimeType={effectiveMime} />;
    }

    if (kind === "image") {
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

    if (kind === "audio") {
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

    if (kind === "video") {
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

    if (kind === "pdf") {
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

    if (kind === "binary" || (kind === "executable" && textContent === null)) {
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

    return <SourceCodeView content={textContent ?? ""} />;
  };

  return (
    <section
      data-testid="file-viewer"
      aria-label={t("viewerLabel")}
      className={cn("flex min-h-0 flex-1 flex-col bg-[var(--bg)] text-[var(--fg)]", className)}
    >
      {meta && !hideHeader && (
        <header className="flex shrink-0 items-center gap-2 border-b border-[var(--line)] bg-[var(--s1)] px-3 py-2">
          <span
            data-testid="file-viewer-title"
            className="min-w-0 flex-1 truncate font-mono text-[length:var(--t-2xs)] font-medium text-[var(--fg)]"
            title={meta.path}
          >
            {meta.name}
          </span>
          {headerSlot}
          {canToggle && (
            <fieldset
              aria-label={meta.name}
              className="inline-flex shrink-0 items-center rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] p-0.5"
            >
              <button
                type="button"
                data-testid="file-viewer-mode-preview"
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
                data-testid="file-viewer-mode-source"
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
          {allowDownload && onDownload && status !== "executable_gate" && (
            <Button
              type="button"
              variant="ghost"
              size="icon-xs"
              data-testid="file-viewer-download"
              aria-label={t("download")}
              onClick={onDownload}
              className="shrink-0"
            >
              <Download className="size-3.5" aria-hidden="true" />
            </Button>
          )}
        </header>
      )}
      {renderBody()}
    </section>
  );
}

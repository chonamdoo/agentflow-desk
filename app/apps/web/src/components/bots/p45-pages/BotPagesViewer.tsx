import {
  CAROUSEL_WINDOW_SIZE,
  type CompiledPageBundle,
  type DataSnapshotRow,
  MAX_RENDERED_LIBRARY_ROWS,
  type PageDataSnapshot,
  PREVIEW_BLOB_LRU_MAX_BYTES,
  PREVIEW_BLOB_LRU_MAX_ENTRIES,
} from "@codeden/contracts/bots";
import { useEffect, useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import {
  AF_BTN_DANGER,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  AF_SURFACE_CARD,
  AF_SURFACE_WELL,
  tonePillStyle,
} from "../bot-design-tokens";
import { HtmlResultCard } from "./HtmlResultCard";
import type { PagePreview } from "./page-preview";
import { SnapshotTable } from "./SnapshotTable";
import { StoredPage } from "./StoredPage";

export interface BlobUrlApi {
  createObjectURL: (blob: Blob) => string;
  revokeObjectURL: (url: string) => void;
}

export interface PreviewBlobEntry {
  key: string;
  url: string;
  byteLength: number;
}

export class PreviewBlobLru {
  private readonly maxEntries: number;
  private readonly maxBytes: number;
  private readonly api: BlobUrlApi;
  private readonly map = new Map<string, PreviewBlobEntry>();
  private totalBytes = 0;

  constructor(options?: { maxEntries?: number; maxBytes?: number; api?: BlobUrlApi }) {
    this.maxEntries = Math.max(1, options?.maxEntries ?? PREVIEW_BLOB_LRU_MAX_ENTRIES);
    this.maxBytes = Math.max(1, options?.maxBytes ?? PREVIEW_BLOB_LRU_MAX_BYTES);
    this.api = options?.api ?? {
      createObjectURL: (blob: Blob) => URL.createObjectURL(blob),
      revokeObjectURL: (url: string) => URL.revokeObjectURL(url),
    };
  }

  get size(): number {
    return this.map.size;
  }

  get bytes(): number {
    return this.totalBytes;
  }

  get(key: string): string | null {
    const existing = this.map.get(key);
    if (!existing) return null;
    this.map.delete(key);
    this.map.set(key, existing);
    return existing.url;
  }

  put(key: string, blob: Blob): string | null {
    const byteLength = blob.size;
    if (byteLength > this.maxBytes) {
      return null;
    }
    const prior = this.map.get(key);
    if (prior) {
      this.map.delete(key);
      this.totalBytes -= prior.byteLength;
      this.api.revokeObjectURL(prior.url);
    }
    while (
      this.map.size > 0 &&
      (this.map.size >= this.maxEntries || this.totalBytes + byteLength > this.maxBytes)
    ) {
      const oldestKey = this.map.keys().next().value;
      if (oldestKey === undefined) break;
      const oldest = this.map.get(oldestKey);
      this.map.delete(oldestKey);
      if (oldest) {
        this.totalBytes -= oldest.byteLength;
        this.api.revokeObjectURL(oldest.url);
      }
    }
    const url = this.api.createObjectURL(blob);
    this.map.set(key, { key, url, byteLength });
    this.totalBytes += byteLength;
    return url;
  }

  delete(key: string): boolean {
    const existing = this.map.get(key);
    if (!existing) return false;
    this.map.delete(key);
    this.totalBytes -= existing.byteLength;
    this.api.revokeObjectURL(existing.url);
    return true;
  }

  clear(): void {
    for (const entry of this.map.values()) {
      this.api.revokeObjectURL(entry.url);
    }
    this.map.clear();
    this.totalBytes = 0;
  }
}

export interface KpiVerificationRow {
  id: string;
  label: string;
  expectedValue: number;
  computedValue: number;
  verified: boolean;
}

export function computeKpiVerification(snapshot: PageDataSnapshot): KpiVerificationRow[] {
  return snapshot.declaredKpis.map((kpi) => {
    const nums: number[] = [];
    for (const row of snapshot.rows) {
      const raw = row[kpi.column];
      if (typeof raw === "number" && Number.isFinite(raw)) {
        nums.push(raw);
      }
    }
    let computedValue = 0;
    switch (kpi.op) {
      case "count":
        computedValue = nums.length;
        break;
      case "sum":
        computedValue = nums.reduce((acc, n) => acc + n, 0);
        break;
      case "avg":
        computedValue = nums.length === 0 ? 0 : nums.reduce((acc, n) => acc + n, 0) / nums.length;
        break;
      case "min":
        computedValue = nums.length === 0 ? 0 : Math.min(...nums);
        break;
      case "max":
        computedValue = nums.length === 0 ? 0 : Math.max(...nums);
        break;
    }
    const verified = Math.abs(computedValue - kpi.expectedValue) <= kpi.tolerance;
    return {
      id: kpi.id,
      label: kpi.label,
      expectedValue: kpi.expectedValue,
      computedValue,
      verified,
    };
  });
}

export interface ProjectedSnapshotRow {
  rowKey: string;
  row: DataSnapshotRow;
}

export function projectSnapshotRows(params: {
  snapshot: PageDataSnapshot;
  searchText: string;
  dateFrom: string;
  dateTo: string;
  sortColumn: string | null;
  sortDir: "asc" | "desc";
  limit?: number;
}): { rows: ProjectedSnapshotRow[]; totalMatched: number } {
  const needle = params.searchText.trim().toLowerCase();
  const dateCol = params.snapshot.dateColumn;

  const indexed: ProjectedSnapshotRow[] = [];
  for (let i = 0; i < params.snapshot.rows.length; i += 1) {
    const row = params.snapshot.rows[i];
    if (!row) continue;
    if (dateCol && (params.dateFrom.length > 0 || params.dateTo.length > 0)) {
      const rawDate = row[dateCol];
      const dateStr = typeof rawDate === "string" ? rawDate : "";
      if (params.dateFrom.length > 0 && dateStr < params.dateFrom) continue;
      if (params.dateTo.length > 0 && dateStr > params.dateTo) continue;
    }
    if (needle.length > 0) {
      const matched = Object.values(row).some(
        (v) => v !== null && v !== undefined && String(v).toLowerCase().includes(needle),
      );
      if (!matched) continue;
    }
    indexed.push({ rowKey: `row-${i}`, row });
  }

  const sorted = [...indexed];
  if (params.sortColumn) {
    const col = params.sortColumn;
    const mul = params.sortDir === "asc" ? 1 : -1;
    sorted.sort((a, b) => {
      const av = a.row[col];
      const bv = b.row[col];
      if (typeof av === "number" && typeof bv === "number") {
        return (av - bv) * mul;
      }
      const as = av === null || av === undefined ? "" : String(av);
      const bs = bv === null || bv === undefined ? "" : String(bv);
      return as < bs ? -mul : as > bs ? mul : 0;
    });
  }

  const bounded = Math.max(
    1,
    Math.min(MAX_RENDERED_LIBRARY_ROWS, params.limit ?? MAX_RENDERED_LIBRARY_ROWS),
  );
  return {
    rows: sorted.slice(0, bounded),
    totalMatched: sorted.length,
  };
}

export function computeCarouselWindow<T>(
  items: readonly T[],
  activeIndex: number,
  windowSize = CAROUSEL_WINDOW_SIZE,
): T[] {
  if (items.length <= windowSize) {
    return [...items];
  }
  const half = Math.floor(windowSize / 2);
  let start = Math.max(0, activeIndex - half);
  if (start + windowSize > items.length) {
    start = Math.max(0, items.length - windowSize);
  }
  return items.slice(start, start + windowSize);
}

export function decodeDataUriToBlob(dataUri: string, mimeType: string): Blob | null {
  const commaIdx = dataUri.indexOf(",");
  if (commaIdx <= 0) {
    return null;
  }
  const header = dataUri.slice(0, commaIdx);
  const payload = dataUri.slice(commaIdx + 1);
  if (!header.startsWith("data:")) {
    return null;
  }
  if (header.endsWith(";base64")) {
    try {
      const binary = atob(payload);
      const bytes = new Uint8Array(binary.length);
      for (let i = 0; i < binary.length; i += 1) {
        bytes[i] = binary.charCodeAt(i);
      }
      return new Blob([bytes], { type: mimeType });
    } catch {
      return null;
    }
  }
  try {
    return new Blob([decodeURIComponent(payload)], { type: mimeType });
  } catch {
    return null;
  }
}

export interface BotPagesViewerProps {
  bundle: CompiledPageBundle | PagePreview;
  blobApi?: BlobUrlApi;
  onClose?: () => void;
  onShareRequest?: () => void;
  onRevokeShare?: () => void;
}

export function BotPagesViewer({
  bundle,
  blobApi,
  onClose,
  onShareRequest,
  onRevokeShare,
}: BotPagesViewerProps) {
  const { lang } = useI18n();
  const ko = lang === "ko";
  const hasTableBlock =
    "blocks" in bundle && bundle.blocks.some((block) => block.kind === "DataTable");
  const [filtersOpen, setFiltersOpen] = useState(false);
  const [searchText, setSearchText] = useState("");
  const [dateFrom, setDateFrom] = useState("");
  const [dateTo, setDateTo] = useState("");
  const [sortColumn, setSortColumn] = useState<string | null>(
    bundle.dataSnapshot.columns[0]?.key ?? null,
  );
  const [sortDir, setSortDir] = useState<"asc" | "desc">("asc");
  const [carouselIndex, setCarouselIndex] = useState(0);
  const [activePreviewUrl, setActivePreviewUrl] = useState<string | null>(null);

  const blobLru = useMemo(() => new PreviewBlobLru({ api: blobApi }), [blobApi]);

  useEffect(() => {
    return () => {
      blobLru.clear();
    };
  }, [blobLru]);

  const effectiveSortColumn = useMemo(() => {
    if (sortColumn && bundle.dataSnapshot.columns.some((c) => c.key === sortColumn)) {
      return sortColumn;
    }
    return bundle.dataSnapshot.columns[0]?.key ?? null;
  }, [bundle.dataSnapshot.columns, sortColumn]);

  const clampedCarouselIndex =
    bundle.assets.length === 0 ? 0 : Math.min(carouselIndex, bundle.assets.length - 1);
  const activeAsset = bundle.assets[clampedCarouselIndex] ?? null;

  useEffect(() => {
    if (!activeAsset?.dataUri) {
      setActivePreviewUrl(null);
      return;
    }
    const cacheKey = `${activeAsset.assetId}:${activeAsset.sha256}`;
    const cached = blobLru.get(cacheKey);
    if (cached) {
      setActivePreviewUrl(cached);
      return;
    }
    const blob = decodeDataUriToBlob(activeAsset.dataUri, activeAsset.mimeType);
    if (!blob) {
      setActivePreviewUrl(null);
      return;
    }
    setActivePreviewUrl(blobLru.put(cacheKey, blob));
  }, [blobLru, activeAsset]);

  const kpiChecks = useMemo(
    () => computeKpiVerification(bundle.dataSnapshot),
    [bundle.dataSnapshot],
  );

  const projected = useMemo(
    () =>
      projectSnapshotRows({
        snapshot: bundle.dataSnapshot,
        searchText,
        dateFrom,
        dateTo,
        sortColumn: effectiveSortColumn,
        sortDir,
        limit: MAX_RENDERED_LIBRARY_ROWS,
      }),
    [bundle.dataSnapshot, searchText, dateFrom, dateTo, effectiveSortColumn, sortDir],
  );

  const tableInContent =
    "blocks" in bundle &&
    bundle.blocks.some(
      (block) =>
        block.kind === "DataTable" &&
        block.maxPreviewRows >= projected.rows.length &&
        block.columns.length === bundle.dataSnapshot.columns.length &&
        block.columns.every(
          (column, index) => column.key === bundle.dataSnapshot.columns[index]?.key,
        ),
    );

  const visibleAssets = useMemo(
    () => computeCarouselWindow(bundle.assets, clampedCarouselIndex, CAROUSEL_WINDOW_SIZE),
    [bundle.assets, clampedCarouselIndex],
  );

  return (
    <section
      className={`p45-pages-viewer mx-auto flex w-full min-w-0 max-w-[66.25rem] flex-col gap-4 border border-[var(--line)] p-3 sm:p-5 md:w-[calc(100%-var(--s4u))] ${AF_SURFACE_CARD}`}
      data-testid="bot-pages-viewer"
    >
      <header className="p45-pages-viewer-header flex flex-wrap items-center justify-between gap-2">
        <h2 className="t-title min-w-0 wrap-anywhere text-foreground">{bundle.title}</h2>
        <div className="p45-pages-viewer-actions flex min-w-0 flex-wrap items-center gap-2">
          {hasTableBlock && bundle.dataSnapshot.columns.length > 0 && (
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="min-h-[var(--sz-control-lg)]"
              aria-expanded={filtersOpen}
              onClick={() => setFiltersOpen((open) => !open)}
            >
              {ko ? "검색 및 정렬" : "Search and sort"}
              {!filtersOpen && (searchText || dateFrom || dateTo)
                ? ` · ${projected.totalMatched}${ko ? "건" : ""}`
                : null}
            </Button>
          )}
          {onClose && (
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="min-h-[var(--sz-control-lg)]"
              data-testid="close-page-viewer-btn"
              onClick={onClose}
            >
              {ko ? "미리보기 닫기" : "Close Page Viewer"}
            </Button>
          )}
          {onShareRequest ? (
            <button
              type="button"
              onClick={onShareRequest}
              className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[length:var(--t-2xs)]`}
            >
              Share Page
            </button>
          ) : null}
          {onRevokeShare ? (
            <button
              type="button"
              onClick={onRevokeShare}
              className={`${AF_BTN_DANGER} px-2.5 py-1 text-[length:var(--t-2xs)]`}
            >
              Revoke Share
            </button>
          ) : null}
        </div>
      </header>

      {kpiChecks.length > 0 ? (
        <div data-testid="kpi-verification-bar" className="flex flex-wrap gap-2">
          {kpiChecks.map((kpi) => (
            <div
              key={kpi.id}
              data-testid={`kpi-check-${kpi.id}`}
              className={`${AF_SURFACE_WELL} flex items-center gap-2 px-3 py-1.5 text-xs`}
            >
              <span className="text-muted-foreground">{kpi.label}</span>
              <strong className="font-mono text-foreground tabular-nums">
                {kpi.computedValue}
              </strong>
              <span
                data-verified={String(kpi.verified)}
                style={tonePillStyle(kpi.verified ? "sealed" : "failed")}
                className="rounded-full px-2 py-0.5 text-[length:var(--t-2xs)] font-semibold"
              >
                {kpi.verified ? "KPI_VERIFIED" : "KPI_MISMATCH"}
              </span>
            </div>
          ))}
        </div>
      ) : null}

      {bundle.dataSnapshot.columns.length > 0 && (!tableInContent || filtersOpen) ? (
        <div
          data-testid="host-filter-controls"
          className={`${AF_SURFACE_WELL} flex flex-col gap-2.5 p-3 text-xs`}
        >
          {(!hasTableBlock || filtersOpen) && (
            <div className="flex min-w-0 flex-wrap items-center gap-2 [&>*]:min-w-0 [&>*]:max-w-full">
              <input
                aria-label={ko ? "표에서 검색" : "Filter rows"}
                type="text"
                value={searchText}
                onChange={(e) => setSearchText(e.target.value)}
                placeholder={ko ? "표에서 검색" : "Filter rows..."}
                className={`${AF_INPUT_CLASS} py-1`}
              />
              {bundle.dataSnapshot.dateColumn ? (
                <>
                  <input
                    aria-label={ko ? "시작일" : "Date from"}
                    type="date"
                    value={dateFrom}
                    onChange={(e) => setDateFrom(e.target.value)}
                    className={`${AF_INPUT_CLASS} py-1`}
                  />
                  <input
                    aria-label={ko ? "종료일" : "Date to"}
                    type="date"
                    value={dateTo}
                    onChange={(e) => setDateTo(e.target.value)}
                    className={`${AF_INPUT_CLASS} py-1`}
                  />
                </>
              ) : null}
              <select
                aria-label={ko ? "정렬 기준" : "Sort column"}
                value={effectiveSortColumn ?? ""}
                onChange={(e) => setSortColumn(e.target.value || null)}
                className={`${AF_INPUT_CLASS} py-1`}
              >
                {bundle.dataSnapshot.columns.map((c) => (
                  <option key={c.key} value={c.key}>
                    {c.label}
                  </option>
                ))}
              </select>
              <button
                type="button"
                onClick={() => setSortDir((d) => (d === "asc" ? "desc" : "asc"))}
                className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[length:var(--t-2xs)]`}
              >
                {ko
                  ? sortDir === "asc"
                    ? "오름차순"
                    : "내림차순"
                  : `Sort: ${sortDir.toUpperCase()}`}
              </button>
              <span
                data-testid="projected-row-count"
                className="ml-auto font-mono text-[length:var(--t-2xs)] text-muted-foreground tabular-nums"
              >
                {ko
                  ? `${projected.totalMatched}건 중 ${projected.rows.length}건 표시`
                  : `Showing ${projected.rows.length} of ${projected.totalMatched}`}
              </span>
            </div>
          )}
          {!tableInContent && (
            <SnapshotTable
              title={bundle.title}
              columns={bundle.dataSnapshot.columns}
              rows={projected.rows}
            />
          )}
        </div>
      ) : null}

      {bundle.assets.length > 0 ? (
        <div
          data-testid="asset-carousel"
          className={`${AF_SURFACE_WELL} flex flex-wrap items-center gap-2 p-2.5 text-xs`}
        >
          <button
            type="button"
            disabled={clampedCarouselIndex <= 0}
            onClick={() =>
              setCarouselIndex((i) => Math.max(0, Math.min(i, bundle.assets.length - 1) - 1))
            }
            className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[length:var(--t-2xs)]`}
          >
            Prev Slide
          </button>
          <button
            type="button"
            disabled={clampedCarouselIndex >= bundle.assets.length - 1}
            onClick={() =>
              setCarouselIndex((i) =>
                Math.min(bundle.assets.length - 1, Math.min(i, bundle.assets.length - 1) + 1),
              )
            }
            className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[length:var(--t-2xs)]`}
          >
            Next Slide
          </button>
          <div
            data-testid="carousel-window-items"
            data-active-asset={activeAsset?.assetId ?? ""}
            data-preview-url={activePreviewUrl ?? ""}
            className="flex flex-wrap items-center gap-1.5"
          >
            {visibleAssets.map((asset) => (
              <span
                key={asset.assetId}
                data-testid={`carousel-item-${asset.assetId}`}
                className={`rounded-full px-2.5 py-0.5 font-mono text-[length:var(--t-2xs)] ${
                  asset.assetId === activeAsset?.assetId
                    ? "bg-[var(--action,var(--foreground))] font-semibold text-[var(--action-ink,var(--background))]"
                    : "border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] text-muted-foreground"
                }`}
              >
                {asset.assetId}
              </span>
            ))}
          </div>
        </div>
      ) : null}

      {"blocks" in bundle ? (
        <StoredPage page={bundle} rows={projected.rows} />
      ) : bundle.sourceKind === "html_subset" ? (
        <HtmlResultCard
          title={bundle.title}
          rawSource={bundle.html}
          htmlPreview={"htmlPreview" in bundle ? bundle.htmlPreview : null}
        />
      ) : (
        <iframe
          data-testid="sandboxed-page-iframe"
          title={bundle.title}
          sandbox=""
          srcDoc={bundle.html}
          className="min-h-70 w-full rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-white"
        />
      )}
    </section>
  );
}

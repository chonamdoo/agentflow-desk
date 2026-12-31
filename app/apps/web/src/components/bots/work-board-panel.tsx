import type { WorkBoardBucket, WorkBoardRow, WorkBoardSnapshot } from "@codeden/contracts";
import { AlertCircle, ChevronDown, ChevronRight } from "lucide-react";
import { type ComponentPropsWithoutRef, useCallback, useMemo, useRef, useState } from "react";
import { CARD_STATE_SPEC } from "@/components/ui/badge";
import { BOT_RUN_STATES, type BotRunState } from "@/components/ui/fsm";
import { type MessageKey, useI18n } from "@/lib/i18n";
import {
  applyWorkBoardSnapshot,
  createEmptyWorkBoardProjection,
  formatRelativeAgeFromAsOf,
  projectWorkBoardBuckets,
  type WorkBoardProjectionState,
} from "./bot-board-projection.hot";
import {
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  AF_SURFACE_CARD,
  BotFilterButton,
  TONE_VARS,
  ToneBadge,
  type ToneKey,
} from "./bot-design-tokens";
import { BotApiError, fetchWorkBoardSnapshot } from "./bot-templates-api";
import { StopReasonBanner } from "./stop-reason-banner";

export type WorkBoardFocus = "all" | "review_draft";

export interface WorkBoardFilter {
  readonly bucket: WorkBoardBucket | null;
  readonly search: string;
  readonly botId?: string | null;
  readonly focus?: WorkBoardFocus;
}

const WORK_BOARD_NO_FILTER: WorkBoardFilter = { bucket: null, search: "" };

export interface WorkBoardPanelProps {
  readonly projection: WorkBoardProjectionState;
  readonly filter?: WorkBoardFilter;
  readonly filterReady?: boolean;
  readonly onFilterChange?: (filter: WorkBoardFilter) => void;
  readonly loading?: boolean;
  readonly error?: string | null;
  readonly onRetry?: () => void;
  readonly onLoadMore?: (cursor: string) => void;
  readonly onSelectBot?: (botId: string) => void;
}

const WORK_BOARD_MAX_ROWS = 1_000;
const WORK_BOARD_SEARCH_WINDOW = 2_000;

const BUCKETS: readonly WorkBoardBucket[] = [
  "needs_you",
  "in_progress",
  "planned",
  "closed",
  "automations",
];

const BOT_RUN_STATE_ORDER: readonly BotRunState[] = [
  "QUEUED",
  "PRECHECK",
  "RUNNING",
  "WAITING_APPROVAL",
  "WAITING_HUMAN_WALL",
  "WAITING_DELEGATION",
  "VERIFYING",
  "AWAITING_SIGNOFF",
  "NEEDS_YOU",
  "QUIET_SKIP",
  "DONE",
  "FAILED",
  "CANCELLED",
  "ESTOPPED",
];

type Translator = ReturnType<typeof useI18n>;

function rowBadge(
  row: WorkBoardRow,
  { t, lang }: Translator,
): { readonly label: string; readonly tone: ToneKey } {
  if (row.truth === "af") {
    const card = Object.entries(CARD_STATE_SPEC).find(([state]) => state === row.cardState)?.[1];
    const cardLabel = lang === "ko" ? card?.labelKo : card?.labelEn;
    return {
      label: t("bots.board.projectWork", { state: cardLabel ?? t("bots.board.state.unknown") }),
      tone: card?.tone ?? "idle",
    };
  }
  const state = BOT_RUN_STATE_ORDER.find((known) => known === row.botRunState);
  const stateTone = state && state !== "DONE" ? BOT_RUN_STATES[state].tone : "idle";
  return {
    label: t("bots.board.botWork", { state: t(`bots.board.state.${state ?? "unknown"}`) }),
    tone: row.deliverableSealed ? "done" : stateTone,
  };
}

function isHumanAuthorityRow(row: WorkBoardRow): boolean {
  if (row.bucket === "needs_you") return true;
  if (row.truth === "af")
    return row.cardState === "NEEDS_YOU" || row.cardState === "READY_TO_MERGE";
  return (
    row.botRunState === "WAITING_APPROVAL" ||
    row.botRunState === "WAITING_HUMAN_WALL" ||
    row.botRunState === "AWAITING_SIGNOFF" ||
    row.botRunState === "NEEDS_YOU"
  );
}

function isReviewOrDraftRow(row: WorkBoardRow): boolean {
  if (isHumanAuthorityRow(row)) return true;
  if (row.truth === "af") return row.cardState === "PR_OPEN";
  return row.botRunState === "VERIFYING" || (!row.deliverableSealed && row.botRunState === "DONE");
}

function normalizeBotId(botId: string | null | undefined): string | null {
  const trimmed = botId?.trim();
  return trimmed ? trimmed : null;
}

function AchromaticFilterButton({
  active,
  className = "",
  ...props
}: Omit<ComponentPropsWithoutRef<"button">, "type" | "aria-pressed"> & { active: boolean }) {
  return (
    <button
      {...props}
      type="button"
      aria-pressed={active}
      className={`ds-press inline-flex max-w-full min-w-0 items-center justify-center rounded-[var(--r-md)] border px-[var(--s2_5u)] py-[var(--s1u)] text-[length:var(--t-2xs)] leading-[var(--lh-2xs)] transition-colors ${
        active
          ? "border-[var(--fg3)] bg-[var(--s2)] font-semibold text-foreground"
          : "border-border bg-[var(--card)] font-medium text-muted-foreground hover:bg-[var(--s2)] hover:text-foreground"
      } ${className}`}
    />
  );
}

interface GroupedRowItem {
  readonly row: WorkBoardRow;
  readonly parentTitle: string | null;
  readonly indented: boolean;
}

type BucketBoardEntry =
  | {
      readonly kind: "single";
      readonly item: GroupedRowItem;
    }
  | {
      readonly kind: "group";
      readonly key: string;
      readonly groupType: "bot" | "af_run";
      readonly label: string;
      readonly items: readonly GroupedRowItem[];
    };

function totalCountsFromBots(projection: WorkBoardProjectionState): {
  readonly workingCount: number;
  readonly needsYouCount: number;
} {
  if (projection.bots.length === 0) {
    return {
      workingCount: projection.workingCount,
      needsYouCount: projection.needsYouCount,
    };
  }
  let workingCount = 0;
  let needsYouCount = 0;
  for (const bot of projection.bots) {
    workingCount += bot.workingCount;
    needsYouCount += bot.needsYouCount;
  }
  return { workingCount, needsYouCount };
}

function buildBucketEntries(
  rows: readonly WorkBoardRow[],
  botNames: ReadonlyMap<string, string>,
  selectedBotId: string | null,
  parentTitleByRunId: ReadonlyMap<string, string>,
  t: Translator["t"],
): BucketBoardEntry[] {
  const botRowByRunId = new Map<string, WorkBoardRow>();
  for (const row of rows) {
    if (row.truth === "bot") {
      botRowByRunId.set(row.runId, row);
    }
  }

  const childrenByParentRowId = new Map<string, WorkBoardRow[]>();
  const claimedChildRowIds = new Set<string>();
  for (const row of rows) {
    if (row.truth !== "af" || !row.delegationId) continue;
    const child = botRowByRunId.get(row.delegationId);
    if (!child || claimedChildRowIds.has(child.rowId)) continue;
    claimedChildRowIds.add(child.rowId);
    const list = childrenByParentRowId.get(row.rowId) ?? [];
    list.push(child);
    childrenByParentRowId.set(row.rowId, list);
  }

  const topRows = rows.filter((row) => !claimedChildRowIds.has(row.rowId));
  const afRunCounts = new Map<string, number>();
  for (const row of topRows) {
    if (row.truth === "af" && row.afRunId) {
      afRunCounts.set(row.afRunId, (afRunCounts.get(row.afRunId) ?? 0) + 1);
    }
  }

  const groupedByAfRun = new Set<string>();
  for (const row of topRows) {
    if (row.truth === "af" && row.afRunId && (afRunCounts.get(row.afRunId) ?? 0) >= 2) {
      groupedByAfRun.add(row.rowId);
    }
  }

  const botCounts = new Map<string, number>();
  if (selectedBotId === null) {
    for (const row of topRows) {
      if (groupedByAfRun.has(row.rowId)) continue;
      if (row.botId) {
        botCounts.set(row.botId, (botCounts.get(row.botId) ?? 0) + 1);
      }
    }
  }

  const expandWithChildren = (row: WorkBoardRow): GroupedRowItem[] => {
    const crossBucketParent =
      row.truth === "bot" ? (parentTitleByRunId.get(row.runId) ?? null) : null;
    const items: GroupedRowItem[] = [
      { row, parentTitle: crossBucketParent, indented: crossBucketParent !== null },
    ];
    const children = childrenByParentRowId.get(row.rowId);
    if (children) {
      for (const child of children) {
        items.push({ row: child, parentTitle: row.title, indented: true });
      }
    }
    return items;
  };

  const emittedAfRuns = new Set<string>();
  const emittedBots = new Set<string>();
  const entries: BucketBoardEntry[] = [];

  for (const row of topRows) {
    if (row.truth === "af" && row.afRunId && (afRunCounts.get(row.afRunId) ?? 0) >= 2) {
      if (emittedAfRuns.has(row.afRunId)) continue;
      emittedAfRuns.add(row.afRunId);
      const groupItems: GroupedRowItem[] = [];
      for (const candidate of topRows) {
        if (candidate.truth === "af" && candidate.afRunId === row.afRunId) {
          groupItems.push(...expandWithChildren(candidate));
        }
      }
      entries.push({
        kind: "group",
        key: row.afRunId,
        groupType: "af_run",
        label: t("bots.board.group.projectRun"),
        items: groupItems,
      });
      continue;
    }

    if (selectedBotId === null && row.botId && (botCounts.get(row.botId) ?? 0) >= 2) {
      if (emittedBots.has(row.botId)) continue;
      emittedBots.add(row.botId);
      const groupItems: GroupedRowItem[] = [];
      for (const candidate of topRows) {
        if (!groupedByAfRun.has(candidate.rowId) && candidate.botId === row.botId) {
          groupItems.push(...expandWithChildren(candidate));
        }
      }
      entries.push({
        kind: "group",
        key: row.botId,
        groupType: "bot",
        label: botNames.get(row.botId) ?? t("bots.board.group.unnamedBot"),
        items: groupItems,
      });
      continue;
    }

    for (const item of expandWithChildren(row)) {
      entries.push({ kind: "single", item });
    }
  }

  return entries;
}

function renderTruthRow(
  row: WorkBoardRow,
  asOf: number,
  botName: string | undefined,
  translator: Translator,
  onSelectBot?: (botId: string) => void,
  parentTitle: string | null = null,
) {
  const { t, lang } = translator;
  const ageLabel = formatRelativeAgeFromAsOf(row.updatedAt, asOf, lang);
  const humanAuthority = isHumanAuthorityRow(row);
  const badge = rowBadge(row, translator);
  const endedByEstop = row.bucket === "closed" && row.stopReason?.kind === "estop";
  return (
    <article
      key={row.rowId}
      data-testid={`work-board-row-${row.rowId}`}
      className="node mt-2 flex flex-col gap-1.5 text-xs"
    >
      <span
        data-testid={`work-board-authority-${row.rowId}`}
        className={`nb ${humanAuthority ? "human" : "auto"}`}
      >
        {t(humanAuthority ? "bots.board.human" : "bots.board.auto")}
      </span>
      {parentTitle ? (
        <p
          data-testid={`work-board-parent-${row.rowId}`}
          className="min-w-0 truncate text-[length:var(--t-2xs)] text-muted-foreground"
        >
          {parentTitle} › {t("bots.board.group.delegatedChild")}
        </p>
      ) : null}
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-1.5">
            <ToneBadge
              tone={badge.tone}
              glyph={row.truth === "af" ? "branch" : row.deliverableSealed ? "done" : undefined}
              className="text-foreground"
            >
              {badge.label}
            </ToneBadge>
          </div>
          <p className="mt-1 wrap-anywhere font-medium text-foreground">{row.title}</p>
        </div>
        <span className="shrink-0 font-mono text-[length:var(--t-2xs)] text-muted-foreground tabular-nums">
          {ageLabel}
        </span>
      </div>

      {row.stopReason && !endedByEstop ? (
        <StopReasonBanner reason={row.stopReason} asOf={asOf} hideEpoch />
      ) : null}

      <div className="flex items-center justify-between gap-2 text-[length:var(--t-2xs)] text-muted-foreground">
        <span className="min-w-0 wrap-anywhere">
          {botName && botName !== row.title ? botName : null}
        </span>
        {row.botId && onSelectBot ? (
          <button
            type="button"
            onClick={() => onSelectBot(row.botId as string)}
            className="shrink-0 px-[var(--s2u)] font-medium text-[var(--brand-accent)] hover:underline max-md:min-h-11"
          >
            {t("bots.board.viewBot")}
          </button>
        ) : null}
      </div>
    </article>
  );
}

export function getWorkBoardSummaryCounts(
  projection: WorkBoardProjectionState,
  filter?: WorkBoardFilter,
  filterReady = true,
): { readonly workingCount: number; readonly needsYouCount: number } {
  return normalizeBotId(filter?.botId) !== null || filterReady === false
    ? totalCountsFromBots(projection)
    : { workingCount: projection.workingCount, needsYouCount: projection.needsYouCount };
}

export function isBoardReady(
  projection: WorkBoardProjectionState,
  loading: boolean,
  error: string | null,
): boolean {
  return projection.seq >= 0 || (!loading && !error);
}

export function WorkBoardPanel({
  projection,
  filter = WORK_BOARD_NO_FILTER,
  filterReady = true,
  onFilterChange,
  loading = false,
  error = null,
  onRetry,
  onLoadMore,
  onSelectBot,
}: WorkBoardPanelProps) {
  const translator = useI18n();
  const { t, lang } = translator;
  const [localBotId, setLocalBotId] = useState<string | null>(() => normalizeBotId(filter.botId));
  const [localFocus, setLocalFocus] = useState<WorkBoardFocus>(() => filter.focus ?? "all");
  const selectedBotId = onFilterChange ? normalizeBotId(filter.botId) : localBotId;
  const selectedFocus: WorkBoardFocus = onFilterChange ? (filter.focus ?? "all") : localFocus;

  const setSelectedBotId = (nextBotId: string | null) => {
    if (onFilterChange) {
      onFilterChange({ ...filter, botId: nextBotId, focus: selectedFocus });
    } else {
      setLocalBotId(nextBotId);
    }
  };
  const setSelectedFocus = (nextFocus: WorkBoardFocus) => {
    if (onFilterChange) {
      onFilterChange({ ...filter, botId: selectedBotId, focus: nextFocus });
    } else {
      setLocalFocus(nextFocus);
    }
  };

  const q = filter.search.trim().toLowerCase();
  const botNames = new Map(projection.bots.map((bot) => [bot.botId, bot.displayName]));
  const botOptionMap = new Map<string, string>();
  for (const bot of projection.bots) {
    botOptionMap.set(bot.botId, bot.displayName);
  }
  for (const row of projection.rows) {
    if (row.botId && !botOptionMap.has(row.botId)) {
      botOptionMap.set(row.botId, botNames.get(row.botId) ?? t("bots.board.group.unnamedBot"));
    }
  }
  if (selectedBotId && !botOptionMap.has(selectedBotId)) {
    botOptionMap.set(
      selectedBotId,
      botNames.get(selectedBotId) ?? t("bots.board.group.unnamedBot"),
    );
  }
  const botOptions = Array.from(botOptionMap.entries()).map(([botId, displayName]) => ({
    botId,
    displayName,
  }));

  const baseVisibleRows = projection.rows.filter(
    (row) =>
      (!filter.bucket || row.bucket === filter.bucket) &&
      (!selectedBotId || row.botId === selectedBotId) &&
      (!q || row.title.toLowerCase().includes(q) || row.rowId.toLowerCase().includes(q)),
  );
  const reviewDraftCount = baseVisibleRows.filter(isReviewOrDraftRow).length;
  const visibleRows =
    selectedFocus === "review_draft" ? baseVisibleRows.filter(isReviewOrDraftRow) : baseVisibleRows;

  const ready = isBoardReady(projection, loading, error);
  const clientFiltered =
    Boolean(q) || selectedFocus === "review_draft" || (selectedBotId !== null && !onFilterChange);
  const boardTotals: Partial<Record<WorkBoardBucket, number>> =
    !filterReady || clientFiltered
      ? {}
      : { needs_you: projection.needsYouCount, in_progress: projection.workingCount };
  const parentTitleByRunId = new Map<string, string>();
  for (const row of visibleRows) {
    if (row.truth === "af" && row.delegationId && !parentTitleByRunId.has(row.delegationId)) {
      parentTitleByRunId.set(row.delegationId, row.title);
    }
  }
  const countLabel = (loadedCount: number, bucket: WorkBoardBucket | null): string | null => {
    const total = bucket ? boardTotals[bucket] : undefined;
    if (!filterReady || (filter.bucket && filter.bucket !== bucket)) {
      return total === undefined ? null : String(total);
    }
    if (total !== undefined) {
      return total > loadedCount ? `${loadedCount}/${total}` : String(loadedCount);
    }
    return projection.nextCursor ? `${loadedCount}+` : String(loadedCount);
  };
  const tabLabel = (bucket: WorkBoardBucket | "all", count: string | null) => {
    const label = t(`bots.board.bucket.${bucket}`);
    return count === null ? label : `${label} (${count})`;
  };
  const emptyBucketText = (bucket: WorkBoardBucket) => {
    if (!filterReady) return t(loading ? "bots.board.loadingShort" : "bots.board.loadFailed");
    const total = boardTotals[bucket] ?? 0;
    if (total > 0) return t("bots.board.notLoaded", { count: total });
    return t(projection.nextCursor ? "bots.board.noneLoaded" : "bots.board.noItems");
  };
  const grouped = projectWorkBoardBuckets(visibleRows);
  const buckets = BUCKETS.filter(
    (bucket) => bucket !== "automations" || grouped.automations.length > 0,
  );
  const bucketsToShow = filter.bucket
    ? buckets.filter((bucket) => bucket === filter.bucket)
    : buckets;

  const runStateCounts = new Map<string, number>();
  for (const row of visibleRows) {
    if (row.truth === "bot") {
      runStateCounts.set(row.botRunState, (runStateCounts.get(row.botRunState) ?? 0) + 1);
    }
  }

  return (
    <section
      aria-label={t("bots.board.title")}
      data-testid="work-board-panel"
      className={`flex flex-col gap-3 p-3.5 ${AF_SURFACE_CARD}`}
    >
      <header className="flex flex-wrap items-center justify-end gap-2">
        <input
          type="search"
          aria-label={t("bots.board.search")}
          value={filter.search}
          onChange={(e) => onFilterChange?.({ ...filter, search: e.target.value })}
          placeholder={t("bots.board.searchPlaceholder")}
          className={`${AF_INPUT_CLASS} max-w-50 max-md:min-h-11`}
        />
      </header>

      {q ? (
        <p data-testid="work-board-search-note" className="text-xs text-muted-foreground">
          {t("bots.board.searchNote", { count: WORK_BOARD_SEARCH_WINDOW.toLocaleString(lang) })}
        </p>
      ) : null}

      {error ? (
        <div
          data-part="note"
          data-tone="failed"
          role="alert"
          data-testid="work-board-error"
          className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--card)] px-3 py-2 text-xs shadow-[var(--lift-1)]"
        >
          <span className="flex min-w-0 flex-1 items-center gap-2">
            <span className="grid size-5 shrink-0 place-items-center text-[var(--failed)]">
              <AlertCircle className="size-4" aria-hidden="true" />
            </span>
            <span className="min-w-0 flex-1 wrap-anywhere text-[var(--fg)]">{error}</span>
          </span>
          {onRetry ? (
            <button
              type="button"
              data-testid="work-board-retry"
              onClick={onRetry}
              className={`${AF_BTN_SECONDARY} shrink-0 px-2.5 py-1 text-[length:var(--t-2xs)] max-md:min-h-11`}
            >
              {t("bots.board.retry")}
            </button>
          ) : null}
        </div>
      ) : null}

      {!ready && loading && !error ? (
        <p
          role="status"
          data-testid="work-board-loading"
          className="py-4 text-center text-xs text-muted-foreground"
        >
          {t("bots.board.loading")}
        </p>
      ) : null}

      {!loading && !error && !filter.bucket && visibleRows.length === 0 ? (
        <p
          data-testid="work-board-empty"
          className="py-4 text-center text-xs text-muted-foreground"
        >
          {t("bots.board.empty")}
        </p>
      ) : null}

      {ready ? (
        <>
          <div className="flex flex-wrap items-center gap-1.5 text-[length:var(--t-2xs)]">
            <BotFilterButton
              active={filter.bucket === null}
              className="max-md:min-h-11"
              data-testid="work-board-tab-all"
              onClick={() => onFilterChange?.({ ...filter, bucket: null })}
            >
              {tabLabel("all", countLabel(visibleRows.length, null))}
            </BotFilterButton>
            {buckets.map((bucket) => (
              <BotFilterButton
                key={bucket}
                active={filter.bucket === bucket}
                className="max-md:min-h-11"
                data-testid={`work-board-tab-${bucket}`}
                onClick={() => onFilterChange?.({ ...filter, bucket })}
              >
                {tabLabel(bucket, countLabel(grouped[bucket].length, bucket))}
              </BotFilterButton>
            ))}
          </div>

          <div className="flex flex-wrap items-center gap-1.5">
            <AchromaticFilterButton
              active={selectedFocus === "review_draft"}
              className="max-md:min-h-11"
              data-testid="work-board-filter-review-draft"
              onClick={() =>
                setSelectedFocus(selectedFocus === "review_draft" ? "all" : "review_draft")
              }
            >
              {filterReady && reviewDraftCount > 0
                ? `${t("bots.board.focus.reviewDraft")} (${reviewDraftCount})`
                : t("bots.board.focus.reviewDraft")}
            </AchromaticFilterButton>
            {botOptions.length > 0 ? (
              <fieldset
                aria-label={t("bots.board.botFilter.label")}
                data-testid="work-board-bot-filter"
                className="flex min-w-0 flex-wrap items-center gap-1.5"
              >
                <AchromaticFilterButton
                  active={selectedBotId === null}
                  className="max-md:min-h-11"
                  data-testid="work-board-bot-all"
                  onClick={() => setSelectedBotId(null)}
                >
                  {t("bots.board.botFilter.all")}
                </AchromaticFilterButton>
                {botOptions.map((bot) => (
                  <AchromaticFilterButton
                    key={bot.botId}
                    active={selectedBotId === bot.botId}
                    title={bot.displayName}
                    className="max-md:min-h-11"
                    data-testid={`work-board-bot-${bot.botId}`}
                    onClick={() => setSelectedBotId(bot.botId)}
                  >
                    <span className="truncate">{bot.displayName}</span>
                  </AchromaticFilterButton>
                ))}
              </fieldset>
            ) : null}
          </div>

          <div className="grid grid-cols-1 gap-3 lg:grid-cols-2">
            {bucketsToShow.map((bucket) => {
              const items = grouped[bucket];
              const entries = buildBucketEntries(
                items,
                botNames,
                selectedBotId,
                parentTitleByRunId,
                t,
              );
              return (
                <div
                  key={bucket}
                  data-testid={`work-board-bucket-${bucket}`}
                  className="lane flex flex-col gap-2"
                >
                  <h4 className="items-center justify-between">
                    <span>{t(`bots.board.bucket.${bucket}`)}</span>
                    <span className="font-mono tabular-nums">
                      {countLabel(items.length, bucket)}
                    </span>
                  </h4>
                  {items.length === 0 ? (
                    <p className="py-3 text-center text-[length:var(--t-2xs)] text-muted-foreground">
                      {emptyBucketText(bucket)}
                    </p>
                  ) : (
                    <div className="flex flex-col gap-2.5">
                      {entries.map((entry) => {
                        if (entry.kind === "single") {
                          const { row, parentTitle, indented } = entry.item;
                          const rendered = renderTruthRow(
                            row,
                            projection.asOf,
                            row.botId ? botNames.get(row.botId) : undefined,
                            translator,
                            onSelectBot,
                            parentTitle,
                          );
                          return indented ? (
                            <div
                              key={row.rowId}
                              className="ml-2 min-w-0 border-l border-[var(--line)] pl-2"
                            >
                              {rendered}
                            </div>
                          ) : (
                            rendered
                          );
                        }
                        return (
                          <div
                            key={`${entry.groupType}:${entry.key}`}
                            data-testid={`work-board-group-${entry.groupType}-${entry.key}`}
                            className="flex min-w-0 flex-col gap-1"
                          >
                            <div
                              data-testid={`work-board-group-header-${entry.groupType}-${entry.key}`}
                              className="flex min-w-0 items-center justify-between gap-2 px-1 pt-1 text-[length:var(--t-2xs)] font-medium text-muted-foreground"
                            >
                              <span className="min-w-0 truncate">{entry.label}</span>
                              <span className="shrink-0 font-mono tabular-nums">
                                {t("bots.board.group.count", { count: entry.items.length })}
                              </span>
                            </div>
                            <div className="flex min-w-0 flex-col gap-2 border-l border-[var(--line)] pl-2">
                              {entry.items.map(({ row, parentTitle, indented }) => {
                                const rendered = renderTruthRow(
                                  row,
                                  projection.asOf,
                                  row.botId ? botNames.get(row.botId) : undefined,
                                  translator,
                                  onSelectBot,
                                  parentTitle,
                                );
                                return indented ? (
                                  <div
                                    key={row.rowId}
                                    className="ml-2 min-w-0 border-l border-[var(--line)] pl-2"
                                  >
                                    {rendered}
                                  </div>
                                ) : (
                                  rendered
                                );
                              })}
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              );
            })}
          </div>

          <details
            data-testid="work-board-fsm-summary"
            data-diagnostics-drawer="true"
            className="group rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2 text-[length:var(--t-2xs)]"
          >
            <summary className="flex min-h-11 cursor-pointer select-none items-center gap-1.5 font-semibold text-muted-foreground hover:text-foreground">
              <ChevronRight aria-hidden="true" className="size-3.5 shrink-0 group-open:rotate-90" />
              {t("bots.board.stateCounts")}
            </summary>
            <div className="mt-2.5 overflow-x-auto">
              <table className="dt">
                <thead>
                  <tr>
                    <th>{t("bots.board.stateColumn")}</th>
                    <th className="num">{t("bots.board.countColumn")}</th>
                  </tr>
                </thead>
                <tbody>
                  {BOT_RUN_STATE_ORDER.map((state) => {
                    const meta = BOT_RUN_STATES[state];
                    const count = runStateCounts.get(state) ?? 0;
                    return (
                      <tr key={state}>
                        <td className="whitespace-nowrap">
                          <span className="inline-flex items-center gap-1.5">
                            <span
                              className="size-2 shrink-0 rounded-full"
                              style={{ background: TONE_VARS[meta.tone] }}
                            />
                            <span>{t(`bots.board.state.${state}`)}</span>
                          </span>
                        </td>
                        <td className="num">{count}</td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          </details>
        </>
      ) : null}

      {!projection.nextCursor && projection.rows.length >= WORK_BOARD_MAX_ROWS ? (
        <p
          data-testid="work-board-limit-note"
          className="text-center text-xs text-muted-foreground"
        >
          {t("bots.board.limitNote", { count: WORK_BOARD_MAX_ROWS.toLocaleString(lang) })}
        </p>
      ) : null}

      {projection.nextCursor && onLoadMore ? (
        <div className="flex flex-col items-center gap-1.5 pt-1">
          {filterReady ? (
            <p data-testid="work-board-loaded-note" className="text-xs text-muted-foreground">
              {selectedFocus === "review_draft"
                ? t("bots.board.focus.loadedNote", {
                    loaded: projection.rows.length,
                    count: visibleRows.length,
                  })
                : t(
                    q || filter.bucket || selectedBotId
                      ? "bots.board.loadedMatchingNote"
                      : "bots.board.loadedNote",
                    {
                      count:
                        selectedBotId !== null && !onFilterChange
                          ? visibleRows.length
                          : projection.rows.length,
                    },
                  )}
            </p>
          ) : null}
          <button
            type="button"
            data-testid="work-board-load-more"
            disabled={loading || !filterReady}
            onClick={() => onLoadMore(projection.nextCursor as string)}
            className={`${AF_BTN_SECONDARY} px-3 py-1 text-[length:var(--t-2xs)] disabled:opacity-60 max-md:min-h-11`}
          >
            {t(loading ? "bots.board.loadingShort" : "bots.board.more")}
          </button>
        </div>
      ) : null}
    </section>
  );
}

export interface CollapsibleWorkBoardProps extends WorkBoardPanelProps {
  readonly defaultOpen?: boolean;
}

export function CollapsibleWorkBoard({
  defaultOpen = false,
  ...panelProps
}: CollapsibleWorkBoardProps) {
  const { t } = useI18n();
  const [open, setOpen] = useState(defaultOpen);
  const { projection, filter, loading = false, error = null } = panelProps;
  const ready = isBoardReady(projection, loading, error);
  const summaryCounts = getWorkBoardSummaryCounts(projection, filter, panelProps.filterReady);

  return (
    <div data-testid="work-board-collapsible" className="flex flex-col gap-2">
      <button
        type="button"
        data-testid="work-board-toggle"
        aria-expanded={open}
        aria-controls="work-board-collapsible-body"
        onClick={() => setOpen((prev) => !prev)}
        className={`flex min-h-11 w-full items-center justify-between gap-2 px-3.5 py-2 text-left text-xs whitespace-nowrap max-md:px-3 ${AF_SURFACE_CARD}`}
      >
        <span className="flex min-w-0 items-center gap-2 max-md:gap-1.5">
          {open ? (
            <ChevronDown aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
          ) : (
            <ChevronRight aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
          )}
          <span className="min-w-0 truncate font-semibold text-foreground">
            {t("bots.board.title")}
          </span>
          {ready ? (
            <>
              <ToneBadge tone="running" glyph="working" className="text-foreground">
                {t("bots.board.bucket.in_progress")} {summaryCounts.workingCount}
              </ToneBadge>
              <ToneBadge tone="needs" glyph="alert" className="text-foreground">
                {t("bots.board.bucket.needs_you")} {summaryCounts.needsYouCount}
              </ToneBadge>
            </>
          ) : !error && !open ? (
            <span className="text-[length:var(--t-2xs)] text-muted-foreground">
              {t("bots.board.loadingShort")}
            </span>
          ) : null}
          {error && !open ? (
            <span className="text-[length:var(--t-2xs)] font-medium text-destructive">
              {t("bots.board.loadFailedShort")}
            </span>
          ) : null}
        </span>
        <span className="shrink-0 text-[length:var(--t-2xs)] text-muted-foreground max-md:hidden">
          {t(open ? "bots.board.collapse" : "bots.board.expand")}
        </span>
      </button>
      {open ? (
        <div
          id="work-board-collapsible-body"
          data-testid="work-board-collapsible-body"
          className="max-h-[min(32dvh,280px)] overflow-y-auto overscroll-contain scroll-thin"
        >
          <WorkBoardPanel {...panelProps} />
        </div>
      ) : null}
    </div>
  );
}

export interface UseWorkBoardSnapshotResult {
  readonly projection: WorkBoardProjectionState;
  readonly snapshot: WorkBoardSnapshot | null;
  readonly filter: WorkBoardFilter;
  readonly filterReady: boolean;
  readonly setFilter: (filter: WorkBoardFilter) => void;
  readonly loading: boolean;
  readonly error: string | null;
  readonly refresh: () => Promise<void>;
  readonly loadMore: () => Promise<void>;
  readonly retry: () => Promise<void>;
  readonly stop: () => void;
}

const WORK_BOARD_PAGE_SIZE = 50;
const WORK_BOARD_MAX_LIMIT = 200;
const WORK_BOARD_TIMEOUT_MS = 20_000;
const WORK_BOARD_SEARCH_DELAY_MS = 300;
const WORK_BOARD_FILTER_STORAGE_KEY = "af.workBoard.filter.v1";

function readStoredWorkBoardFilter(): WorkBoardFilter {
  if (typeof window === "undefined") return WORK_BOARD_NO_FILTER;
  try {
    const raw = window.sessionStorage.getItem(WORK_BOARD_FILTER_STORAGE_KEY);
    if (!raw) return WORK_BOARD_NO_FILTER;
    const parsed = JSON.parse(raw) as {
      bucket?: unknown;
      search?: unknown;
      botId?: unknown;
      focus?: unknown;
    };
    const bucket =
      typeof parsed.bucket === "string" && BUCKETS.includes(parsed.bucket as WorkBoardBucket)
        ? (parsed.bucket as WorkBoardBucket)
        : null;
    const search = typeof parsed.search === "string" ? parsed.search.trim() : "";
    const botId =
      typeof parsed.botId === "string" && parsed.botId.trim().length > 0
        ? parsed.botId.trim()
        : null;
    const focus: WorkBoardFocus = parsed.focus === "review_draft" ? "review_draft" : "all";
    return { bucket, search, botId, focus };
  } catch {
    return WORK_BOARD_NO_FILTER;
  }
}

function writeStoredWorkBoardFilter(next: WorkBoardFilter) {
  if (typeof window === "undefined") return;
  try {
    const botId = normalizeBotId(next.botId);
    const focus: WorkBoardFocus = next.focus === "review_draft" ? "review_draft" : "all";
    if (next.bucket === null && next.search.trim().length === 0 && !botId && focus === "all") {
      window.sessionStorage.removeItem(WORK_BOARD_FILTER_STORAGE_KEY);
      return;
    }
    window.sessionStorage.setItem(
      WORK_BOARD_FILTER_STORAGE_KEY,
      JSON.stringify({
        bucket: next.bucket,
        search: next.search,
        ...(botId ? { botId } : {}),
        ...(focus !== "all" ? { focus } : {}),
      }),
    );
  } catch (err) {
    console.warn("work-board filter storage unavailable", err);
  }
}
const WORK_BOARD_ERROR_KEYS: Readonly<Record<string, MessageKey>> = {
  unauthorized: "bots.board.error.signIn",
  sign_in_required: "bots.board.error.signIn",
  forbidden: "bots.board.error.forbidden",
  forbidden_origin: "bots.board.error.forbidden",
  cursor_stale: "bots.board.error.changed",
  invalid_view: "bots.board.error.request",
  invalid_bucket: "bots.board.error.request",
  invalid_limit: "bots.board.error.request",
  invalid_cursor: "bots.board.error.request",
  invalid_response: "bots.board.error.response",
  internal_error: "bots.board.error.server",
};

function isKoreanOnlyMessage(message: string): boolean {
  return /[가-힣]/.test(message) && !/[A-Za-z]/.test(message);
}

function workBoardErrorKey(err: unknown): MessageKey {
  if (err instanceof BotApiError) {
    const known = err.code ? WORK_BOARD_ERROR_KEYS[err.code] : undefined;
    if (known) return known;
    if (err.status === 401) return "bots.board.error.signIn";
    if (err.status === 403) return "bots.board.error.forbidden";
    if (err.status === 409) return "bots.board.error.changed";
    if (err.status === 400) return "bots.board.error.request";
    if (err.status >= 500) return "bots.board.error.server";
    return "bots.board.error.refused";
  }
  if (err instanceof Error && err.name === "TimeoutError") return "bots.board.error.timeout";
  if (err instanceof Error && err.name === "AbortError") return "bots.board.error.cancelled";
  return "bots.board.error.offline";
}

function describeWorkBoardError(err: unknown, t: Translator["t"]): string {
  if (err instanceof Error && err.name === "Error" && isKoreanOnlyMessage(err.message)) {
    return err.message;
  }
  return t(workBoardErrorKey(err));
}

function isSameFilter(a: WorkBoardFilter, b: WorkBoardFilter): boolean {
  return (
    a.bucket === b.bucket &&
    a.search.trim() === b.search.trim() &&
    normalizeBotId(a.botId) === normalizeBotId(b.botId)
  );
}

export function useWorkBoardSnapshot(): UseWorkBoardSnapshotResult {
  const { t } = useI18n();
  const initialFilterRef = useRef<WorkBoardFilter | null>(null);
  if (initialFilterRef.current === null) {
    initialFilterRef.current = readStoredWorkBoardFilter();
  }
  const initialFilter = initialFilterRef.current;
  const [projection, setProjection] = useState<WorkBoardProjectionState>(() =>
    createEmptyWorkBoardProjection(),
  );
  const [filter, setFilter] = useState<WorkBoardFilter>(initialFilter);
  const [loadedFilter, setLoadedFilter] = useState<WorkBoardFilter>(initialFilter);
  const [requesting, setRequesting] = useState(true);
  const [failure, setFailure] = useState<{ readonly cause: unknown } | null>(null);
  const queueRef = useRef({
    filter: initialFilter,
    searchTimer: undefined as ReturnType<typeof setTimeout> | undefined,
    running: false,
    refresh: false,
    more: false,
    moreFailed: false,
    rowLimit: WORK_BOARD_PAGE_SIZE,
    projection: createEmptyWorkBoardProjection(),
  });

  const drain = useCallback(async () => {
    const queue = queueRef.current;
    if (queue.running) return;
    queue.running = true;
    const growLimit = () => {
      queue.rowLimit = Math.min(WORK_BOARD_MAX_ROWS, queue.rowLimit + WORK_BOARD_PAGE_SIZE);
    };
    let refreshChunkRetried = false;
    while (queue.refresh || queue.more) {
      const requested = queue.filter;
      const cursor = queue.more ? queue.projection.nextCursor : null;
      queue.more = false;
      if (!cursor) queue.refresh = false;
      let firstPage = true;
      try {
        let pageTarget = cursor ? WORK_BOARD_PAGE_SIZE : queue.rowLimit;
        let merged = queue.projection;
        let nextCursor = cursor;
        while (pageTarget > 0) {
          const chunkLimit = Math.min(WORK_BOARD_MAX_LIMIT, pageTarget);
          const requestedBotId = normalizeBotId(requested.botId);
          const snap = await fetchWorkBoardSnapshot({
            ...(nextCursor ? { cursor: nextCursor } : {}),
            ...(requestedBotId ? { botId: requestedBotId } : {}),
            ...(requested.bucket ? { bucket: requested.bucket } : {}),
            ...(requested.search ? { search: requested.search } : {}),
            limit: chunkLimit,
            signal: AbortSignal.timeout(WORK_BOARD_TIMEOUT_MS),
          });
          if (queue.filter !== requested) break;
          merged = applyWorkBoardSnapshot(merged, snap, {
            merge: !firstPage || cursor !== null,
          });
          firstPage = false;
          pageTarget -= chunkLimit;
          nextCursor = snap.nextCursor;
          if (!nextCursor || pageTarget <= 0 || cursor !== null) break;
        }
        if (queue.filter !== requested) continue;
        refreshChunkRetried = false;
        queue.projection = merged;
        if (cursor) growLimit();
        queue.moreFailed = false;
        setProjection(queue.projection);
        setLoadedFilter(requested);
        setFailure(null);
      } catch (err) {
        if (err instanceof BotApiError && err.status === 401) {
          queue.projection = createEmptyWorkBoardProjection();
          queue.rowLimit = WORK_BOARD_PAGE_SIZE;
          queue.more = false;
          queue.moreFailed = false;
          queue.refresh = false;
          refreshChunkRetried = false;
          setProjection(queue.projection);
          setFailure({ cause: err });
          continue;
        }
        if (queue.filter !== requested) continue;
        if (
          !cursor &&
          !firstPage &&
          !refreshChunkRetried &&
          err instanceof BotApiError &&
          err.code === "cursor_stale"
        ) {
          refreshChunkRetried = true;
          queue.refresh = true;
          continue;
        }
        if (cursor && err instanceof BotApiError && err.code === "cursor_stale") {
          growLimit();
          queue.refresh = true;
          continue;
        }
        refreshChunkRetried = false;
        queue.moreFailed = cursor !== null;
        setFailure({ cause: err });
      }
      setRequesting(queue.more);
    }
    queue.running = false;
    setRequesting(false);
  }, []);

  const refresh = useCallback(() => {
    queueRef.current.refresh = true;
    return drain();
  }, [drain]);

  const changeFilter = useCallback(
    (next: WorkBoardFilter) => {
      const queue = queueRef.current;
      setFilter(next);
      writeStoredWorkBoardFilter(next);
      clearTimeout(queue.searchTimer);
      if (isSameFilter(next, queue.filter)) return;
      const search = next.search.trim();
      const botId = normalizeBotId(next.botId);
      const focus: WorkBoardFocus = next.focus === "review_draft" ? "review_draft" : "all";
      const load = () => {
        queue.filter = { bucket: next.bucket, search, botId, focus };
        queue.rowLimit = WORK_BOARD_PAGE_SIZE;
        queue.more = false;
        queue.moreFailed = false;
        setFailure(null);
        void refresh();
      };
      if (search === queue.filter.search) load();
      else queue.searchTimer = setTimeout(load, WORK_BOARD_SEARCH_DELAY_MS);
    },
    [refresh],
  );

  const stop = useCallback(() => clearTimeout(queueRef.current.searchTimer), []);

  const loadMore = useCallback(() => {
    queueRef.current.more = true;
    setRequesting(true);
    setFailure(null);
    return drain();
  }, [drain]);

  const retry = useCallback(() => {
    if (queueRef.current.moreFailed) return loadMore();
    setRequesting(true);
    setFailure(null);
    return refresh();
  }, [loadMore, refresh]);

  const snapshot = useMemo<WorkBoardSnapshot | null>(() => {
    if (projection.seq < 0) return null;
    const summaryCounts =
      normalizeBotId(filter.botId) !== null || normalizeBotId(loadedFilter.botId) !== null
        ? totalCountsFromBots(projection)
        : { workingCount: projection.workingCount, needsYouCount: projection.needsYouCount };
    return {
      ...projection,
      workingCount: summaryCounts.workingCount,
      needsYouCount: summaryCounts.needsYouCount,
      kind: "snapshot",
      bots: [...projection.bots],
      rows: [...projection.rows],
    };
  }, [projection, filter.botId, loadedFilter.botId]);

  const filterReady = isSameFilter(filter, loadedFilter);
  const error = failure ? describeWorkBoardError(failure.cause, t) : null;
  return {
    projection,
    snapshot,
    filter,
    filterReady,
    setFilter: changeFilter,
    loading: requesting || (!filterReady && !error),
    error,
    refresh,
    loadMore,
    retry,
    stop,
  };
}

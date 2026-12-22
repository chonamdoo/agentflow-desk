import type { WorkBoardBucket, WorkBoardRow, WorkBoardSnapshot } from "@codeden/contracts";
import { ChevronDown, ChevronRight } from "lucide-react";
import { useCallback, useMemo, useRef, useState } from "react";
import { BOT_RUN_STATES, type BotRunState } from "@/components/ui/fsm";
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
} from "./bot-design-tokens";
import { BotApiError, fetchWorkBoardSnapshot } from "./bot-templates-api";
import { StopReasonBanner } from "./stop-reason-banner";

export interface WorkBoardPanelProps {
  readonly projection: WorkBoardProjectionState;
  readonly selectedBotId?: string | null;
  readonly loading?: boolean;
  readonly error?: string | null;
  readonly onRetry?: () => void;
  readonly onLoadMore?: (cursor: string) => void;
  readonly onSelectBot?: (botId: string) => void;
}

const BUCKET_META: ReadonlyArray<{
  readonly id: WorkBoardBucket;
  readonly label: string;
}> = [
  { id: "needs_you", label: "확인 필요" },
  { id: "in_progress", label: "진행 중" },
  { id: "planned", label: "예정" },
  { id: "closed", label: "완료" },
  { id: "automations", label: "자동화" },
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

function renderTruthRow(row: WorkBoardRow, asOf: number, onSelectBot?: (botId: string) => void) {
  const ageLabel = formatRelativeAgeFromAsOf(row.updatedAt, asOf);
  const humanAuthority = isHumanAuthorityRow(row);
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
        {humanAuthority ? "사람 확인" : "자동 실행"}
      </span>
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-1.5">
            {row.truth === "af" ? (
              <ToneBadge tone="running" glyph="branch">
                프로젝트 작업 · {row.cardState}
              </ToneBadge>
            ) : (
              <ToneBadge
                tone={row.deliverableSealed ? "done" : "idle"}
                glyph={row.deliverableSealed ? "done" : undefined}
              >
                봇 작업 · {row.botRunState}
              </ToneBadge>
            )}
          </div>
          <p className="mt-1 truncate font-medium text-foreground">{row.title}</p>
        </div>
        <span className="shrink-0 font-mono text-[10.5px] text-muted-foreground tabular-nums">
          {ageLabel}
        </span>
      </div>

      {row.stopReason ? <StopReasonBanner reason={row.stopReason} asOf={asOf} /> : null}

      <div className="flex items-center justify-between gap-2 text-[10.5px] text-muted-foreground">
        <span className="truncate font-mono">
          {row.truth === "af"
            ? `${row.projectId}${row.afRunId ? ` · ${row.afRunId}` : ""}`
            : `실행 ${row.runId}`}
        </span>
        {row.botId && onSelectBot ? (
          <button
            type="button"
            onClick={() => onSelectBot(row.botId as string)}
            className="shrink-0 font-medium text-[var(--brand-accent)] hover:underline"
          >
            봇 보기
          </button>
        ) : null}
      </div>
    </article>
  );
}

export function WorkBoardPanel({
  projection,
  selectedBotId,
  loading = false,
  error = null,
  onRetry,
  onLoadMore,
  onSelectBot,
}: WorkBoardPanelProps) {
  const [search, setSearch] = useState("");
  const [activeBucket, setActiveBucket] = useState<WorkBoardBucket | "all">("all");

  const q = search.trim().toLowerCase();
  const visibleRows = projection.rows.filter((row) => {
    if (selectedBotId && row.botId !== selectedBotId) return false;
    if (q && !row.title.toLowerCase().includes(q) && !row.rowId.toLowerCase().includes(q)) {
      return false;
    }
    return true;
  });

  const grouped = projectWorkBoardBuckets(visibleRows);
  const bucketsToShow =
    activeBucket === "all" ? BUCKET_META : BUCKET_META.filter((meta) => meta.id === activeBucket);

  const runStateCounts = new Map<string, number>();
  for (const row of visibleRows) {
    if (row.truth === "bot") {
      runStateCounts.set(row.botRunState, (runStateCounts.get(row.botRunState) ?? 0) + 1);
    }
  }

  return (
    <section
      data-testid="work-board-panel"
      className={`flex flex-col gap-3 p-3.5 ${AF_SURFACE_CARD}`}
    >
      <header className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <h3 className="text-xs font-semibold text-foreground">작업 보드</h3>
          <ToneBadge tone="running" glyph="working">
            진행 중 {projection.workingCount}
          </ToneBadge>
          <ToneBadge tone="needs" glyph="alert">
            확인 필요 {projection.needsYouCount}
          </ToneBadge>
        </div>
        <input
          type="search"
          aria-label="작업 검색"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          placeholder="작업 검색..."
          className={`${AF_INPUT_CLASS} max-w-[200px]`}
        />
      </header>

      {error ? (
        <div
          role="alert"
          data-testid="work-board-error"
          className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-md)] border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
        >
          <span className="min-w-0 flex-1 wrap-anywhere">{error}</span>
          {onRetry ? (
            <button
              type="button"
              data-testid="work-board-retry"
              onClick={onRetry}
              className={`${AF_BTN_SECONDARY} shrink-0 px-2.5 py-1 text-[length:var(--t-2xs)]`}
            >
              다시 시도
            </button>
          ) : null}
        </div>
      ) : null}

      {loading && projection.rows.length === 0 && !error ? (
        <p
          role="status"
          data-testid="work-board-loading"
          className="py-4 text-center text-xs text-muted-foreground"
        >
          작업 보드를 불러오는 중...
        </p>
      ) : null}

      {!loading && !error && visibleRows.length === 0 ? (
        <p
          data-testid="work-board-empty"
          className="py-4 text-center text-xs text-muted-foreground"
        >
          표시할 작업이 없습니다.
        </p>
      ) : null}

      <div className="flex flex-wrap gap-1.5 text-[11px]">
        <BotFilterButton active={activeBucket === "all"} onClick={() => setActiveBucket("all")}>
          전체 ({visibleRows.length})
        </BotFilterButton>
        {BUCKET_META.map((meta) => (
          <BotFilterButton
            key={meta.id}
            active={activeBucket === meta.id}
            data-testid={`work-board-tab-${meta.id}`}
            onClick={() => setActiveBucket(meta.id)}
          >
            {meta.label} ({grouped[meta.id].length})
          </BotFilterButton>
        ))}
      </div>

      <div className="grid grid-cols-1 gap-3 lg:grid-cols-2">
        {bucketsToShow.map((meta) => {
          const items = grouped[meta.id];
          return (
            <div
              key={meta.id}
              data-testid={`work-board-bucket-${meta.id}`}
              className="lane flex flex-col gap-2"
            >
              <h4 className="items-center justify-between">
                <span>{meta.label}</span>
                <span className="font-mono tabular-nums">{items.length}</span>
              </h4>
              {items.length === 0 ? (
                <p className="py-3 text-center text-[11px] text-muted-foreground">
                  표시할 항목이 없습니다.
                </p>
              ) : (
                <div className="flex flex-col gap-2.5">
                  {items.map((row) => renderTruthRow(row, projection.asOf, onSelectBot))}
                </div>
              )}
            </div>
          );
        })}
      </div>

      <details
        data-testid="work-board-fsm-summary"
        data-diagnostics-drawer="true"
        className="rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2 text-[11px]"
      >
        <summary className="cursor-pointer select-none font-semibold text-muted-foreground hover:text-foreground">
          14개 실행 상태 파이프라인 보기
        </summary>
        <div className="mt-2.5 overflow-x-auto">
          <table className="dt">
            <thead>
              <tr>
                <th>상태</th>
                <th>설명</th>
                <th className="num">건수</th>
              </tr>
            </thead>
            <tbody>
              {BOT_RUN_STATE_ORDER.map((state) => {
                const meta = BOT_RUN_STATES[state];
                const count = runStateCounts.get(state) ?? 0;
                return (
                  <tr key={state}>
                    <td className="font-mono whitespace-nowrap">
                      <span className="inline-flex items-center gap-1.5">
                        <span
                          className="size-2 shrink-0 rounded-full"
                          style={{ background: TONE_VARS[meta.tone] }}
                        />
                        <span>{state}</span>
                      </span>
                    </td>
                    <td className="break-keep">{meta.labelKo}</td>
                    <td className="num">{count}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      </details>

      {projection.nextCursor && onLoadMore ? (
        <div className="flex justify-center pt-1">
          <button
            type="button"
            data-testid="work-board-load-more"
            disabled={loading}
            onClick={() => onLoadMore(projection.nextCursor as string)}
            className={`${AF_BTN_SECONDARY} px-3 py-1 text-[length:var(--t-2xs)] disabled:opacity-60`}
          >
            {loading ? "불러오는 중..." : "Show more"}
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
  const [open, setOpen] = useState(defaultOpen);
  const { projection, error } = panelProps;

  return (
    <div data-testid="work-board-collapsible" className="flex flex-col gap-2">
      <button
        type="button"
        data-testid="work-board-toggle"
        aria-expanded={open}
        aria-controls="work-board-collapsible-body"
        onClick={() => setOpen((prev) => !prev)}
        className={`flex w-full flex-wrap items-center justify-between gap-2 px-3.5 py-2 text-left text-xs ${AF_SURFACE_CARD}`}
      >
        <span className="flex flex-wrap items-center gap-2">
          {open ? (
            <ChevronDown aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
          ) : (
            <ChevronRight aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
          )}
          <span className="font-semibold text-foreground">작업 보드</span>
          <ToneBadge tone="running" glyph="working">
            진행 중 {projection.workingCount}
          </ToneBadge>
          <ToneBadge tone="needs" glyph="alert">
            확인 필요 {projection.needsYouCount}
          </ToneBadge>
          {error && !open ? (
            <span className="text-[length:var(--t-2xs)] font-medium text-destructive">
              불러오기 실패
            </span>
          ) : null}
        </span>
        <span className="text-[length:var(--t-2xs)] text-muted-foreground">
          {open ? "접기" : "펼치기"}
        </span>
      </button>
      {open ? (
        <div id="work-board-collapsible-body" data-testid="work-board-collapsible-body">
          <WorkBoardPanel {...panelProps} />
        </div>
      ) : null}
    </div>
  );
}

export interface UseWorkBoardSnapshotResult {
  readonly projection: WorkBoardProjectionState;
  readonly snapshot: WorkBoardSnapshot | null;
  readonly loading: boolean;
  readonly error: string | null;
  readonly refresh: () => Promise<void>;
  readonly loadMore: () => Promise<void>;
  readonly retry: () => Promise<void>;
}

const WORK_BOARD_PAGE_SIZE = 50;
const WORK_BOARD_MAX_LIMIT = 200;
const WORK_BOARD_TIMEOUT_MS = 20_000;

export function useWorkBoardSnapshot(): UseWorkBoardSnapshotResult {
  const [projection, setProjection] = useState<WorkBoardProjectionState>(() =>
    createEmptyWorkBoardProjection(),
  );
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const queueRef = useRef({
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
      queue.rowLimit = Math.min(WORK_BOARD_MAX_LIMIT, queue.rowLimit + WORK_BOARD_PAGE_SIZE);
    };
    while (queue.refresh || queue.more) {
      const cursor = queue.more ? queue.projection.nextCursor : null;
      queue.more = false;
      if (!cursor) queue.refresh = false;
      try {
        const snap = await fetchWorkBoardSnapshot({
          ...(cursor ? { cursor } : {}),
          limit: cursor ? WORK_BOARD_PAGE_SIZE : queue.rowLimit,
          signal: AbortSignal.timeout(WORK_BOARD_TIMEOUT_MS),
        });
        queue.projection = applyWorkBoardSnapshot(queue.projection, snap, {
          merge: cursor !== null,
        });
        if (cursor) growLimit();
        queue.moreFailed = false;
        setProjection(queue.projection);
        setError(null);
      } catch (err) {
        if (cursor && err instanceof BotApiError && err.code === "cursor_stale") {
          growLimit();
          queue.refresh = true;
          continue;
        }
        queue.moreFailed = cursor !== null;
        setError(
          err instanceof Error && err.name !== "TimeoutError"
            ? err.message
            : "작업 보드를 불러오지 못했습니다.",
        );
      }
      setLoading(queue.more);
    }
    queue.running = false;
    setLoading(false);
  }, []);

  const refresh = useCallback(() => {
    queueRef.current.refresh = true;
    return drain();
  }, [drain]);

  const loadMore = useCallback(() => {
    queueRef.current.more = true;
    setLoading(true);
    setError(null);
    return drain();
  }, [drain]);

  const retry = useCallback(() => {
    if (queueRef.current.moreFailed) return loadMore();
    setLoading(true);
    setError(null);
    return refresh();
  }, [loadMore, refresh]);

  const snapshot = useMemo<WorkBoardSnapshot | null>(
    () =>
      projection.seq < 0
        ? null
        : {
            ...projection,
            kind: "snapshot",
            bots: [...projection.bots],
            rows: [...projection.rows],
          },
    [projection],
  );

  return { projection, snapshot, loading, error, refresh, loadMore, retry };
}

import type { WorkBoardBucket, WorkBoardRow, WorkBoardSnapshot } from "@codeden/contracts";
import { ChevronDown, ChevronRight } from "lucide-react";
import { useCallback, useMemo, useRef, useState } from "react";
import { CARD_STATE_SPEC } from "@/components/ui/badge";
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
  type ToneKey,
} from "./bot-design-tokens";
import { BotApiError, fetchWorkBoardSnapshot } from "./bot-templates-api";
import { StopReasonBanner } from "./stop-reason-banner";

export interface WorkBoardFilter {
  readonly bucket: WorkBoardBucket | null;
  readonly search: string;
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

const BUCKET_META: ReadonlyArray<{
  readonly id: WorkBoardBucket;
  readonly label: string;
}> = [
  { id: "needs_you", label: "확인 필요" },
  { id: "in_progress", label: "진행 중" },
  { id: "planned", label: "예정" },
  { id: "closed", label: "종료" },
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

const UNKNOWN_STATE_LABEL = "알 수 없는 상태";
const RUN_STATE_LABELS: Partial<Record<BotRunState, string>> = {
  WAITING_APPROVAL: "승인 대기",
  WAITING_HUMAN_WALL: "사람 조치 대기",
  QUIET_SKIP: "건너뜀",
  DONE: "완료",
  FAILED: "실패",
  CANCELLED: "취소됨",
  ESTOPPED: "전체 정지로 중단됨",
};

function runStateLabel(state: BotRunState): string {
  return RUN_STATE_LABELS[state] ?? BOT_RUN_STATES[state].labelKo;
}

function rowBadge(row: WorkBoardRow): { readonly label: string; readonly tone: ToneKey } {
  if (row.truth === "af") {
    const card = Object.entries(CARD_STATE_SPEC).find(([state]) => state === row.cardState)?.[1];
    return {
      label: `프로젝트 작업 · ${card?.labelKo ?? UNKNOWN_STATE_LABEL}`,
      tone: card?.tone ?? "idle",
    };
  }
  const state = BOT_RUN_STATE_ORDER.find((known) => known === row.botRunState);
  const stateTone = state && state !== "DONE" ? BOT_RUN_STATES[state].tone : "idle";
  return {
    label: `봇 작업 · ${state ? runStateLabel(state) : UNKNOWN_STATE_LABEL}`,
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

function renderTruthRow(
  row: WorkBoardRow,
  asOf: number,
  botName: string | undefined,
  onSelectBot?: (botId: string) => void,
) {
  const ageLabel = formatRelativeAgeFromAsOf(row.updatedAt, asOf);
  const humanAuthority = isHumanAuthorityRow(row);
  const badge = rowBadge(row);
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
        {humanAuthority ? "사람 확인" : "자동 실행"}
      </span>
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
        <StopReasonBanner reason={row.stopReason} asOf={asOf} />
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
            봇 보기
          </button>
        ) : null}
      </div>
    </article>
  );
}

function isBoardReady(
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
  const q = filter.search.trim().toLowerCase();
  const visibleRows = projection.rows.filter(
    (row) =>
      (!filter.bucket || row.bucket === filter.bucket) &&
      (!q || row.title.toLowerCase().includes(q) || row.rowId.toLowerCase().includes(q)),
  );

  const ready = isBoardReady(projection, loading, error);
  const botNames = new Map(projection.bots.map((bot) => [bot.botId, bot.displayName]));
  const boardTotals: Partial<Record<WorkBoardBucket, number>> = q
    ? {}
    : { needs_you: projection.needsYouCount, in_progress: projection.workingCount };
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
  const tabLabel = (label: string, count: string | null) =>
    count === null ? label : `${label} (${count})`;
  const emptyBucketText = (bucket: WorkBoardBucket) => {
    if (!filterReady) return loading ? "불러오는 중..." : "불러오지 못했습니다.";
    const total = boardTotals[bucket] ?? 0;
    if (total > 0) {
      return `아직 불러오지 않은 작업이 ${total}개 있습니다. 위 탭을 누르면 볼 수 있습니다.`;
    }
    return projection.nextCursor ? "불러온 작업 중에는 없습니다." : "표시할 항목이 없습니다.";
  };
  const grouped = projectWorkBoardBuckets(visibleRows);
  const buckets = BUCKET_META.filter(
    (meta) => meta.id !== "automations" || grouped.automations.length > 0,
  );
  const bucketsToShow = filter.bucket
    ? buckets.filter((meta) => meta.id === filter.bucket)
    : buckets;

  const runStateCounts = new Map<string, number>();
  for (const row of visibleRows) {
    if (row.truth === "bot") {
      runStateCounts.set(row.botRunState, (runStateCounts.get(row.botRunState) ?? 0) + 1);
    }
  }

  return (
    <section
      aria-label="작업 보드"
      data-testid="work-board-panel"
      className={`flex flex-col gap-3 p-3.5 ${AF_SURFACE_CARD}`}
    >
      <header className="flex flex-wrap items-center justify-end gap-2">
        <input
          type="search"
          aria-label="작업 검색"
          value={filter.search}
          onChange={(e) => onFilterChange?.({ ...filter, search: e.target.value })}
          placeholder="작업 검색..."
          className={`${AF_INPUT_CLASS} max-w-[200px] max-md:min-h-11`}
        />
      </header>

      {q ? (
        <p data-testid="work-board-search-note" className="text-xs text-muted-foreground">
          최근 작업 {WORK_BOARD_SEARCH_WINDOW.toLocaleString("ko-KR")}개 안에서 찾습니다.
        </p>
      ) : null}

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
              className={`${AF_BTN_SECONDARY} shrink-0 px-2.5 py-1 text-[length:var(--t-2xs)] max-md:min-h-11`}
            >
              다시 시도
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
          작업 보드를 불러오는 중...
        </p>
      ) : null}

      {!loading && !error && !filter.bucket && visibleRows.length === 0 ? (
        <p
          data-testid="work-board-empty"
          className="py-4 text-center text-xs text-muted-foreground"
        >
          표시할 작업이 없습니다.
        </p>
      ) : null}

      {ready ? (
        <>
          <div className="flex flex-wrap gap-1.5 text-[length:var(--t-2xs)]">
            <BotFilterButton
              active={filter.bucket === null}
              className="max-md:min-h-11"
              data-testid="work-board-tab-all"
              onClick={() => onFilterChange?.({ ...filter, bucket: null })}
            >
              {tabLabel("전체", countLabel(visibleRows.length, null))}
            </BotFilterButton>
            {buckets.map((meta) => (
              <BotFilterButton
                key={meta.id}
                active={filter.bucket === meta.id}
                className="max-md:min-h-11"
                data-testid={`work-board-tab-${meta.id}`}
                onClick={() => onFilterChange?.({ ...filter, bucket: meta.id })}
              >
                {tabLabel(meta.label, countLabel(grouped[meta.id].length, meta.id))}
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
                    <span className="font-mono tabular-nums">
                      {countLabel(items.length, meta.id)}
                    </span>
                  </h4>
                  {items.length === 0 ? (
                    <p className="py-3 text-center text-[length:var(--t-2xs)] text-muted-foreground">
                      {emptyBucketText(meta.id)}
                    </p>
                  ) : (
                    <div className="flex flex-col gap-2.5">
                      {items.map((row) =>
                        renderTruthRow(
                          row,
                          projection.asOf,
                          row.botId ? botNames.get(row.botId) : undefined,
                          onSelectBot,
                        ),
                      )}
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
              14개 실행 상태별 건수 보기
            </summary>
            <div className="mt-2.5 overflow-x-auto">
              <table className="dt">
                <thead>
                  <tr>
                    <th>상태</th>
                    <th className="num">불러온 건수</th>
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
                            <span>{runStateLabel(state)}</span>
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
          최근 작업 {WORK_BOARD_MAX_ROWS.toLocaleString("ko-KR")}개까지만 보여줍니다.
        </p>
      ) : null}

      {projection.nextCursor && onLoadMore ? (
        <div className="flex flex-col items-center gap-1.5 pt-1">
          <p data-testid="work-board-loaded-note" className="text-xs text-muted-foreground">
            {q || filter.bucket ? "조건에 맞는 " : ""}최근 작업 {projection.rows.length}개를
            불러왔습니다.
          </p>
          <button
            type="button"
            data-testid="work-board-load-more"
            disabled={loading || !filterReady}
            onClick={() => onLoadMore(projection.nextCursor as string)}
            className={`${AF_BTN_SECONDARY} px-3 py-1 text-[length:var(--t-2xs)] disabled:opacity-60 max-md:min-h-11`}
          >
            {loading ? "불러오는 중..." : "더 보기"}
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
  const { projection, loading = false, error = null } = panelProps;
  const ready = isBoardReady(projection, loading, error);

  return (
    <div data-testid="work-board-collapsible" className="flex flex-col gap-2">
      <button
        type="button"
        data-testid="work-board-toggle"
        aria-expanded={open}
        aria-controls="work-board-collapsible-body"
        onClick={() => setOpen((prev) => !prev)}
        className={`flex min-h-11 w-full flex-wrap items-center justify-between gap-2 px-3.5 py-2 text-left text-xs ${AF_SURFACE_CARD}`}
      >
        <span className="flex flex-wrap items-center gap-2">
          {open ? (
            <ChevronDown aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
          ) : (
            <ChevronRight aria-hidden="true" className="size-3.5 shrink-0 text-muted-foreground" />
          )}
          <span className="font-semibold text-foreground">작업 보드</span>
          {ready ? (
            <>
              <ToneBadge tone="running" glyph="working" className="text-foreground">
                진행 중 {projection.workingCount}
              </ToneBadge>
              <ToneBadge tone="needs" glyph="alert" className="text-foreground">
                확인 필요 {projection.needsYouCount}
              </ToneBadge>
            </>
          ) : !error && !open ? (
            <span className="text-[length:var(--t-2xs)] text-muted-foreground">불러오는 중...</span>
          ) : null}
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
  readonly filter: WorkBoardFilter;
  readonly filterReady: boolean;
  readonly setFilter: (filter: WorkBoardFilter) => void;
  readonly loading: boolean;
  readonly error: string | null;
  readonly refresh: () => Promise<void>;
  readonly loadMore: () => Promise<void>;
  readonly retry: () => Promise<void>;
}

const WORK_BOARD_PAGE_SIZE = 50;
const WORK_BOARD_MAX_LIMIT = 200;
const WORK_BOARD_TIMEOUT_MS = 20_000;
const WORK_BOARD_SEARCH_DELAY_MS = 300;
const WORK_BOARD_ERROR_MESSAGES: Readonly<Record<string, string>> = {
  unauthorized: "로그인이 만료됐습니다. 서버에 다시 연결해 주세요.",
  sign_in_required: "로그인이 만료됐습니다. 서버에 다시 연결해 주세요.",
  forbidden: "이 기기에는 작업 보드를 볼 권한이 없습니다.",
  forbidden_origin: "이 기기에는 작업 보드를 볼 권한이 없습니다.",
  cursor_stale: "작업 보드가 바뀌어 목록을 다시 불러와야 합니다.",
  invalid_view: "작업 보드 요청 형식이 올바르지 않습니다. 다시 시도해 주세요.",
  invalid_bucket: "작업 보드 요청 형식이 올바르지 않습니다. 다시 시도해 주세요.",
  invalid_limit: "작업 보드 요청 형식이 올바르지 않습니다. 다시 시도해 주세요.",
  invalid_cursor: "작업 보드 요청 형식이 올바르지 않습니다. 다시 시도해 주세요.",
  internal_error: "서버에서 작업 보드를 읽지 못했습니다. 잠시 후 다시 시도해 주세요.",
};

function isKoreanOnlyMessage(message: string): boolean {
  return /[가-힣]/.test(message) && !/[A-Za-z]/.test(message);
}

function describeWorkBoardError(err: unknown): string {
  if (err instanceof BotApiError) {
    if (err.code && WORK_BOARD_ERROR_MESSAGES[err.code]) {
      return WORK_BOARD_ERROR_MESSAGES[err.code] as string;
    }
    if (err.status === 401) {
      return "로그인이 만료됐습니다. 서버에 다시 연결해 주세요.";
    }
    if (err.status === 403) {
      return "이 기기에는 작업 보드를 볼 권한이 없습니다.";
    }
    if (err.status === 409) {
      return "작업 보드가 바뀌어 목록을 다시 불러와야 합니다.";
    }
    if (err.status === 400) {
      return "작업 보드 요청 형식이 올바르지 않습니다. 다시 시도해 주세요.";
    }
    if (err.status >= 500) {
      return "서버에서 작업 보드를 읽지 못했습니다. 잠시 후 다시 시도해 주세요.";
    }
    return "작업 보드를 불러오지 못했습니다. 잠시 후 다시 시도해 주세요.";
  }
  if (err instanceof Error && err.name === "TimeoutError") {
    return "서버 응답이 늦어 작업 보드를 불러오지 못했습니다.";
  }
  if (err instanceof Error && err.name === "AbortError") {
    return "요청이 취소됐습니다. 다시 시도해 주세요.";
  }
  if (err instanceof Error && err.name === "Error" && isKoreanOnlyMessage(err.message)) {
    return err.message;
  }
  return "서버에 연결하지 못했습니다. 연결을 확인하고 다시 시도해 주세요.";
}

function isSameFilter(a: WorkBoardFilter, b: WorkBoardFilter): boolean {
  return a.bucket === b.bucket && a.search.trim() === b.search.trim();
}

export function useWorkBoardSnapshot(): UseWorkBoardSnapshotResult {
  const [projection, setProjection] = useState<WorkBoardProjectionState>(() =>
    createEmptyWorkBoardProjection(),
  );
  const [filter, setFilter] = useState(WORK_BOARD_NO_FILTER);
  const [loadedFilter, setLoadedFilter] = useState(WORK_BOARD_NO_FILTER);
  const [requesting, setRequesting] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const queueRef = useRef({
    filter: WORK_BOARD_NO_FILTER,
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
      queue.rowLimit = Math.min(WORK_BOARD_MAX_LIMIT, queue.rowLimit + WORK_BOARD_PAGE_SIZE);
    };
    while (queue.refresh || queue.more) {
      const requested = queue.filter;
      const cursor = queue.more ? queue.projection.nextCursor : null;
      queue.more = false;
      if (!cursor) queue.refresh = false;
      try {
        const snap = await fetchWorkBoardSnapshot({
          ...(cursor ? { cursor } : {}),
          ...(requested.bucket ? { bucket: requested.bucket } : {}),
          ...(requested.search ? { search: requested.search } : {}),
          limit: cursor ? WORK_BOARD_PAGE_SIZE : queue.rowLimit,
          signal: AbortSignal.timeout(WORK_BOARD_TIMEOUT_MS),
        });
        if (queue.filter !== requested) continue;
        queue.projection = applyWorkBoardSnapshot(queue.projection, snap, {
          merge: cursor !== null,
        });
        if (cursor) growLimit();
        queue.moreFailed = false;
        setProjection(queue.projection);
        setLoadedFilter(requested);
        setError(null);
      } catch (err) {
        if (queue.filter !== requested) continue;
        if (cursor && err instanceof BotApiError && err.code === "cursor_stale") {
          growLimit();
          queue.refresh = true;
          continue;
        }
        queue.moreFailed = cursor !== null;
        setError(describeWorkBoardError(err));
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
      clearTimeout(queue.searchTimer);
      if (isSameFilter(next, queue.filter)) return;
      const search = next.search.trim();
      const load = () => {
        queue.filter = { bucket: next.bucket, search };
        queue.rowLimit = WORK_BOARD_PAGE_SIZE;
        queue.more = false;
        queue.moreFailed = false;
        setError(null);
        void refresh();
      };
      if (search === queue.filter.search) load();
      else queue.searchTimer = setTimeout(load, WORK_BOARD_SEARCH_DELAY_MS);
    },
    [refresh],
  );

  const loadMore = useCallback(() => {
    queueRef.current.more = true;
    setRequesting(true);
    setError(null);
    return drain();
  }, [drain]);

  const retry = useCallback(() => {
    if (queueRef.current.moreFailed) return loadMore();
    setRequesting(true);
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

  const filterReady = isSameFilter(filter, loadedFilter);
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
  };
}

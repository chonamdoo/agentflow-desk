import type { WorkBoardBucket, WorkBoardRow } from "@codeden/contracts";
import { useState } from "react";
import { BOT_RUN_STATES, type BotRunState } from "@/components/ui/fsm";
import {
  formatRelativeAgeFromAsOf,
  projectWorkBoardBuckets,
  type WorkBoardProjectionState,
} from "./bot-board-projection.hot";
import {
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  AF_SURFACE_CARD,
  TONE_VARS,
  ToneBadge,
} from "./bot-design-tokens";
import { StopReasonBanner } from "./stop-reason-banner";

export interface WorkBoardPanelProps {
  readonly projection: WorkBoardProjectionState;
  readonly selectedBotId?: string | null;
  readonly onLoadMore?: (cursor: string) => void;
  readonly onSelectBot?: (botId: string) => void;
}

const BUCKET_META: ReadonlyArray<{
  readonly id: WorkBoardBucket;
  readonly label: string;
}> = [
  { id: "needs_you", label: "Needs you" },
  { id: "in_progress", label: "In progress" },
  { id: "planned", label: "Planned" },
  { id: "closed", label: "Closed" },
  { id: "automations", label: "Automations" },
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
              <ToneBadge tone={row.deliverableSealed ? "done" : "idle"} glyph="done">
                봇 작업 · {row.botRunState}
              </ToneBadge>
            )}
            {row.unread ? (
              <span className="inline-block size-2 rounded-full bg-[var(--needs,var(--status-needs))]" />
            ) : null}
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
            className="shrink-0 font-medium text-[var(--accent)] hover:underline"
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

      <div className="flex flex-wrap gap-1.5 text-[11px]">
        <button
          type="button"
          onClick={() => setActiveBucket("all")}
          className={`${AF_BTN_SECONDARY} px-2.5 py-1 ${activeBucket === "all" ? "border-[var(--accent)] text-foreground" : ""}`}
        >
          전체 ({visibleRows.length})
        </button>
        {BUCKET_META.map((meta) => (
          <button
            key={meta.id}
            type="button"
            data-testid={`work-board-tab-${meta.id}`}
            onClick={() => setActiveBucket(meta.id)}
            className={`${AF_BTN_SECONDARY} px-2.5 py-1 ${activeBucket === meta.id ? "border-[var(--accent)] text-foreground" : ""}`}
          >
            {meta.label} ({grouped[meta.id].length})
          </button>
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
            onClick={() => onLoadMore(projection.nextCursor as string)}
            className={`${AF_BTN_SECONDARY} px-3 py-1 text-[11px]`}
          >
            Show more
          </button>
        </div>
      ) : null}
    </section>
  );
}

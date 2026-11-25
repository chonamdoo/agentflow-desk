import type { WorkBoardBucket, WorkBoardRow } from "@codeden/contracts";
import { useState } from "react";
import {
  formatRelativeAgeFromAsOf,
  projectWorkBoardBuckets,
  type WorkBoardProjectionState,
} from "./bot-board-projection.hot";
import { AF_BTN_SECONDARY, AF_INPUT_CLASS, AF_SURFACE_CARD, ToneBadge } from "./bot-design-tokens";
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

function renderTruthRow(row: WorkBoardRow, asOf: number, onSelectBot?: (botId: string) => void) {
  const ageLabel = formatRelativeAgeFromAsOf(row.updatedAt, asOf);
  return (
    <article
      key={row.rowId}
      data-testid={`work-board-row-${row.rowId}`}
      className="flex flex-col gap-1.5 rounded-[10px] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-2.5 text-xs"
    >
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-1.5">
            {row.truth === "af" ? (
              <ToneBadge tone="running" glyph="branch">
                AF 위임 · {row.cardState}
              </ToneBadge>
            ) : (
              <ToneBadge tone={row.deliverableSealed ? "done" : "idle"} glyph="done">
                봇 실행 · {row.botRunState}
              </ToneBadge>
            )}
            {row.unread ? (
              <span className="inline-block size-2 rounded-full bg-[var(--needs,var(--status-needs))]" />
            ) : null}
          </div>
          <p className="mt-1 truncate font-medium text-foreground">{row.title}</p>
        </div>
        <span className="shrink-0 text-[10.5px] text-muted-foreground">{ageLabel}</span>
      </div>

      {row.stopReason ? <StopReasonBanner reason={row.stopReason} asOf={asOf} /> : null}

      <div className="flex items-center justify-between gap-2 text-[10.5px] text-muted-foreground">
        <span>
          {row.truth === "af"
            ? `${row.projectId}${row.afRunId ? ` · ${row.afRunId}` : ""}`
            : `실행 ${row.runId}`}
        </span>
        {row.botId && onSelectBot ? (
          <button
            type="button"
            onClick={() => onSelectBot(row.botId as string)}
            className="font-medium text-[var(--accent)] hover:underline"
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

  return (
    <section
      data-testid="work-board-panel"
      className={`flex flex-col gap-3 p-3.5 ${AF_SURFACE_CARD}`}
    >
      <header className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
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
              className="flex flex-col gap-2 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-2.5"
            >
              <div className="flex items-center justify-between text-[11px] font-semibold">
                <span className="text-foreground">{meta.label}</span>
                <span className="font-mono text-muted-foreground">{items.length}</span>
              </div>
              {items.length === 0 ? (
                <p className="py-3 text-center text-[11px] text-muted-foreground">
                  표시할 항목이 없습니다.
                </p>
              ) : (
                <div className="flex flex-col gap-2">
                  {items.map((row) => renderTruthRow(row, projection.asOf, onSelectBot))}
                </div>
              )}
            </div>
          );
        })}
      </div>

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

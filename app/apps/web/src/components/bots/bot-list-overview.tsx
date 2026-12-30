import type { WorkBoardSnapshot } from "@codeden/contracts";
import { Link, useRouter } from "@tanstack/react-router";
import {
  AlertTriangle,
  ChevronRight,
  ClipboardList,
  Ellipsis,
  FolderOpen,
  MessagesSquare,
} from "lucide-react";
import { type KeyboardEvent, type ReactNode, useState } from "react";
import { DsContextMenu } from "@/components/ui/context-menu";
import { Button, EmptyView, RowSkeleton } from "@/components/ui/design-system";
import { useI18n } from "@/lib/i18n";
import { useClientDisconnected } from "@/lib/offline-guard";
import { cn } from "@/lib/utils";
import { type BotCardItem, formatActionDescriptorSummary } from "./bot-cards";
import { BotAvatar, deriveBotCharacterState } from "./bot-character";
import { buildBotContextMenuEntries } from "./bot-menu-entries";
import { sanitizeBotSummaryDisplay } from "./bot-summary-format";
import type { BotRoomSummary, BotRosterItem } from "./bot-workspace";

export interface BotListOverviewProps {
  readonly isPhone: boolean;
  readonly bots: readonly BotRosterItem[];
  readonly rooms: readonly BotRoomSummary[];
  readonly needsYouCards: readonly BotCardItem[];
  readonly loading: boolean;
  readonly loadError: string | null;
  readonly retrying?: boolean;
  readonly estopActive: boolean;
  readonly viewOnly: boolean;
  readonly selectedBotId?: string;
  readonly onRetry: () => void;
  readonly onSelectBot: (botId: string) => void;
  readonly onSelectRoom: (roomId: string) => void;
  readonly onOpenCreateBot: () => void;
  readonly onOpenBotSettings?: (botId: string) => void;
  readonly onAutonomyChange?: (botId: string, level: 0 | 1 | 2) => void;
  readonly onToggleBotState?: (botId: string, nextState: "active" | "paused") => void;
  readonly onRequestPauseBot?: (botId: string) => void;
  readonly onRequestArchiveBot?: (botId: string) => void;
  readonly onMenuTriggerChange?: (trigger: HTMLElement | null) => void;
}

export interface BotsOverviewFooterProps {
  readonly boardSnapshot: WorkBoardSnapshot | null;
  readonly libraryCount: number;
  readonly onOpenBoard: () => void;
  readonly onScrollToLibrary?: () => void;
  readonly children?: ReactNode;
}

function deriveBotActivityLine(bot: BotRosterItem, waitingCount: number): string {
  if (bot.status === "paused") {
    return "멈춤 · 다시 켜면 이어서 해요";
  }
  if (waitingCount > 0 || bot.status === "waiting") {
    return "확인을 기다리고 있어요";
  }
  const cleanRole = sanitizeBotSummaryDisplay(bot.role).trim();
  if (bot.status === "thinking" || bot.status === "browsing" || bot.status === "delegating") {
    return cleanRole ? `일하는 중 · ${cleanRole}` : "일하는 중이에요";
  }
  return cleanRole || "쉬는 중이에요";
}

function buildWaitingCountByBot(
  bots: readonly BotRosterItem[],
  needsYouCards: readonly BotCardItem[],
): Map<string, number> {
  const counts = new Map<string, number>();
  for (const card of needsYouCards) {
    if (!card.botId) continue;
    counts.set(card.botId, (counts.get(card.botId) ?? 0) + 1);
  }
  for (const bot of bots) {
    if (bot.status === "waiting" && !counts.has(bot.botId)) {
      counts.set(bot.botId, 1);
    }
  }
  return counts;
}

const SECTION_HEADING_CLASS = "px-[var(--s2u)] text-[length:var(--t-2xs)] font-medium text-fg3";

const ROW_BASE_CLASS =
  "flex min-h-[var(--sz-control-lg)] w-full items-center gap-[var(--s3u)] rounded-[var(--r-md)] px-[var(--s2u)] py-[var(--s2u)] text-left transition-colors hover:bg-[var(--hov)] focus-visible:bg-[var(--hov)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] max-md:min-h-[calc(var(--sz-control-lg)+var(--s3u))]";

export function BotListOverview({
  isPhone,
  bots,
  rooms,
  needsYouCards,
  loading,
  loadError,
  retrying = false,
  estopActive,
  viewOnly,
  selectedBotId,
  onRetry,
  onSelectBot,
  onSelectRoom,
  onOpenCreateBot,
  onOpenBotSettings,
  onAutonomyChange,
  onToggleBotState,
  onRequestPauseBot,
  onRequestArchiveBot,
  onMenuTriggerChange,
}: BotListOverviewProps) {
  const { t } = useI18n();
  const disconnected = useClientDisconnected();
  const router = useRouter({ warn: false });
  const hasRouter = Boolean(router);
  const [botCtxMenu, setBotCtxMenu] = useState<{
    botId: string;
    x: number;
    y: number;
  } | null>(null);
  const botsById = new Map(bots.map((bot) => [bot.botId, bot]));
  const waitingByBot = buildWaitingCountByBot(bots, needsYouCards);
  const pausedBots = bots.filter((bot) => bot.status === "paused");
  const hasAttention = estopActive || pausedBots.length > 0 || needsYouCards.length > 0;

  return (
    <section
      data-testid={isPhone ? "mobile-bots-list" : "bots-roster-section"}
      aria-label="내 봇"
      className="flex flex-col gap-[var(--s5u)]"
    >
      {hasAttention ? (
        <div data-testid="bots-attention-section" className="flex flex-col gap-[var(--s1_5u)]">
          <h2 className={SECTION_HEADING_CLASS}>살펴볼 것</h2>
          <div className="flex flex-col divide-y divide-line">
            {estopActive ? (
              <div
                data-testid="bots-attention-estop"
                className="flex min-h-[var(--sz-control-lg)] items-center gap-[var(--s3u)] px-[var(--s2u)] py-[var(--s2u)]"
              >
                <AlertTriangle
                  aria-hidden="true"
                  className="size-[var(--sz-icon-lg)] shrink-0 text-failed"
                />
                <div className="min-w-0 flex-1">
                  <div className="truncate text-[length:var(--t-body)] font-medium text-fg">
                    모든 봇이 멈춰 있어요
                  </div>
                  <div className="truncate text-[length:var(--t-ui)] text-fg3">
                    위 상태 줄에서 다시 켜면 멈춘 일을 이어서 해요
                  </div>
                </div>
              </div>
            ) : null}
            {pausedBots.map((bot) => {
              const rowContent = (
                <>
                  <BotAvatar bot={bot} size={28} state="PAUSED" ground="var(--bg)" />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-[length:var(--t-body)] font-medium text-fg">
                      멈춘 봇: {bot.name}
                    </span>
                    <span className="block truncate text-[length:var(--t-ui)] text-fg3">
                      일시정지 · 봇 설정에서 다시 켜요
                    </span>
                  </span>
                  <ChevronRight aria-hidden="true" className="size-4 shrink-0 text-fg3" />
                </>
              );
              if (hasRouter) {
                return (
                  <Link
                    key={`paused-${bot.botId}`}
                    to="/bots/$botId"
                    params={{ botId: bot.botId }}
                    data-testid={`bots-attention-paused-${bot.botId}`}
                    className={ROW_BASE_CLASS}
                  >
                    {rowContent}
                  </Link>
                );
              }
              return (
                <button
                  key={`paused-${bot.botId}`}
                  type="button"
                  data-testid={`bots-attention-paused-${bot.botId}`}
                  onClick={() => onSelectBot(bot.botId)}
                  className={ROW_BASE_CLASS}
                >
                  {rowContent}
                </button>
              );
            })}
            {needsYouCards.map((card) => {
              const summary = formatActionDescriptorSummary(card.descriptor);
              const matchedBot = botsById.get(card.botId);
              const faceSource = matchedBot ?? { botId: card.botId, name: card.botName };
              const rowContent = (
                <>
                  <BotAvatar bot={faceSource} size={28} state="NEEDS_YOU" ground="var(--bg)" />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-[length:var(--t-body)] font-medium text-fg">
                      {card.botName}
                    </span>
                    <span className="block truncate text-[length:var(--t-ui)] text-fg3">
                      {summary}
                    </span>
                  </span>
                  <span className="shrink-0 text-[length:var(--t-ui)] font-semibold text-needs tabular-nums">
                    1
                  </span>
                  <ChevronRight aria-hidden="true" className="size-4 shrink-0 text-fg3" />
                </>
              );
              if (hasRouter) {
                return (
                  <Link
                    key={`attention-${card.cardId}`}
                    to="/bots/$botId"
                    params={{ botId: card.botId }}
                    data-testid={`bots-attention-card-${card.cardId}`}
                    className={ROW_BASE_CLASS}
                  >
                    {rowContent}
                  </Link>
                );
              }
              return (
                <button
                  key={`attention-${card.cardId}`}
                  type="button"
                  data-testid={`bots-attention-card-${card.cardId}`}
                  onClick={() => onSelectBot(card.botId)}
                  className={ROW_BASE_CLASS}
                >
                  {rowContent}
                </button>
              );
            })}
          </div>
        </div>
      ) : null}

      <div className="flex flex-col gap-[var(--s1_5u)]">
        <h2 className={SECTION_HEADING_CLASS}>봇 목록</h2>
        {loadError ? (
          <div
            role="alert"
            data-testid="bots-load-error"
            className="flex flex-wrap items-center justify-between gap-[var(--s3u)] rounded-[var(--r-md)] bg-s1 px-[var(--s3u)] py-[var(--s2_5u)]"
          >
            <div className="min-w-0 flex-1">
              <p className="text-[length:var(--t-ui)] font-medium text-failed">
                봇 목록을 불러오지 못했어요
              </p>
              <p className="mt-[var(--s0_5u)] break-words text-[length:var(--t-2xs)] text-fg3">
                {loadError}
              </p>
            </div>
            <Button
              type="button"
              variant="outline"
              size="sm"
              data-testid="bots-retry-btn"
              disabled={retrying}
              pending={retrying}
              onClick={onRetry}
              className="shrink-0 px-[var(--s2_5u)] max-md:min-h-[var(--sz-control-lg)]"
            >
              다시 시도
            </Button>
          </div>
        ) : null}

        {loading && bots.length === 0 ? (
          <div data-testid="bots-loading-state" className="px-[var(--s2u)]">
            <RowSkeleton count={3} />
          </div>
        ) : bots.length === 0 ? (
          !loadError ? (
            <div data-testid="bot-empty-state">
              <EmptyView
                title="아직 추가된 봇이 없어요"
                description="봇 만들기를 눌러 첫 봇을 만들거나 아래 추천 팩에서 바로 시작해요."
                actions={
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    data-testid="empty-create-bot-btn"
                    disabled={estopActive || viewOnly}
                    onClick={onOpenCreateBot}
                    className="px-[var(--s3u)] max-md:min-h-[var(--sz-control-lg)]"
                  >
                    봇 만들기
                  </Button>
                }
              />
            </div>
          ) : null
        ) : (
          <ul data-testid="bots-roster-list" className="flex flex-col divide-y divide-line">
            {bots.map((bot) => {
              const waitingCount = waitingByBot.get(bot.botId) ?? 0;
              const activityLine = deriveBotActivityLine(bot, waitingCount);
              const characterState = deriveBotCharacterState(bot.status, bot.computerState);
              const isSelectedBot = selectedBotId === bot.botId;
              const isCtxOpen = botCtxMenu?.botId === bot.botId;
              const rowTestId = isPhone
                ? `mobile-bot-row-${bot.botId}`
                : `bot-list-row-${bot.botId}`;
              const openMenuAtPoint = (el: HTMLElement, x: number, y: number) => {
                onMenuTriggerChange?.(el);
                setBotCtxMenu({ botId: bot.botId, x, y });
              };
              const openMenuAtElement = (el: HTMLElement) => {
                const rect = el.getBoundingClientRect();
                openMenuAtPoint(el, rect.left, rect.bottom + 4);
              };
              const handleRowKeyDown = (event: KeyboardEvent<HTMLElement>) => {
                if ((event.shiftKey && event.key === "F10") || event.key === "ContextMenu") {
                  event.preventDefault();
                  openMenuAtElement(event.currentTarget);
                }
              };
              const rowBody = (
                <>
                  <BotAvatar bot={bot} size={28} state={characterState} ground="var(--bg)" />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-[length:var(--t-body)] font-medium text-fg">
                      {bot.name}
                    </span>
                    <span className="block truncate text-[length:var(--t-ui)] text-fg3">
                      {activityLine}
                    </span>
                  </span>
                  {waitingCount > 0 ? (
                    <span
                      data-testid={`bot-row-waiting-${bot.botId}`}
                      className="shrink-0 text-[length:var(--t-ui)] font-semibold text-needs tabular-nums"
                    >
                      {waitingCount}
                    </span>
                  ) : null}
                  <ChevronRight aria-hidden="true" className="size-4 shrink-0 text-fg3" />
                </>
              );
              return (
                <li
                  key={bot.botId}
                  data-ctx-open={isCtxOpen ? "" : undefined}
                  className={cn(
                    "flex min-w-0 items-center gap-[var(--s1u)]",
                    isSelectedBot && "bg-[var(--sel)]",
                  )}
                >
                  {hasRouter ? (
                    <Link
                      to="/bots/$botId"
                      params={{ botId: bot.botId }}
                      data-testid={rowTestId}
                      aria-current={isSelectedBot ? "page" : undefined}
                      onContextMenu={(event) => {
                        event.preventDefault();
                        openMenuAtPoint(event.currentTarget, event.clientX, event.clientY);
                      }}
                      onKeyDown={handleRowKeyDown}
                      className={cn(ROW_BASE_CLASS, "min-w-0 flex-1")}
                    >
                      {rowBody}
                    </Link>
                  ) : (
                    <button
                      type="button"
                      data-testid={rowTestId}
                      aria-current={isSelectedBot ? "page" : undefined}
                      onClick={() => onSelectBot(bot.botId)}
                      onContextMenu={(event) => {
                        event.preventDefault();
                        openMenuAtPoint(event.currentTarget, event.clientX, event.clientY);
                      }}
                      onKeyDown={handleRowKeyDown}
                      className={cn(ROW_BASE_CLASS, "min-w-0 flex-1")}
                    >
                      {rowBody}
                    </button>
                  )}
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-sm"
                    data-testid={`bot-row-menu-btn-${bot.botId}`}
                    aria-label={t("botMenu.menuLabel", { name: bot.name })}
                    aria-haspopup="menu"
                    aria-expanded={isCtxOpen}
                    onClick={(event) => {
                      event.stopPropagation();
                      openMenuAtElement(event.currentTarget);
                    }}
                    className="shrink-0 text-fg3 max-md:size-[var(--sz-control-lg)] pointer-coarse:size-[var(--sz-control-lg)]"
                  >
                    <Ellipsis aria-hidden="true" className="size-4" />
                  </Button>
                </li>
              );
            })}
          </ul>
        )}
      </div>

      {rooms.length > 0 ? (
        <div className="flex flex-col gap-[var(--s1_5u)]">
          <h2 className={SECTION_HEADING_CLASS}>그룹 대화</h2>
          <ul className="flex flex-col divide-y divide-line">
            {rooms.map((room) => {
              const roomTestId = isPhone
                ? `mobile-room-row-${room.roomId}`
                : `bot-room-row-${room.roomId}`;
              const roomBody = (
                <>
                  <span className="flex size-7 shrink-0 items-center justify-center rounded-[var(--r-md)] bg-s2 text-fg2">
                    <MessagesSquare aria-hidden="true" className="size-4" />
                  </span>
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-[length:var(--t-body)] font-medium text-fg">
                      {room.name}
                    </span>
                    <span className="block truncate text-[length:var(--t-ui)] text-fg3">
                      멤버 {room.memberCount}명
                    </span>
                  </span>
                  <ChevronRight aria-hidden="true" className="size-4 shrink-0 text-fg3" />
                </>
              );
              return (
                <li key={room.roomId}>
                  {hasRouter ? (
                    <Link
                      to="/bots"
                      search={{ room: room.roomId }}
                      data-testid={roomTestId}
                      className={ROW_BASE_CLASS}
                    >
                      {roomBody}
                    </Link>
                  ) : (
                    <button
                      type="button"
                      data-testid={roomTestId}
                      onClick={() => onSelectRoom(room.roomId)}
                      className={ROW_BASE_CLASS}
                    >
                      {roomBody}
                    </button>
                  )}
                </li>
              );
            })}
          </ul>
        </div>
      ) : null}
      {botCtxMenu
        ? (() => {
            const target = bots.find((item) => item.botId === botCtxMenu.botId);
            if (!target) return null;
            return (
              <DsContextMenu
                open
                x={botCtxMenu.x}
                y={botCtxMenu.y}
                entries={buildBotContextMenuEntries({
                  target: {
                    botId: target.botId,
                    name: target.name,
                    autonomyLevel: target.autonomyLevel,
                    paused: target.status === "paused",
                  },
                  t,
                  viewOnly,
                  offline: disconnected,
                  estopActive,
                  onOpenChat: () => onSelectBot(target.botId),
                  onCopyId: () => {
                    void navigator.clipboard?.writeText(target.botId);
                  },
                  onSetAutonomy: (level) => {
                    onAutonomyChange?.(target.botId, level);
                  },
                  onOpenSettings: () => {
                    if (onOpenBotSettings) onOpenBotSettings(target.botId);
                    else onSelectBot(target.botId);
                  },
                  onTogglePause: () => {
                    if (target.status === "paused") {
                      onToggleBotState?.(target.botId, "active");
                    } else if (onRequestPauseBot) {
                      onRequestPauseBot(target.botId);
                    } else {
                      onToggleBotState?.(target.botId, "paused");
                    }
                  },
                  onDelete: () => {
                    onRequestArchiveBot?.(target.botId);
                  },
                })}
                onClose={() => setBotCtxMenu(null)}
              />
            );
          })()
        : null}
    </section>
  );
}

export function BotsOverviewFooter({
  boardSnapshot,
  libraryCount,
  onOpenBoard,
  onScrollToLibrary,
  children,
}: BotsOverviewFooterProps) {
  return (
    <section
      data-testid="bots-overview-summary"
      aria-label="한눈에"
      className="flex flex-col gap-[var(--s4u)] border-t border-line pt-[var(--s4u)]"
    >
      <div className="flex flex-col gap-[var(--s1_5u)]">
        <h2 className={SECTION_HEADING_CLASS}>한눈에</h2>
        <div className="flex flex-col divide-y divide-line">
          {boardSnapshot ? (
            <button
              type="button"
              data-testid="bots-overview-board-row"
              onClick={onOpenBoard}
              className={ROW_BASE_CLASS}
            >
              <ClipboardList
                aria-hidden="true"
                className="size-[var(--sz-icon-lg)] shrink-0 text-fg3"
              />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-[length:var(--t-body)] font-medium text-fg">
                  봇 작업판
                </span>
                <span className="block truncate text-[length:var(--t-ui)] text-fg3">
                  하는 중 {boardSnapshot.workingCount} · 확인 필요 {boardSnapshot.needsYouCount}
                </span>
              </span>
              <ChevronRight aria-hidden="true" className="size-4 shrink-0 text-fg3" />
            </button>
          ) : null}
          {libraryCount > 0 && onScrollToLibrary ? (
            <button
              type="button"
              data-testid="bots-overview-library-row"
              onClick={onScrollToLibrary}
              className={ROW_BASE_CLASS}
            >
              <FolderOpen
                aria-hidden="true"
                className="size-[var(--sz-icon-lg)] shrink-0 text-fg3"
              />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-[length:var(--t-body)] font-medium text-fg">
                  봇이 만든 자료
                </span>
                <span className="block truncate text-[length:var(--t-ui)] text-fg3">
                  {libraryCount}개
                </span>
              </span>
              <ChevronRight aria-hidden="true" className="size-4 shrink-0 text-fg3" />
            </button>
          ) : null}
        </div>
      </div>
      {children}
    </section>
  );
}

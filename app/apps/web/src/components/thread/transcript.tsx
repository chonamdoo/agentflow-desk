import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowUp, Loader2 } from "lucide-react";
import {
  type MutableRefObject,
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { Button } from "@/components/ui/button";
import { ScrollToEndPill } from "@/components/ui/scroll-to-end-pill";
import { TurnJumpRail } from "@/components/ui/turn-jump-rail";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { readPmConversationScroll, writePmConversationScroll } from "@/lib/pm-work-tasks";
import type { EarlierTurns } from "@/lib/queries";
import { jumpToEnd, observeScrollEnd } from "@/lib/scroll-to-end";
import type { TranscriptState } from "@/lib/transcript/reducer";
import { buildTimeline, rowIndexOfItem, type TimelineRow } from "@/lib/transcript/timeline";
import {
  buildTurnRailLabels,
  extractSessionTurnItems,
  resolveActiveTurnIdFromRowIndex,
  type TurnRailItem,
} from "@/lib/transcript/turn-rail";
import { cn } from "@/lib/utils";
import { useSessionHtmlArtifacts } from "./session-html-artifacts";
import { TimelineRowView } from "./timeline-row";
import { isInternalOrchestrationTool } from "./working-card";

const gapAfter = (row: TimelineRow, next: TimelineRow | undefined): number => {
  if (!next) return 0;
  const slim = (r: TimelineRow) => r.type === "work" || r.type === "hook";
  if (slim(row) && slim(next)) return 4;
  // An assistant message's Copy action hangs 20px below it; the next row would cover it.
  if (row.type === "user" || next.type === "user" || row.type === "assistant") return 24;
  if (next.type === "turn-end" || row.type === "turn-end") return 18;
  return 14;
};

/** How long a row opened from search stays highlighted. */
const FOCUS_HIGHLIGHT_MS = 2400;

/** Scrolled this close to the top, the page of earlier turns loads. */
const LOAD_EARLIER_PX = 160;

function scrollElementToBottom(el: HTMLDivElement, behavior: ScrollBehavior = "auto") {
  if (typeof el.scrollTo === "function") {
    el.scrollTo({ top: el.scrollHeight, behavior });
  } else {
    el.scrollTop = el.scrollHeight;
  }
}

/**
 * Virtualised transcript (§13). Sticks to the bottom while the user is there; scrolling up
 * releases it and shows a "jump to latest" button. With `focusItemId` (a search hit) it opens
 * at that item instead: centred, its work group expanded, briefly highlighted. With `earlier`
 * (a long session opens at its latest turns), scrolling to the top loads the turns before them,
 * keeping what is on screen in place.
 */
export function Transcript({
  transcript,
  threadId,
  sessionId,
  focusItemId,
  footer,
  inlineNotice,
  earlier,
  showTimestamps = false,
  scrollToBottomSignal,
  hideScrollToEnd = false,
  onAwayFromEndChange,
  onHasNewResponseChange,
  scrollToEndRef,
  dockedQuestionRequestId,
  closedQuestionRequestIds,
  hiddenDecisionBlockIds,
  hiddenDecisionBlocksByMessage,
  hideTurnRail = false,
  preserveScroll = false,
  className,
  contentClassName,
}: {
  transcript: TranscriptState;
  threadId: string;
  sessionId: string;
  focusItemId?: string;
  footer?: ReactNode;
  inlineNotice?: { readonly afterItemId: string | null; readonly node: ReactNode };
  /** The root turns before the loaded ones, loaded on demand. */
  earlier?: EarlierTurns;
  showTimestamps?: boolean;
  scrollToBottomSignal?: number;
  hideScrollToEnd?: boolean;
  onAwayFromEndChange?: (away: boolean) => void;
  onHasNewResponseChange?: (hasNew: boolean) => void;
  scrollToEndRef?: MutableRefObject<(() => void) | null>;
  dockedQuestionRequestId?: string | null;
  closedQuestionRequestIds?: ReadonlySet<string>;
  hiddenDecisionBlockIds?: ReadonlySet<string>;
  hiddenDecisionBlocksByMessage?: ReadonlyMap<string, ReadonlySet<string>>;
  hideTurnRail?: boolean;
  preserveScroll?: boolean;
  className?: string;
  contentClassName?: string;
}) {
  const { t } = useI18n();
  const completionChecksAvailable = isCapabilityAvailable(
    useCapabilities(),
    "sessions.completion_checks",
  );
  const htmlArtifactsByItem = useSessionHtmlArtifacts(sessionId, threadId);
  const htmlArtifactItemIds = useMemo(
    () => (htmlArtifactsByItem.size > 0 ? new Set(htmlArtifactsByItem.keys()) : undefined),
    [htmlArtifactsByItem],
  );
  const rows = useMemo(
    () =>
      buildTimeline(transcript, threadId, htmlArtifactItemIds).filter(
        (row) =>
          row.type !== "hook" &&
          !(row.key.startsWith("cc:") && !completionChecksAvailable) &&
          !(
            row.type === "work" &&
            row.entries.every((e) => e.kind === "hook_run" || isInternalOrchestrationTool(e))
          ),
      ),
    [transcript, threadId, completionChecksAvailable, htmlArtifactItemIds],
  );
  const currentAssistantKey = useMemo(() => {
    const last = rows.findLastIndex((row) => row.type === "assistant");
    if (last < 0) return null;
    const settled = rows
      .slice(last + 1)
      .every((row) => row.type !== "user" && row.type !== "working");
    return settled ? (rows[last]?.key ?? null) : null;
  }, [rows]);
  const noticeRowKey = inlineNotice?.afterItemId
    ? rows[rowIndexOfItem(rows, inlineNotice.afterItemId)]?.key
    : undefined;
  const scrollRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const [scrollEl, setScrollEl] = useState<HTMLDivElement | null>(null);
  const [contentEl, setContentEl] = useState<HTMLDivElement | null>(null);
  const [awayFromEnd, setAwayFromEnd] = useState(false);
  const [hasNewResponse, setHasNewResponse] = useState(false);
  const [activeTurnId, setActiveTurnId] = useState<string | null>(null);
  const [jumpTurnId, setJumpTurnId] = useState<string | null>(null);
  const [railHighlightKey, setRailHighlightKey] = useState<string | null>(null);
  const [railAnnouncement, setRailAnnouncement] = useState("");
  const onAwayFromEndChangeRef = useRef(onAwayFromEndChange);
  onAwayFromEndChangeRef.current = onAwayFromEndChange;
  const onHasNewResponseChangeRef = useRef(onHasNewResponseChange);
  onHasNewResponseChangeRef.current = onHasNewResponseChange;
  const stick = useRef(true);
  const hasNewResponseRef = useRef(false);
  const lastSeenThreadRef = useRef<string | null>(null);
  const lastSeenTailKeyRef = useRef<string | null>(null);
  const suppressAutoloadRef = useRef(false);
  const railRafRef = useRef<number | null>(null);
  const railAlignRafRef = useRef<number | null>(null);
  const pendingRailAlignRef = useRef<{ readonly rowKey: string; readonly anchorId: string } | null>(
    null,
  );
  const railHighlightTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const jumpTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const searchRealignTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const railLabels = useMemo(() => buildTurnRailLabels(t), [t]);
  const railItems = useMemo(
    () =>
      hideTurnRail
        ? []
        : extractSessionTurnItems({
            rows,
            transcript,
            sessionId,
            threadId,
            labels: railLabels,
          }),
    [hideTurnRail, railLabels, rows, sessionId, threadId, transcript],
  );
  const railItemsRef = useRef(railItems);
  railItemsRef.current = railItems;
  // The row opened from search while it is highlighted, and the item it was opened for.
  const [focus, setFocus] = useState<{ key: string } | null>(null);
  const focusedItem = useRef<string | null>(null);
  const lastClientHeightRef = useRef(0);
  const rowsRef = useRef(rows);
  rowsRef.current = rows;
  const focusItemIdRef = useRef(focusItemId);
  focusItemIdRef.current = focusItemId;
  // Once a transcript has had earlier turns, the slot above the rows stays (its label changes),
  // so the rows don't move when the last page arrives.
  const threadKey = `${sessionId}:${threadId}`;
  const paged = useRef<string | null>(null);
  if (earlier?.hasMore) paged.current = threadKey;

  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: (i) => {
      const type = rows[i]?.type;
      if (type === "work" || type === "hook") return 30;
      if (type === "turn-end") return 24;
      if (type === "working") return 110;
      return 120;
    },
    getItemKey: (i) => rows[i]?.key ?? i,
    // Earlier turns go in above the rows on screen: keep those rows where they are (by key).
    anchorTo: "end",
    overscan: 8,
  });

  const cancelPendingRailAlign = useCallback(() => {
    pendingRailAlignRef.current = null;
    if (railAlignRafRef.current !== null) {
      cancelAnimationFrame(railAlignRafRef.current);
      railAlignRafRef.current = null;
    }
  }, []);

  const syncActiveTurn = useCallback(() => {
    const scroller = scrollRef.current;
    const currentItems = railItemsRef.current;
    if (!scroller || currentItems.length === 0) return;
    if (stick.current) {
      const lastId = currentItems.at(-1)?.id ?? null;
      setActiveTurnId((prev) => (prev === lastId ? prev : lastId));
      return;
    }
    const list = listRef.current;
    const contentOffset =
      list && scroller
        ? list.getBoundingClientRect().top -
          scroller.getBoundingClientRect().top +
          scroller.scrollTop
        : 0;
    const virtualItems = virtualizer.getVirtualItems();
    const readingLine = scroller.scrollTop + scroller.clientHeight / 3;
    const listLine = readingLine - contentOffset;
    let foundRowIndex = -1;
    for (const v of virtualItems) {
      if (v.end < listLine - 0.5) continue;
      if (v.start <= listLine + 0.5) {
        foundRowIndex = v.index;
        break;
      }
      if (foundRowIndex === -1) foundRowIndex = v.index;
      break;
    }
    if (foundRowIndex < 0) foundRowIndex = virtualItems[0]?.index ?? 0;
    const nextId = resolveActiveTurnIdFromRowIndex(currentItems, foundRowIndex, false);
    setActiveTurnId((prev) => (prev === nextId ? prev : nextId));
  }, [virtualizer]);

  const scheduleActiveTurnSync = useCallback(() => {
    if (railRafRef.current !== null) return;
    railRafRef.current = requestAnimationFrame(() => {
      railRafRef.current = null;
      syncActiveTurn();
    });
  }, [syncActiveTurn]);

  const attachContent = useCallback((node: HTMLDivElement | null) => {
    contentRef.current = node;
    setContentEl(node);
  }, []);

  const attachScroller = useCallback(
    (scroller: HTMLDivElement) => {
      scrollRef.current = scroller;
      lastClientHeightRef.current = scroller.clientHeight;
      setScrollEl(scroller);
      const content = contentRef.current;
      const stopObserving = content
        ? observeScrollEnd({
            scroller,
            content,
            distanceToEnd: () => scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight,
            isFollowing: () => stick.current,
            hasNewResponse: () => hasNewResponseRef.current,
            onChange: (next) => {
              setAwayFromEnd(next);
              onAwayFromEndChangeRef.current?.(next);
            },
          })
        : undefined;
      const onManualInteract = () => {
        suppressAutoloadRef.current = false;
        cancelPendingRailAlign();
      };
      scroller.addEventListener("wheel", onManualInteract, { passive: true });
      scroller.addEventListener("touchstart", onManualInteract, { passive: true });
      scroller.addEventListener("pointerdown", onManualInteract, { passive: true });
      return () => {
        if (preserveScroll) {
          writePmConversationScroll(sessionId, threadId, {
            scrollTop: scroller.scrollTop,
            atEnd: stick.current,
          });
        }
        stopObserving?.();
        scroller.removeEventListener("wheel", onManualInteract);
        scroller.removeEventListener("touchstart", onManualInteract);
        scroller.removeEventListener("pointerdown", onManualInteract);
        cancelPendingRailAlign();
        if (railRafRef.current !== null) {
          cancelAnimationFrame(railRafRef.current);
          railRafRef.current = null;
        }
        if (railHighlightTimerRef.current !== null) {
          clearTimeout(railHighlightTimerRef.current);
          railHighlightTimerRef.current = null;
        }
        if (jumpTimerRef.current !== null) {
          clearTimeout(jumpTimerRef.current);
          jumpTimerRef.current = null;
        }
        onAwayFromEndChangeRef.current?.(false);
        scrollRef.current = null;
        setScrollEl(null);
      };
    },
    [cancelPendingRailAlign, preserveScroll, sessionId, threadId],
  );

  useLayoutEffect(() => {
    void threadId;
    const targetId = focusItemIdRef.current;
    if (targetId && rowIndexOfItem(rowsRef.current, targetId) !== -1) return;
    if (preserveScroll) {
      const saved = readPmConversationScroll(sessionId, threadId);
      if (saved && !saved.atEnd) {
        stick.current = false;
        const restore = () => {
          if (stick.current) return;
          const el = scrollRef.current;
          if (el) el.scrollTop = saved.scrollTop;
        };
        restore();
        const frame = requestAnimationFrame(restore);
        const timer = setTimeout(restore, 120);
        return () => {
          cancelAnimationFrame(frame);
          clearTimeout(timer);
        };
      }
    }
    stick.current = true;
    const snap = () => {
      if (!stick.current) return;
      const el = scrollRef.current;
      if (el) scrollElementToBottom(el);
    };
    requestAnimationFrame(snap);
    const t = setTimeout(snap, 120);
    return () => clearTimeout(t);
  }, [preserveScroll, sessionId, threadId]);

  // Open at the search hit once its row exists: stop following the end, then centre it.
  useLayoutEffect(() => {
    if (!focusItemId || focusedItem.current === focusItemId) return;
    const index = rowIndexOfItem(rows, focusItemId);
    const row = rows[index];
    if (!row) return;
    focusedItem.current = focusItemId;
    stick.current = false;
    setFocus({ key: row.key });
  }, [focusItemId, rows]);

  useEffect(() => {
    if (!focus) return;
    // By key: earlier turns loaded meanwhile move the row down.
    const centre = () => {
      const index = rowsRef.current.findIndex((r) => r.key === focus.key);
      if (index !== -1) virtualizer.scrollToIndex(index, { align: "center" });
    };
    centre();
    // Rows measure (and the work group opens) after the first scroll: centre again.
    searchRealignTimerRef.current = setTimeout(() => {
      searchRealignTimerRef.current = null;
      centre();
    }, 150);
    const done = setTimeout(() => setFocus(null), FOCUS_HIGHLIGHT_MS);
    return () => {
      if (searchRealignTimerRef.current !== null) {
        clearTimeout(searchRealignTimerRef.current);
        searchRealignTimerRef.current = null;
      }
      clearTimeout(done);
    };
  }, [focus, virtualizer]);

  const loadEarlier = () => {
    if (!earlier?.hasMore || earlier.loading) return;
    stick.current = false;
    earlier.load();
  };

  const updateHasNewResponse = useCallback((next: boolean) => {
    hasNewResponseRef.current = next;
    setHasNewResponse((prev) => {
      if (prev === next) return prev;
      onHasNewResponseChangeRef.current?.(next);
      return next;
    });
  }, []);

  const total = virtualizer.getTotalSize();
  useEffect(() => {
    const tailKey = rows.at(-1)?.key ?? null;
    if (lastSeenThreadRef.current !== threadKey) {
      lastSeenThreadRef.current = threadKey;
      lastSeenTailKeyRef.current = tailKey;
      updateHasNewResponse(false);
    } else {
      const prevTailKey = lastSeenTailKeyRef.current;
      const tailChanged = tailKey !== null && prevTailKey !== null && tailKey !== prevTailKey;
      if (tailKey !== null) {
        lastSeenTailKeyRef.current = tailKey;
      }
      if (tailChanged && !stick.current) {
        updateHasNewResponse(true);
        const el = scrollRef.current;
        if (el) el.dispatchEvent(new Event("scroll"));
      }
    }
    if (stick.current && total > 0) {
      const el = scrollRef.current;
      if (el) scrollElementToBottom(el);
    }
  }, [rows, threadKey, total, updateHasNewResponse]);

  useEffect(() => {
    if (!scrollToBottomSignal) return;
    cancelPendingRailAlign();
    stick.current = true;
    updateHasNewResponse(false);
    setFocus(null);
    setRailHighlightKey(null);
    if (railHighlightTimerRef.current !== null) {
      clearTimeout(railHighlightTimerRef.current);
      railHighlightTimerRef.current = null;
    }
    const snap = () => {
      const el = scrollRef.current;
      if (el) scrollElementToBottom(el);
    };
    snap();
    const frame = requestAnimationFrame(snap);
    return () => cancelAnimationFrame(frame);
  }, [cancelPendingRailAlign, scrollToBottomSignal, updateHasNewResponse]);

  const handleJumpToEnd = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    if (searchRealignTimerRef.current !== null) {
      clearTimeout(searchRealignTimerRef.current);
      searchRealignTimerRef.current = null;
    }
    cancelPendingRailAlign();
    stick.current = true;
    updateHasNewResponse(false);
    suppressAutoloadRef.current = false;
    setJumpTurnId(null);
    setRailHighlightKey(null);
    if (railHighlightTimerRef.current !== null) {
      clearTimeout(railHighlightTimerRef.current);
      railHighlightTimerRef.current = null;
    }
    jumpToEnd(el, (behavior) => scrollElementToBottom(el, behavior));
    scheduleActiveTurnSync();
  }, [cancelPendingRailAlign, scheduleActiveTurnSync, updateHasNewResponse]);
  const scrollToMessage = useCallback(
    (item: TurnRailItem) => {
      const indexByKey = rowsRef.current.findIndex((r) => r.key === item.rowKey);
      const index = indexByKey >= 0 ? indexByKey : rowIndexOfItem(rowsRef.current, item.anchorId);
      const row = rowsRef.current[index];
      if (!row) {
        setRailAnnouncement(t("turnRail.changed"));
        return;
      }
      if (searchRealignTimerRef.current !== null) {
        clearTimeout(searchRealignTimerRef.current);
        searchRealignTimerRef.current = null;
      }
      cancelPendingRailAlign();
      stick.current = false;
      suppressAutoloadRef.current = true;
      setRailAnnouncement("");
      setJumpTurnId(item.id);
      setActiveTurnId(item.id);
      setRailHighlightKey(row.key);
      virtualizer.scrollToIndex(index, { align: "center" });
      pendingRailAlignRef.current = { rowKey: row.key, anchorId: item.anchorId };
      railAlignRafRef.current = requestAnimationFrame(() => {
        railAlignRafRef.current = null;
        const pending = pendingRailAlignRef.current;
        pendingRailAlignRef.current = null;
        if (!pending) return;
        const currentIdx = rowsRef.current.findIndex((r) => r.key === pending.rowKey);
        const targetIdx =
          currentIdx >= 0 ? currentIdx : rowIndexOfItem(rowsRef.current, pending.anchorId);
        if (targetIdx >= 0) {
          virtualizer.scrollToIndex(targetIdx, { align: "center" });
        }
      });
      if (railHighlightTimerRef.current !== null) clearTimeout(railHighlightTimerRef.current);
      railHighlightTimerRef.current = setTimeout(() => {
        railHighlightTimerRef.current = null;
        setRailHighlightKey(null);
      }, FOCUS_HIGHLIGHT_MS);
      if (jumpTimerRef.current !== null) clearTimeout(jumpTimerRef.current);
      jumpTimerRef.current = setTimeout(() => {
        jumpTimerRef.current = null;
        setJumpTurnId(null);
      }, 240);
    },
    [cancelPendingRailAlign, t, virtualizer],
  );
  if (scrollToEndRef) {
    scrollToEndRef.current = handleJumpToEnd;
  }

  return (
    <div className={cn("relative flex min-h-0 flex-1 flex-col", className)}>
      {!hideTurnRail && (
        <TurnJumpRail
          conversationKey={threadKey}
          items={railItems}
          activeId={activeTurnId}
          jumpId={jumpTurnId}
          hasMoreBefore={Boolean(earlier?.hasMore)}
          loadingEarlier={Boolean(earlier?.loading)}
          scrollElement={scrollEl}
          contentElement={contentEl}
          onJump={scrollToMessage}
          announcement={railAnnouncement}
        />
      )}
      <div
        ref={attachScroller}
        data-testid="transcript-scroll"
        className="min-h-0 flex-1 overflow-y-auto scroll-thin [scrollbar-gutter:stable]"
        onScroll={(e) => {
          const el = e.currentTarget;
          const prevClientHeight = lastClientHeightRef.current;
          lastClientHeightRef.current = el.clientHeight;
          const shrank = prevClientHeight > 0 && el.clientHeight < prevClientHeight;
          if (!shrank || !stick.current) {
            stick.current = el.scrollHeight - el.scrollTop - el.clientHeight <= 48;
          }
          if (stick.current) {
            suppressAutoloadRef.current = false;
            updateHasNewResponse(false);
          }
          if (preserveScroll) {
            writePmConversationScroll(sessionId, threadId, {
              scrollTop: el.scrollTop,
              atEnd: stick.current,
            });
          }
          scheduleActiveTurnSync();
          if (
            el.scrollTop < LOAD_EARLIER_PX &&
            !focus &&
            !suppressAutoloadRef.current &&
            earlier?.status !== "error"
          ) {
            loadEarlier();
          }
        }}
      >
        {/* Safety net: long words wrap, and nothing that still overflows can scroll sideways. */}
        <div
          ref={attachContent}
          className={cn(
            "mx-auto flex w-full max-w-[680px] flex-col gap-5 overflow-x-clip px-6 pt-4 pb-6 wrap-break-word max-md:gap-4 max-md:px-4 max-md:pt-3 max-md:pb-4",
            contentClassName,
          )}
        >
          {earlier && paged.current === threadKey && (
            <div
              data-testid="transcript-earlier-bar"
              data-earlier-state={earlier.status}
              className="flex min-h-11 flex-col items-center justify-center gap-1"
            >
              {earlier.status === "error" ? (
                <div
                  role="alert"
                  data-testid="transcript-earlier-error"
                  className="flex flex-wrap items-center justify-center gap-2 text-2xs text-[var(--failed)]"
                >
                  <span>{earlier.error}</span>
                  <Button
                    size="xs"
                    variant="outline"
                    onClick={loadEarlier}
                    data-testid="transcript-earlier"
                  >
                    <ArrowUp />
                    {t("inbox.tryAgain")}
                  </Button>
                </div>
              ) : earlier.hasMore ? (
                <Button
                  size="xs"
                  variant="ghost"
                  className="text-muted-foreground"
                  disabled={earlier.loading}
                  aria-busy={earlier.loading || undefined}
                  onClick={loadEarlier}
                  data-testid="transcript-earlier"
                >
                  {earlier.loading ? <Loader2 className="animate-spin" /> : <ArrowUp />}
                  {earlier.loading
                    ? t("transcript.loadingEarlier")
                    : earlier.count > 0
                      ? earlier.count === 1
                        ? t("transcript.earlierTurnOne")
                        : t("transcript.earlierTurnMany", { count: earlier.count })
                      : t("transcript.loadEarlier")}
                </Button>
              ) : (
                <span
                  data-testid="transcript-earlier-end"
                  className="pt-1 text-3xs text-muted-foreground"
                >
                  {t("transcript.sessionStart")}
                </span>
              )}
            </div>
          )}
          <div ref={listRef} style={{ height: total, position: "relative" }}>
            {virtualizer.getVirtualItems().map((v) => {
              const row = rows[v.index];
              if (!row) return null;
              const searchFocused = focus?.key === row.key;
              const focused = searchFocused || railHighlightKey === row.key;
              return (
                <div
                  key={v.key}
                  data-index={v.index}
                  ref={virtualizer.measureElement}
                  className="absolute inset-x-0 top-0"
                  style={{
                    transform: `translateY(${v.start}px)`,
                    paddingBottom: gapAfter(row, rows[v.index + 1]),
                  }}
                >
                  <div
                    data-focused={focused || undefined}
                    className={cn(
                      "rounded-[var(--r-lg)] transition-[background-color,box-shadow] duration-700",
                      focused && "bg-[var(--sel)]",
                    )}
                  >
                    <TimelineRowView
                      row={row}
                      sessionId={sessionId}
                      focusItemId={searchFocused ? focusItemId : undefined}
                      showTimestamps={showTimestamps}
                      transcript={transcript}
                      threadId={threadId}
                      currentAssistant={row.key === currentAssistantKey}
                      dockedQuestionRequestId={dockedQuestionRequestId}
                      closedQuestionRequestIds={closedQuestionRequestIds}
                      hiddenDecisionBlockIds={hiddenDecisionBlockIds}
                      hiddenDecisionBlocksByMessage={hiddenDecisionBlocksByMessage}
                      htmlArtifacts={
                        row.type === "assistant" ? htmlArtifactsByItem.get(row.item.id) : undefined
                      }
                    />
                  </div>
                  {row.key === noticeRowKey && (
                    <div className="pt-[var(--s6u)]">{inlineNotice?.node}</div>
                  )}
                </div>
              );
            })}
          </div>
          {inlineNotice && noticeRowKey === undefined && (
            <div className="pt-[var(--s6u)]">{inlineNotice.node}</div>
          )}
          {footer}
        </div>
      </div>
      {!onAwayFromEndChange && (
        <ScrollToEndPill
          visible={awayFromEnd && !hideScrollToEnd}
          hasNewResponse={hasNewResponse}
          testId="transcript-latest-btn"
          className="bottom-2"
          onSelect={handleJumpToEnd}
        />
      )}
    </div>
  );
}

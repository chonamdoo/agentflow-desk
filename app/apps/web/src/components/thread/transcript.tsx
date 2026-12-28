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
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import type { EarlierTurns } from "@/lib/queries";
import { jumpToEnd, observeScrollEnd } from "@/lib/scroll-to-end";
import type { TranscriptState } from "@/lib/transcript/reducer";
import { buildTimeline, rowIndexOfItem, type TimelineRow } from "@/lib/transcript/timeline";
import { cn } from "@/lib/utils";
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
  scrollToEndRef,
  dockedQuestionRequestId,
  closedQuestionRequestIds,
  hiddenDecisionBlockIds,
  hiddenDecisionBlocksByMessage,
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
  scrollToEndRef?: MutableRefObject<(() => void) | null>;
  dockedQuestionRequestId?: string | null;
  closedQuestionRequestIds?: ReadonlySet<string>;
  hiddenDecisionBlockIds?: ReadonlySet<string>;
  hiddenDecisionBlocksByMessage?: ReadonlyMap<string, ReadonlySet<string>>;
  className?: string;
  contentClassName?: string;
}) {
  const { t } = useI18n();
  const completionChecksAvailable = isCapabilityAvailable(
    useCapabilities(),
    "sessions.completion_checks",
  );
  const rows = useMemo(
    () =>
      buildTimeline(transcript, threadId).filter(
        (row) =>
          row.type !== "hook" &&
          !(row.key.startsWith("cc:") && !completionChecksAvailable) &&
          !(
            row.type === "work" &&
            row.entries.every((e) => e.kind === "hook_run" || isInternalOrchestrationTool(e))
          ),
      ),
    [transcript, threadId, completionChecksAvailable],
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
  const [awayFromEnd, setAwayFromEnd] = useState(false);
  const onAwayFromEndChangeRef = useRef(onAwayFromEndChange);
  onAwayFromEndChangeRef.current = onAwayFromEndChange;
  const stick = useRef(true);
  // The row opened from search while it is highlighted, and the item it was opened for.
  const [focus, setFocus] = useState<{ key: string } | null>(null);
  const focusedItem = useRef<string | null>(null);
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

  const attachScroller = useCallback((scroller: HTMLDivElement) => {
    scrollRef.current = scroller;
    const content = contentRef.current;
    const stopObserving = content
      ? observeScrollEnd({
          scroller,
          content,
          distanceToEnd: () => scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight,
          isFollowing: () => stick.current,
          onChange: (next) => {
            setAwayFromEnd(next);
            onAwayFromEndChangeRef.current?.(next);
          },
        })
      : undefined;
    return () => {
      stopObserving?.();
      onAwayFromEndChangeRef.current?.(false);
      scrollRef.current = null;
    };
  }, []);

  // Jump to the end on first render of a thread, unless it opens at a search hit.
  useLayoutEffect(() => {
    void threadId;
    const targetId = focusItemIdRef.current;
    if (targetId && rowIndexOfItem(rowsRef.current, targetId) !== -1) return;
    stick.current = true;
    const snap = () => {
      const el = scrollRef.current;
      if (el) scrollElementToBottom(el);
    };
    requestAnimationFrame(snap);
    const t = setTimeout(snap, 120);
    return () => clearTimeout(t);
  }, [threadId]);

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
    const again = setTimeout(centre, 150);
    const done = setTimeout(() => setFocus(null), FOCUS_HIGHLIGHT_MS);
    return () => {
      clearTimeout(again);
      clearTimeout(done);
    };
  }, [focus, virtualizer]);

  const loadEarlier = () => {
    if (!earlier?.hasMore || earlier.loading) return;
    stick.current = false;
    earlier.load();
  };

  // Follow new content while pinned.
  const total = virtualizer.getTotalSize();
  useEffect(() => {
    if (stick.current && total > 0) {
      const el = scrollRef.current;
      if (el) scrollElementToBottom(el);
    }
  }, [total]);

  useEffect(() => {
    if (!scrollToBottomSignal) return;
    stick.current = true;
    setFocus(null);
    const snap = () => {
      const el = scrollRef.current;
      if (el) scrollElementToBottom(el);
    };
    snap();
    const frame = requestAnimationFrame(snap);
    return () => cancelAnimationFrame(frame);
  }, [scrollToBottomSignal]);

  const handleJumpToEnd = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    stick.current = true;
    jumpToEnd(el, (behavior) => scrollElementToBottom(el, behavior));
  }, []);
  if (scrollToEndRef) {
    scrollToEndRef.current = handleJumpToEnd;
  }

  return (
    <div className={cn("relative flex min-h-0 flex-1 flex-col", className)}>
      <div
        ref={attachScroller}
        data-testid="transcript-scroll"
        className="min-h-0 flex-1 overflow-y-auto scroll-thin [scrollbar-gutter:stable]"
        onScroll={(e) => {
          const el = e.currentTarget;
          stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
          // Not while a search hit is being centred: it may sit near the top.
          if (el.scrollTop < LOAD_EARLIER_PX && !focus) loadEarlier();
        }}
      >
        {/* Safety net: long words wrap, and nothing that still overflows can scroll sideways. */}
        <div
          ref={contentRef}
          className={cn(
            "mx-auto flex w-full max-w-[680px] flex-col gap-5 overflow-x-clip px-6 pt-4 pb-6 wrap-break-word max-md:gap-4 max-md:px-4 max-md:pt-3 max-md:pb-4",
            contentClassName,
          )}
        >
          {earlier && paged.current === threadKey && (
            <div className="flex h-11 items-start justify-center">
              {earlier.hasMore ? (
                <Button
                  size="xs"
                  variant="ghost"
                  className="text-muted-foreground"
                  disabled={earlier.loading}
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
                <span className="pt-1 text-3xs text-muted-foreground">
                  {t("transcript.sessionStart")}
                </span>
              )}
            </div>
          )}
          <div style={{ height: total, position: "relative" }}>
            {virtualizer.getVirtualItems().map((v) => {
              const row = rows[v.index];
              if (!row) return null;
              const focused = focus?.key === row.key;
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
                      focusItemId={focused ? focusItemId : undefined}
                      showTimestamps={showTimestamps}
                      transcript={transcript}
                      threadId={threadId}
                      currentAssistant={row.key === currentAssistantKey}
                      dockedQuestionRequestId={dockedQuestionRequestId}
                      closedQuestionRequestIds={closedQuestionRequestIds}
                      hiddenDecisionBlockIds={hiddenDecisionBlockIds}
                      hiddenDecisionBlocksByMessage={hiddenDecisionBlocksByMessage}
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
          testId="transcript-latest-btn"
          className="bottom-2"
          onSelect={handleJumpToEnd}
        />
      )}
    </div>
  );
}

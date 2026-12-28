import { Bookmark, ChevronLeft } from "lucide-react";
import {
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  useCallback,
  useId,
  useMemo,
  useRef,
  useState,
} from "react";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import {
  BACK_SLOT_HEIGHT,
  computeRailLayout,
  computeVerticalSlots,
  EARLIER_SLOT_HEIGHT,
  fisheyeOpacity,
  fisheyeWidth,
  pickBucketRepresentativeIndex,
  pointerYToSlot,
  pointInHoverTriangle,
  slotRange,
  TICK_ACTIVE_WIDTH,
  TICK_BASE_WIDTH,
  TICK_MAX_WIDTH,
  type TurnRailItem,
  turnToSlot,
  VERTICAL_SAFE_MARGIN,
} from "@/lib/transcript/turn-rail";
import { bindTurnBookmarksSync, useTurnBookmarksStore } from "@/stores/turn-bookmarks";

const EXIT_GRACE_MS = 150;

function isTouchOnlyDevice(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return false;
  return window.matchMedia("(hover: none) and (pointer: coarse)").matches;
}

function measureViewport({
  host,
  scrollElement,
  contentElement,
  leftInset,
}: {
  host: HTMLElement | null;
  scrollElement: HTMLElement | null;
  contentElement: HTMLElement | null;
  leftInset: number;
}) {
  if (!host) return { width: 0, height: 0, columnLeft: undefined as number | undefined };
  const hostRect = host.getBoundingClientRect();
  const width = scrollElement?.clientWidth || host.clientWidth || hostRect.width;
  const height = scrollElement?.clientHeight || host.clientHeight || hostRect.height;
  let columnLeft: number | undefined;
  if (contentElement) {
    const colRect = contentElement.getBoundingClientRect();
    if (colRect.width > 0) {
      columnLeft = Math.max(0, colRect.left - hostRect.left);
    }
  }
  if (leftInset < 0) return { width, height, columnLeft };
  return { width, height, columnLeft };
}

export function TurnJumpRail({
  items,
  activeId,
  jumpId,
  hasMoreBefore = false,
  loadingEarlier = false,
  scrollElement,
  contentElement,
  leftInset = 0,
  onJump,
  announcement: externalAnnouncement,
  className,
}: {
  readonly items: readonly TurnRailItem[];
  readonly activeId: string | null;
  readonly jumpId: string | null;
  readonly hasMoreBefore?: boolean;
  readonly loadingEarlier?: boolean;
  readonly scrollElement: HTMLElement | null;
  readonly contentElement: HTMLElement | null;
  readonly leftInset?: number;
  readonly onJump: (item: TurnRailItem) => void;
  readonly announcement?: string;
  readonly className?: string;
}) {
  const { t } = useI18n();
  const helpId = useId();
  const hostRef = useRef<HTMLDivElement | null>(null);
  const sliderRef = useRef<HTMLDivElement | null>(null);
  const cardRef = useRef<HTMLFieldSetElement | null>(null);
  const openerFocusRef = useRef<HTMLElement | null>(null);
  const exitTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const rafRef = useRef<number | null>(null);
  const lastPointerRef = useRef<{ x: number; y: number } | null>(null);
  const pressedTargetRef = useRef<{
    id: string;
    isBucket: boolean;
    start: number;
    end: number;
  } | null>(null);
  const waitPointerMoveRef = useRef(false);
  const keyboardNavRef = useRef(false);
  const suppressedUntilInputRef = useRef(false);

  const [metrics, setMetrics] = useState<{ width: number; height: number; columnLeft?: number }>({
    width: 0,
    height: 0,
    columnLeft: undefined,
  });
  const [rangeStack, setRangeStack] = useState<readonly (readonly [number, number])[]>([]);
  const [exploreState, setExploreState] = useState<{
    readonly slotIndex: number;
    readonly itemId: string;
    readonly open: boolean;
  } | null>(null);
  const [localAnnouncement, setLocalAnnouncement] = useState("");

  const bookmarkKeys = useTurnBookmarksStore((s) => s.keys);
  const bookmarkProfileId = useTurnBookmarksStore((s) => s.profileId);
  const bookmarkLocked = useTurnBookmarksStore((s) => s.locked);
  const toggleBookmark = useTurnBookmarksStore((s) => s.toggle);

  const isBookmarked = useCallback(
    (item: TurnRailItem | undefined): boolean => {
      if (!item?.bookmarkRef || !bookmarkProfileId || bookmarkLocked) return false;
      const scope = item.bookmarkRef.scope;
      const target = item.bookmarkRef.target;
      const key = JSON.stringify([
        bookmarkProfileId,
        ...(scope.kind === "session"
          ? ["session", scope.sessionId, scope.threadId]
          : ["bot", scope.botId, scope.conversationId]),
        ...(target.kind === "turn" ? ["turn", target.turnId] : ["message", target.messageId]),
      ]);
      return Boolean(bookmarkKeys[key]);
    },
    [bookmarkKeys, bookmarkLocked, bookmarkProfileId],
  );

  const clearExitTimer = useCallback(() => {
    if (exitTimerRef.current !== null) {
      clearTimeout(exitTimerRef.current);
      exitTimerRef.current = null;
    }
  }, []);

  const closePreviewImmediately = useCallback(
    (restoreFocus = false) => {
      clearExitTimer();
      pressedTargetRef.current = null;
      keyboardNavRef.current = false;
      setExploreState(null);
      if (restoreFocus && openerFocusRef.current) {
        const target = openerFocusRef.current;
        openerFocusRef.current = null;
        if (target.isConnected) target.focus({ preventScroll: true });
      }
    },
    [clearExitTimer],
  );

  const scheduleMeasure = useCallback(() => {
    if (rafRef.current !== null) return;
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      const next = measureViewport({
        host: hostRef.current,
        scrollElement,
        contentElement,
        leftInset,
      });
      setMetrics((prev) =>
        prev.width === next.width &&
        prev.height === next.height &&
        prev.columnLeft === next.columnLeft
          ? prev
          : next,
      );
    });
  }, [contentElement, leftInset, scrollElement]);

  const attachHost = useCallback(
    (node: HTMLDivElement | null) => {
      hostRef.current = node;
      if (!node) return;
      const unbindSync = bindTurnBookmarksSync();
      const readNow = () => {
        const next = measureViewport({
          host: node,
          scrollElement,
          contentElement,
          leftInset,
        });
        setMetrics((prev) =>
          prev.width === next.width &&
          prev.height === next.height &&
          prev.columnLeft === next.columnLeft
            ? prev
            : next,
        );
      };
      readNow();
      const observer =
        typeof ResizeObserver === "function" ? new ResizeObserver(() => scheduleMeasure()) : null;
      observer?.observe(node);
      if (scrollElement) observer?.observe(scrollElement);
      if (contentElement) observer?.observe(contentElement);
      const onPointerDownOutside = (event: PointerEvent) => {
        const target = event.target as Node | null;
        if (!target) return;
        if (hostRef.current?.contains(target)) return;
        if (cardRef.current?.contains(target)) return;
        closePreviewImmediately(false);
      };
      document.addEventListener("pointerdown", onPointerDownOutside);
      window.addEventListener("resize", scheduleMeasure);
      return () => {
        unbindSync();
        observer?.disconnect();
        document.removeEventListener("pointerdown", onPointerDownOutside);
        window.removeEventListener("resize", scheduleMeasure);
        clearExitTimer();
        if (rafRef.current !== null) {
          cancelAnimationFrame(rafRef.current);
          rafRef.current = null;
        }
        hostRef.current = null;
      };
    },
    [
      clearExitTimer,
      closePreviewImmediately,
      contentElement,
      leftInset,
      scheduleMeasure,
      scrollElement,
    ],
  );

  const scheduleExitClose = useCallback(() => {
    clearExitTimer();
    if (cardRef.current?.contains(document.activeElement)) return;
    exitTimerRef.current = setTimeout(() => {
      exitTimerRef.current = null;
      if (cardRef.current?.contains(document.activeElement)) return;
      setExploreState(null);
      pressedTargetRef.current = null;
    }, EXIT_GRACE_MS);
  }, [clearExitTimer]);

  const currentRange = useMemo<[number, number]>(() => {
    const top = rangeStack.at(-1);
    if (!top) return [0, items.length];
    const start = Math.max(0, Math.min(items.length, top[0]));
    const end = Math.max(start, Math.min(items.length, top[1]));
    if (end - start <= 0) return [0, items.length];
    return [start, end];
  }, [items.length, rangeStack]);

  const visibleItems = useMemo(
    () => items.slice(currentRange[0], currentRange[1]),
    [currentRange, items],
  );
  const activeGlobalIndex = useMemo(() => {
    const targetId = jumpId ?? activeId;
    if (!targetId) return items.length > 0 ? items.length - 1 : -1;
    const found = items.findIndex((item) => item.id === targetId);
    return found >= 0 ? found : items.length - 1;
  }, [activeId, items, jumpId]);

  const touchOnly = isTouchOnlyDevice();
  const geometry = useMemo(
    () =>
      computeRailLayout({
        width: metrics.width,
        height: metrics.height,
        leftInset,
        columnLeft: metrics.columnLeft,
      }),
    [leftInset, metrics.columnLeft, metrics.height, metrics.width],
  );
  const hasDrilldown = rangeStack.length > 0;
  const topReserve = hasDrilldown ? BACK_SLOT_HEIGHT : hasMoreBefore ? EARLIER_SLOT_HEIGHT : 0;
  const vertical = useMemo(
    () => computeVerticalSlots(visibleItems.length, metrics.height, topReserve),
    [metrics.height, topReserve, visibleItems.length],
  );

  const slots = useMemo(() => {
    if (!vertical.visible || vertical.slotCount <= 0) return [];
    const list = [];
    for (let i = 0; i < vertical.slotCount; i++) {
      const [localStart, localEnd] = slotRange(i, vertical.slotCount, visibleItems.length);
      const globalStart = currentRange[0] + localStart;
      const globalEnd = currentRange[0] + localEnd;
      const isBucket = globalEnd - globalStart > 1;
      let hasBookmarked = false;
      let hasStreaming = false;
      for (let g = globalStart; g < globalEnd; g++) {
        const entry = items[g];
        if (isBookmarked(entry)) hasBookmarked = true;
        if (entry?.streaming) hasStreaming = true;
      }
      const repGlobalIndex = pickBucketRepresentativeIndex(
        globalStart,
        globalEnd,
        activeGlobalIndex,
        (idx) => isBookmarked(items[idx]),
      );
      const rep = items[repGlobalIndex] ?? visibleItems[localStart];
      const containsActive = activeGlobalIndex >= globalStart && activeGlobalIndex < globalEnd;
      list.push({
        slotIndex: i,
        globalStart,
        globalEnd,
        isBucket,
        repGlobalIndex,
        rep,
        containsActive,
        hasBookmarked,
        hasStreaming,
        centerY: vertical.startY + (i + 0.5) * vertical.pitch,
      });
    }
    return list;
  }, [activeGlobalIndex, currentRange, isBookmarked, items, vertical, visibleItems]);

  const activeExploreSlot = useMemo(() => {
    if (!exploreState?.open) return null;
    const byId = slots.find((slot) => slot.rep?.id === exploreState.itemId);
    if (byId) return byId;
    return slots[Math.max(0, Math.min(slots.length - 1, exploreState.slotIndex))] ?? null;
  }, [exploreState, slots]);

  const isVisible =
    !touchOnly && items.length >= 2 && geometry.mode !== "hidden" && vertical.visible;

  const cardTop = useMemo(() => {
    if (!activeExploreSlot) return VERTICAL_SAFE_MARGIN;
    const desired = activeExploreSlot.centerY - geometry.cardHeight / 2;
    const maxTop = Math.max(
      VERTICAL_SAFE_MARGIN,
      metrics.height - VERTICAL_SAFE_MARGIN - geometry.cardHeight,
    );
    return Math.max(VERTICAL_SAFE_MARGIN, Math.min(maxTop, desired));
  }, [activeExploreSlot, geometry.cardHeight, metrics.height]);

  const handleSliderPointerMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (waitPointerMoveRef.current) {
      waitPointerMoveRef.current = false;
    }
    suppressedUntilInputRef.current = false;
    keyboardNavRef.current = false;
    clearExitTimer();
    const hostRect = hostRef.current?.getBoundingClientRect();
    if (!hostRect) return;
    const px = event.clientX - hostRect.left;
    const py = event.clientY - hostRect.top;
    const prev = lastPointerRef.current;
    lastPointerRef.current = { x: px, y: py };

    if (prev && activeExploreSlot?.rep && px > prev.x) {
      const cardLocalLeft = geometry.cardX - geometry.railX;
      if (
        pointInHoverTriangle(
          px,
          py,
          prev.x,
          prev.y,
          cardLocalLeft,
          cardTop,
          cardTop + geometry.cardHeight,
        )
      ) {
        return;
      }
    }

    const idx = pointerYToSlot(py, vertical.startY, vertical.span, vertical.slotCount);
    const slot = slots[idx];
    const rep = slot?.rep;
    if (!rep) return;
    setExploreState((cur) =>
      cur?.open && cur.slotIndex === idx && cur.itemId === rep.id
        ? cur
        : { slotIndex: idx, itemId: rep.id, open: true },
    );
  };

  const handleSliderPointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    const hostRect = hostRef.current?.getBoundingClientRect();
    if (!hostRect) return;
    const py = event.clientY - hostRect.top;
    const idx = pointerYToSlot(py, vertical.startY, vertical.span, vertical.slotCount);
    const slot = slots[idx];
    if (!slot?.rep) return;
    pressedTargetRef.current = {
      id: slot.rep.id,
      isBucket: slot.isBucket,
      start: slot.globalStart,
      end: slot.globalEnd,
    };
  };

  const handleSliderPointerUp = (event: ReactPointerEvent<HTMLDivElement>) => {
    const pressed = pressedTargetRef.current;
    pressedTargetRef.current = null;
    if (!pressed) return;
    const hostRect = hostRef.current?.getBoundingClientRect();
    if (!hostRect) return;
    const py = event.clientY - hostRect.top;
    const idx = pointerYToSlot(py, vertical.startY, vertical.span, vertical.slotCount);
    const slot = slots[idx];
    if (!slot?.rep || slot.rep.id !== pressed.id) return;
    if (slot.isBucket) {
      waitPointerMoveRef.current = true;
      setRangeStack((prev) => [...prev, [pressed.start, pressed.end]]);
      setExploreState(null);
      return;
    }
    const targetItem = slot.rep;
    setRangeStack([]);
    closePreviewImmediately(false);
    onJump(targetItem);
  };

  const handleSliderKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (items.length === 0) return;
    if (event.key === "Escape") {
      event.preventDefault();
      if (rangeStack.length > 0) {
        setRangeStack((prev) => prev.slice(0, -1));
        return;
      }
      suppressedUntilInputRef.current = true;
      closePreviewImmediately(true);
      return;
    }
    const currentGlobal = exploreState?.open
      ? Math.max(
          0,
          items.findIndex((item) => item.id === exploreState.itemId),
        )
      : Math.max(0, activeGlobalIndex);
    let nextGlobal: number | null = null;
    if (event.key === "ArrowDown") nextGlobal = Math.min(items.length - 1, currentGlobal + 1);
    else if (event.key === "ArrowUp") nextGlobal = Math.max(0, currentGlobal - 1);
    else if (event.key === "Home") nextGlobal = 0;
    else if (event.key === "End") nextGlobal = items.length - 1;
    if (nextGlobal !== null) {
      event.preventDefault();
      keyboardNavRef.current = true;
      suppressedUntilInputRef.current = false;
      clearExitTimer();
      const target = items[nextGlobal];
      if (!target) return;
      if (nextGlobal < currentRange[0] || nextGlobal >= currentRange[1]) {
        setRangeStack([]);
      }
      const localIdx = Math.max(0, Math.min(visibleItems.length - 1, nextGlobal - currentRange[0]));
      const nextSlot = turnToSlot(localIdx, vertical.slotCount, visibleItems.length);
      setExploreState({ slotIndex: nextSlot, itemId: target.id, open: true });
      return;
    }
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      const target = items[currentGlobal];
      if (!target) return;
      setRangeStack([]);
      closePreviewImmediately(false);
      onJump(target);
    }
  };

  const handleBookmarkClick = () => {
    const rep = activeExploreSlot?.rep;
    if (!rep?.bookmarkRef) {
      setLocalAnnouncement(t("turnRail.bookmarkLocked"));
      return;
    }
    const result = toggleBookmark(rep.bookmarkRef);
    if (result.ok) {
      setLocalAnnouncement(
        result.bookmarked ? t("turnRail.bookmarkSaved") : t("turnRail.bookmarkRemoved"),
      );
    } else if (result.reason === "locked") {
      setLocalAnnouncement(t("turnRail.bookmarkLocked"));
    } else if (result.reason === "failed") {
      setLocalAnnouncement(t("turnRail.bookmarkFailed"));
    }
  };

  const activeValueIndex = useMemo(() => {
    if (exploreState?.open) {
      const idx = items.findIndex((i) => i.id === exploreState.itemId);
      if (idx >= 0) return idx;
    }
    return Math.max(0, activeGlobalIndex);
  }, [activeGlobalIndex, exploreState, items]);

  const activeValueItem = items[activeValueIndex];
  const valueTextParts = [
    t("turnRail.valueText", { index: activeValueIndex + 1, total: items.length }),
    activeValueItem?.title ?? "",
    activeValueItem?.id === activeId ? t("turnRail.current") : "",
    isBookmarked(activeValueItem) ? t("turnRail.bookmarked") : "",
  ].filter(Boolean);

  const previewItem = activeExploreSlot?.rep ?? null;
  const previewBookmarked = isBookmarked(previewItem ?? undefined);
  const announceText = externalAnnouncement || localAnnouncement;
  const bridgeOffsetX = geometry.cardX - geometry.railX - 8;
  const cardOffsetX = geometry.cardX - geometry.railX;

  return (
    <div
      ref={attachHost}
      data-testid="turn-jump-rail"
      data-mode={isVisible ? geometry.mode : "hidden"}
      aria-hidden={!isVisible || undefined}
      className={className ? `turn-rail-nav ${className}` : "turn-rail-nav"}
      style={{
        left: `${geometry.railX}px`,
        display: isVisible ? undefined : "none",
      }}
    >
      {isVisible && (
        <>
          <span id={helpId} className="sr-only">
            {t("turnRail.help")}
          </span>
          <span aria-live="polite" className="sr-only" data-testid="turn-rail-announce">
            {announceText}
          </span>
          {hasDrilldown ? (
            <button
              type="button"
              data-testid="turn-rail-back-btn"
              className="turn-rail-back"
              style={{ top: `${VERTICAL_SAFE_MARGIN}px` }}
              onClick={() => {
                setRangeStack((prev) => prev.slice(0, -1));
                setExploreState(null);
                sliderRef.current?.focus({ preventScroll: true });
              }}
            >
              <ChevronLeft className="size-3.5" aria-hidden="true" />
              {t("turnRail.backRange")}
            </button>
          ) : hasMoreBefore ? (
            <div
              role="img"
              data-testid="turn-rail-earlier-dots"
              aria-label={loadingEarlier ? t("turnRail.earlierLoading") : t("turnRail.earlierMore")}
              className="turn-rail-earlier"
              style={{ top: `${VERTICAL_SAFE_MARGIN}px` }}
            >
              <span className="turn-rail-earlier-dot" />
              <span className="turn-rail-earlier-dot" />
              <span className="turn-rail-earlier-dot" />
            </div>
          ) : null}
          <nav aria-label={t("turnRail.navLabel")}>
            <div
              ref={sliderRef}
              role="slider"
              tabIndex={0}
              data-testid="turn-rail-slider"
              aria-label={t("turnRail.navLabel")}
              aria-orientation="vertical"
              aria-valuemin={1}
              aria-valuemax={items.length}
              aria-valuenow={activeValueIndex + 1}
              aria-valuetext={valueTextParts.join(", ")}
              aria-describedby={helpId}
              className="turn-rail-slider"
              style={{
                top: `${vertical.hitTop}px`,
                height: `${vertical.hitHeight}px`,
              }}
              onFocus={(event) => {
                if (!openerFocusRef.current) {
                  openerFocusRef.current =
                    event.relatedTarget instanceof HTMLElement ? event.relatedTarget : null;
                }
                if (!exploreState?.open && !suppressedUntilInputRef.current && items.length > 0) {
                  const targetIdx = Math.max(0, activeGlobalIndex);
                  const target = items[targetIdx];
                  if (target) {
                    const localIdx = Math.max(
                      0,
                      Math.min(visibleItems.length - 1, targetIdx - currentRange[0]),
                    );
                    setExploreState({
                      slotIndex: turnToSlot(localIdx, vertical.slotCount, visibleItems.length),
                      itemId: target.id,
                      open: true,
                    });
                  }
                }
              }}
              onBlur={(event) => {
                const next = event.relatedTarget as Node | null;
                if (next && cardRef.current?.contains(next)) return;
                scheduleExitClose();
              }}
              onPointerEnter={clearExitTimer}
              onPointerMove={handleSliderPointerMove}
              onPointerDown={handleSliderPointerDown}
              onPointerUp={handleSliderPointerUp}
              onPointerLeave={() => {
                lastPointerRef.current = null;
                scheduleExitClose();
              }}
              onKeyDown={handleSliderKeyDown}
            >
              {slots.map((slot) => {
                const hoverIdx = activeExploreSlot?.slotIndex ?? null;
                const hWidth =
                  hoverIdx === null ? TICK_BASE_WIDTH : fisheyeWidth(slot.slotIndex - hoverIdx);
                const aWidth = slot.containsActive ? TICK_ACTIVE_WIDTH : TICK_BASE_WIDTH;
                const width = Math.max(hWidth, aWidth);
                const opacity = fisheyeOpacity(width);
                const isBold = slot.containsActive || slot.slotIndex === hoverIdx;
                const scaleX = width / TICK_MAX_WIDTH;
                const topPx = slot.centerY - vertical.hitTop;
                return (
                  <div
                    key={slot.slotIndex}
                    aria-hidden="true"
                    data-slot-index={slot.slotIndex}
                    data-active={slot.containsActive || undefined}
                    data-hover={slot.slotIndex === hoverIdx || undefined}
                    data-bookmarked={slot.hasBookmarked || undefined}
                    data-streaming={slot.hasStreaming || undefined}
                    className="turn-rail-slot"
                    style={{ top: `${topPx}px`, height: "0px" }}
                  >
                    {slot.hasBookmarked && <span className="turn-rail-bm-dot" />}
                    <span
                      className="turn-rail-tick"
                      style={{
                        transform: `scaleX(${scaleX.toFixed(4)})`,
                        opacity: isBold ? 0 : opacity,
                      }}
                    />
                    <span
                      className="turn-rail-tick-bold"
                      style={{
                        transform: `scaleX(${scaleX.toFixed(4)})`,
                        opacity: isBold ? opacity : 0,
                      }}
                    />
                    {slot.hasStreaming && <span className="turn-rail-stream-dot" />}
                  </div>
                );
              })}
            </div>
          </nav>
          {activeExploreSlot && previewItem && (
            <>
              <div
                aria-hidden="true"
                data-testid="turn-rail-bridge"
                className="turn-rail-bridge"
                style={{
                  left: `${bridgeOffsetX}px`,
                  top: `${cardTop}px`,
                  height: `${geometry.cardHeight}px`,
                }}
                onPointerEnter={clearExitTimer}
                onPointerLeave={scheduleExitClose}
              />
              <fieldset
                ref={cardRef}
                data-testid="turn-rail-preview-card"
                data-mode={geometry.mode}
                aria-label={
                  activeExploreSlot.isBucket
                    ? t("turnRail.rangeAria", {
                        start: activeExploreSlot.globalStart + 1,
                        end: activeExploreSlot.globalEnd,
                        total: items.length,
                      })
                    : previewItem.title
                }
                className="turn-rail-card"
                style={{
                  width: `${geometry.cardWidth}px`,
                  height: `${geometry.cardHeight}px`,
                  transform: `translate3d(${cardOffsetX}px, ${cardTop}px, 0)`,
                }}
                onPointerEnter={clearExitTimer}
                onPointerLeave={scheduleExitClose}
                onKeyDown={(event) => {
                  if (event.key === "Escape") {
                    event.preventDefault();
                    sliderRef.current?.focus({ preventScroll: true });
                  }
                }}
                onBlur={(event) => {
                  const next = event.relatedTarget as Node | null;
                  if (
                    next &&
                    (cardRef.current?.contains(next) || sliderRef.current?.contains(next))
                  ) {
                    return;
                  }
                  scheduleExitClose();
                }}
              >
                <div className="turn-rail-card-head">
                  <div className="turn-rail-card-title">
                    {activeExploreSlot.isBucket && (
                      <span className="turn-rail-card-range">
                        {t("turnRail.rangeText", {
                          start: activeExploreSlot.globalStart + 1,
                          end: activeExploreSlot.globalEnd,
                          rep: activeExploreSlot.repGlobalIndex + 1,
                        })}{" "}
                      </span>
                    )}
                    {previewItem.title}
                  </div>
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-sm"
                    data-testid="turn-rail-bookmark-btn"
                    aria-label={t("turnRail.bookmark")}
                    aria-pressed={previewBookmarked}
                    title={t("turnRail.bookmarkHelp")}
                    disabled={!previewItem.bookmarkRef || bookmarkLocked}
                    onClick={handleBookmarkClick}
                  >
                    <Bookmark
                      className="size-4"
                      aria-hidden="true"
                      fill={previewBookmarked ? "currentColor" : "none"}
                    />
                  </Button>
                </div>
                <p
                  className="turn-rail-card-body"
                  style={{ WebkitLineClamp: geometry.previewLines }}
                >
                  {previewItem.preview}
                </p>
              </fieldset>
            </>
          )}
        </>
      )}
    </div>
  );
}

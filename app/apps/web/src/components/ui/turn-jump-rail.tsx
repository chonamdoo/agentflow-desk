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
  RAIL_HIT_WIDTH,
  slotRange,
  TICK_ACTIVE_WIDTH,
  TICK_BASE_WIDTH,
  TICK_MAX_WIDTH,
  type TurnRailItem,
  turnToSlot,
  VERTICAL_SAFE_MARGIN,
} from "@/lib/transcript/turn-rail";
import {
  bindTurnBookmarksSync,
  serializeBookmarkKey,
  useTurnBookmarksStore,
} from "@/stores/turn-bookmarks";

const EXIT_GRACE_MS = 150;
const FILTER_SLOT_HEIGHT = 28;
const SPEAKER_BADGE_ROW_HEIGHT = 28;
const TOUCH_ONLY_QUERY = "(hover: none) and (pointer: coarse)";

function isEditableTarget(node: EventTarget | Node | null): boolean {
  const el = node instanceof HTMLElement ? node : node instanceof Node ? node.parentElement : null;
  if (!el) return false;
  if (el.isContentEditable) return true;
  if (el.closest("input, textarea, select")) return true;
  const editable = el.closest("[contenteditable]");
  if (!editable) return false;
  const attr = editable.getAttribute("contenteditable");
  return attr !== null && attr.toLowerCase() !== "false";
}

const NARROW_WEB_MIN_WIDTH = 768;

function isTouchOnlyDevice(): boolean {
  if (typeof window === "undefined") return false;
  if (window.innerWidth > 0 && window.innerWidth < NARROW_WEB_MIN_WIDTH) return true;
  if (typeof window.matchMedia !== "function") return false;
  return window.matchMedia(TOUCH_ONLY_QUERY).matches;
}

function measureViewport({
  host,
  scrollElement,
  contentElement,
  leftInset = 0,
}: {
  host: HTMLElement | null;
  scrollElement: HTMLElement | null;
  contentElement: HTMLElement | null;
  leftInset?: number;
}) {
  if (!host) {
    return {
      width: 0,
      height: 0,
      topInset: 0,
      bottomInset: 0,
      columnLeft: undefined as number | undefined,
      touchOnly: isTouchOnlyDevice(),
    };
  }
  const parentEl = host.parentElement;
  const parentRect = parentEl?.getBoundingClientRect();
  const scrollRect = scrollElement?.getBoundingClientRect();
  const baseRect = parentRect && parentRect.height > 0 ? parentRect : scrollRect;
  const originEl = scrollElement ?? parentEl;
  const originRect =
    originEl === scrollElement && scrollRect
      ? scrollRect
      : originEl === parentEl && parentRect
        ? parentRect
        : undefined;
  const width = scrollElement?.clientWidth || parentEl?.clientWidth || baseRect?.width || 0;
  const rawHeight = scrollElement?.clientHeight || parentEl?.clientHeight || baseRect?.height || 0;
  let height = rawHeight;
  let topInset = 0;
  let bottomInset = 0;
  let columnLeft: number | undefined;
  if (contentElement && originRect) {
    const colRect = contentElement.getBoundingClientRect();
    if (colRect.width > 0) {
      columnLeft = Math.max(0, colRect.left - originRect.left);
    }
  }
  if (baseRect && baseRect.height > 0) {
    let visibleTop = baseRect.top;
    let visibleBottom = baseRect.bottom;
    if (scrollRect && scrollRect.height > 0) {
      visibleTop = Math.max(visibleTop, scrollRect.top);
      visibleBottom = Math.min(visibleBottom, scrollRect.bottom);
    }
    if (typeof window !== "undefined" && window.innerHeight > 0) {
      visibleTop = Math.max(visibleTop, 0);
      visibleBottom = Math.min(visibleBottom, window.innerHeight);
    }
    if (parentEl && typeof window !== "undefined") {
      const { railX } = computeRailLayout({
        width,
        height: rawHeight,
        leftInset,
        columnLeft,
      });
      const railBandLeft = (parentRect?.left ?? baseRect.left) + railX;
      const railBandRight = railBandLeft + RAIL_HIT_WIDTH;
      for (const sibling of parentEl.children) {
        if (!(sibling instanceof HTMLElement) || sibling === host || sibling === scrollElement) {
          continue;
        }
        if (scrollElement?.contains(sibling)) continue;
        const style = window.getComputedStyle(sibling);
        if (
          style.display === "none" ||
          style.visibility === "hidden" ||
          style.pointerEvents === "none"
        ) {
          continue;
        }
        if (style.position !== "fixed" && style.position !== "sticky") continue;
        const rect = sibling.getBoundingClientRect();
        if (rect.height <= 0 || rect.width <= 0) continue;
        if (rect.right <= railBandLeft || rect.left >= railBandRight) continue;
        if (rect.top <= visibleTop + 1 && rect.bottom > visibleTop && rect.bottom < visibleBottom) {
          visibleTop = rect.bottom;
        } else if (
          rect.bottom >= visibleBottom - 1 &&
          rect.top < visibleBottom &&
          rect.top > visibleTop
        ) {
          visibleBottom = rect.top;
        }
      }
    }
    visibleBottom = Math.max(visibleTop, visibleBottom);
    height = Math.max(0, Math.min(rawHeight, visibleBottom - visibleTop));
    topInset = Math.max(0, visibleTop - baseRect.top);
    bottomInset = Math.max(0, baseRect.bottom - visibleBottom);
  }
  return {
    width,
    height,
    topInset,
    bottomInset,
    columnLeft,
    touchOnly: isTouchOnlyDevice(),
  };
}

export interface TurnJumpRailProps {
  readonly items: readonly TurnRailItem[];
  readonly activeId: string | null;
  readonly jumpId: string | null;
  readonly conversationKey?: string;
  readonly hasMoreBefore?: boolean;
  readonly loadingEarlier?: boolean;
  readonly scrollElement: HTMLElement | null;
  readonly contentElement: HTMLElement | null;
  readonly leftInset?: number;
  readonly onJump: (item: TurnRailItem) => void;
  readonly announcement?: string;
  readonly className?: string;
}

export function TurnJumpRail(props: TurnJumpRailProps) {
  const bookmarkProfileId = useTurnBookmarksStore((s) => s.profileId);
  const resetKey = `${props.conversationKey ?? ""}\0${bookmarkProfileId ?? ""}`;
  return <TurnJumpRailInner key={resetKey} {...props} />;
}

function TurnJumpRailInner({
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
}: TurnJumpRailProps) {
  const { t } = useI18n();
  const helpId = useId();
  const filterEmptyId = useId();
  const hostRef = useRef<HTMLDivElement | null>(null);
  const filterBtnRef = useRef<HTMLButtonElement | null>(null);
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
  const waitPointerMoveRef = useRef<{ readonly x: number; readonly y: number } | null>(null);
  const keyboardNavRef = useRef(false);
  const suppressedUntilInputRef = useRef(false);

  const [metrics, setMetrics] = useState<{
    width: number;
    height: number;
    topInset: number;
    bottomInset: number;
    columnLeft?: number;
    touchOnly: boolean;
  }>(() => ({
    width: 0,
    height: 0,
    topInset: 0,
    bottomInset: 0,
    columnLeft: undefined,
    touchOnly: isTouchOnlyDevice(),
  }));
  const [rangeStack, setRangeStack] = useState<readonly (readonly [number, number])[]>([]);
  const [exploreState, setExploreState] = useState<{
    readonly slotIndex: number;
    readonly itemId: string;
    readonly open: boolean;
  } | null>(null);
  const [bookmarkedOnly, setBookmarkedOnly] = useState(false);
  const [filterHoveredOrFocused, setFilterHoveredOrFocused] = useState(false);
  const [localAnnouncement, setLocalAnnouncement] = useState("");
  const [measuredCard, setMeasuredCard] = useState<{
    readonly key: string;
    readonly height: number;
  } | null>(null);

  const bookmarkKeys = useTurnBookmarksStore((s) => s.keys);
  const bookmarkProfileId = useTurnBookmarksStore((s) => s.profileId);
  const bookmarkLocked = useTurnBookmarksStore((s) => s.locked);
  const toggleBookmark = useTurnBookmarksStore((s) => s.toggle);

  const isBookmarked = useCallback(
    (item: TurnRailItem | undefined): boolean => {
      if (!item?.bookmarkRef || !bookmarkProfileId || bookmarkLocked) return false;
      return Boolean(bookmarkKeys[serializeBookmarkKey(bookmarkProfileId, item.bookmarkRef)]);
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

  const applyMetrics = useCallback(
    (node: HTMLDivElement | null) => {
      const next = measureViewport({
        host: node,
        scrollElement,
        contentElement,
        leftInset,
      });
      setMetrics((prev) =>
        prev.width === next.width &&
        prev.height === next.height &&
        prev.topInset === next.topInset &&
        prev.bottomInset === next.bottomInset &&
        prev.columnLeft === next.columnLeft &&
        prev.touchOnly === next.touchOnly
          ? prev
          : next,
      );
    },
    [contentElement, leftInset, scrollElement],
  );

  const scheduleMeasure = useCallback(() => {
    if (rafRef.current !== null) return;
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      applyMetrics(hostRef.current);
    });
  }, [applyMetrics]);

  const attachHost = useCallback(
    (node: HTMLDivElement | null) => {
      hostRef.current = node;
      if (!node) return;
      const unbindSync = bindTurnBookmarksSync();
      applyMetrics(node);
      const observer =
        typeof ResizeObserver === "function" ? new ResizeObserver(() => scheduleMeasure()) : null;
      if (node.parentElement) observer?.observe(node.parentElement);
      if (scrollElement) observer?.observe(scrollElement);
      if (contentElement) observer?.observe(contentElement);
      const onPointerDownOutside = (event: PointerEvent) => {
        const target = event.target as Node | null;
        if (!target) return;
        if (hostRef.current?.contains(target)) return;
        if (cardRef.current?.contains(target)) return;
        closePreviewImmediately(false);
      };
      const mediaQueries =
        typeof window !== "undefined" && typeof window.matchMedia === "function"
          ? [window.matchMedia(TOUCH_ONLY_QUERY)]
          : [];
      for (const mq of mediaQueries) {
        mq?.addEventListener?.("change", scheduleMeasure);
      }
      document.addEventListener("pointerdown", onPointerDownOutside);
      window.addEventListener("resize", scheduleMeasure);
      return () => {
        unbindSync();
        observer?.disconnect();
        for (const mq of mediaQueries) {
          mq?.removeEventListener?.("change", scheduleMeasure);
        }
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
      applyMetrics,
      clearExitTimer,
      closePreviewImmediately,
      contentElement,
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

  const originalIndexById = useMemo(() => {
    const map = new Map<string, number>();
    for (let i = 0; i < items.length; i++) {
      const item = items[i];
      if (item && !map.has(item.id)) map.set(item.id, i);
    }
    return map;
  }, [items]);

  const rawActiveIndex = useMemo(() => {
    const targetId = jumpId ?? activeId;
    if (!targetId) return items.length > 0 ? items.length - 1 : -1;
    const found = items.findIndex((item) => item.id === targetId);
    return found >= 0 ? found : items.length - 1;
  }, [activeId, items, jumpId]);

  const displayItems = useMemo(
    () => (bookmarkedOnly ? items.filter((item) => isBookmarked(item)) : items),
    [bookmarkedOnly, isBookmarked, items],
  );

  const drilldownCollapsed = useMemo(() => {
    const top = rangeStack.at(-1);
    if (!top) return false;
    const start = Math.max(0, Math.min(displayItems.length, top[0]));
    const end = Math.max(start, Math.min(displayItems.length, top[1]));
    return end - start < 2;
  }, [displayItems.length, rangeStack]);

  const currentRange = useMemo<[number, number]>(() => {
    const top = rangeStack.at(-1);
    if (!top) return [0, displayItems.length];
    const start = Math.max(0, Math.min(displayItems.length, top[0]));
    const end = Math.max(start, Math.min(displayItems.length, top[1]));
    if (end - start < 2) return [0, displayItems.length];
    return [start, end];
  }, [displayItems.length, rangeStack]);

  const visibleItems = useMemo(
    () => displayItems.slice(currentRange[0], currentRange[1]),
    [currentRange, displayItems],
  );
  const { activeGlobalIndex, insertionIndex } = useMemo(() => {
    if (!bookmarkedOnly)
      return { activeGlobalIndex: rawActiveIndex, insertionIndex: rawActiveIndex };
    const index = displayItems.findIndex(
      (item) => (originalIndexById.get(item.id) ?? -1) >= rawActiveIndex,
    );
    return {
      activeGlobalIndex:
        index >= 0 && displayItems[index]?.id === items[rawActiveIndex]?.id ? index : -1,
      insertionIndex: index < 0 ? displayItems.length : index,
    };
  }, [bookmarkedOnly, displayItems, items, originalIndexById, rawActiveIndex]);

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
  const hasDrilldown = rangeStack.length > 0 && !drilldownCollapsed;
  const baseTopReserve = FILTER_SLOT_HEIGHT + (hasMoreBefore ? EARLIER_SLOT_HEIGHT : 0);
  const allVertical = useMemo(
    () => computeVerticalSlots(items.length, metrics.height, baseTopReserve),
    [baseTopReserve, items.length, metrics.height],
  );
  const topReserve =
    FILTER_SLOT_HEIGHT +
    (hasDrilldown ? BACK_SLOT_HEIGHT : hasMoreBefore ? EARLIER_SLOT_HEIGHT : 0);
  const vertical = useMemo(() => {
    if (bookmarkedOnly && visibleItems.length === 1) {
      const top = VERTICAL_SAFE_MARGIN + topReserve;
      const available = metrics.height - VERTICAL_SAFE_MARGIN - top;
      if (!Number.isFinite(metrics.height) || available < 4) {
        return computeVerticalSlots(0, metrics.height, topReserve);
      }
      const pitch = Math.min(12, available);
      const span = pitch;
      const startY = top + (available - span) / 2;
      const hitHeight = Math.max(4, Math.min(available, 28));
      const hitTop = top + (available - hitHeight) / 2;
      return {
        visible: true,
        slotCount: 1,
        startY,
        span,
        pitch,
        hitTop,
        hitHeight,
        topReserve,
      };
    }
    return computeVerticalSlots(visibleItems.length, metrics.height, topReserve);
  }, [bookmarkedOnly, metrics.height, topReserve, visibleItems.length]);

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
        const entry = displayItems[g];
        if (isBookmarked(entry)) hasBookmarked = true;
        if (entry?.streaming) hasStreaming = true;
      }
      const repGlobalIndex = pickBucketRepresentativeIndex(
        globalStart,
        globalEnd,
        activeGlobalIndex,
        (idx) => isBookmarked(displayItems[idx]),
      );
      const rep = displayItems[repGlobalIndex] ?? visibleItems[localStart];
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
  }, [activeGlobalIndex, currentRange, displayItems, isBookmarked, vertical, visibleItems]);

  const exploreGlobalIndex = useMemo(() => {
    if (!exploreState?.open) return -1;
    return displayItems.findIndex((item) => item.id === exploreState.itemId);
  }, [displayItems, exploreState]);

  const exploreItem = useMemo(
    () => (exploreGlobalIndex >= 0 ? (displayItems[exploreGlobalIndex] ?? null) : null),
    [displayItems, exploreGlobalIndex],
  );

  const activeExploreSlot = useMemo(() => {
    if (!exploreState?.open || exploreGlobalIndex < 0) return null;
    return (
      slots.find(
        (slot) => exploreGlobalIndex >= slot.globalStart && exploreGlobalIndex < slot.globalEnd,
      ) ?? null
    );
  }, [exploreGlobalIndex, exploreState, slots]);

  const desktopVisible =
    !metrics.touchOnly && items.length >= 2 && geometry.mode !== "hidden" && allVertical.visible;
  const isVisible = desktopVisible;
  const renderedMode = desktopVisible ? geometry.mode : "hidden";
  const hardHidden = metrics.touchOnly || items.length < 2 || geometry.mode === "hidden";

  if (exploreState?.open && (exploreGlobalIndex < 0 || !desktopVisible)) {
    setExploreState(null);
  }
  if (rangeStack.length > 0 && (hardHidden || drilldownCollapsed)) {
    setRangeStack([]);
  }
  if (bookmarkedOnly && (hardHidden || bookmarkLocked)) {
    setBookmarkedOnly(false);
  }
  if (filterHoveredOrFocused && hardHidden) {
    setFilterHoveredOrFocused(false);
  }

  const popRange = useCallback(() => {
    if (rangeStack.length === 0) return;
    const nextStack = rangeStack.slice(0, -1);
    const parentTop = nextStack.at(-1);
    const pStart = parentTop ? Math.max(0, Math.min(displayItems.length, parentTop[0])) : 0;
    const pEnd = parentTop
      ? Math.max(pStart, Math.min(displayItems.length, parentTop[1]))
      : displayItems.length;
    const parentRange: readonly [number, number] =
      pEnd - pStart >= 2 ? [pStart, pEnd] : [0, displayItems.length];
    setRangeStack(nextStack);
    if (exploreState?.open && exploreGlobalIndex >= 0) {
      const parentTotal = parentRange[1] - parentRange[0];
      const parentTopReserve =
        FILTER_SLOT_HEIGHT +
        (nextStack.length > 0 ? BACK_SLOT_HEIGHT : hasMoreBefore ? EARLIER_SLOT_HEIGHT : 0);
      const parentVertical = computeVerticalSlots(parentTotal, metrics.height, parentTopReserve);
      const localIdx = Math.max(0, Math.min(parentTotal - 1, exploreGlobalIndex - parentRange[0]));
      const nextSlot = turnToSlot(localIdx, parentVertical.slotCount, parentTotal);
      setExploreState({ slotIndex: nextSlot, itemId: exploreState.itemId, open: true });
    } else {
      setExploreState(null);
    }
  }, [
    displayItems.length,
    exploreGlobalIndex,
    exploreState,
    hasMoreBefore,
    metrics.height,
    rangeStack,
  ]);

  const hasOpenOverlay = Boolean(
    (activeExploreSlot && exploreItem) || rangeStack.length > 0 || bookmarkedOnly,
  );
  const globalKeyHandlerRef = useRef<((event: KeyboardEvent) => void) | null>(null);
  globalKeyHandlerRef.current = (event: KeyboardEvent) => {
    if (event.isComposing || event.keyCode === 229 || event.defaultPrevented) return;
    const target = event.target instanceof Node ? event.target : null;
    if (
      event.altKey &&
      !event.metaKey &&
      !event.ctrlKey &&
      !event.shiftKey &&
      (event.key === "ArrowUp" || event.key === "ArrowDown") &&
      desktopVisible &&
      displayItems.length > 0
    ) {
      if (isEditableTarget(target) || isEditableTarget(document.activeElement)) return;
      if (
        target instanceof Element &&
        target.closest('dialog[open], [role="dialog"], [role="alertdialog"]')
      ) {
        return;
      }
      event.preventDefault();
      let targetItem: TurnRailItem | undefined;
      if (bookmarkedOnly) {
        const exploredItem = exploreGlobalIndex >= 0 ? displayItems[exploreGlobalIndex] : null;
        const currentFullIndex = exploredItem
          ? (originalIndexById.get(exploredItem.id) ?? rawActiveIndex)
          : rawActiveIndex;
        if (event.key === "ArrowUp") {
          if (currentFullIndex < 0) {
            targetItem = displayItems.at(-1);
          } else {
            for (let i = displayItems.length - 1; i >= 0; i--) {
              const candidate = displayItems[i];
              const orig = candidate ? (originalIndexById.get(candidate.id) ?? -1) : -1;
              if (orig >= 0 && orig < currentFullIndex) {
                targetItem = candidate;
                break;
              }
            }
          }
        } else if (currentFullIndex < 0) {
          targetItem = displayItems[0];
        } else {
          for (const candidate of displayItems) {
            const orig = originalIndexById.get(candidate.id) ?? -1;
            if (orig > currentFullIndex) {
              targetItem = candidate;
              break;
            }
          }
        }
      } else {
        const current =
          exploreGlobalIndex >= 0 ? exploreGlobalIndex : Math.max(0, activeGlobalIndex);
        const nextIdx =
          event.key === "ArrowUp"
            ? Math.max(0, current - 1)
            : Math.min(displayItems.length - 1, current + 1);
        targetItem = displayItems[nextIdx];
      }
      if (!targetItem) return;
      const targetOriginalIndex = originalIndexById.get(targetItem.id) ?? -1;
      setRangeStack([]);
      closePreviewImmediately(false);
      if (targetOriginalIndex >= 0) {
        setLocalAnnouncement(
          t("turnRail.valueText", { index: targetOriginalIndex + 1, total: items.length }),
        );
      }
      onJump(targetItem);
      return;
    }
    if (event.key !== "Escape") return;
    if (!hasOpenOverlay) return;
    if (target && sliderRef.current?.contains(target)) return;
    if (target && cardRef.current?.contains(target)) {
      event.preventDefault();
      suppressedUntilInputRef.current = true;
      closePreviewImmediately(false);
      sliderRef.current?.focus({ preventScroll: true });
      return;
    }
    if (
      target instanceof Element &&
      target.closest('dialog[open], [role="dialog"], [role="alertdialog"]')
    ) {
      return;
    }
    if (isEditableTarget(target) || isEditableTarget(document.activeElement)) return;
    if (activeExploreSlot && exploreItem) {
      event.preventDefault();
      suppressedUntilInputRef.current = true;
      closePreviewImmediately(false);
    } else if (rangeStack.length > 0) {
      event.preventDefault();
      popRange();
    } else if (bookmarkedOnly) {
      event.preventDefault();
      setBookmarkedOnly(false);
      setLocalAnnouncement(
        t("turnRail.valueText", {
          index: rawActiveIndex >= 0 ? rawActiveIndex + 1 : 1,
          total: items.length,
        }),
      );
    }
  };
  const attachGlobalKeyListener = useCallback((node: HTMLSpanElement | null) => {
    if (!node) return;
    const onKeyDown = (event: KeyboardEvent) => {
      globalKeyHandlerRef.current?.(event);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
    };
  }, []);

  const cardMeasureKey =
    activeExploreSlot && exploreItem
      ? `${exploreItem.id}\0${geometry.cardWidth}\0${geometry.cardHeight}\0${activeExploreSlot.isBucket ? "b" : "s"}`
      : "";
  const attachCard = useCallback(
    (node: HTMLFieldSetElement | null) => {
      cardRef.current = node;
      if (!node || !cardMeasureKey) return;
      const measure = () => {
        const rectHeight = node.getBoundingClientRect().height;
        const nextHeight = rectHeight > 0 ? rectHeight : node.offsetHeight;
        if (nextHeight <= 0) return;
        const rounded = Math.ceil(nextHeight);
        setMeasuredCard((prev) =>
          prev && prev.key === cardMeasureKey && prev.height === rounded
            ? prev
            : { key: cardMeasureKey, height: rounded },
        );
      };
      measure();
      const observer = typeof ResizeObserver === "function" ? new ResizeObserver(measure) : null;
      observer?.observe(node);
      return () => {
        observer?.disconnect();
        if (cardRef.current === node) cardRef.current = null;
      };
    },
    [cardMeasureKey],
  );
  const estimatedCardHeight =
    geometry.cardHeight + (exploreItem?.speakers?.length ? SPEAKER_BADGE_ROW_HEIGHT : 0);
  const maxCardHeight = Math.max(geometry.cardHeight, metrics.height - VERTICAL_SAFE_MARGIN * 2);
  const measuredCardHeight =
    measuredCard && measuredCard.key === cardMeasureKey && measuredCard.height > 0
      ? measuredCard.height
      : null;
  const effectiveCardHeight = Math.max(
    geometry.cardHeight,
    Math.min(maxCardHeight, measuredCardHeight ?? estimatedCardHeight),
  );
  const cardTop = useMemo(() => {
    if (!activeExploreSlot) return VERTICAL_SAFE_MARGIN;
    const desired = activeExploreSlot.centerY - effectiveCardHeight / 2;
    const maxTop = Math.max(
      VERTICAL_SAFE_MARGIN,
      metrics.height - VERTICAL_SAFE_MARGIN - effectiveCardHeight,
    );
    return Math.max(VERTICAL_SAFE_MARGIN, Math.min(maxTop, desired));
  }, [activeExploreSlot, effectiveCardHeight, metrics.height]);

  const handleSliderPointerMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    const waiting = waitPointerMoveRef.current;
    if (waiting) {
      if (Math.abs(event.clientX - waiting.x) < 1 && Math.abs(event.clientY - waiting.y) < 1) {
        return;
      }
      waitPointerMoveRef.current = null;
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

    if (prev && activeExploreSlot && exploreItem && px > prev.x) {
      const cardLocalLeft = geometry.cardX - geometry.railX;
      if (
        pointInHoverTriangle(
          px,
          py,
          prev.x,
          prev.y,
          cardLocalLeft,
          cardTop,
          cardTop + effectiveCardHeight,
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
      waitPointerMoveRef.current = { x: event.clientX, y: event.clientY };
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
    if (displayItems.length === 0) return;
    if (
      event.altKey &&
      !event.metaKey &&
      !event.ctrlKey &&
      !event.shiftKey &&
      (event.key === "ArrowUp" || event.key === "ArrowDown")
    ) {
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      if (rangeStack.length > 0) {
        popRange();
        return;
      }
      if (exploreState?.open) {
        suppressedUntilInputRef.current = true;
        closePreviewImmediately(true);
        return;
      }
      if (bookmarkedOnly) {
        setBookmarkedOnly(false);
        setLocalAnnouncement(
          t("turnRail.valueText", {
            index: rawActiveIndex >= 0 ? rawActiveIndex + 1 : 1,
            total: items.length,
          }),
        );
        return;
      }
      suppressedUntilInputRef.current = true;
      closePreviewImmediately(true);
      return;
    }
    const currentGlobal = exploreGlobalIndex >= 0 ? exploreGlobalIndex : activeGlobalIndex;
    let nextGlobal: number | null = null;
    if (event.key === "ArrowDown") {
      nextGlobal = Math.min(
        displayItems.length - 1,
        currentGlobal < 0 ? insertionIndex : currentGlobal + 1,
      );
    } else if (event.key === "ArrowUp") {
      nextGlobal = Math.max(0, (currentGlobal < 0 ? insertionIndex : currentGlobal) - 1);
    } else if (event.key === "Home") {
      nextGlobal = 0;
    } else if (event.key === "End") {
      nextGlobal = displayItems.length - 1;
    }
    if (nextGlobal !== null) {
      event.preventDefault();
      keyboardNavRef.current = true;
      suppressedUntilInputRef.current = false;
      clearExitTimer();
      const target = displayItems[nextGlobal];
      if (!target) return;
      const leavingRange = nextGlobal < currentRange[0] || nextGlobal >= currentRange[1];
      const targetRange: readonly [number, number] = leavingRange
        ? [0, displayItems.length]
        : currentRange;
      if (leavingRange) {
        setRangeStack([]);
      }
      const nextTotal = targetRange[1] - targetRange[0];
      const nextExtraReserve = leavingRange
        ? hasMoreBefore
          ? EARLIER_SLOT_HEIGHT
          : 0
        : topReserve - FILTER_SLOT_HEIGHT;
      const nextTopReserve = FILTER_SLOT_HEIGHT + nextExtraReserve;
      const nextVertical = leavingRange
        ? computeVerticalSlots(nextTotal, metrics.height, nextTopReserve)
        : vertical;
      const localIdx = Math.max(0, Math.min(nextTotal - 1, nextGlobal - targetRange[0]));
      const nextSlot = turnToSlot(localIdx, nextVertical.slotCount, nextTotal);
      setExploreState({ slotIndex: nextSlot, itemId: target.id, open: true });
      return;
    }
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      const target = exploreItem ?? displayItems[currentGlobal];
      if (!target) return;
      setRangeStack([]);
      closePreviewImmediately(false);
      onJump(target);
    }
  };

  const toggleItemBookmark = useCallback(
    (item: TurnRailItem | null | undefined) => {
      if (!item?.bookmarkRef) {
        setLocalAnnouncement(t("turnRail.bookmarkLocked"));
        return;
      }
      const result = toggleBookmark(item.bookmarkRef);
      if (result.ok) {
        if (bookmarkedOnly && !result.bookmarked) {
          const remaining = displayItems.filter((entry) => entry.id !== item.id).length;
          if (cardRef.current?.contains(document.activeElement)) {
            if (remaining === 0) {
              filterBtnRef.current?.focus({ preventScroll: true });
            } else {
              sliderRef.current?.focus({ preventScroll: true });
            }
          }
          setLocalAnnouncement(
            remaining === 0
              ? `${t("turnRail.bookmarkRemoved")} ${t("turnRail.filterEmpty")}`
              : t("turnRail.bookmarkRemoved"),
          );
          return;
        }
        setLocalAnnouncement(
          result.bookmarked ? t("turnRail.bookmarkSaved") : t("turnRail.bookmarkRemoved"),
        );
      } else if (result.reason === "locked") {
        setLocalAnnouncement(t("turnRail.bookmarkLocked"));
      } else if (result.reason === "failed") {
        setLocalAnnouncement(t("turnRail.bookmarkFailed"));
      }
    },
    [bookmarkedOnly, displayItems, t, toggleBookmark],
  );

  const handleBookmarkClick = () => {
    toggleItemBookmark(exploreItem);
  };

  const activeValueIndex = useMemo(() => {
    if (exploreGlobalIndex >= 0) return exploreGlobalIndex;
    return activeGlobalIndex;
  }, [activeGlobalIndex, exploreGlobalIndex]);

  const activeValueItem = activeValueIndex >= 0 ? displayItems[activeValueIndex] : undefined;
  const activeValueOriginalIndex = activeValueItem
    ? (originalIndexById.get(activeValueItem.id) ?? activeValueIndex)
    : -1;
  const valueTextParts = (
    activeValueOriginalIndex >= 0
      ? [
          t("turnRail.valueText", { index: activeValueOriginalIndex + 1, total: items.length }),
          activeValueItem?.title ?? "",
          activeValueItem?.id === activeId ? t("turnRail.current") : "",
          isBookmarked(activeValueItem) ? t("turnRail.bookmarked") : "",
        ]
      : [
          t("turnRail.filterBookmarked"),
          rawActiveIndex >= 0
            ? t("turnRail.valueText", { index: rawActiveIndex + 1, total: items.length })
            : "",
        ]
  ).filter(Boolean);

  const previewItem = exploreItem;
  const previewBookmarked = isBookmarked(previewItem ?? undefined);
  const announceText = externalAnnouncement || localAnnouncement;
  const bridgeOffsetX = geometry.cardX - geometry.railX - 8;
  const cardOffsetX = geometry.cardX - geometry.railX;
  const belowFilterTop = VERTICAL_SAFE_MARGIN + FILTER_SLOT_HEIGHT;
  const hostClassName = className ? `turn-rail-nav ${className}` : "turn-rail-nav";

  return (
    <div
      ref={attachHost}
      data-testid="turn-jump-rail"
      data-mode={renderedMode}
      aria-hidden={!isVisible || undefined}
      className={hostClassName}
      style={{
        left: `${geometry.railX}px`,
        top: `${metrics.topInset}px`,
        bottom: `${metrics.bottomInset}px`,
        display: isVisible ? undefined : "none",
      }}
    >
      {isVisible && (
        <>
          <span ref={attachGlobalKeyListener} hidden aria-hidden="true" />
          <span aria-live="polite" className="sr-only" data-testid="turn-rail-announce">
            {announceText}
          </span>
        </>
      )}
      {isVisible && (
        <>
          <span id={helpId} className="sr-only">
            {t("turnRail.help")}
          </span>
          <button
            ref={filterBtnRef}
            type="button"
            data-testid="turn-rail-filter-bookmarked"
            aria-label={t("turnRail.filterBookmarked")}
            aria-pressed={bookmarkedOnly}
            aria-describedby={
              bookmarkedOnly && displayItems.length === 0 && filterHoveredOrFocused
                ? filterEmptyId
                : undefined
            }
            title={t("turnRail.filterBookmarked")}
            disabled={bookmarkLocked && !bookmarkedOnly}
            className="turn-rail-filter"
            style={{ top: `${VERTICAL_SAFE_MARGIN}px` }}
            onPointerEnter={() => setFilterHoveredOrFocused(true)}
            onPointerLeave={() => setFilterHoveredOrFocused(false)}
            onFocus={() => setFilterHoveredOrFocused(true)}
            onBlur={() => setFilterHoveredOrFocused(false)}
            onClick={() => {
              const next = !bookmarkedOnly;
              setBookmarkedOnly(next);
              setRangeStack([]);
              setExploreState(null);
              const nextItems = next ? items.filter((item) => isBookmarked(item)) : items;
              const activeItem = items[rawActiveIndex];
              const activeOrigIdx =
                activeItem && nextItems.includes(activeItem) ? rawActiveIndex : -1;
              if (next) {
                setLocalAnnouncement(
                  nextItems.length === 0
                    ? t("turnRail.filterEmpty")
                    : activeOrigIdx >= 0
                      ? t("turnRail.valueText", { index: activeOrigIdx + 1, total: items.length })
                      : t("turnRail.filterBookmarked"),
                );
              } else {
                setLocalAnnouncement(
                  t("turnRail.valueText", {
                    index: rawActiveIndex >= 0 ? rawActiveIndex + 1 : 1,
                    total: items.length,
                  }),
                );
              }
            }}
          >
            <Bookmark
              className="size-3.5"
              aria-hidden="true"
              fill={bookmarkedOnly ? "currentColor" : "none"}
            />
          </button>
          {bookmarkedOnly && displayItems.length === 0 && filterHoveredOrFocused && (
            <p
              id={filterEmptyId}
              data-testid="turn-rail-filter-empty"
              className="turn-rail-filter-empty"
              style={{
                left: `${cardOffsetX}px`,
                top: `${VERTICAL_SAFE_MARGIN}px`,
                maxWidth: `${geometry.cardWidth}px`,
              }}
            >
              {t("turnRail.filterEmpty")}
            </p>
          )}
          {hasDrilldown ? (
            <button
              type="button"
              data-testid="turn-rail-back-btn"
              className="turn-rail-back"
              style={{ top: `${belowFilterTop}px` }}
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
              style={{ top: `${belowFilterTop}px` }}
            >
              <span className="turn-rail-earlier-dot" />
              <span className="turn-rail-earlier-dot" />
              <span className="turn-rail-earlier-dot" />
            </div>
          ) : null}
          {vertical.visible && (
            <nav aria-label={t("turnRail.navLabel")}>
              <div
                ref={sliderRef}
                role="slider"
                tabIndex={0}
                data-testid="turn-rail-slider"
                aria-label={t("turnRail.navLabel")}
                aria-orientation="vertical"
                aria-valuemin={1}
                aria-valuemax={displayItems.length}
                aria-valuenow={activeValueIndex >= 0 ? activeValueIndex + 1 : undefined}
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
                  if (
                    !exploreState?.open &&
                    !suppressedUntilInputRef.current &&
                    displayItems.length > 0
                  ) {
                    const targetIdx = Math.min(displayItems.length - 1, insertionIndex);
                    const target = displayItems[targetIdx];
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
                  const opacity = slot.containsActive ? 1 : fisheyeOpacity(width);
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
          )}
          {activeExploreSlot && previewItem && (
            <>
              <div
                aria-hidden="true"
                data-testid="turn-rail-bridge"
                className="turn-rail-bridge"
                style={{
                  left: `${bridgeOffsetX}px`,
                  top: `${cardTop}px`,
                  height: `${effectiveCardHeight}px`,
                }}
                onPointerEnter={clearExitTimer}
                onPointerLeave={scheduleExitClose}
              />
              <fieldset
                ref={attachCard}
                data-testid="turn-rail-preview-card"
                data-mode={geometry.mode}
                aria-label={
                  activeExploreSlot.isBucket
                    ? t("turnRail.rangeAria", {
                        start:
                          (originalIndexById.get(
                            displayItems[activeExploreSlot.globalStart]?.id ?? "",
                          ) ?? activeExploreSlot.globalStart) + 1,
                        end:
                          (originalIndexById.get(
                            displayItems[activeExploreSlot.globalEnd - 1]?.id ?? "",
                          ) ?? activeExploreSlot.globalEnd - 1) + 1,
                        total: items.length,
                      })
                    : previewItem.title
                }
                className="turn-rail-card"
                style={{
                  width: `${geometry.cardWidth}px`,
                  minHeight: `${geometry.cardHeight}px`,
                  maxHeight: `${maxCardHeight}px`,
                  transform: `translate3d(${cardOffsetX}px, ${cardTop}px, 0)`,
                }}
                onPointerEnter={clearExitTimer}
                onPointerLeave={scheduleExitClose}
                onKeyDown={(event) => {
                  if (event.nativeEvent.isComposing || event.keyCode === 229) return;
                  if (event.key === "Escape") {
                    event.preventDefault();
                    event.stopPropagation();
                    suppressedUntilInputRef.current = true;
                    closePreviewImmediately(false);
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
                          start:
                            (originalIndexById.get(
                              displayItems[activeExploreSlot.globalStart]?.id ?? "",
                            ) ?? activeExploreSlot.globalStart) + 1,
                          end:
                            (originalIndexById.get(
                              displayItems[activeExploreSlot.globalEnd - 1]?.id ?? "",
                            ) ?? activeExploreSlot.globalEnd - 1) + 1,
                          rep: (originalIndexById.get(previewItem.id) ?? exploreGlobalIndex) + 1,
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
                {previewItem.speakers && previewItem.speakers.length > 0 && (
                  <ul
                    data-testid="turn-rail-speaker-badges"
                    aria-label={t("turnRail.speakers")}
                    className="turn-rail-card-speakers"
                  >
                    {previewItem.speakers.map((speaker) => (
                      <li key={speaker} className="turn-rail-speaker-badge">
                        {speaker}
                      </li>
                    ))}
                  </ul>
                )}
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

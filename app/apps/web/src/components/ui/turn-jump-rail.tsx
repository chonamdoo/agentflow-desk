import { Bookmark, ChevronDown, ChevronLeft, List, X } from "lucide-react";
import {
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  useCallback,
  useId,
  useMemo,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import {
  BACK_SLOT_HEIGHT,
  computeRailLayout,
  computeVerticalSlots,
  EARLIER_SLOT_HEIGHT,
  fisheyeOpacity,
  fisheyeWidth,
  MIN_RAIL_GAP,
  MIN_RAIL_HEIGHT,
  MOBILE_RAIL_BREAKPOINT,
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
const SPEAKER_BADGE_ROW_HEIGHT = 28;
const FOCUSABLE_SELECTOR =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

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

function getFocusableElements(container: HTMLElement): HTMLElement[] {
  return Array.from(container.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)).filter(
    (el) => !el.hidden && el.closest('[hidden], [aria-hidden="true"]') === null,
  );
}

function isTouchOnlyDevice(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return false;
  return window.matchMedia("(hover: none) and (pointer: coarse)").matches;
}

function isMobileRailViewport(width: number): boolean {
  if (isTouchOnlyDevice()) return true;
  if (typeof window === "undefined") return false;
  if (width <= 0 || width >= MOBILE_RAIL_BREAKPOINT) return false;
  if (window.innerWidth > 0 && window.innerWidth < MOBILE_RAIL_BREAKPOINT) return true;
  if (typeof window.matchMedia === "function") {
    return window.matchMedia(`(max-width: ${MOBILE_RAIL_BREAKPOINT - 1}px)`).matches;
  }
  return false;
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
      mobileHeight: 0,
      fallbackHeight: 0,
      topInset: 0,
      bottomInset: 0,
      columnLeft: undefined as number | undefined,
      mobileViewport: isMobileRailViewport(0),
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
  let mobileHeight =
    parentRect && parentRect.height > 0
      ? parentRect.height
      : parentEl?.clientHeight || rawHeight;
  if (typeof window !== "undefined" && window.innerHeight > 0 && baseRect && baseRect.height > 0) {
    const clampedTop = Math.max(baseRect.top, 0);
    const clampedBottom = Math.min(baseRect.bottom, window.innerHeight);
    mobileHeight = Math.max(0, Math.min(mobileHeight, clampedBottom - clampedTop));
  }
  let fallbackHeight = mobileHeight;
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
    let fallbackTop = baseRect.top;
    let fallbackBottom = baseRect.bottom;
    if (scrollRect && scrollRect.height > 0) {
      visibleTop = Math.max(visibleTop, scrollRect.top);
      visibleBottom = Math.min(visibleBottom, scrollRect.bottom);
    }
    if (typeof window !== "undefined" && window.innerHeight > 0) {
      visibleTop = Math.max(visibleTop, 0);
      visibleBottom = Math.min(visibleBottom, window.innerHeight);
      fallbackTop = Math.max(fallbackTop, 0);
      fallbackBottom = Math.min(fallbackBottom, window.innerHeight);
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
        if (rect.right > baseRect.left && rect.left < baseRect.right) {
          if (
            rect.top <= fallbackTop + 1 &&
            rect.bottom > fallbackTop &&
            rect.bottom < fallbackBottom
          ) {
            fallbackTop = rect.bottom;
          } else if (
            rect.bottom >= fallbackBottom - 1 &&
            rect.top < fallbackBottom &&
            rect.top > fallbackTop
          ) {
            fallbackBottom = rect.top;
          }
        }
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
    fallbackBottom = Math.max(fallbackTop, fallbackBottom);
    height = Math.max(0, Math.min(rawHeight, visibleBottom - visibleTop));
    fallbackHeight = Math.max(0, Math.min(mobileHeight, fallbackBottom - fallbackTop));
    topInset = Math.max(0, visibleTop - baseRect.top);
    bottomInset = Math.max(0, baseRect.bottom - visibleBottom);
  }
  return {
    width,
    height,
    mobileHeight,
    fallbackHeight,
    topInset,
    bottomInset,
    columnLeft,
    mobileViewport: isMobileRailViewport(width),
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
  readonly disableDesktopFallback?: boolean;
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
  disableDesktopFallback = false,
}: TurnJumpRailProps) {
  const { t } = useI18n();
  const helpId = useId();
  const drawerId = useId();
  const hostRef = useRef<HTMLDivElement | null>(null);
  const sliderRef = useRef<HTMLDivElement | null>(null);
  const cardRef = useRef<HTMLFieldSetElement | null>(null);
  const mobileTriggerRef = useRef<HTMLButtonElement | null>(null);
  const mobileDrawerRef = useRef<HTMLDivElement | null>(null);
  const mobileCloseRef = useRef<HTMLButtonElement | null>(null);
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
    mobileHeight: number;
    fallbackHeight: number;
    topInset: number;
    bottomInset: number;
    columnLeft?: number;
    mobileViewport: boolean;
  }>(() => ({
    width: 0,
    height: 0,
    mobileHeight: 0,
    fallbackHeight: 0,
    topInset: 0,
    bottomInset: 0,
    columnLeft: undefined,
    mobileViewport: isMobileRailViewport(0),
  }));
  const [rangeStack, setRangeStack] = useState<readonly (readonly [number, number])[]>([]);
  const [exploreState, setExploreState] = useState<{
    readonly slotIndex: number;
    readonly itemId: string;
    readonly open: boolean;
  } | null>(null);
  const [mobileOpen, setMobileOpen] = useState(false);
  const [bookmarkedOnly, setBookmarkedOnly] = useState(false);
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
        prev.mobileHeight === next.mobileHeight &&
        prev.fallbackHeight === next.fallbackHeight &&
        prev.topInset === next.topInset &&
        prev.bottomInset === next.bottomInset &&
        prev.columnLeft === next.columnLeft &&
        prev.mobileViewport === next.mobileViewport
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

  const drilldownCollapsed = useMemo(() => {
    const top = rangeStack.at(-1);
    if (!top) return false;
    const start = Math.max(0, Math.min(items.length, top[0]));
    const end = Math.max(start, Math.min(items.length, top[1]));
    return end - start < 2;
  }, [items.length, rangeStack]);

  const currentRange = useMemo<[number, number]>(() => {
    const top = rangeStack.at(-1);
    if (!top) return [0, items.length];
    const start = Math.max(0, Math.min(items.length, top[0]));
    const end = Math.max(start, Math.min(items.length, top[1]));
    if (end - start < 2) return [0, items.length];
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

  const mobileViewport = metrics.mobileViewport;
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

  const exploreGlobalIndex = useMemo(() => {
    if (!exploreState?.open) return -1;
    return items.findIndex((item) => item.id === exploreState.itemId);
  }, [exploreState, items]);

  const exploreItem = useMemo(
    () => (exploreGlobalIndex >= 0 ? (items[exploreGlobalIndex] ?? null) : null),
    [exploreGlobalIndex, items],
  );

  const activeExploreSlot = useMemo(() => {
    if (!exploreState?.open || exploreGlobalIndex < 0) return null;
    return (
      slots.find(
        (slot) => exploreGlobalIndex >= slot.globalStart && exploreGlobalIndex < slot.globalEnd,
      ) ?? null
    );
  }, [exploreGlobalIndex, exploreState, slots]);

  const desktopFallbackMobile =
    !disableDesktopFallback &&
    !mobileViewport &&
    metrics.width > 0 &&
    items.length >= 2 &&
    geometry.gap < MIN_RAIL_GAP &&
    metrics.fallbackHeight >= MIN_RAIL_HEIGHT;
  const useMobileChrome = mobileViewport || desktopFallbackMobile;
  const mobileVisible =
    (mobileViewport && items.length >= 2 && metrics.mobileHeight >= MIN_RAIL_HEIGHT) ||
    desktopFallbackMobile;
  const desktopVisible =
    !useMobileChrome && items.length >= 2 && geometry.mode !== "hidden" && vertical.visible;
  const isVisible = desktopVisible;
  const renderedMode = mobileVisible ? "mobile" : desktopVisible ? geometry.mode : "hidden";
  const hardHidden = useMobileChrome || items.length < 2 || geometry.mode === "hidden";

  if (exploreState?.open && (exploreGlobalIndex < 0 || !desktopVisible)) {
    setExploreState(null);
  }
  if (rangeStack.length > 0 && (hardHidden || drilldownCollapsed)) {
    setRangeStack([]);
  }
  if (mobileOpen && !mobileVisible) {
    setMobileOpen(false);
  }

  const popRange = useCallback(() => {
    if (rangeStack.length === 0) return;
    const nextStack = rangeStack.slice(0, -1);
    const parentTop = nextStack.at(-1);
    const pStart = parentTop ? Math.max(0, Math.min(items.length, parentTop[0])) : 0;
    const pEnd = parentTop ? Math.max(pStart, Math.min(items.length, parentTop[1])) : items.length;
    const parentRange: readonly [number, number] =
      pEnd - pStart >= 2 ? [pStart, pEnd] : [0, items.length];
    setRangeStack(nextStack);
    if (exploreState?.open && exploreGlobalIndex >= 0) {
      const parentTotal = parentRange[1] - parentRange[0];
      const parentTopReserve =
        nextStack.length > 0 ? BACK_SLOT_HEIGHT : hasMoreBefore ? EARLIER_SLOT_HEIGHT : 0;
      const parentVertical = computeVerticalSlots(parentTotal, metrics.height, parentTopReserve);
      const localIdx = Math.max(0, Math.min(parentTotal - 1, exploreGlobalIndex - parentRange[0]));
      const nextSlot = turnToSlot(localIdx, parentVertical.slotCount, parentTotal);
      setExploreState({ slotIndex: nextSlot, itemId: exploreState.itemId, open: true });
    } else {
      setExploreState(null);
    }
  }, [exploreGlobalIndex, exploreState, hasMoreBefore, items.length, metrics.height, rangeStack]);

  const hasOpenOverlay = Boolean(
    (activeExploreSlot && exploreItem) || rangeStack.length > 0 || mobileOpen,
  );
  const closeMobileDrawer = useCallback((restoreFocus: boolean) => {
    setMobileOpen(false);
    if (restoreFocus && mobileTriggerRef.current?.isConnected) {
      mobileTriggerRef.current.focus({ preventScroll: true });
    }
  }, []);
  const attachMobileDrawer = useCallback((node: HTMLDivElement | null) => {
    mobileDrawerRef.current = node;
    if (!node) return;
    const focusTarget = mobileCloseRef.current ?? getFocusableElements(node)[0] ?? node;
    if (focusTarget.isConnected) {
      focusTarget.focus({ preventScroll: true });
    }
  }, []);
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
      (desktopVisible || mobileVisible) &&
      items.length >= 2
    ) {
      if (isEditableTarget(target) || isEditableTarget(document.activeElement)) return;
      if (
        target instanceof Element &&
        target.closest('dialog[open], [role="dialog"], [role="alertdialog"]') &&
        !mobileDrawerRef.current?.contains(target)
      ) {
        return;
      }
      event.preventDefault();
      const current = exploreGlobalIndex >= 0 ? exploreGlobalIndex : Math.max(0, activeGlobalIndex);
      const nextIdx =
        event.key === "ArrowUp"
          ? Math.max(0, current - 1)
          : Math.min(items.length - 1, current + 1);
      const targetItem = items[nextIdx];
      if (!targetItem) return;
      setRangeStack([]);
      if (mobileOpen) closeMobileDrawer(true);
      else closePreviewImmediately(false);
      setLocalAnnouncement(
        t("turnRail.valueText", { index: nextIdx + 1, total: items.length }),
      );
      onJump(targetItem);
      return;
    }
    if (event.key === "Tab" && mobileOpen) {
      const drawer = mobileDrawerRef.current;
      if (!drawer) return;
      if (
        target instanceof Element &&
        target.closest('dialog[open], [role="dialog"], [role="alertdialog"]') &&
        !drawer.contains(target)
      ) {
        return;
      }
      const focusables = getFocusableElements(drawer);
      const first = focusables[0];
      const last = focusables.at(-1);
      const active = document.activeElement;
      if (!first || !last) {
        event.preventDefault();
        drawer.focus({ preventScroll: true });
        return;
      }
      if (!(active instanceof Node) || !drawer.contains(active)) {
        event.preventDefault();
        (event.shiftKey ? last : first).focus({ preventScroll: true });
        return;
      }
      if (event.shiftKey && (active === first || active === drawer)) {
        event.preventDefault();
        last.focus({ preventScroll: true });
        return;
      }
      if (!event.shiftKey && active === last) {
        event.preventDefault();
        first.focus({ preventScroll: true });
        return;
      }
      return;
    }
    if (event.key !== "Escape") return;
    if (!hasOpenOverlay) return;
    if (mobileOpen) {
      if (
        target instanceof Element &&
        target.closest('dialog[open], [role="dialog"], [role="alertdialog"]') &&
        !mobileDrawerRef.current?.contains(target)
      ) {
        return;
      }
      event.preventDefault();
      closeMobileDrawer(true);
      return;
    }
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
    if (items.length === 0) return;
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
      suppressedUntilInputRef.current = true;
      closePreviewImmediately(true);
      return;
    }
    const currentGlobal =
      exploreGlobalIndex >= 0 ? exploreGlobalIndex : Math.max(0, activeGlobalIndex);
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
      const leavingRange = nextGlobal < currentRange[0] || nextGlobal >= currentRange[1];
      const targetRange: readonly [number, number] = leavingRange
        ? [0, items.length]
        : currentRange;
      if (leavingRange) {
        setRangeStack([]);
      }
      const nextTotal = targetRange[1] - targetRange[0];
      const nextTopReserve = leavingRange ? (hasMoreBefore ? EARLIER_SLOT_HEIGHT : 0) : topReserve;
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
      const target = exploreItem ?? items[currentGlobal];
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
        setLocalAnnouncement(
          result.bookmarked ? t("turnRail.bookmarkSaved") : t("turnRail.bookmarkRemoved"),
        );
      } else if (result.reason === "locked") {
        setLocalAnnouncement(t("turnRail.bookmarkLocked"));
      } else if (result.reason === "failed") {
        setLocalAnnouncement(t("turnRail.bookmarkFailed"));
      }
    },
    [t, toggleBookmark],
  );

  const handleBookmarkClick = () => {
    toggleItemBookmark(exploreItem);
  };

  const activeValueIndex = useMemo(() => {
    if (exploreGlobalIndex >= 0) return exploreGlobalIndex;
    return Math.max(0, activeGlobalIndex);
  }, [activeGlobalIndex, exploreGlobalIndex]);

  const mobileFilteredItems = useMemo(
    () =>
      items
        .map((item, index) => ({ item, index }))
        .filter(({ item }) => !bookmarkedOnly || isBookmarked(item)),
    [bookmarkedOnly, isBookmarked, items],
  );
  const activeValueItem = items[activeValueIndex];
  const valueTextParts = [
    t("turnRail.valueText", { index: activeValueIndex + 1, total: items.length }),
    activeValueItem?.title ?? "",
    activeValueItem?.id === activeId ? t("turnRail.current") : "",
    isBookmarked(activeValueItem) ? t("turnRail.bookmarked") : "",
  ].filter(Boolean);

  const previewItem = exploreItem;
  const previewBookmarked = isBookmarked(previewItem ?? undefined);
  const announceText = externalAnnouncement || localAnnouncement;
  const bridgeOffsetX = geometry.cardX - geometry.railX - 8;
  const cardOffsetX = geometry.cardX - geometry.railX;
  const hostVisible = desktopVisible || mobileVisible;
  const hostClassName = mobileVisible
    ? className
      ? `turn-rail-mobile-host ${className}`
      : "turn-rail-mobile-host"
    : className
      ? `turn-rail-nav ${className}`
      : "turn-rail-nav";

  return (
    <div
      ref={attachHost}
      data-testid="turn-jump-rail"
      data-mode={renderedMode}
      aria-hidden={!hostVisible || undefined}
      className={hostClassName}
      style={
        mobileVisible
          ? undefined
          : {
              left: `${geometry.railX}px`,
              top: `${metrics.topInset}px`,
              bottom: `${metrics.bottomInset}px`,
              display: hostVisible ? undefined : "none",
            }
      }
    >
      {hostVisible && (
        <>
          <span ref={attachGlobalKeyListener} hidden aria-hidden="true" />
          <span aria-live="polite" className="sr-only" data-testid="turn-rail-announce">
            {announceText}
          </span>
        </>
      )}
      {mobileVisible && (
        <>
          <button
            ref={mobileTriggerRef}
            type="button"
            data-testid="turn-rail-mobile-trigger"
            className="turn-rail-mobile-trigger"
            aria-label={t("turnRail.mobileOpen", {
              index: activeValueIndex + 1,
              total: items.length,
            })}
            aria-expanded={mobileOpen}
            aria-controls={drawerId}
            onClick={() => setMobileOpen((prev) => !prev)}
          >
            <List className="size-4 shrink-0" aria-hidden="true" />
            <span>{t("turnRail.mobileLabel")}</span>
            <span className="turn-rail-mobile-trigger-count tabular-nums">
              {activeValueIndex + 1} / {items.length}
            </span>
            <ChevronDown
              className={
                mobileOpen
                  ? "turn-rail-mobile-trigger-chevron rotate-180"
                  : "turn-rail-mobile-trigger-chevron"
              }
              aria-hidden="true"
            />
          </button>
          {mobileOpen &&
            typeof document !== "undefined" &&
            createPortal(
              <>
                <div
                  aria-hidden="true"
                  data-testid="turn-rail-mobile-backdrop"
                  className="turn-rail-mobile-backdrop"
                  onClick={() => closeMobileDrawer(true)}
                />
                <div
                  ref={attachMobileDrawer}
                  id={drawerId}
                  role="dialog"
                  tabIndex={-1}
                  aria-modal="true"
                  aria-label={t("turnRail.navLabel")}
                  data-testid="turn-rail-mobile-drawer"
                  className="turn-rail-mobile-drawer"
                >
                  <div className="turn-rail-mobile-header">
                    <div className="turn-rail-mobile-title-wrap">
                      <span className="turn-rail-mobile-title">{t("turnRail.navLabel")}</span>
                      <span className="turn-rail-mobile-count tabular-nums">
                        {mobileFilteredItems.length}/{items.length}
                      </span>
                    </div>
                    <div className="turn-rail-mobile-actions">
                      <Button
                        type="button"
                        variant={bookmarkedOnly ? "secondary" : "ghost"}
                        size="sm"
                        data-testid="turn-rail-filter-bookmarked"
                        aria-pressed={bookmarkedOnly}
                        className="turn-rail-mobile-control"
                        onClick={() => setBookmarkedOnly((prev) => !prev)}
                      >
                        <Bookmark
                          className="size-3.5"
                          aria-hidden="true"
                          fill={bookmarkedOnly ? "currentColor" : "none"}
                        />
                        <span>{t("turnRail.filterBookmarked")}</span>
                      </Button>
                      <Button
                        ref={mobileCloseRef}
                        type="button"
                        variant="ghost"
                        size="icon-sm"
                        data-testid="turn-rail-mobile-close"
                        aria-label={t("turnRail.close")}
                        className="turn-rail-mobile-control"
                        onClick={() => closeMobileDrawer(true)}
                      >
                        <X className="size-4" aria-hidden="true" />
                      </Button>
                    </div>
                  </div>
                  {mobileFilteredItems.length === 0 ? (
                    <p data-testid="turn-rail-filter-empty" className="turn-rail-mobile-empty">
                      {t("turnRail.filterEmpty")}
                    </p>
                  ) : (
                    <ul className="turn-rail-mobile-list" aria-label={t("turnRail.navLabel")}>
                      {mobileFilteredItems.map(({ item, index }) => {
                        const itemBookmarked = isBookmarked(item);
                        const isCurrent = item.id === activeId;
                        return (
                          <li
                            key={item.id}
                            data-active={isCurrent || undefined}
                            className="turn-rail-mobile-row"
                          >
                            <button
                              type="button"
                              data-testid={`turn-rail-mobile-item-${index}`}
                              aria-current={isCurrent ? "true" : undefined}
                              aria-label={`${t("turnRail.jumpToTurn", { index: index + 1 })}: ${item.title}`}
                              className="turn-rail-mobile-jump"
                              onClick={() => {
                                closeMobileDrawer(true);
                                onJump(item);
                              }}
                            >
                              <span className="turn-rail-mobile-item-head">
                                <span className="turn-rail-mobile-index tabular-nums">
                                  {index + 1}
                                </span>
                                <span className="turn-rail-mobile-item-title">{item.title}</span>
                                {item.streaming && (
                                  <span
                                    aria-label={t("turnRail.streaming")}
                                    className="turn-rail-mobile-stream-dot"
                                  />
                                )}
                              </span>
                              {item.speakers && item.speakers.length > 0 && (
                                <span
                                  className="turn-rail-card-speakers"
                                  aria-label={t("turnRail.speakers")}
                                >
                                  {item.speakers.map((speaker) => (
                                    <span key={speaker} className="turn-rail-speaker-badge">
                                      {speaker}
                                    </span>
                                  ))}
                                </span>
                              )}
                              <span className="turn-rail-mobile-item-preview">{item.preview}</span>
                            </button>
                            <Button
                              type="button"
                              variant="ghost"
                              size="icon-sm"
                              data-testid={`turn-rail-mobile-bookmark-${index}`}
                              aria-label={t("turnRail.bookmark")}
                              aria-pressed={itemBookmarked}
                              disabled={!item.bookmarkRef || bookmarkLocked}
                              className="turn-rail-mobile-control shrink-0"
                              onClick={() => toggleItemBookmark(item)}
                            >
                              <Bookmark
                                className="size-4"
                                aria-hidden="true"
                                fill={itemBookmarked ? "currentColor" : "none"}
                              />
                            </Button>
                          </li>
                        );
                      })}
                    </ul>
                  )}
                </div>
              </>,
              document.body,
            )}
        </>
      )}
      {isVisible && (
        <>
          <span id={helpId} className="sr-only">
            {t("turnRail.help")}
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
                        start: activeExploreSlot.globalStart + 1,
                        end: activeExploreSlot.globalEnd,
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
                          start: activeExploreSlot.globalStart + 1,
                          end: activeExploreSlot.globalEnd,
                          rep: exploreGlobalIndex + 1,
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
                  <div
                    data-testid="turn-rail-speaker-badges"
                    aria-label={t("turnRail.speakers")}
                    className="turn-rail-card-speakers"
                  >
                    {previewItem.speakers.map((speaker) => (
                      <span key={speaker} className="turn-rail-speaker-badge">
                        {speaker}
                      </span>
                    ))}
                  </div>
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

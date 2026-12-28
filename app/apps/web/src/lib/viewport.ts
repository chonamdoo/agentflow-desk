import { useSyncExternalStore } from "react";
import {
  resolveResponsiveSnapshot,
  type ResponsiveSnapshot,
} from "./responsive-tier";

export interface Viewport {
  phone: boolean;
  drawerNav: boolean;
  railNav: boolean;
  sheetPanels: boolean;
}

const COARSE_QUERY = "(pointer: coarse)";

function readCoarse(): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return false;
  return window.matchMedia(COARSE_QUERY).matches;
}

function readWidth(): number {
  if (typeof window === "undefined") return 1440;
  return window.innerWidth;
}

function readHeight(): number {
  if (typeof window === "undefined") return 900;
  return window.innerHeight;
}

function readSnapshotKey(): string {
  return `${readWidth()}x${readHeight()}:${readCoarse() ? "1" : "0"}`;
}

function subscribeViewport(onChange: () => void): () => void {
  if (typeof window === "undefined") return () => {};
  window.addEventListener("resize", onChange);
  const coarseList =
    typeof window.matchMedia === "function" ? window.matchMedia(COARSE_QUERY) : null;
  coarseList?.addEventListener?.("change", onChange);
  return () => {
    window.removeEventListener("resize", onChange);
    coarseList?.removeEventListener?.("change", onChange);
  };
}

function subscribeWindowWidth(onChange: () => void): () => void {
  if (typeof window === "undefined") return () => {};
  window.addEventListener("resize", onChange);
  return () => window.removeEventListener("resize", onChange);
}

export function viewportFrom(flags: {
  phone: boolean;
  narrow: boolean;
  medium: boolean;
  coarse: boolean;
  shortLandscape?: boolean;
}): Viewport {
  const shortLandscape = Boolean(flags.shortLandscape);
  const phone = flags.phone || shortLandscape;
  const drawerNav = phone || (flags.narrow && flags.coarse);
  const railNav = !drawerNav && flags.medium && flags.coarse;
  return { phone, drawerNav, railNav, sheetPanels: drawerNav || railNav };
}

export function useWindowWidth(): number {
  return useSyncExternalStore(subscribeWindowWidth, readWidth, () => 1440);
}

export function useWindowHeight(): number {
  return useSyncExternalStore(subscribeWindowWidth, readHeight, () => 900);
}

export function useResponsiveSnapshot(): ResponsiveSnapshot {
  const key = useSyncExternalStore(subscribeViewport, readSnapshotKey, () => "1440x900:0");
  const [size = "1440x900", coarseFlag = "0"] = key.split(":");
  const [wStr = "1440", hStr = "900"] = size.split("x");
  const width = Number(wStr);
  const height = Number(hStr);
  return resolveResponsiveSnapshot({
    width: Number.isFinite(width) ? width : 1440,
    height: Number.isFinite(height) ? height : 900,
    coarse: coarseFlag === "1",
  });
}

export interface VirtualViewportState {
  readonly visualViewportHeight: number;
  readonly visualViewportOffsetTop: number;
  readonly keyboardOpen: boolean;
}

const VIRTUAL_KEYBOARD_THRESHOLD_PX = 120;
const VIRTUAL_VIEWPORT_MAX_SCALE = 1.05;
const VIRTUAL_VIEWPORT_THROTTLE_MS = 32;
const VIRTUAL_VIEWPORT_RECHECK_MS = 120;

const NON_TEXT_INPUT_TYPES = new Set([
  "button",
  "checkbox",
  "color",
  "file",
  "image",
  "radio",
  "range",
  "reset",
  "submit",
]);

const SERVER_VIRTUAL_VIEWPORT: VirtualViewportState = {
  visualViewportHeight: 900,
  visualViewportOffsetTop: 0,
  keyboardOpen: false,
};

function isEditableElement(el: EventTarget | null): boolean {
  if (!el || typeof HTMLElement === "undefined" || !(el instanceof HTMLElement)) return false;
  if (el.isContentEditable) return true;
  const tag = el.tagName.toUpperCase();
  if (tag === "SELECT") return !(el as HTMLSelectElement).disabled;
  if (tag === "TEXTAREA") {
    const textarea = el as HTMLTextAreaElement;
    return !textarea.disabled && !textarea.readOnly;
  }
  if (tag === "INPUT") {
    const input = el as HTMLInputElement;
    return (
      !input.disabled &&
      !input.readOnly &&
      !NON_TEXT_INPUT_TYPES.has(input.type.toLowerCase())
    );
  }
  return false;
}

function isEditableElementFocused(): boolean {
  if (typeof document === "undefined") return false;
  return isEditableElement(document.activeElement);
}

export function computeVirtualViewportState({
  innerHeight,
  visualHeight,
  visualOffsetTop = 0,
  restingHeight,
  editableFocused = false,
  scale,
  isPhoneOrCoarse,
}: {
  readonly innerHeight: number;
  readonly visualHeight: number;
  readonly visualOffsetTop?: number;
  readonly restingHeight?: number;
  readonly editableFocused?: boolean;
  readonly scale: number;
  readonly isPhoneOrCoarse: boolean;
}): VirtualViewportState {
  const safeInner = Number.isFinite(innerHeight) && innerHeight > 0 ? Math.round(innerHeight) : 900;
  const safeOffsetTop =
    Number.isFinite(visualOffsetTop) && visualOffsetTop > 0 ? Math.round(visualOffsetTop) : 0;
  if (!Number.isFinite(scale) || scale > VIRTUAL_VIEWPORT_MAX_SCALE) {
    return { visualViewportHeight: safeInner, visualViewportOffsetTop: 0, keyboardOpen: false };
  }
  const safeVisual =
    Number.isFinite(visualHeight) && visualHeight > 0
      ? Math.min(Math.round(visualHeight), safeInner)
      : safeInner;
  const safeResting =
    restingHeight !== undefined && Number.isFinite(restingHeight) && restingHeight > 0
      ? Math.max(Math.round(restingHeight), safeInner)
      : safeInner;
  const iosShrunk = safeInner - safeVisual >= VIRTUAL_KEYBOARD_THRESHOLD_PX;
  const androidShrunk =
    editableFocused && safeResting - safeVisual >= VIRTUAL_KEYBOARD_THRESHOLD_PX;
  const keyboardOpen = isPhoneOrCoarse && (iosShrunk || androidShrunk);
  return {
    visualViewportHeight: keyboardOpen ? safeVisual : safeInner,
    visualViewportOffsetTop: keyboardOpen ? safeOffsetTop : 0,
    keyboardOpen,
  };
}

let cachedVirtualViewport: VirtualViewportState = SERVER_VIRTUAL_VIEWPORT;
let vvRestingWidth: number | null = null;
let vvRestingHeight: number | null = null;
let vvSubscribers = new Set<() => void>();
let vvCleanup: (() => void) | null = null;
let vvThrottleTimer: ReturnType<typeof setTimeout> | null = null;
let vvRecheckTimer: ReturnType<typeof setTimeout> | null = null;
let vvLastEmitAt = 0;

function resolveRestingHeight(width: number, height: number): number {
  const safeWidth = Math.round(width);
  const safeHeight = Math.round(height);
  if (vvRestingWidth === null || vvRestingWidth !== safeWidth || vvRestingHeight === null) {
    vvRestingWidth = safeWidth;
    vvRestingHeight = safeHeight;
    return safeHeight;
  }
  if (safeHeight > vvRestingHeight) {
    vvRestingHeight = safeHeight;
  }
  return vvRestingHeight;
}

function sameVirtualViewport(a: VirtualViewportState, b: VirtualViewportState): boolean {
  return (
    a.visualViewportHeight === b.visualViewportHeight &&
    a.visualViewportOffsetTop === b.visualViewportOffsetTop &&
    a.keyboardOpen === b.keyboardOpen
  );
}

function readVirtualViewportRaw(): VirtualViewportState {
  if (typeof window === "undefined") return SERVER_VIRTUAL_VIEWPORT;
  const vv = window.visualViewport;
  const width = readWidth();
  const height = readHeight();
  const coarse = readCoarse();
  const editableFocused = isEditableElementFocused();
  const restingHeight = resolveRestingHeight(width, height);
  const snapshot = resolveResponsiveSnapshot({ width, height, coarse });
  return computeVirtualViewportState({
    innerHeight: height,
    visualHeight: vv ? vv.height : height,
    visualOffsetTop: vv ? vv.offsetTop : 0,
    restingHeight,
    editableFocused,
    scale: vv ? vv.scale : 1,
    isPhoneOrCoarse: snapshot.isPhone || coarse,
  });
}

function flushVirtualViewport() {
  vvLastEmitAt = Date.now();
  const next = readVirtualViewportRaw();
  if (sameVirtualViewport(next, cachedVirtualViewport)) {
    return;
  }
  cachedVirtualViewport = next;
  for (const listener of vvSubscribers) {
    listener();
  }
}

function scheduleVirtualViewportCheck(withRecheck: boolean) {
  const elapsed = Date.now() - vvLastEmitAt;
  if (elapsed >= VIRTUAL_VIEWPORT_THROTTLE_MS) {
    flushVirtualViewport();
  } else if (vvThrottleTimer === null) {
    vvThrottleTimer = setTimeout(() => {
      vvThrottleTimer = null;
      flushVirtualViewport();
    }, VIRTUAL_VIEWPORT_THROTTLE_MS - elapsed);
  }
  if (withRecheck) {
    if (vvRecheckTimer !== null) clearTimeout(vvRecheckTimer);
    vvRecheckTimer = setTimeout(() => {
      vvRecheckTimer = null;
      flushVirtualViewport();
    }, VIRTUAL_VIEWPORT_RECHECK_MS);
  }
}

function subscribeVirtualViewport(onChange: () => void): () => void {
  if (typeof window === "undefined") return () => {};
  vvSubscribers.add(onChange);
  if (!vvCleanup) {
    cachedVirtualViewport = readVirtualViewportRaw();
    const vv = window.visualViewport;
    const onResize = () => scheduleVirtualViewportCheck(true);
    const onScroll = () => scheduleVirtualViewportCheck(false);
    const onFocusIn = () => scheduleVirtualViewportCheck(true);
    const onFocusOut = (event: FocusEvent) => {
      if (isEditableElement(event.relatedTarget)) return;
      scheduleVirtualViewportCheck(true);
    };
    const coarseList =
      typeof window.matchMedia === "function" ? window.matchMedia(COARSE_QUERY) : null;
    vv?.addEventListener("resize", onResize);
    vv?.addEventListener("scroll", onScroll);
    window.addEventListener("resize", onResize);
    coarseList?.addEventListener?.("change", onResize);
    document.addEventListener("focusin", onFocusIn, true);
    document.addEventListener("focusout", onFocusOut, true);
    vvCleanup = () => {
      vv?.removeEventListener("resize", onResize);
      vv?.removeEventListener("scroll", onScroll);
      window.removeEventListener("resize", onResize);
      coarseList?.removeEventListener?.("change", onResize);
      document.removeEventListener("focusin", onFocusIn, true);
      document.removeEventListener("focusout", onFocusOut, true);
      if (vvThrottleTimer !== null) {
        clearTimeout(vvThrottleTimer);
        vvThrottleTimer = null;
      }
      if (vvRecheckTimer !== null) {
        clearTimeout(vvRecheckTimer);
        vvRecheckTimer = null;
      }
      vvRestingWidth = null;
      vvRestingHeight = null;
    };
  }
  return () => {
    vvSubscribers.delete(onChange);
    if (vvSubscribers.size === 0 && vvCleanup) {
      vvCleanup();
      vvCleanup = null;
    }
  };
}

function getVirtualViewportSnapshot(): VirtualViewportState {
  if (typeof window === "undefined") return SERVER_VIRTUAL_VIEWPORT;
  if (vvCleanup !== null) return cachedVirtualViewport;
  const next = readVirtualViewportRaw();
  if (!sameVirtualViewport(next, cachedVirtualViewport)) {
    cachedVirtualViewport = next;
  }
  return cachedVirtualViewport;
}

export function useVirtualViewport(): VirtualViewportState {
  return useSyncExternalStore(
    subscribeVirtualViewport,
    getVirtualViewportSnapshot,
    () => SERVER_VIRTUAL_VIEWPORT,
  );
}

export function useViewport(): Viewport {
  const snapshot = useResponsiveSnapshot();
  return {
    phone: snapshot.isPhone,
    drawerNav: snapshot.drawerNav,
    railNav: snapshot.railNav,
    sheetPanels: snapshot.sheetPanels,
  };
}

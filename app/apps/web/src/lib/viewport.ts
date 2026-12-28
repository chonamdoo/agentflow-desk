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
  readonly keyboardOpen: boolean;
}

const VIRTUAL_KEYBOARD_THRESHOLD_PX = 120;
const VIRTUAL_VIEWPORT_MAX_SCALE = 1.05;
const VIRTUAL_VIEWPORT_THROTTLE_MS = 32;
const VIRTUAL_VIEWPORT_RECHECK_MS = 120;

const SERVER_VIRTUAL_VIEWPORT: VirtualViewportState = {
  visualViewportHeight: 900,
  keyboardOpen: false,
};

export function computeVirtualViewportState({
  innerHeight,
  visualHeight,
  scale,
  isPhoneOrCoarse,
}: {
  readonly innerHeight: number;
  readonly visualHeight: number;
  readonly scale: number;
  readonly isPhoneOrCoarse: boolean;
}): VirtualViewportState {
  const safeInner = Number.isFinite(innerHeight) && innerHeight > 0 ? Math.round(innerHeight) : 900;
  if (!Number.isFinite(scale) || scale > VIRTUAL_VIEWPORT_MAX_SCALE) {
    return { visualViewportHeight: safeInner, keyboardOpen: false };
  }
  const safeVisual =
    Number.isFinite(visualHeight) && visualHeight > 0
      ? Math.min(Math.round(visualHeight), safeInner)
      : safeInner;
  const keyboardOpen =
    isPhoneOrCoarse && safeInner - safeVisual >= VIRTUAL_KEYBOARD_THRESHOLD_PX;
  return {
    visualViewportHeight: keyboardOpen ? safeVisual : safeInner,
    keyboardOpen,
  };
}

function readVirtualViewportRaw(): VirtualViewportState {
  if (typeof window === "undefined") return SERVER_VIRTUAL_VIEWPORT;
  const vv = window.visualViewport;
  const width = readWidth();
  const height = readHeight();
  const coarse = readCoarse();
  const snapshot = resolveResponsiveSnapshot({ width, height, coarse });
  return computeVirtualViewportState({
    innerHeight: height,
    visualHeight: vv ? vv.height : height,
    scale: vv ? vv.scale : 1,
    isPhoneOrCoarse: snapshot.isPhone || coarse,
  });
}

let cachedVirtualViewport: VirtualViewportState = SERVER_VIRTUAL_VIEWPORT;
let vvSubscribers = new Set<() => void>();
let vvCleanup: (() => void) | null = null;
let vvThrottleTimer: ReturnType<typeof setTimeout> | null = null;
let vvRecheckTimer: ReturnType<typeof setTimeout> | null = null;
let vvLastEmitAt = 0;

function flushVirtualViewport() {
  vvLastEmitAt = Date.now();
  const next = readVirtualViewportRaw();
  if (
    next.visualViewportHeight === cachedVirtualViewport.visualViewportHeight &&
    next.keyboardOpen === cachedVirtualViewport.keyboardOpen
  ) {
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
    const onFocusChange = () => scheduleVirtualViewportCheck(true);
    const coarseList =
      typeof window.matchMedia === "function" ? window.matchMedia(COARSE_QUERY) : null;
    vv?.addEventListener("resize", onResize);
    vv?.addEventListener("scroll", onScroll);
    window.addEventListener("resize", onResize);
    coarseList?.addEventListener?.("change", onResize);
    document.addEventListener("focusin", onFocusChange, true);
    document.addEventListener("focusout", onFocusChange, true);
    vvCleanup = () => {
      vv?.removeEventListener("resize", onResize);
      vv?.removeEventListener("scroll", onScroll);
      window.removeEventListener("resize", onResize);
      coarseList?.removeEventListener?.("change", onResize);
      document.removeEventListener("focusin", onFocusChange, true);
      document.removeEventListener("focusout", onFocusChange, true);
      if (vvThrottleTimer !== null) {
        clearTimeout(vvThrottleTimer);
        vvThrottleTimer = null;
      }
      if (vvRecheckTimer !== null) {
        clearTimeout(vvRecheckTimer);
        vvRecheckTimer = null;
      }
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
  const next = readVirtualViewportRaw();
  if (
    next.visualViewportHeight !== cachedVirtualViewport.visualViewportHeight ||
    next.keyboardOpen !== cachedVirtualViewport.keyboardOpen
  ) {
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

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

export function useViewport(): Viewport {
  const snapshot = useResponsiveSnapshot();
  return {
    phone: snapshot.isPhone,
    drawerNav: snapshot.drawerNav,
    railNav: snapshot.railNav,
    sheetPanels: snapshot.sheetPanels,
  };
}

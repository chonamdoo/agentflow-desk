import { useSyncExternalStore } from "react";

/**
 * Responsive layout modes (§13). The desktop layout is unchanged, including narrow desktop
 * windows with a mouse; below it:
 * - phones (< 768 px) and portrait touch tablets (< 1024 px) get the sidebar as a slide-out
 *   drawer;
 * - touch tablets in landscape (1024–1279 px, coarse pointer) keep a slim icon rail;
 * - in both, the right panel opens as an overlay sheet instead of squeezing the transcript.
 */
export interface Viewport {
  /** Narrower than 768 px. */
  phone: boolean;
  /** The sidebar lives in a drawer opened from a menu button. */
  drawerNav: boolean;
  /** The sidebar is shown as the icon rail; expanding it opens the drawer. */
  railNav: boolean;
  /** The right panel opens as an overlay sheet. */
  sheetPanels: boolean;
}

const QUERIES = {
  phone: "(max-width: 767.98px)",
  narrow: "(max-width: 1023.98px)",
  medium: "(max-width: 1279.98px)",
  coarse: "(pointer: coarse)",
  shortLandscape: "(max-height: 479.98px)",
} as const;

type Key = keyof typeof QUERIES;

function matches(key: Key): boolean {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return false;
  return window.matchMedia(QUERIES[key]).matches;
}

function read(): string {
  return (Object.keys(QUERIES) as Key[]).map((k) => (matches(k) ? "1" : "0")).join("");
}

function subscribe(onChange: () => void): () => void {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return () => {};
  const lists = Object.values(QUERIES).map((q) => window.matchMedia(q));
  for (const list of lists) list.addEventListener?.("change", onChange);
  return () => {
    for (const list of lists) list.removeEventListener?.("change", onChange);
  };
}

/** Derive the layout modes from the media query results. */
export function viewportFrom(
  flags: Omit<Record<Key, boolean>, "shortLandscape"> & { shortLandscape?: boolean },
): Viewport {
  const shortLandscape = Boolean(flags.shortLandscape);
  const phone = flags.phone || shortLandscape;
  const drawerNav = phone || (flags.narrow && flags.coarse);
  const railNav = !drawerNav && flags.medium && flags.coarse;
  return { phone, drawerNav, railNav, sheetPanels: drawerNav || railNav };
}

function readWindowWidth(): number {
  if (typeof window === "undefined") return 1440;
  return window.innerWidth;
}

function subscribeWindowWidth(onChange: () => void): () => void {
  if (typeof window === "undefined") return () => {};
  window.addEventListener("resize", onChange);
  return () => window.removeEventListener("resize", onChange);
}

export function useWindowWidth(): number {
  return useSyncExternalStore(subscribeWindowWidth, readWindowWidth, () => 1440);
}

/** The current layout modes, updated as the window resizes or rotates. */
export function useViewport(): Viewport {
  const key = useSyncExternalStore(subscribe, read, () => "00000");
  const [phone, narrow, medium, coarse, shortLandscape] = [...key].map(
    (c) => c === "1",
  ) as boolean[];
  return viewportFrom({
    phone: Boolean(phone),
    narrow: Boolean(narrow),
    medium: Boolean(medium),
    coarse: Boolean(coarse),
    shortLandscape: Boolean(shortLandscape),
  });
}

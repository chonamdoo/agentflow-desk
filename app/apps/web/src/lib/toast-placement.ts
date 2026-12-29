import { type RefObject, useEffect } from "react";
import type { ToasterProps } from "sonner";
import { useUiStore } from "@/stores/ui";

/** Where the composer's box is on screen, in viewport pixels, with the viewport it was measured in. */
export interface ComposerBounds {
  top: number;
  left: number;
  right: number;
  viewportWidth: number;
  viewportHeight: number;
}

// Where the toaster draws toasts (its defaults): a 356 px column 24 px in from the corner, or
// full width 16 px from the edges on narrow screens (at 600 px and below, decided by its CSS).
const TOAST_WIDTH = 356;
const OFFSET = 24;
const MOBILE_OFFSET = 16;
/** Space between a lifted toast and the top of the composer. */
const GAP = 8;
const COMPACT_TOP_MIN_CLEARANCE = 156;

export interface ToasterLayout extends Pick<ToasterProps, "position" | "offset" | "mobileOffset"> {
  compactTop: boolean;
}

export function toasterLayout(
  composer: ComposerBounds | null,
  question: ComposerBounds | null = null,
): ToasterLayout {
  if (!question) {
    return { position: "bottom-right", compactTop: false, ...toasterOffsets(composer) };
  }
  const obstacleTop = Math.min(composer?.top ?? question.top, question.top);
  const obstacleLeft = Math.min(composer?.left ?? question.left, question.left);
  const obstacleRight = Math.max(composer?.right ?? question.right, question.right);
  const columnLeft = question.viewportWidth - OFFSET - TOAST_WIDTH;
  const beside =
    question.viewportWidth > 600 &&
    (obstacleRight <= columnLeft || obstacleLeft >= columnLeft + TOAST_WIDTH);
  if (beside) {
    return { position: "bottom-right", compactTop: false };
  }
  if (obstacleTop >= COMPACT_TOP_MIN_CLEARANCE) {
    const lifted = Math.max(0, question.viewportHeight - obstacleTop) + GAP;
    return {
      position: "bottom-right",
      compactTop: false,
      mobileOffset: { bottom: Math.max(MOBILE_OFFSET, lifted) },
      offset: { bottom: Math.max(OFFSET, lifted) },
    };
  }
  return {
    position: "top-right",
    compactTop: true,
    offset: { top: 0, right: 0 },
    mobileOffset: { top: 0, left: 0, right: 0 },
  };
}

/**
 * The toaster's bottom offsets that keep toasts clear of the composer (§13), for toasts in the
 * bottom-right corner. Narrow screens show toasts full width, so they always sit above the
 * composer. Wider ones lift them only when the toast column would overlap the composer, so a
 * composer beside the column (a wide desktop window) leaves toasts in the corner. Without a
 * composer on screen, toasts keep the default offsets.
 */
export function toasterOffsets(
  composer: ComposerBounds | null,
): Pick<ToasterProps, "offset" | "mobileOffset"> {
  if (!composer) return {};
  const lifted = Math.max(0, composer.viewportHeight - composer.top) + GAP;
  const columnLeft = composer.viewportWidth - OFFSET - TOAST_WIDTH;
  const beside = composer.right <= columnLeft || composer.left >= columnLeft + TOAST_WIDTH;
  return {
    mobileOffset: { bottom: Math.max(MOBILE_OFFSET, lifted) },
    ...(beside ? {} : { offset: { bottom: Math.max(OFFSET, lifted) } }),
  };
}

export function measureElementBounds(box: HTMLElement): ComposerBounds | null {
  const r = box.getBoundingClientRect();
  if (r.width === 0 || r.height === 0) return null;
  return {
    top: Math.round(r.top),
    left: Math.round(r.left),
    right: Math.round(r.right),
    viewportWidth: window.innerWidth,
    viewportHeight: window.innerHeight,
  };
}

function measure(box: HTMLElement): ComposerBounds | null {
  return measureElementBounds(box);
}

/**
 * Publish where the composer's `box` is, so the toaster can keep toasts off it. Cleared when the
 * composer goes away.
 *
 * The box moves whenever the layout around it changes size, often while keeping its own size:
 * the right panel opening or closing re-centres it, the terminal drawer or a banner pushes it up
 * or down, the sidebar resizes. The shell is a flex layout that fills the window, so every such
 * move resizes one of the box's ancestors. The box and each of its ancestors are watched (plus
 * the window), and the box is measured again whenever any of them changes size.
 */
export function useComposerBounds(box: RefObject<HTMLElement | null>): void {
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const { setComposerBounds } = useUiStore.getState();
    const publish = () => setComposerBounds(measure(el));
    publish();
    const observer = new ResizeObserver(publish);
    for (let node: Element | null = el; node; node = node.parentElement) observer.observe(node);
    window.addEventListener("resize", publish);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", publish);
      setComposerBounds(null);
    };
  }, [box]);
}

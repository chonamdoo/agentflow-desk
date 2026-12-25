const OPEN_MODAL_SELECTOR =
  '[role="dialog"]:not([data-state="closed"]), [role="alertdialog"]:not([data-state="closed"]), [aria-modal="true"]:not([data-state="closed"])';

export type SafelyFocusable<T extends HTMLElement = HTMLElement> = T & {
  readonly __safelyFocusable: true;
};

export function hasOpenModalDialog(inside: Element | null = null): boolean {
  if (typeof document === "undefined") return false;
  return [...document.querySelectorAll(OPEN_MODAL_SELECTOR)].some(
    (modal) => !modal.contains(inside),
  );
}

export function isSafelyFocusable<T extends HTMLElement>(el: T | null): el is SafelyFocusable<T> {
  if (!el?.isConnected) return false;
  if (el.matches(":disabled") || el.getAttribute("aria-disabled") === "true") return false;
  if (el.closest('[inert], [hidden], [aria-hidden="true"]')) return false;
  const checkVisibility: ((options?: { visibilityProperty?: boolean }) => boolean) | undefined =
    el.checkVisibility;
  if (typeof checkVisibility === "function") {
    if (!checkVisibility.call(el, { visibilityProperty: true })) return false;
  } else if (typeof window !== "undefined") {
    for (let node: HTMLElement | null = el; node; node = node.parentElement) {
      if (node.hidden) return false;
      const style = window.getComputedStyle(node);
      if (style.display === "none" || style.visibility === "hidden") return false;
    }
  }
  return true;
}

export function isFocusLostToDocument(): boolean {
  if (typeof document === "undefined") return false;
  const active = document.activeElement;
  return active === null || active === document.body || active === document.documentElement;
}

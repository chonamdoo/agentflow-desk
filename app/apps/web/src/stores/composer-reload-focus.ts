const FOCUS_KEY = "agentflow.composer-focus";

type FocusMark = { key: string; path: string };

function read(): FocusMark | null {
  try {
    const raw = window.sessionStorage.getItem(FOCUS_KEY);
    if (!raw) return null;
    const mark = JSON.parse(raw) as Partial<FocusMark>;
    return typeof mark.key === "string" && typeof mark.path === "string"
      ? { key: mark.key, path: mark.path }
      : null;
  } catch {
    return null;
  }
}

function write(mark: FocusMark | null): void {
  try {
    if (mark === null) window.sessionStorage.removeItem(FOCUS_KEY);
    else window.sessionStorage.setItem(FOCUS_KEY, JSON.stringify(mark));
  } catch {
    return;
  }
}

function reloaded(): boolean {
  if (typeof performance === "undefined" || typeof performance.getEntriesByType !== "function") {
    return false;
  }
  const nav = performance.getEntriesByType("navigation")[0] as
    | PerformanceNavigationTiming
    | undefined;
  return nav?.type === "reload";
}

function snapshot(): FocusMark | null {
  if (typeof window === "undefined") return null;
  const mark = read();
  write(null);
  return reloaded() && mark?.path === window.location.pathname ? mark : null;
}

let pending: FocusMark | null = snapshot();

export function rememberComposerFocus(draftKey: string): void {
  write({ key: draftKey, path: window.location.pathname });
}

export function forgetComposerFocus(draftKey: string): void {
  if (document.visibilityState === "hidden" || !document.hasFocus()) return;
  if (read()?.key === draftKey) write(null);
}

export function forgetAllComposerFocus(): void {
  pending = null;
  write(null);
}

export function reloadFocusPending(draftKey: string): boolean {
  if (!pending) return false;
  if (pending.path !== window.location.pathname) {
    pending = null;
    return false;
  }
  return pending.key === draftKey;
}

export function consumeReloadFocus(): void {
  pending = null;
}

export function expireReloadFocus(): void {
  pending = null;
}

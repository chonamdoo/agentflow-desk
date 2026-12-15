const FOCUS_KEY = "agentflow.composer-focus";

let restored = false;

function read(): string | null {
  try {
    return window.sessionStorage.getItem(FOCUS_KEY);
  } catch {
    return null;
  }
}

function write(value: string | null): void {
  try {
    if (value === null) window.sessionStorage.removeItem(FOCUS_KEY);
    else window.sessionStorage.setItem(FOCUS_KEY, value);
  } catch {
    restored = true;
  }
}

export function rememberComposerFocus(draftKey: string): void {
  write(draftKey);
}

export function forgetComposerFocus(draftKey: string): void {
  if (document.visibilityState === "hidden" || !document.hasFocus()) return;
  if (read() === draftKey) write(null);
}

function reloaded(): boolean {
  const entries =
    typeof performance.getEntriesByType === "function"
      ? performance.getEntriesByType("navigation")
      : [];
  const nav = entries[0] as PerformanceNavigationTiming | undefined;
  return nav?.type === "reload";
}

export function reloadFocusPending(draftKey: string): boolean {
  return !restored && reloaded() && read() === draftKey;
}

export function consumeReloadFocus(): void {
  restored = true;
}

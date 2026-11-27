/** Keyboard shortcuts: one registry for binding, the help dialog and Settings. */

export type ShortcutId =
  | "palette"
  | "sidebar"
  | "rightPanel"
  | "terminal"
  | "inbox"
  | "orchestrator"
  | "settings"
  | "theme"
  | "help"
  | "send"
  | "newline"
  | "stop"
  | "dictate"
  | "focusComposer"
  | "modelPicker"
  | "tab1"
  | "tab2"
  | "tab3"
  | "tab4"
  | "tab5"
  | "tab6";

export interface Shortcut {
  id: ShortcutId;
  combo: string;
  label: string;
  group: "General" | "Navigation" | "Composer" | "Panels";
}

export const SHORTCUTS: Shortcut[] = [
  { id: "palette", combo: "mod+k", label: "Command palette", group: "General" },
  { id: "help", combo: "shift+?", label: "Keyboard shortcuts", group: "General" },
  { id: "theme", combo: "mod+shift+l", label: "Toggle light / dark", group: "General" },
  { id: "settings", combo: "mod+,", label: "Settings", group: "General" },
  { id: "orchestrator", combo: "alt+o", label: "Go to orchestrator", group: "Navigation" },
  { id: "inbox", combo: "alt+i", label: "Go to inbox", group: "Navigation" },
  { id: "sidebar", combo: "mod+b", label: "Toggle sidebar", group: "Panels" },
  { id: "rightPanel", combo: "mod+\\", label: "Toggle right panel", group: "Panels" },
  { id: "terminal", combo: "mod+j", label: "Toggle terminal drawer", group: "Panels" },
  { id: "tab1", combo: "alt+1", label: "Diff tab", group: "Panels" },
  { id: "tab2", combo: "alt+2", label: "Files tab", group: "Panels" },
  { id: "tab3", combo: "alt+3", label: "Browser tab", group: "Panels" },
  { id: "tab4", combo: "alt+4", label: "Terminal tab", group: "Panels" },
  { id: "tab5", combo: "alt+5", label: "Issue / PR tab", group: "Panels" },
  { id: "tab6", combo: "alt+6", label: "Details tab", group: "Panels" },
  { id: "focusComposer", combo: "/", label: "Focus the composer", group: "Composer" },
  { id: "send", combo: "enter", label: "Send (queue while running)", group: "Composer" },
  { id: "newline", combo: "shift+enter", label: "New line", group: "Composer" },
  { id: "stop", combo: "mod+.", label: "Stop the running turn", group: "Composer" },
  { id: "dictate", combo: "mod+shift+m", label: "Start / stop dictation", group: "Composer" },
  { id: "modelPicker", combo: "alt+m", label: "Choose model and effort", group: "Composer" },
];

export const GLOBAL_HALT_COMBO = "ctrl+alt+mod+.";

export interface NavigatorPlatformLike {
  userAgentData?: { platform?: string };
  platform?: string;
  userAgent?: string;
}

const MAC_PLATFORM_RE = /Mac|iPhone|iPad|iPod/i;

export function isMacPlatform(nav?: NavigatorPlatformLike | null): boolean {
  const source: NavigatorPlatformLike | null =
    nav === undefined
      ? typeof navigator !== "undefined"
        ? (navigator as NavigatorPlatformLike)
        : null
      : nav;
  if (!source) return false;
  const candidate = source.userAgentData?.platform || source.platform || source.userAgent || "";
  return MAC_PLATFORM_RE.test(candidate);
}

export const isMac = isMacPlatform();

export interface ComboFormatOptions {
  mac?: boolean;
}

export function formatComboParts(combo: string, options?: ComboFormatOptions): string[] {
  const mac = options?.mac ?? isMacPlatform();
  const rawParts = combo.split("+");
  const out: string[] = [];
  for (const raw of rawParts) {
    const part = raw.toLowerCase();
    let token: string;
    if (part === "mod") token = mac ? "⌘" : "Ctrl";
    else if (part === "ctrl") token = mac ? "⌃" : "Ctrl";
    else if (part === "shift") token = mac ? "⇧" : "Shift";
    else if (part === "alt") token = mac ? "⌥" : "Alt";
    else token = raw.charAt(0).toUpperCase() + raw.slice(1);
    if (!mac && token === "Ctrl" && out.includes("Ctrl")) continue;
    out.push(token);
  }
  return out;
}

/** Human label for a combo, e.g. `Ctrl+Shift+L`, `⌘⇧L`, `⌃⌥⌘.`, or `Ctrl+Alt+.`. */
export function formatCombo(combo: string, options?: ComboFormatOptions): string {
  const mac = options?.mac ?? isMacPlatform();
  const parts = formatComboParts(combo, { mac });
  return parts.join(mac ? "" : "+");
}

/** Does a keyboard event match a combo like `mod+shift+l`? */
export function matchesCombo(
  e: Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "shiftKey" | "altKey" | "code">,
  combo: string,
  options?: ComboFormatOptions,
): boolean {
  const mac = options?.mac ?? isMacPlatform();
  const parts = combo.toLowerCase().split("+");
  const key = parts.at(-1) ?? "";
  const modifiers = parts.slice(0, -1);
  const wantMod = modifiers.includes("mod");
  const wantCtrl = modifiers.includes("ctrl");
  const wantShift = modifiers.includes("shift");
  const wantAlt = modifiers.includes("alt");
  const modPressed = mac ? e.metaKey : e.ctrlKey;
  if (wantMod !== modPressed) return false;
  if (wantCtrl && !e.ctrlKey) return false;
  if (!wantMod && !wantCtrl && (e.ctrlKey || e.metaKey)) return false;
  if (wantAlt !== e.altKey) return false;
  if (key.length === 1 && !/[a-z0-9]/.test(key)) {
    return e.key === key || (key === "\\" && e.code === "Backslash");
  }
  if (wantShift !== e.shiftKey) return false;
  if (/^[0-9]$/.test(key)) return e.code === `Digit${key}` || e.key === key;
  return (e.key === " " ? "space" : e.key.toLowerCase()) === key;
}

export function shortcut(id: ShortcutId): Shortcut {
  const s = SHORTCUTS.find((x) => x.id === id);
  if (!s) throw new Error(`Unknown shortcut ${id}`);
  return s;
}

/**
 * Whether a combo leaves typing alone: it holds Ctrl/⌘ or Alt, or is a function key (F1–F24).
 * Shift alone doesn't count (Shift+A types "A"); a combo like `space`, `a` or `enter` would take
 * that key over in every text field.
 */
export function leavesTypingAlone(combo: string): boolean {
  const parts = combo.toLowerCase().split("+");
  if (parts.includes("mod") || parts.includes("alt")) return true;
  return /^f([1-9]|1[0-9]|2[0-4])$/.test(parts.at(-1) ?? "");
}

/** True when focus is in a text field, where single-key shortcuts must not fire. */
export function isTyping(target: EventTarget | null): boolean {
  const el = target as HTMLElement | null;
  if (!el) return false;
  return (
    el.isContentEditable ||
    ["INPUT", "TEXTAREA", "SELECT"].includes(el.tagName) ||
    Boolean(el.closest?.(".cm-editor, .xterm"))
  );
}

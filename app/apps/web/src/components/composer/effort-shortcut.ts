import type { ReasoningEffort } from "@codeden/contracts";
import { hasOpenModalDialog } from "@/lib/focus-safety";
import { type ComboFormatOptions, formatCombo } from "@/lib/shortcuts";
import { sortEfforts } from "./model-picker/logic";

export type EffortOverlayOwner = "none" | "modal" | "picker" | "suggest" | "question";

const OPEN_PICKER_SELECTOR = [
  '[role="menu"]:not([data-state="closed"])',
  '[role="listbox"]:not([data-state="closed"])',
  '[data-slot="popover-content"][data-state="open"]',
  '[data-slot="dropdown-menu-content"][data-state="open"]',
  '[data-testid="model-picker"][data-state="open"]',
  '[data-radix-popper-content-wrapper] [data-state="open"]',
].join(", ");

export function detectEffortOverlayOwner(suggestionsOpen: boolean): EffortOverlayOwner {
  if (hasOpenModalDialog()) return "modal";
  if (suggestionsOpen) return "suggest";
  if (typeof document !== "undefined") {
    const questionDock = document.querySelector<HTMLElement>(
      '[data-testid="nara-question-dock"]:not([data-question-dock-expanded="false"])',
    );
    if (questionDock) return "question";
    if (document.querySelector(OPEN_PICKER_SELECTOR)) return "picker";
  }
  return "none";
}

export interface EffortKeyEventLike {
  readonly key: string;
  readonly shiftKey: boolean;
  readonly ctrlKey: boolean;
  readonly metaKey: boolean;
  readonly altKey: boolean;
  readonly repeat?: boolean;
  readonly defaultPrevented?: boolean;
  readonly isComposing?: boolean;
  readonly keyCode?: number;
  readonly getModifierState?: (keyArg: string) => boolean;
}

export interface EffortCycleContext {
  readonly focused: boolean;
  readonly overlayOwner: EffortOverlayOwner;
  readonly imeComposing: boolean;
  readonly locked: boolean;
  readonly rawTextLength: number;
  readonly attachmentCount: number;
  readonly pendingAttachmentCount: number;
  readonly selectionCollapsed: boolean;
  readonly pendingChange: boolean;
  readonly levels: readonly ReasoningEffort[];
  readonly currentEffort: ReasoningEffort | null;
}

export function getEffortShortcutLabel(options?: ComboFormatOptions): string {
  return formatCombo("shift+arrowup", options);
}

export function isExactShiftArrowUp(event: EffortKeyEventLike): boolean {
  if (event.defaultPrevented || event.repeat) return false;
  if (event.isComposing || event.keyCode === 229 || event.key === "Process") return false;
  if (event.getModifierState?.("AltGraph")) return false;
  if (event.key !== "ArrowUp") return false;
  if (!event.shiftKey) return false;
  if (event.ctrlKey || event.metaKey || event.altKey) return false;
  return true;
}

export function canCycleEffort(ctx: EffortCycleContext): boolean {
  if (!ctx.focused) return false;
  if (ctx.overlayOwner !== "none") return false;
  if (ctx.imeComposing) return false;
  if (ctx.locked) return false;
  if (ctx.pendingChange) return false;
  if (ctx.rawTextLength > 0) return false;
  if (ctx.attachmentCount > 0) return false;
  if (ctx.pendingAttachmentCount > 0) return false;
  if (!ctx.selectionCollapsed) return false;
  const ordered = sortEfforts(ctx.levels);
  if (ordered.length < 2) return false;
  if (ctx.currentEffort === null || !ordered.includes(ctx.currentEffort)) return false;
  return true;
}

export function nextEffortLevel(
  levels: readonly ReasoningEffort[],
  current: ReasoningEffort | null,
): ReasoningEffort | null {
  const ordered = sortEfforts(levels);
  if (ordered.length < 2 || current === null) return null;
  const index = ordered.indexOf(current);
  if (index < 0) return null;
  return ordered[(index + 1) % ordered.length] ?? null;
}

export interface EffortCycleToken {
  readonly targetKey: string;
  readonly generation: number;
  readonly requestId: number;
}

export interface EffortCycleGuard {
  syncTarget: (targetKey: string) => void;
  beginPress: () => EffortCycleToken | null;
  releaseKey: () => void;
  blur: () => void;
  isCurrent: (token: EffortCycleToken, liveTargetKey?: string) => boolean;
  settle: (token: EffortCycleToken) => void;
  isPending: () => boolean;
  isHeld: () => boolean;
  currentGeneration: () => number;
}

export function createEffortCycleGuard(initialTargetKey = ""): EffortCycleGuard {
  let targetKey = initialTargetKey;
  let generation = 0;
  let nextRequestId = 1;
  let held = false;
  let pending: EffortCycleToken | null = null;

  return {
    syncTarget(nextTargetKey: string) {
      if (nextTargetKey === targetKey) return;
      targetKey = nextTargetKey;
      generation += 1;
      pending = null;
    },
    beginPress(): EffortCycleToken | null {
      if (held || pending !== null) return null;
      held = true;
      const token: EffortCycleToken = {
        targetKey,
        generation,
        requestId: nextRequestId,
      };
      nextRequestId += 1;
      pending = token;
      return token;
    },
    releaseKey() {
      held = false;
    },
    blur() {
      held = false;
    },
    isCurrent(token: EffortCycleToken, liveTargetKey?: string): boolean {
      if (liveTargetKey !== undefined && token.targetKey !== liveTargetKey) {
        return false;
      }
      return (
        pending !== null &&
        pending.requestId === token.requestId &&
        token.targetKey === targetKey &&
        token.generation === generation
      );
    },
    settle(token: EffortCycleToken) {
      if (
        pending !== null &&
        pending.requestId === token.requestId &&
        pending.generation === token.generation
      ) {
        pending = null;
      }
    },
    isPending(): boolean {
      return pending !== null;
    },
    isHeld(): boolean {
      return held;
    },
    currentGeneration(): number {
      return generation;
    },
  };
}

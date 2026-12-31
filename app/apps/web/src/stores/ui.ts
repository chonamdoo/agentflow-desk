import { create } from "zustand";
import type { ComposerBounds } from "@/lib/toast-placement";

/** The handoff dialog (§9): the session to hand off and, when chosen already, the provider. */
export interface HandoffTarget {
  sessionId: string;
  provider: string | null;
}

/**
 * The review dialog (§9): the session whose changes another agent reviews and, when chosen
 * already, the reviewer's provider.
 */
export interface ReviewTarget {
  sessionId: string;
  provider: string | null;
}

export interface ForkConfirmTarget {
  sessionId: string;
  turnId: string | null;
}

export interface VisibleQuestion {
  sessionId: string;
  requestId: string;
}

export type AccountBlockedCode =
  | "account_unavailable"
  | "account_login_required"
  | "account_identity_unverified";

interface UiState {
  paletteOpen: boolean;
  paletteReturnFocus: HTMLElement | null;
  /** The open handoff dialog, or null. */
  handoff: HandoffTarget | null;
  review: ReviewTarget | null;
  forkConfirm: ForkConfirmTarget | null;
  worktreeRemovalSessionId: string | null;
  addProjectOpen: boolean;
  shortcutsOpen: boolean;
  stopAllOpen: boolean;
  usageOverlayOpen: boolean;
  accountPickerRequest: { sessionId: string; n: number } | null;
  accountBlocked: Readonly<
    Record<string, { accountId: string | null; at: number; code?: AccountBlockedCode }>
  >;
  /** The sidebar drawer on phones and tablets. */
  navOpen: boolean;
  mobileSubpageOpen: boolean;
  sidebarFilterPending: boolean;
  /** Where the composer on screen is (toasts are lifted clear of it), or null without one. */
  composerBounds: ComposerBounds | null;
  questionBounds: ComposerBounds | null;
  visibleQuestion: VisibleQuestion | null;
  setPaletteOpen: (open: boolean, returnFocusTarget?: HTMLElement | null) => void;
  clearPaletteReturnFocus: () => void;
  /** Open the handoff dialog for a session, optionally with a provider chosen; null closes it. */
  setHandoff: (target: HandoffTarget | null) => void;
  setReview: (target: ReviewTarget | null) => void;
  setForkConfirm: (target: ForkConfirmTarget | null) => void;
  setWorktreeRemovalSessionId: (sessionId: string | null) => void;
  setAddProjectOpen: (open: boolean) => void;
  setShortcutsOpen: (open: boolean) => void;
  setStopAllOpen: (open: boolean) => void;
  setUsageOverlayOpen: (open: boolean) => void;
  requestAccountPicker: (sessionId: string) => void;
  setAccountBlocked: (
    sessionId: string,
    accountId: string | null | undefined,
    code?: AccountBlockedCode,
  ) => void;
  setNavOpen: (open: boolean) => void;
  setMobileSubpageOpen: (open: boolean) => void;
  setSidebarFilterPending: (pending: boolean) => void;
  setComposerBounds: (bounds: ComposerBounds | null) => void;
  setQuestionBounds: (bounds: ComposerBounds | null) => void;
  setVisibleQuestion: (target: VisibleQuestion | null) => void;
}

const sameBounds = (a: ComposerBounds | null, b: ComposerBounds | null) =>
  a === b ||
  (a !== null &&
    b !== null &&
    a.top === b.top &&
    a.left === b.left &&
    a.right === b.right &&
    a.viewportWidth === b.viewportWidth &&
    a.viewportHeight === b.viewportHeight);

const resolveReturnFocusCandidate = (explicit?: HTMLElement | null): HTMLElement | null => {
  const candidate =
    explicit ??
    (typeof document !== "undefined" && document.activeElement instanceof HTMLElement
      ? document.activeElement
      : null);
  if (!candidate) return null;
  if (
    typeof document !== "undefined" &&
    (candidate === document.body || candidate === document.documentElement)
  ) {
    return null;
  }
  return candidate;
};

/** Transient UI state (dialogs, palette). Not persisted. */
export const useUiStore = create<UiState>()((set, get) => ({
  paletteOpen: false,
  paletteReturnFocus: null,
  handoff: null,
  review: null,
  forkConfirm: null,
  worktreeRemovalSessionId: null,
  addProjectOpen: false,
  shortcutsOpen: false,
  stopAllOpen: false,
  usageOverlayOpen: false,
  accountPickerRequest: null,
  accountBlocked: {},
  navOpen: false,
  mobileSubpageOpen: false,
  sidebarFilterPending: false,
  composerBounds: null,
  questionBounds: null,
  visibleQuestion: null,
  setPaletteOpen: (paletteOpen, returnFocusTarget) => {
    if (paletteOpen && !get().paletteOpen) {
      set({
        paletteOpen: true,
        paletteReturnFocus: resolveReturnFocusCandidate(returnFocusTarget),
      });
      return;
    }
    set({ paletteOpen });
  },
  clearPaletteReturnFocus: () => {
    if (get().paletteReturnFocus !== null) {
      set({ paletteReturnFocus: null });
    }
  },
  setHandoff: (handoff) => set({ handoff }),
  setReview: (review) => set({ review }),
  setForkConfirm: (forkConfirm) => set({ forkConfirm }),
  setWorktreeRemovalSessionId: (worktreeRemovalSessionId) => set({ worktreeRemovalSessionId }),
  setAddProjectOpen: (addProjectOpen) => set({ addProjectOpen }),
  setShortcutsOpen: (shortcutsOpen) => set({ shortcutsOpen }),
  setStopAllOpen: (stopAllOpen) => set({ stopAllOpen }),
  setUsageOverlayOpen: (usageOverlayOpen) => set({ usageOverlayOpen }),
  requestAccountPicker: (sessionId) =>
    set((s) => ({
      accountPickerRequest: { sessionId, n: (s.accountPickerRequest?.n ?? 0) + 1 },
    })),
  setAccountBlocked: (sessionId, accountId, code) =>
    set((s) => {
      const { [sessionId]: _previous, ...rest } = s.accountBlocked;
      return {
        accountBlocked:
          accountId === undefined
            ? rest
            : {
                ...rest,
                [sessionId]: {
                  accountId,
                  at: Date.now(),
                  ...(code ? { code } : {}),
                },
              },
      };
    }),
  setNavOpen: (navOpen) => set({ navOpen }),
  setMobileSubpageOpen: (mobileSubpageOpen) => set({ mobileSubpageOpen }),
  setSidebarFilterPending: (sidebarFilterPending) => set({ sidebarFilterPending }),
  setComposerBounds: (composerBounds) => {
    if (!sameBounds(get().composerBounds, composerBounds)) set({ composerBounds });
  },
  setQuestionBounds: (questionBounds) => {
    if (!sameBounds(get().questionBounds, questionBounds)) set({ questionBounds });
  },
  setVisibleQuestion: (visibleQuestion) => {
    const prev = get().visibleQuestion;
    if (
      prev === visibleQuestion ||
      (prev !== null &&
        visibleQuestion !== null &&
        prev.sessionId === visibleQuestion.sessionId &&
        prev.requestId === visibleQuestion.requestId)
    ) {
      return;
    }
    set({ visibleQuestion });
  },
}));

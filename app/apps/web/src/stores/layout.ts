import { create } from "zustand";
import { persist } from "zustand/middleware";
import { type LastConversation, parseLastConversation } from "@/lib/last-conversation";
import { type ResponsiveSnapshot, stepResponsiveShellFold } from "@/lib/responsive-tier";
import { shellMetrics } from "@/lib/shell-metrics";

export type RightTab =
  | "work-tasks"
  | "agents"
  | "schedules"
  | "diff"
  | "files"
  | "work-items"
  | "artifacts"
  | "browser"
  | "github"
  | "details"
  | "thread"
  | "side-chat";

const PERSISTABLE_RIGHT_TABS: ReadonlySet<RightTab> = new Set([
  "work-tasks",
  "agents",
  "schedules",
  "diff",
  "files",
  "work-items",
  "artifacts",
  "browser",
  "github",
  "details",
  "thread",
  "side-chat",
]);

export const SIDEBAR = { min: 220, max: 420, rail: 56 } as const;
export const RIGHT = shellMetrics.conversationPanel;
const LEGACY_PANEL_WIDTH = 460;

const clamp = (v: number, min: number, max: number) => Math.min(max, Math.max(min, v));

export function resolveSidebarWidth(saved: number | null, viewportWidth: number) {
  const { minWidth, maxWidth, viewportShare } = shellMetrics.sidebar;
  return saved ?? clamp(viewportWidth * viewportShare, minWidth, maxWidth);
}

export type RightPanelLayout =
  | { mode: "sheet" }
  | { mode: "inline"; width: number; maxWidth: number };

export function resolveRightPanelLayout({
  viewportWidth,
  inlineSidebar,
  sidebarCollapsed,
  sidebarWidth,
  requestedRightWidth,
  sheetPanels,
}: {
  viewportWidth: number;
  inlineSidebar: boolean;
  sidebarCollapsed: boolean;
  sidebarWidth: number | null;
  requestedRightWidth: number | null;
  sheetPanels: boolean;
}): RightPanelLayout {
  if (sheetPanels) return { mode: "sheet" };
  const effectiveSidebarWidth = !inlineSidebar
    ? 0
    : sidebarCollapsed
      ? SIDEBAR.rail
      : resolveSidebarWidth(sidebarWidth, viewportWidth);
  if (viewportWidth > 0) {
    const available = viewportWidth - effectiveSidebarWidth;
    const maxInlineWidth = Math.floor(available - RIGHT.minChatWidth);
    if (maxInlineWidth < RIGHT.min) return { mode: "sheet" };
    const maxWidth = Math.min(RIGHT.max, maxInlineWidth);
    return {
      mode: "inline",
      width: clamp(requestedRightWidth ?? available * RIGHT.workspaceShare, RIGHT.min, maxWidth),
      maxWidth,
    };
  }
  return {
    mode: "inline",
    width: clamp(requestedRightWidth ?? RIGHT.min, RIGHT.min, RIGHT.max),
    maxWidth: RIGHT.max,
  };
}

interface LayoutState {
  sidebarWidth: number | null;
  sidebarCollapsed: boolean;
  rightOpen: boolean;
  rightSheetOpen: boolean;
  savedRightPanel: RightTab | null;
  rightWidth: number | null;
  rightTab: RightTab;
  /**
   * Subagent thread shown in the right panel's Thread tab; `focusItemId` (a search hit) opens
   * it at that item instead of the end.
   */
  childThread: { sessionId: string; threadId: string; focusItemId?: string } | null;
  focusedWorkTask: { sessionId: string; taskId: string; seq: number } | null;
  selectedFile: { sessionId: string; path: string; seq: number } | null;
  fileFullScreen: boolean;
  sideChat: { parentSessionId: string; sessionId: string } | null;
  sideChatOnScreen: boolean;
  expandedProjects: Record<string, boolean>;
  activeRightSessionId: string | null;
  shellSessionId: string | null;
  rightTabSelectionSeq: number;
  rightTabSelectedForSessionId: string | null;
  pendingExternalRightTab: boolean;
  dismissedRightForSession: Record<string, boolean>;
  lastConversation: LastConversation | null;
  rememberConversation: (next: (last: LastConversation | null) => LastConversation | null) => void;
  setSidebarWidth: (w: number | null) => void;
  toggleSidebar: () => void;
  setRightWidth: (w: number | null) => void;
  setActiveRightSessionId: (sessionId: string | null) => void;
  setShellSessionId: (sessionId: string | null) => void;
  toggleRight: (open?: boolean, sessionId?: string) => void;
  applyResponsiveFold: (
    prev: ResponsiveSnapshot,
    next: ResponsiveSnapshot,
    canRestore?: boolean,
    options?: {
      readonly preserveInlineRight?: boolean;
      readonly preserveChanged?: boolean;
      readonly preserveSideChatSheet?: boolean;
    },
  ) => boolean;
  autoOpenRightForSession: (sessionId: string) => void;
  restoreSavedRightForMirror: () => void;
  openRightTab: (tab: RightTab, sessionId?: string) => void;
  openWorkTaskDetail: (sessionId: string, taskId: string) => void;
  openFileInPanel: (sessionId: string, path: string) => void;
  openChildThread: (sessionId: string, threadId: string, focusItemId?: string) => void;
  openSideChat: (parentSessionId: string, sessionId: string) => void;
  closeSideChat: () => void;
  toggleProject: (id: string, open?: boolean) => void;
}

/** Shell layout: panel sizes, open state and tabs. Persisted per browser. */
export const useLayoutStore = create<LayoutState>()(
  persist<LayoutState, [], [], Partial<LayoutState>>(
    (set) => ({
      sidebarWidth: null,
      sidebarCollapsed: false,
      rightOpen: true,
      rightSheetOpen: false,
      savedRightPanel: null,
      rightWidth: null,
      rightTab: "diff",
      childThread: null,
      focusedWorkTask: null,
      selectedFile: null,
      fileFullScreen: false,
      sideChat: null,
      sideChatOnScreen: false,
      expandedProjects: { "p-storefront": true, "p-billing": true },
      activeRightSessionId: null,
      shellSessionId: null,
      rightTabSelectionSeq: 0,
      rightTabSelectedForSessionId: null,
      pendingExternalRightTab: false,
      dismissedRightForSession: {},
      lastConversation: null,
      rememberConversation: (next) =>
        set((s) => {
          const last = s.lastConversation;
          const visited = next(last);
          return visited?.projectId === last?.projectId && visited?.sessionId === last?.sessionId
            ? s
            : { lastConversation: visited };
        }),
      setSidebarWidth: (w) =>
        set({ sidebarWidth: w === null ? null : clamp(w, SIDEBAR.min, SIDEBAR.max) }),
      toggleSidebar: () => set((s) => ({ sidebarCollapsed: !s.sidebarCollapsed })),
      setRightWidth: (w) => set({ rightWidth: w === null ? null : clamp(w, RIGHT.min, RIGHT.max) }),
      setActiveRightSessionId: (sessionId) =>
        set((s) => {
          if (s.activeRightSessionId === sessionId) {
            if (sessionId && s.pendingExternalRightTab) {
              return {
                rightTabSelectedForSessionId: sessionId,
                pendingExternalRightTab: false,
              };
            }
            return s;
          }
          if (s.activeRightSessionId === null) {
            return {
              activeRightSessionId: sessionId,
              ...(sessionId && s.pendingExternalRightTab
                ? { rightTabSelectedForSessionId: sessionId, pendingExternalRightTab: false }
                : {}),
            };
          }
          return {
            activeRightSessionId: sessionId,
            rightSheetOpen: false,
            savedRightPanel: null,
            rightTabSelectedForSessionId: sessionId && s.pendingExternalRightTab ? sessionId : null,
            pendingExternalRightTab: false,
          };
        }),
      setShellSessionId: (shellSessionId) => set({ shellSessionId }),
      toggleRight: (open, sessionId) =>
        set((s) => {
          const next = open ?? !s.rightOpen;
          const targetSessionId = sessionId ?? s.activeRightSessionId ?? undefined;
          if (!targetSessionId) {
            return {
              rightOpen: next,
              rightSheetOpen: next,
              savedRightPanel: null,
              ...(next ? { fileFullScreen: false } : {}),
            };
          }
          return {
            rightOpen: next,
            rightSheetOpen: next,
            savedRightPanel: null,
            ...(next ? { fileFullScreen: false } : {}),
            dismissedRightForSession: {
              ...s.dismissedRightForSession,
              [targetSessionId]: !next,
            },
          };
        }),
      applyResponsiveFold: (prev, next, canRestore = true, options) => {
        let shouldCloseNav = false;
        set((s) => {
          const folded = stepResponsiveShellFold(
            prev,
            next,
            {
              rightOpen: s.rightOpen,
              rightSheetOpen: s.rightSheetOpen,
              rightTab: s.rightTab,
              savedRightPanel: s.savedRightPanel,
              navOpen: true,
            },
            {
              canRestoreRightPanel: canRestore,
              preserveInlineRight: options?.preserveInlineRight,
              preserveChanged: options?.preserveChanged,
              preserveSideChatSheet: options?.preserveSideChatSheet,
            },
          );
          shouldCloseNav = !folded.navOpen;
          if (
            folded.rightOpen === s.rightOpen &&
            folded.rightSheetOpen === s.rightSheetOpen &&
            folded.rightTab === s.rightTab &&
            folded.savedRightPanel === s.savedRightPanel
          ) {
            return s;
          }
          return {
            rightOpen: folded.rightOpen,
            rightSheetOpen: folded.rightSheetOpen,
            rightTab: folded.rightTab,
            savedRightPanel: folded.savedRightPanel,
          };
        });
        return shouldCloseNav;
      },
      autoOpenRightForSession: (_sessionId) => set((s) => s),
      restoreSavedRightForMirror: () =>
        set((s) =>
          s.savedRightPanel !== null && !s.rightOpen
            ? {
                rightOpen: true,
                rightSheetOpen: false,
                rightTab: s.savedRightPanel,
                savedRightPanel: null,
              }
            : s,
        ),
      openRightTab: (tab, sessionId) =>
        set((s) => {
          const targetSessionId = sessionId ?? s.activeRightSessionId ?? s.shellSessionId;
          return {
            rightTab: tab,
            ...(tab !== "work-tasks" ? { focusedWorkTask: null } : {}),
            fileFullScreen: false,
            rightOpen: true,
            rightSheetOpen: true,
            savedRightPanel: null,
            rightTabSelectionSeq: s.rightTabSelectionSeq + 1,
            rightTabSelectedForSessionId: targetSessionId,
            pendingExternalRightTab: targetSessionId === null,
          };
        }),
      openFileInPanel: (sessionId, path) =>
        set((s) => ({
          selectedFile: { sessionId, path, seq: (s.selectedFile?.seq ?? 0) + 1 },
          fileFullScreen: true,
          activeRightSessionId: sessionId,
          rightTab: "files",
          rightOpen: true,
          rightSheetOpen: true,
          savedRightPanel: null,
          rightTabSelectionSeq: s.rightTabSelectionSeq + 1,
          rightTabSelectedForSessionId: sessionId,
          pendingExternalRightTab: false,
        })),
      openWorkTaskDetail: (sessionId, taskId) =>
        set((s) => ({
          focusedWorkTask: { sessionId, taskId, seq: (s.focusedWorkTask?.seq ?? 0) + 1 },
          activeRightSessionId: sessionId,
          rightTab: "work-tasks",
          rightOpen: true,
          rightSheetOpen: true,
          savedRightPanel: null,
          rightTabSelectionSeq: s.rightTabSelectionSeq + 1,
          rightTabSelectedForSessionId: sessionId,
          pendingExternalRightTab: false,
        })),
      openChildThread: (sessionId, threadId, focusItemId) =>
        set((s) => ({
          childThread: { sessionId, threadId, ...(focusItemId ? { focusItemId } : {}) },
          activeRightSessionId: sessionId,
          rightTab: "thread",
          rightOpen: true,
          rightSheetOpen: true,
          savedRightPanel: null,
          rightTabSelectionSeq: s.rightTabSelectionSeq + 1,
          rightTabSelectedForSessionId: sessionId,
          pendingExternalRightTab: false,
        })),
      openSideChat: (parentSessionId, sessionId) =>
        set((s) => ({
          sideChat: { parentSessionId, sessionId },
          activeRightSessionId: parentSessionId,
          rightTab: "side-chat",
          rightOpen: true,
          rightSheetOpen: true,
          savedRightPanel: null,
          rightTabSelectionSeq: s.rightTabSelectionSeq + 1,
          rightTabSelectedForSessionId: parentSessionId,
          pendingExternalRightTab: false,
        })),
      closeSideChat: () =>
        set((s) => ({
          sideChat: null,
          ...(s.rightTab === "side-chat"
            ? {
                rightTab: "diff",
                rightTabSelectedForSessionId: null,
                pendingExternalRightTab: false,
              }
            : {}),
        })),
      toggleProject: (id, open) =>
        set((s) => ({
          expandedProjects: { ...s.expandedProjects, [id]: open ?? !s.expandedProjects[id] },
        })),
    }),
    {
      name: "codeden.layout",
      version: 2,
      migrate: (state, version) => {
        const layout = { ...(state as Partial<LayoutState> | null) };
        if (version === 0 && layout.sidebarWidth === 268) layout.sidebarWidth = null;
        if (version < 2 && layout.rightWidth === LEGACY_PANEL_WIDTH) layout.rightWidth = null;
        return layout;
      },
      partialize: ({
        childThread: _c,
        focusedWorkTask: _fwt,
        selectedFile: _sf,
        fileFullScreen: _ffs,
        sideChat: _sc,
        sideChatOnScreen: _so,
        rightSheetOpen: _s,
        savedRightPanel: _srp,
        activeRightSessionId: _ar,
        shellSessionId: _ss,
        rightTabSelectionSeq: _rts,
        rightTabSelectedForSessionId: _rtsid,
        pendingExternalRightTab: _pert,
        ...rest
      }) => rest,
      merge: (persistedState, currentState) => {
        if (!persistedState || typeof persistedState !== "object") {
          return currentState;
        }
        const raw = persistedState as Record<string, unknown>;
        const { drawerOpen: _drawerOpen, drawerHeight: _drawerHeight, ...rest } = raw;
        const width = rest.sidebarWidth;
        const sidebarWidth =
          typeof width === "number" && Number.isFinite(width) && width > 0
            ? clamp(width, SIDEBAR.min, SIDEBAR.max)
            : null;
        const panel = rest.rightWidth;
        const rightWidth =
          typeof panel === "number" && Number.isFinite(panel) && panel > 0
            ? clamp(panel, RIGHT.min, RIGHT.max)
            : null;
        const candidateTab = rest.rightTab;
        const rightTab: RightTab =
          typeof candidateTab === "string" && PERSISTABLE_RIGHT_TABS.has(candidateTab as RightTab)
            ? (candidateTab as RightTab)
            : currentState.rightTab;
        return {
          ...currentState,
          ...(rest as Partial<LayoutState>),
          sidebarWidth,
          rightWidth,
          rightTab,
          lastConversation: parseLastConversation(rest.lastConversation),
        };
      },
    },
  ),
);

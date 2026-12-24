import { create } from "zustand";
import { persist } from "zustand/middleware";
import { type LastConversation, parseLastConversation } from "@/lib/last-conversation";
import { shellMetrics } from "@/lib/shell-metrics";

export type RightTab =
  | "work"
  | "diff"
  | "files"
  | "work-items"
  | "browser"
  | "github"
  | "details"
  | "thread"
  | "side-chat";

const PERSISTABLE_RIGHT_TABS: ReadonlySet<RightTab> = new Set([
  "work",
  "diff",
  "files",
  "work-items",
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
  workList = false,
}: {
  viewportWidth: number;
  inlineSidebar: boolean;
  sidebarCollapsed: boolean;
  sidebarWidth: number | null;
  requestedRightWidth: number | null;
  sheetPanels: boolean;
  workList?: boolean;
}): RightPanelLayout {
  if (sheetPanels) return { mode: "sheet" };
  if (workList && viewportWidth > 0 && viewportWidth < RIGHT.workListMinViewport) {
    return { mode: "sheet" };
  }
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

export interface WorkPanelContext {
  ownerId: string;
  autoOpen: boolean;
}

export interface RightPanelContext {
  mode: RightPanelLayout["mode"];
  work: WorkPanelContext | null;
}

interface LayoutState {
  sidebarWidth: number | null;
  sidebarCollapsed: boolean;
  rightOpen: boolean;
  /**
   * The right panel as an overlay sheet (phones and tablets). Not persisted, so a phone
   * never opens on a sheet covering the transcript.
   */
  rightSheetOpen: boolean;
  rightWidth: number | null;
  rightTab: RightTab;
  /**
   * Subagent thread shown in the right panel's Thread tab; `focusItemId` (a search hit) opens
   * it at that item instead of the end.
   */
  childThread: { sessionId: string; threadId: string; focusItemId?: string } | null;
  sideChat: { parentSessionId: string; sessionId: string } | null;
  sideChatOnScreen: boolean;
  expandedProjects: Record<string, boolean>;
  activeRightSessionId: string | null;
  shellSessionId: string | null;
  dismissedRightForSession: Record<string, boolean>;
  rightMode: RightPanelLayout["mode"] | null;
  work: WorkPanelContext | null;
  workPanels: Record<string, boolean>;
  lastConversation: LastConversation | null;
  rememberConversation: (next: (last: LastConversation | null) => LastConversation | null) => void;
  setSidebarWidth: (w: number | null) => void;
  toggleSidebar: () => void;
  setRightWidth: (w: number | null) => void;
  setActiveRightSessionId: (sessionId: string | null) => void;
  setRightPanelContext: (context: RightPanelContext) => void;
  setShellSessionId: (sessionId: string | null) => void;
  toggleRight: (open?: boolean, sessionId?: string) => void;
  autoOpenRightForSession: (sessionId: string) => void;
  openRightTab: (tab: RightTab) => void;
  leaveForWorkSession: () => void;
  openChildThread: (sessionId: string, threadId: string, focusItemId?: string) => void;
  openSideChat: (parentSessionId: string, sessionId: string) => void;
  closeSideChat: () => void;
  toggleProject: (id: string, open?: boolean) => void;
}

function isWorkPanelOpen(state: Pick<LayoutState, "work" | "workPanels">): boolean {
  if (!state.work) return false;
  return state.workPanels[state.work.ownerId] ?? state.work.autoOpen;
}

export function isRightPanelOpen(
  state: Pick<LayoutState, "work" | "workPanels" | "rightOpen" | "rightSheetOpen" | "rightMode">,
): boolean {
  if (!state.work) return state.rightOpen || state.rightSheetOpen;
  return state.rightMode === "sheet" ? state.rightSheetOpen : isWorkPanelOpen(state);
}

export function isInlinePanelOpen(
  state: Pick<LayoutState, "work" | "workPanels" | "rightOpen">,
): boolean {
  return state.work ? isWorkPanelOpen(state) : state.rightOpen;
}

function panelOpened(
  state: Pick<LayoutState, "work" | "workPanels" | "rightMode">,
  open: boolean,
): Partial<LayoutState> {
  if (!state.work) return { rightOpen: open, rightSheetOpen: open };
  if (state.rightMode === "sheet") return { rightSheetOpen: open };
  return {
    rightSheetOpen: open,
    workPanels: { ...state.workPanels, [state.work.ownerId]: open },
  };
}

/** Shell layout: panel sizes, open state and tabs. Persisted per browser. */
export const useLayoutStore = create<LayoutState>()(
  persist<LayoutState, [], [], Partial<LayoutState>>(
    (set) => ({
      sidebarWidth: null,
      sidebarCollapsed: false,
      rightOpen: true,
      rightSheetOpen: false,
      rightWidth: null,
      rightTab: "diff",
      childThread: null,
      sideChat: null,
      sideChatOnScreen: false,
      expandedProjects: { "p-storefront": true, "p-billing": true },
      activeRightSessionId: null,
      shellSessionId: null,
      dismissedRightForSession: {},
      rightMode: null,
      work: null,
      workPanels: {},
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
          if (s.activeRightSessionId === sessionId) return s;
          if (s.activeRightSessionId === null) return { activeRightSessionId: sessionId };
          return { activeRightSessionId: sessionId, rightSheetOpen: false };
        }),
      setRightPanelContext: ({ mode, work }) =>
        set((s) => {
          const sameWork = s.work?.ownerId === work?.ownerId && s.work?.autoOpen === work?.autoOpen;
          if (s.rightMode === mode && sameWork) return s;
          return {
            rightMode: mode,
            work: sameWork ? s.work : work,
            ...(work && s.rightMode === "inline" && mode === "sheet"
              ? { rightSheetOpen: false }
              : {}),
          };
        }),
      setShellSessionId: (shellSessionId) => set({ shellSessionId }),
      toggleRight: (open, sessionId) =>
        set((s) => {
          if (s.work) return panelOpened(s, open ?? !isRightPanelOpen(s));
          const next = open ?? !s.rightOpen;
          const targetSessionId = sessionId ?? s.activeRightSessionId ?? undefined;
          if (!targetSessionId) return { rightOpen: next, rightSheetOpen: next };
          return {
            rightOpen: next,
            rightSheetOpen: next,
            dismissedRightForSession: {
              ...s.dismissedRightForSession,
              [targetSessionId]: !next,
            },
          };
        }),
      autoOpenRightForSession: (sessionId) =>
        set((s) => {
          if (s.dismissedRightForSession[sessionId] || s.rightOpen) return s;
          return { rightOpen: true };
        }),
      openRightTab: (tab) => set((s) => ({ rightTab: tab, ...panelOpened(s, true) })),
      leaveForWorkSession: () => set({ rightTab: "work", rightSheetOpen: false }),
      openChildThread: (sessionId, threadId, focusItemId) =>
        set((s) => ({
          childThread: { sessionId, threadId, ...(focusItemId ? { focusItemId } : {}) },
          activeRightSessionId: sessionId,
          rightTab: "thread",
          ...panelOpened(s, true),
          rightOpen: true,
        })),
      openSideChat: (parentSessionId, sessionId) =>
        set((s) => ({
          sideChat: { parentSessionId, sessionId },
          activeRightSessionId: parentSessionId,
          rightTab: "side-chat",
          ...panelOpened(s, true),
          rightOpen: true,
        })),
      closeSideChat: () =>
        set((s) => ({
          sideChat: null,
          ...(s.rightTab === "side-chat" ? { rightTab: "diff" } : {}),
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
        sideChat: _sc,
        sideChatOnScreen: _so,
        rightSheetOpen: _s,
        activeRightSessionId: _ar,
        rightMode: _rm,
        work: _w,
        shellSessionId: _ss,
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

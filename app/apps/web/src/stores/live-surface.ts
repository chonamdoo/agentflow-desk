import type { LiveSurfaceViewerMode } from "@codeden/contracts";
import { create } from "zustand";
import { LiveSurfaceConnection } from "@/lib/live-surface-ws";
import {
  RIGHT,
  type RightPanelLayout,
  resolveRightPanelLayout,
  resolveSidebarWidth,
  SIDEBAR,
  useLayoutStore,
} from "./layout";

export const LIVE_MIRROR_PANEL = {
  min: 320,
  default: 420,
  max: 720,
  minChatWidth: 360,
  step: 24,
} as const;

export function canFitThreePaneWithMirrorCollapsed({
  viewportWidth,
  inlineSidebar,
}: {
  readonly viewportWidth: number;
  readonly inlineSidebar: boolean;
}): boolean {
  const railWidth = inlineSidebar ? SIDEBAR.rail : 0;
  return (
    viewportWidth >=
    railWidth + LIVE_MIRROR_PANEL.minChatWidth + LIVE_MIRROR_PANEL.min + RIGHT.min
  );
}

export type LiveMirrorPanelLayout =
  | { readonly mode: "fullscreen" }
  | {
      readonly mode: "docked";
      readonly width: number;
      readonly minWidth: number;
      readonly maxWidth: number;
    };

const clamp = (value: number, min: number, max: number) => Math.min(max, Math.max(min, value));

export function resolveLiveMirrorPanelLayout({
  viewportWidth,
  isPhone,
  sidebarWidth,
  rightPanelWidth = 0,
  requestedWidth,
}: {
  readonly viewportWidth: number;
  readonly isPhone: boolean;
  readonly sidebarWidth: number;
  readonly rightPanelWidth?: number;
  readonly requestedWidth: number | null;
}): LiveMirrorPanelLayout {
  if (isPhone) {
    return { mode: "fullscreen" };
  }
  if (viewportWidth > 0) {
    const available = viewportWidth - sidebarWidth - rightPanelWidth;
    const maxDockedWidth = Math.floor(available - LIVE_MIRROR_PANEL.minChatWidth);
    if (maxDockedWidth < LIVE_MIRROR_PANEL.min) {
      return { mode: "fullscreen" };
    }
    const maxWidth = Math.min(LIVE_MIRROR_PANEL.max, maxDockedWidth);
    return {
      mode: "docked",
      width: clamp(requestedWidth ?? LIVE_MIRROR_PANEL.default, LIVE_MIRROR_PANEL.min, maxWidth),
      minWidth: LIVE_MIRROR_PANEL.min,
      maxWidth,
    };
  }
  return {
    mode: "docked",
    width: clamp(
      requestedWidth ?? LIVE_MIRROR_PANEL.default,
      LIVE_MIRROR_PANEL.min,
      LIVE_MIRROR_PANEL.max,
    ),
    minWidth: LIVE_MIRROR_PANEL.min,
    maxWidth: LIVE_MIRROR_PANEL.max,
  };
}

export function resolveWorkspacePaneLayout({
  viewportWidth,
  isPhone,
  inlineSidebar,
  railNav,
  sidebarCollapsed,
  sidebarForceExpanded,
  savedSidebarWidth,
  sheetPanels,
  hasRightPanel,
  rightOpen,
  requestedRightWidth,
  liveMirrorActive,
  requestedMirrorWidth,
  keepRightInlineAfterMirror = false,
}: {
  readonly viewportWidth: number;
  readonly isPhone: boolean;
  readonly inlineSidebar: boolean;
  readonly railNav: boolean;
  readonly sidebarCollapsed: boolean;
  readonly sidebarForceExpanded: boolean;
  readonly savedSidebarWidth: number | null;
  readonly sheetPanels: boolean;
  readonly hasRightPanel: boolean;
  readonly rightOpen: boolean;
  readonly requestedRightWidth: number | null;
  readonly liveMirrorActive: boolean;
  readonly requestedMirrorWidth: number | null;
  readonly keepRightInlineAfterMirror?: boolean;
}): {
  readonly sidebarWidth: number;
  readonly autoCollapseSidebarForMirror: boolean;
  readonly collapsed: boolean;
  readonly effectiveSidebarWidth: number;
  readonly rightPanelLayout: RightPanelLayout;
  readonly liveMirrorLayout: LiveMirrorPanelLayout;
} {
  const sidebarWidth = resolveSidebarWidth(savedSidebarWidth, viewportWidth);
  if (!liveMirrorActive || isPhone || viewportWidth <= 0) {
    const collapsed = railNav || sidebarCollapsed;
    const effectiveSidebarWidth = !inlineSidebar ? 0 : collapsed ? SIDEBAR.rail : sidebarWidth;
    const keepInlineNow =
      keepRightInlineAfterMirror &&
      !isPhone &&
      hasRightPanel &&
      rightOpen &&
      viewportWidth >= 860 &&
      viewportWidth < 1180;
    return {
      sidebarWidth,
      autoCollapseSidebarForMirror: false,
      collapsed,
      effectiveSidebarWidth,
      rightPanelLayout: resolveRightPanelLayout({
        viewportWidth,
        inlineSidebar,
        sidebarCollapsed: collapsed,
        sidebarWidth: savedSidebarWidth,
        requestedRightWidth,
        sheetPanels: keepInlineNow ? false : sheetPanels,
      }),
      liveMirrorLayout: resolveLiveMirrorPanelLayout({
        viewportWidth,
        isPhone,
        sidebarWidth: effectiveSidebarWidth,
        requestedWidth: requestedMirrorWidth,
      }),
    };
  }

  const inlineRightWanted = hasRightPanel && rightOpen;
  const railWidth = inlineSidebar ? SIDEBAR.rail : 0;
  const minWidthCollapsedAll =
    railWidth +
    LIVE_MIRROR_PANEL.minChatWidth +
    LIVE_MIRROR_PANEL.min +
    (inlineRightWanted ? RIGHT.min : 0);

  if (viewportWidth < minWidthCollapsedAll) {
    const collapsed = railNav || sidebarCollapsed;
    const effectiveSidebarWidth = !inlineSidebar ? 0 : collapsed ? SIDEBAR.rail : sidebarWidth;
    return {
      sidebarWidth,
      autoCollapseSidebarForMirror: false,
      collapsed,
      effectiveSidebarWidth,
      rightPanelLayout: resolveRightPanelLayout({
        viewportWidth,
        inlineSidebar,
        sidebarCollapsed: collapsed,
        sidebarWidth: savedSidebarWidth,
        requestedRightWidth,
        sheetPanels,
      }),
      liveMirrorLayout: { mode: "fullscreen" },
    };
  }

  const desiredRightWidth = inlineRightWanted
    ? clamp(
        requestedRightWidth ?? Math.max(RIGHT.min, Math.round(viewportWidth * RIGHT.workspaceShare)),
        RIGHT.min,
        RIGHT.max,
      )
    : 0;
  const desiredMirrorWidth = clamp(
    requestedMirrorWidth ?? LIVE_MIRROR_PANEL.default,
    LIVE_MIRROR_PANEL.min,
    LIVE_MIRROR_PANEL.max,
  );
  const expandedSidebar = inlineSidebar && !railNav && !sidebarCollapsed ? sidebarWidth : railWidth;
  const neededWithExpandedSidebar =
    expandedSidebar + LIVE_MIRROR_PANEL.minChatWidth + desiredMirrorWidth + desiredRightWidth;
  const shouldAutoCollapse =
    inlineSidebar && !railNav && !sidebarCollapsed && viewportWidth < neededWithExpandedSidebar;
  const effectiveAutoCollapse = shouldAutoCollapse && !sidebarForceExpanded;
  const collapsed = railNav || sidebarCollapsed || effectiveAutoCollapse;
  const effectiveSidebarWidth = !inlineSidebar ? 0 : collapsed ? SIDEBAR.rail : sidebarWidth;
  const available = viewportWidth - effectiveSidebarWidth;
  const minNeededWithCurrentSidebar =
    LIVE_MIRROR_PANEL.minChatWidth + LIVE_MIRROR_PANEL.min + (inlineRightWanted ? RIGHT.min : 0);

  if (sidebarForceExpanded && available < minNeededWithCurrentSidebar) {
    return {
      sidebarWidth,
      autoCollapseSidebarForMirror: false,
      collapsed,
      effectiveSidebarWidth,
      rightPanelLayout: resolveRightPanelLayout({
        viewportWidth,
        inlineSidebar,
        sidebarCollapsed: collapsed,
        sidebarWidth: savedSidebarWidth,
        requestedRightWidth,
        sheetPanels: inlineRightWanted ? false : sheetPanels,
      }),
      liveMirrorLayout: { mode: "fullscreen" },
    };
  }

  const maxRight = inlineRightWanted
    ? Math.max(
        RIGHT.min,
        Math.min(RIGHT.max, Math.floor(available - LIVE_MIRROR_PANEL.minChatWidth - LIVE_MIRROR_PANEL.min)),
      )
    : RIGHT.max;
  const rightWidth = inlineRightWanted
    ? clamp(desiredRightWidth, RIGHT.min, maxRight)
    : clamp(requestedRightWidth ?? RIGHT.min, RIGHT.min, RIGHT.max);
  const allocatedRight = inlineRightWanted ? rightWidth : 0;
  const maxMirror = Math.max(
    LIVE_MIRROR_PANEL.min,
    Math.min(
      LIVE_MIRROR_PANEL.max,
      Math.floor(available - allocatedRight - LIVE_MIRROR_PANEL.minChatWidth),
    ),
  );
  const mirrorWidth = clamp(desiredMirrorWidth, LIVE_MIRROR_PANEL.min, maxMirror);

  return {
    sidebarWidth,
    autoCollapseSidebarForMirror: effectiveAutoCollapse,
    collapsed,
    effectiveSidebarWidth,
    rightPanelLayout: {
      mode: "inline",
      width: rightWidth,
      maxWidth: maxRight,
    },
    liveMirrorLayout: {
      mode: "docked",
      width: mirrorWidth,
      minWidth: LIVE_MIRROR_PANEL.min,
      maxWidth: maxMirror,
    },
  };
}

export interface LiveSurfaceCallbacks {
  readonly onTerminalSurface?: (
    sessionId: string,
    surfaceId: string,
    status: number | null,
  ) => void;
  readonly onVisibilityVisible?: (sessionId: string) => void;
  readonly onRefreshSurfaces?: (sessionId: string) => void;
}

export interface LiveSurfaceStoreState {
  readonly open: boolean;
  readonly expanded: boolean;
  readonly sessionId: string | null;
  readonly surfaceId: string | null;
  readonly connection: LiveSurfaceConnection | null;
  readonly panelWidth: number | null;
  readonly sidebarForceExpanded: boolean;
  readonly autoCollapsedSidebar: boolean;
  readonly keepRightInlineAfterMirror: boolean;
  readonly powerOffInFlight: {
    readonly sessionId: string;
    readonly surfaceId: string;
    readonly connection: LiveSurfaceConnection;
  } | null;
  openSurface: (
    sessionId: string,
    surfaceId: string,
    options?: {
      readonly viewerMode?: LiveSurfaceViewerMode;
      readonly createConnection?: () => LiveSurfaceConnection;
      readonly callbacks?: LiveSurfaceCallbacks;
    },
  ) => LiveSurfaceConnection;
  closeMirror: (options?: {
    readonly refresh?: boolean;
    readonly onRefresh?: (sessionId: string) => void;
    readonly keepRightInline?: boolean;
  }) => void;
  syncSession: (nextSessionId: string | null) => void;
  reconnect: (viewerMode?: LiveSurfaceViewerMode, onRefresh?: () => void) => void;
  setPanelWidth: (width: number | null) => void;
  setExpanded: (expanded: boolean) => void;
  toggleExpanded: () => void;
  setSidebarForceExpanded: (expanded: boolean) => void;
  setAutoCollapsedSidebar: (collapsed: boolean) => void;
  setKeepRightInlineAfterMirror: (keep: boolean) => void;
  setPowerOffInFlight: (
    pending: {
      readonly sessionId: string;
      readonly surfaceId: string;
      readonly connection: LiveSurfaceConnection;
    } | null,
  ) => void;
  clearPowerOffForConnection: (connection: LiveSurfaceConnection) => void;
}

export const useLiveSurfaceStore = create<LiveSurfaceStoreState>((set, get) => ({
  open: false,
  expanded: false,
  sessionId: null,
  surfaceId: null,
  connection: null,
  panelWidth: null,
  sidebarForceExpanded: false,
  autoCollapsedSidebar: false,
  keepRightInlineAfterMirror: false,
  powerOffInFlight: null,
  openSurface: (sessionId, surfaceId, options) => {
    const current = get();
    const viewerMode = options?.viewerMode ?? "expanded";
    if (
      current.open &&
      current.sessionId === sessionId &&
      current.surfaceId === surfaceId &&
      current.connection !== null &&
      !current.connection.isDisposed()
    ) {
      const reusedConnection = current.connection;
      if (options?.callbacks) {
        reusedConnection.setCallbacks({
          onTerminalSurface: (removedId, status) => {
            options.callbacks?.onTerminalSurface?.(sessionId, removedId, status);
          },
          onVisibilityVisible: () => {
            options.callbacks?.onVisibilityVisible?.(sessionId);
          },
          onAutoClosed: () => {
            const state = get();
            if (state.connection !== reusedConnection) return;
            if (state.powerOffInFlight?.connection === reusedConnection) return;
            set({
              open: false,
              expanded: false,
              sessionId: null,
              surfaceId: null,
              connection: null,
              sidebarForceExpanded: false,
              autoCollapsedSidebar: false,
              powerOffInFlight: null,
            });
          },
        });
      }
      options?.callbacks?.onRefreshSurfaces?.(sessionId);
      return reusedConnection;
    }
    if (current.connection) {
      current.connection.close();
    }
    const nextConnection = options?.createConnection
      ? options.createConnection()
      : new LiveSurfaceConnection();
    nextConnection.setCallbacks({
      onTerminalSurface: (removedId, status) => {
        options?.callbacks?.onTerminalSurface?.(sessionId, removedId, status);
      },
      onVisibilityVisible: () => {
        options?.callbacks?.onVisibilityVisible?.(sessionId);
      },
      onAutoClosed: () => {
        const state = get();
        if (state.connection !== nextConnection) return;
        if (state.powerOffInFlight?.connection === nextConnection) return;
        set({
          open: false,
          expanded: false,
          sessionId: null,
          surfaceId: null,
          connection: null,
          sidebarForceExpanded: false,
          autoCollapsedSidebar: false,
          powerOffInFlight: null,
        });
      },
    });
    set({
      open: true,
      expanded: options?.viewerMode === "mobile_single" ? false : get().expanded,
      sessionId,
      surfaceId,
      connection: nextConnection,
      sidebarForceExpanded: false,
      keepRightInlineAfterMirror: false,
      powerOffInFlight: null,
    });
    if (
      viewerMode !== "mobile_single" &&
      typeof window !== "undefined" &&
      window.innerHeight >= 480 &&
      canFitThreePaneWithMirrorCollapsed({
        viewportWidth: window.innerWidth,
        inlineSidebar: window.innerWidth >= 860,
      })
    ) {
      useLayoutStore.getState().restoreSavedRightForMirror();
    }
    options?.callbacks?.onRefreshSurfaces?.(sessionId);
    void nextConnection.open(surfaceId, viewerMode);
    return nextConnection;
  },
  closeMirror: (options) => {
    const current = get();
    const previousSessionId = current.sessionId;
    if (current.connection) {
      current.connection.close();
    }
    const shouldKeepRightInline =
      options?.keepRightInline ??
      (typeof window !== "undefined" &&
        window.innerWidth >= 860 &&
        window.innerWidth < 1180 &&
        window.innerHeight >= 480);
    set({
      open: false,
      expanded: false,
      sessionId: null,
      surfaceId: null,
      connection: null,
      sidebarForceExpanded: false,
      autoCollapsedSidebar: false,
      keepRightInlineAfterMirror: shouldKeepRightInline,
      powerOffInFlight: null,
    });
    if (options?.refresh && previousSessionId) {
      options.onRefresh?.(previousSessionId);
    }
  },
  syncSession: (nextSessionId) => {
    const current = get();
    if (!current.open || current.sessionId === nextSessionId) return;
    if (current.connection) {
      current.connection.close();
    }
    set({
      open: false,
      expanded: false,
      sessionId: null,
      surfaceId: null,
      connection: null,
      sidebarForceExpanded: false,
      autoCollapsedSidebar: false,
      keepRightInlineAfterMirror: false,
      powerOffInFlight: null,
    });
  },
  reconnect: (viewerMode = "expanded", onRefresh) => {
    const current = get();
    if (!current.open || !current.connection || !current.surfaceId) return;
    onRefresh?.();
    void current.connection.open(current.surfaceId, viewerMode);
  },
  setPanelWidth: (width) =>
    set({
      panelWidth:
        width === null ? null : clamp(width, LIVE_MIRROR_PANEL.min, LIVE_MIRROR_PANEL.max),
    }),
  setExpanded: (expanded) => set({ expanded }),
  toggleExpanded: () => set((state) => ({ expanded: !state.expanded })),
  setSidebarForceExpanded: (sidebarForceExpanded) => set({ sidebarForceExpanded }),
  setAutoCollapsedSidebar: (autoCollapsedSidebar) =>
    set((state) =>
      state.autoCollapsedSidebar === autoCollapsedSidebar ? state : { autoCollapsedSidebar },
    ),
  setKeepRightInlineAfterMirror: (keepRightInlineAfterMirror) =>
    set((state) =>
      state.keepRightInlineAfterMirror === keepRightInlineAfterMirror
        ? state
        : { keepRightInlineAfterMirror },
    ),
  setPowerOffInFlight: (pending) => set({ powerOffInFlight: pending }),
  clearPowerOffForConnection: (connection) =>
    set((state) =>
      state.powerOffInFlight?.connection === connection ? { powerOffInFlight: null } : state,
    ),
}));

export function toggleSidebarRespectingMirror(toggleLayoutSidebar: () => void) {
  const live = useLiveSurfaceStore.getState();
  if (live.open && (live.autoCollapsedSidebar || live.sidebarForceExpanded)) {
    live.setSidebarForceExpanded(!live.sidebarForceExpanded);
    return;
  }
  toggleLayoutSidebar();
}

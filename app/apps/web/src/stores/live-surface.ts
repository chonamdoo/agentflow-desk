import type { LiveSurfaceViewerMode } from "@codeden/contracts";
import { create } from "zustand";
import { LiveSurfaceConnection } from "@/lib/live-surface-ws";

export const LIVE_MIRROR_PANEL = {
  min: 320,
  default: 420,
  max: 720,
  minChatWidth: 360,
  step: 24,
} as const;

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
  readonly sessionId: string | null;
  readonly surfaceId: string | null;
  readonly connection: LiveSurfaceConnection | null;
  readonly panelWidth: number | null;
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
  }) => void;
  syncSession: (nextSessionId: string | null) => void;
  reconnect: (viewerMode?: LiveSurfaceViewerMode, onRefresh?: () => void) => void;
  setPanelWidth: (width: number | null) => void;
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
  sessionId: null,
  surfaceId: null,
  connection: null,
  panelWidth: null,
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
            if (get().connection !== reusedConnection) return;
            set({
              open: false,
              sessionId: null,
              surfaceId: null,
              connection: null,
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
        if (get().connection !== nextConnection) return;
        set({
          open: false,
          sessionId: null,
          surfaceId: null,
          connection: null,
          powerOffInFlight: null,
        });
      },
    });
    set({
      open: true,
      sessionId,
      surfaceId,
      connection: nextConnection,
      powerOffInFlight: null,
    });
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
    set({
      open: false,
      sessionId: null,
      surfaceId: null,
      connection: null,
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
      sessionId: null,
      surfaceId: null,
      connection: null,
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
  setPowerOffInFlight: (pending) => set({ powerOffInFlight: pending }),
  clearPowerOffForConnection: (connection) =>
    set((state) =>
      state.powerOffInFlight?.connection === connection ? { powerOffInFlight: null } : state,
    ),
}));

import type { HealthResponse, RunnerConnectionStatus, RunnerRecord } from "@codeden/contracts";
import { create } from "zustand";
import type {
  HostLocalServer,
  HostMode,
  HostResourcesChangedPayload,
  HostResourcesSnapshot,
  HostStatusResponse,
} from "@/generated/contracts";

export type SocketState = "connecting" | "open" | "closed";
export type AuthState = "unknown" | "ok" | "unauthorized";

export interface DraftScope {
  readonly origin: string;
  readonly hostEnvironmentId: string;
  readonly accountScope: string | null;
  readonly deviceId: string | null;
}

interface ConnectionState {
  socket: SocketState;
  auth: AuthState;
  seq: number;
  runner: RunnerConnectionStatus | null;
  runners: RunnerRecord[];
  disconnected: boolean;
  hostOriginExpired: boolean;
  disconnectedAt: number | null;
  lastHealthyAt: number | null;
  missedHeartbeats: number;
  hostMode: HostMode;
  hostCanResume: boolean;
  headlessHost: boolean;
  hostInstanceId: string | null;
  hostResources: HostResourcesSnapshot | null;
  hostServers: HostLocalServer[];
  hostServersLoaded: boolean;
  draftScope: DraftScope | null;
  checkingDrafts: boolean;
  accountScope: string | null;
  viewOnly: boolean;
  viewOnlyPeriod: number;
  connectionPeriod: number;
  setViewOnly: (sentInPeriod: number | undefined) => void;
  setSocket: (socket: SocketState) => void;
  setAuth: (auth: AuthState) => void;
  setAccountScope: (accountScope: string | null) => void;
  setSeq: (seq: number) => void;
  setRunner: (runner: RunnerConnectionStatus, runners?: RunnerRecord[]) => void;
  markHealthy: (timestampMs: number, health?: Partial<HealthResponse>) => void;
  recordHeartbeatMiss: (timestampMs: number, missThreshold?: number) => void;
  markDisconnected: (timestampMs: number) => void;
  markHostOriginExpired: (timestampMs: number) => void;
  setHostMode: (mode: HostMode, instanceId?: string) => void;
  setHostStatus: (status: HostStatusResponse) => void;
  setHostResources: (payload: HostResourcesChangedPayload) => void;
  resetHostConnection: () => void;
}

export const BOT_SELECTED_PROJECT_STORAGE_KEY = "afdesk.bot-selected-project";

export function draftsLocked(state: ConnectionState): boolean {
  return state.auth === "unauthorized" || state.checkingDrafts;
}

export const useConnectionStore = create<ConnectionState>()((set) => ({
  socket: "connecting",
  auth: "unknown",
  seq: 0,
  runner: null,
  runners: [],
  disconnected: false,
  hostOriginExpired: false,
  disconnectedAt: null,
  lastHealthyAt: null,
  missedHeartbeats: 0,
  hostMode: "normal",
  hostCanResume: false,
  headlessHost: false,
  hostInstanceId: null,
  hostResources: null,
  hostServers: [],
  hostServersLoaded: false,
  draftScope: null,
  checkingDrafts: false,
  accountScope: null,
  viewOnly: false,
  viewOnlyPeriod: 0,
  connectionPeriod: 0,
  setViewOnly: (sentInPeriod) =>
    set((state) =>
      sentInPeriod === state.connectionPeriod
        ? { viewOnly: true, viewOnlyPeriod: sentInPeriod }
        : state,
    ),
  setSocket: (socket) =>
    set((state) => ({
      socket,
      connectionPeriod:
        state.connectionPeriod + Number(state.socket === "open" && socket !== "open"),
      viewOnly:
        state.viewOnly && !(socket === "open" && state.viewOnlyPeriod < state.connectionPeriod),
    })),
  setAuth: (auth) =>
    set((state) => {
      if (auth === "unauthorized") {
        try {
          globalThis.sessionStorage?.removeItem(BOT_SELECTED_PROJECT_STORAGE_KEY);
        } catch {}
      }
      return {
        auth,
        hostOriginExpired: false,
        ...(auth === "ok"
          ? { accountScope: state.accountScope }
          : {
              draftScope: null,
              checkingDrafts: false,
              ...(auth === "unauthorized"
                ? {
                    accountScope: null,
                    hostResources: null,
                    hostServers: [],
                    hostServersLoaded: false,
                  }
                : { accountScope: state.accountScope }),
            }),
      };
    }),
  setAccountScope: (accountScope) => set({ accountScope }),
  setSeq: (seq) => set({ seq }),
  setRunner: (runner, runners) => set(runners ? { runner, runners } : { runner }),
  markHealthy: (timestampMs, health) =>
    set((state) => ({
      disconnected: false,
      hostOriginExpired: false,
      disconnectedAt: null,
      lastHealthyAt: timestampMs,
      missedHeartbeats: 0,
      hostMode: health?.hostMode ?? state.hostMode,
      hostInstanceId: health?.instanceId ?? state.hostInstanceId,
      hostCanResume:
        health?.hostMode !== undefined
          ? health.hostMode === "boot-hold"
            ? state.hostCanResume || true
            : false
          : state.hostCanResume,
    })),
  recordHeartbeatMiss: (timestampMs, missThreshold = 2) =>
    set((state) => {
      const nextMisses = state.missedHeartbeats + 1;
      if (nextMisses < missThreshold) {
        return { missedHeartbeats: nextMisses };
      }
      return {
        missedHeartbeats: nextMisses,
        disconnected: true,
        disconnectedAt: state.disconnectedAt ?? state.lastHealthyAt ?? timestampMs,
      };
    }),
  markDisconnected: (timestampMs) =>
    set((state) => ({
      disconnected: true,
      disconnectedAt: state.disconnectedAt ?? state.lastHealthyAt ?? timestampMs,
    })),
  markHostOriginExpired: (timestampMs) =>
    set((state) => ({
      hostOriginExpired: true,
      disconnected: true,
      disconnectedAt: state.disconnectedAt ?? state.lastHealthyAt ?? timestampMs,
    })),
  setHostMode: (mode, instanceId) =>
    set((state) => ({
      hostMode: mode,
      hostCanResume: mode === "boot-hold" ? state.hostCanResume : false,
      ...(instanceId !== undefined ? { hostInstanceId: instanceId } : {}),
    })),
  setHostStatus: (status) =>
    set((state) => ({
      hostMode: status.mode,
      hostCanResume: status.canResume,
      headlessHost: status.headlessHost,
      hostInstanceId: status.instanceId,
      ...(status.hostResources !== undefined ? { hostResources: status.hostResources } : {}),
      ...(status.servers !== undefined
        ? { hostServers: status.servers, hostServersLoaded: true }
        : { hostServers: state.hostServers, hostServersLoaded: state.hostServersLoaded }),
    })),
  setHostResources: (payload) =>
    set((state) => ({
      hostResources: payload.hostResources,
      ...(payload.servers !== undefined
        ? { hostServers: payload.servers, hostServersLoaded: true }
        : { hostServers: state.hostServers, hostServersLoaded: state.hostServersLoaded }),
    })),
  resetHostConnection: () =>
    set((state) => {
      try {
        globalThis.sessionStorage?.removeItem(BOT_SELECTED_PROJECT_STORAGE_KEY);
      } catch {}
      return {
        disconnected: false,
        hostOriginExpired: false,
        disconnectedAt: null,
        lastHealthyAt: null,
        missedHeartbeats: 0,
        hostMode: "normal",
        hostCanResume: false,
        headlessHost: false,
        hostInstanceId: null,
        hostResources: null,
        hostServers: [],
        hostServersLoaded: false,
        draftScope: null,
        checkingDrafts: false,
        accountScope: null,
        viewOnly: false,
        connectionPeriod: state.connectionPeriod + 1,
      };
    }),
}));

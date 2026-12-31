import type { UpdateStatus } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { useEffect } from "react";
import { create } from "zustand";
import { serverOrigin, useClient } from "@/lib/api";
import {
  captureConnectionResponseGuard,
  isConnectionResponseGuardCurrent,
} from "@/lib/snapshot-inbox";
import { isStrictSemver, useUpdateNoticeStore } from "@/lib/web-update-policy";
import { useConnectionStore } from "@/stores/connection";

export const updatesKey = ["updates"] as const;

export function updatesHostKey(hostKey: string) {
  return [...updatesKey, hostKey] as const;
}

export function useUpdates() {
  const client = useClient();
  const hostKey = useConnectionStore((s) => s.hostInstanceId ?? "local");
  return useQuery({
    queryKey: updatesHostKey(hostKey),
    queryFn: async () => {
      const guard = captureConnectionResponseGuard();
      const requestHostKey = guard.hostInstanceId ?? "local";
      const requestPeriod = useConnectionStore.getState().connectionPeriod;
      const requestOrigin = serverOrigin;
      const next = await client.getUpdates();
      const current = useConnectionStore.getState();
      if (
        !isConnectionResponseGuardCurrent(guard) ||
        (current.hostInstanceId ?? "local") !== requestHostKey ||
        current.connectionPeriod !== requestPeriod ||
        serverOrigin !== requestOrigin
      ) {
        throw new Error("Connection scope changed while checking updates");
      }
      if (!next.error && next.latest !== null && isStrictSemver(next.latest)) {
        useUpdateNoticeStore.getState().recordSuccess(
          {
            latest: next.latest,
            checkedAt: next.checkedAt,
            serverVersion: next.current,
          },
          requestHostKey,
        );
      }
      return next;
    },
    staleTime: 6 * 3600_000,
    refetchInterval: 6 * 3600_000,
    retry: false,
  });
}

type HandoverPhase = "idle" | "waiting" | "timeout";

interface HandoverState {
  phase: HandoverPhase;
  target: string | null;
  set: (phase: HandoverPhase, target: string | null) => void;
}

/** The browser's side of a restart: waiting for the new server, or given up. */
export const useHandoverStore = create<HandoverState>()((set) => ({
  phase: "idle",
  target: null,
  set: (phase, target) => set({ phase, target }),
}));

const UPDATED_KEY = "codeden.updated-to";
const HANDOVER_TIMEOUT_MS = 120_000;

/**
 * While the server restarts into `target`: poll `/api/health` and reload the page once the new
 * version answers (the auth cookie survives: same port, same install token). If another version
 * comes back after the server went away (the new one failed and the old one restarted), reload
 * too so the failure shows. After two minutes, ask for a manual restart instead. The polling
 * outlives status changes (the new server's first status is no longer "restarting").
 */
export function useHandover(status: UpdateStatus | undefined): void {
  const client = useClient();
  const restarting = status?.state === "restarting" ? status.target : null;
  useEffect(() => {
    if (restarting) startHandover(restarting, () => client.updates.serverVersion());
  }, [restarting, client]);
}

function startHandover(target: string, serverVersion: () => Promise<string | null>): void {
  const store = useHandoverStore.getState();
  if (store.phase === "waiting" && store.target === target) return;
  store.set("waiting", target);
  let sawDown = false;
  const started = Date.now();
  const tick = async () => {
    const version = await serverVersion();
    if (version === target) {
      remember(UPDATED_KEY, target);
      window.location.reload();
      return;
    }
    if (version === null) sawDown = true;
    else if (sawDown) {
      window.location.reload();
      return;
    }
    if (Date.now() - started > HANDOVER_TIMEOUT_MS) {
      useHandoverStore.getState().set("timeout", target);
      return;
    }
    setTimeout(() => void tick(), 1000);
  };
  setTimeout(() => void tick(), 800);
}

/** The version this page reloaded into after a hand-over (read once per page load). */
export const updatedTo: string | null = takeOnce(UPDATED_KEY);

function takeOnce(key: string): string | null {
  try {
    const value = sessionStorage.getItem(key);
    sessionStorage.removeItem(key);
    return value;
  } catch {
    return null;
  }
}

function remember(key: string, value: string): void {
  try {
    sessionStorage.setItem(key, value);
  } catch (error) {
    console.debug("sessionStorage unavailable", error);
  }
}

const DISMISSED_KEY = "codeden.update-dismissed";

/** Whether the update notice for `version` was dismissed ("Later") in this browser. */
export function updateDismissed(version: string): boolean {
  try {
    return localStorage.getItem(DISMISSED_KEY) === version;
  } catch {
    return false;
  }
}

export function dismissUpdate(version: string): void {
  try {
    localStorage.setItem(DISMISSED_KEY, version);
  } catch (error) {
    console.debug("localStorage unavailable", error);
  }
}

export function clearDismissedUpdate(): void {
  try {
    localStorage.removeItem(DISMISSED_KEY);
  } catch (error) {
    console.debug("localStorage unavailable", error);
  }
}

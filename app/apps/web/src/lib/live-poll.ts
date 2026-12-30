import { useSyncExternalStore } from "react";
import { useConnectionStore } from "@/stores/connection";

function isTabHidden(): boolean {
  return typeof document !== "undefined" && document.visibilityState === "hidden";
}

function subscribeVisibility(listener: () => void): () => void {
  if (typeof document === "undefined") return () => {};
  document.addEventListener("visibilitychange", listener);
  return () => document.removeEventListener("visibilitychange", listener);
}

function useTabHidden(): boolean {
  return useSyncExternalStore(subscribeVisibility, isTabHidden, () => false);
}

function useSocketHealthy(): boolean {
  return useConnectionStore((s) => s.socket === "open" && !s.disconnected);
}

function livePollInterval(opts: {
  readonly baseMs: number;
  readonly socketHealthy: boolean;
  readonly active: boolean;
  readonly hidden?: boolean;
  readonly hostOriginExpired?: boolean;
}): number | false {
  if (opts.hidden || opts.hostOriginExpired) return false;
  if (opts.socketHealthy && !opts.active) return false;
  return opts.baseMs;
}

export function useLivePollResolver(baseMs: number): (active: boolean) => number | false {
  const socketHealthy = useSocketHealthy();
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const hidden = useTabHidden();
  return (active: boolean) =>
    livePollInterval({ baseMs, socketHealthy, active, hidden, hostOriginExpired });
}

export function useLivePollInterval(baseMs: number, active: boolean): number | false {
  return useLivePollResolver(baseMs)(active);
}

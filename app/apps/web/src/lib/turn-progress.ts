import { useSyncExternalStore } from "react";

const heardAt = new Map<string, number>();
const listeners = new Set<() => void>();

function changed(): void {
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function recordTurnProgress(sessionId: string, turnId: string): void {
  for (const key of heardAt.keys()) {
    if (key.startsWith(`${sessionId}\0`)) heardAt.delete(key);
  }
  heardAt.set(`${sessionId}\0${turnId}`, Date.now());
  changed();
}

export function resetTurnProgress(): void {
  if (heardAt.size === 0) return;
  heardAt.clear();
  changed();
}

export function useTurnHeardAt(sessionId: string, turnId: string): number | null {
  return useSyncExternalStore(subscribe, () => heardAt.get(`${sessionId}\0${turnId}`) ?? null);
}

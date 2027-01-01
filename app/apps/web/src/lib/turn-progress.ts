import { useSyncExternalStore } from "react";

interface TurnProgressEntry {
  readonly heardAt: number;
  readonly phase: string | null;
  readonly label: string | null;
}

const entries = new Map<string, TurnProgressEntry>();
const listeners = new Set<() => void>();

function changed(): void {
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function recordTurnProgress(
  sessionId: string,
  turnId: string,
  phase?: string | null,
  label?: string | null,
): void {
  for (const key of entries.keys()) {
    if (key.startsWith(`${sessionId}\0`)) entries.delete(key);
  }
  entries.set(`${sessionId}\0${turnId}`, {
    heardAt: Date.now(),
    phase: phase?.trim() || null,
    label: label?.trim() || null,
  });
  changed();
}

export function resetTurnProgress(): void {
  if (entries.size === 0) return;
  entries.clear();
  changed();
}

export function useTurnHeardAt(sessionId: string, turnId: string): number | null {
  return useSyncExternalStore(
    subscribe,
    () => entries.get(`${sessionId}\0${turnId}`)?.heardAt ?? null,
  );
}

export function useTurnWaitingWorkspaceLabel(sessionId: string, turnId: string): string | null {
  return useSyncExternalStore(subscribe, () => {
    const entry = entries.get(`${sessionId}\0${turnId}`);
    return entry?.phase === "waiting_workspace" ? entry.label : null;
  });
}

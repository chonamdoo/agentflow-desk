import { useSyncExternalStore } from "react";

export interface TurnProgressEntry {
  readonly heardAt: number;
  readonly phase: string | null;
  readonly label: string | null;
}

export interface RoomBotProgressEntry {
  readonly heardAt: number;
  readonly phase: string | null;
  readonly label: string | null;
  readonly hasOutput: boolean;
}

const EMPTY_ROOM_PROGRESS: Readonly<Record<string, RoomBotProgressEntry>> = Object.freeze({});
const entries = new Map<string, TurnProgressEntry>();
const roomEntries = new Map<string, Readonly<Record<string, RoomBotProgressEntry>>>();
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

export function recordRoomProgress(payload: {
  readonly roomId: string;
  readonly botId: string;
  readonly phase?: string | null;
  readonly label?: string | null;
  readonly hasOutput?: boolean;
}): void {
  const prev = roomEntries.get(payload.roomId) ?? EMPTY_ROOM_PROGRESS;
  roomEntries.set(payload.roomId, {
    ...prev,
    [payload.botId]: {
      heardAt: Date.now(),
      phase: payload.phase?.trim() || null,
      label: payload.label?.trim() || null,
      hasOutput: Boolean(payload.hasOutput),
    },
  });
  changed();
}

export function clearRoomProgress(roomId: string): void {
  if (!roomEntries.delete(roomId)) return;
  changed();
}

export function resetTurnProgress(): void {
  if (entries.size === 0 && roomEntries.size === 0) return;
  entries.clear();
  roomEntries.clear();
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

export function useTurnProgressLabel(sessionId: string, turnId: string): string | null {
  return useSyncExternalStore(subscribe, () => {
    const entry = entries.get(`${sessionId}\0${turnId}`);
    return entry?.label ?? null;
  });
}

export function useRoomProgressMap(
  roomId: string | null | undefined,
): Readonly<Record<string, RoomBotProgressEntry>> {
  return useSyncExternalStore(subscribe, () =>
    roomId ? (roomEntries.get(roomId) ?? EMPTY_ROOM_PROGRESS) : EMPTY_ROOM_PROGRESS,
  );
}

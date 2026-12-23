import type { RoomProgressEnvelope } from "@codeden/contracts";
import { useSyncExternalStore } from "react";

export interface RoomProgressSnapshot {
  readonly chainId: string | null;
  readonly botId: string;
  readonly label: string;
  readonly hasOutput: boolean;
  readonly startedAt: number;
  readonly updatedAt: number;
}

const activeByRoom = new Map<string, RoomProgressSnapshot>();
const storeListeners = new Set<() => void>();

function emitChange(): void {
  for (const listener of storeListeners) listener();
}

export function recordRoomProgress({ payload, ts }: RoomProgressEnvelope): void {
  const { roomId, chainId, botId, label, hasOutput } = payload;
  const at = Date.parse(ts);
  const previous = activeByRoom.get(roomId);
  const sameTurn = previous?.botId === botId && previous.chainId === chainId;
  activeByRoom.set(roomId, {
    chainId,
    botId,
    label: label.trim(),
    hasOutput,
    startedAt: sameTurn ? previous.startedAt : at,
    updatedAt: at,
  });
  emitChange();
}

export function clearRoomProgress(roomId: string, answeredBy?: string): void {
  const active = activeByRoom.get(roomId);
  if (!active || (answeredBy !== undefined && answeredBy !== active.botId)) return;
  activeByRoom.delete(roomId);
  emitChange();
}

export function resetRoomProgressStore(): void {
  if (activeByRoom.size === 0) return;
  activeByRoom.clear();
  emitChange();
}

function subscribe(notify: () => void): () => void {
  storeListeners.add(notify);
  return () => {
    storeListeners.delete(notify);
  };
}

export function useRoomProgress(roomId: string | null): RoomProgressSnapshot | null {
  return useSyncExternalStore(subscribe, () =>
    roomId === null ? null : (activeByRoom.get(roomId) ?? null),
  );
}

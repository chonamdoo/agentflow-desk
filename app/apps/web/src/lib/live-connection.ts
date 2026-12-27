import { useSyncExternalStore } from "react";
import { useClientDisconnected } from "@/lib/offline-guard";
import { useConnectionStore } from "@/stores/connection";

const SOCKET_CLOSED_GRACE_MS = 400;
let socketClosedGraceSettled = false;
let socketClosedGraceTimer: ReturnType<typeof setTimeout> | null = null;
const socketGraceListeners = new Set<() => void>();

function notifySocketGrace() {
  for (const listener of socketGraceListeners) listener();
}

function syncSocketGrace(socket: "open" | "connecting" | "closed") {
  if (socket === "open") {
    if (socketClosedGraceTimer !== null) {
      clearTimeout(socketClosedGraceTimer);
      socketClosedGraceTimer = null;
    }
    if (socketClosedGraceSettled) {
      socketClosedGraceSettled = false;
      notifySocketGrace();
    }
    return;
  }
  if (socket !== "closed") return;
  if (socketClosedGraceSettled || socketClosedGraceTimer !== null) return;
  socketClosedGraceTimer = setTimeout(() => {
    socketClosedGraceTimer = null;
    if (useConnectionStore.getState().socket === "open") return;
    socketClosedGraceSettled = true;
    notifySocketGrace();
  }, SOCKET_CLOSED_GRACE_MS);
}

function subscribeSocketClosedGrace(listener: () => void) {
  socketGraceListeners.add(listener);
  syncSocketGrace(useConnectionStore.getState().socket);
  const unsubscribeStore = useConnectionStore.subscribe((state) => {
    syncSocketGrace(state.socket);
  });
  return () => {
    unsubscribeStore();
    socketGraceListeners.delete(listener);
    if (socketGraceListeners.size === 0) syncSocketGrace("open");
  };
}

function getSocketClosedGraceSnapshot() {
  return socketClosedGraceSettled;
}

export function useLiveConnectionLost(): boolean {
  const offline = useClientDisconnected();
  const socketClosedSettled = useSyncExternalStore(
    subscribeSocketClosedGrace,
    getSocketClosedGraceSnapshot,
    () => false,
  );
  return offline || socketClosedSettled;
}

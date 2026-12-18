import { useState, useSyncExternalStore } from "react";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useClientDisconnected } from "@/lib/offline-guard";
import { useOptionalSnapshotData } from "@/lib/queries";
import { useConnectionStore } from "@/stores/connection";

function watchVisibility(notify: () => void) {
  document.addEventListener("visibilitychange", notify);
  return () => document.removeEventListener("visibilitychange", notify);
}

function createViewStore() {
  let view = 0;
  return {
    read: () => (document.hidden ? null : view),
    subscribe: (notify: () => void) =>
      watchVisibility(() => {
        view += 1;
        notify();
      }),
  };
}

export function usePersonalView(): number | null {
  const [store] = useState(createViewStore);
  return useSyncExternalStore(store.subscribe, store.read, () => null);
}

export function usePersonalStyleScope() {
  const scope = usePersonalAssistScope();
  const hidden = useSyncExternalStore(
    watchVisibility,
    () => document.hidden,
    () => true,
  );
  return hidden ? null : scope;
}

export function usePersonalAssistScope() {
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const connected = useConnectionStore((s) => s.auth === "ok" && !s.checkingDrafts);
  const instance = useConnectionStore((s) => s.hostInstanceId);
  const scope = useConnectionStore((s) => s.draftScope);
  const account = useConnectionStore((s) => s.accountScope);
  const offline = useClientDisconnected();
  if (!connected || offline || !isCapabilityAvailable(capabilities, "personal_assist.reply_style"))
    return null;
  return JSON.stringify([instance, scope, account]);
}

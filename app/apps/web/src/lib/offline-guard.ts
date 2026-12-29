import type { UiLanguage } from "@codeden/contracts";
import { useSyncExternalStore } from "react";
import { ApiRequestError } from "@/lib/api/http";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";

function isBrowserOffline(): boolean {
  return typeof navigator !== "undefined" && navigator.onLine === false;
}

export function isClientDisconnected(): boolean {
  return isBrowserOffline() || useConnectionStore.getState().disconnected;
}

function subscribeConnectivity(notify: () => void) {
  const unsubscribe = useConnectionStore.subscribe(notify);
  window.addEventListener("online", notify);
  window.addEventListener("offline", notify);
  return () => {
    unsubscribe();
    window.removeEventListener("online", notify);
    window.removeEventListener("offline", notify);
  };
}

export function useClientDisconnected(): boolean {
  return useSyncExternalStore(subscribeConnectivity, isClientDisconnected, isClientDisconnected);
}

export function offlineActionErrorMessage(lang?: UiLanguage): string {
  const effective = lang ?? useLocaleStore.getState().language;
  return effective === "ko"
    ? "오프라인 상태입니다. 다시 연결된 뒤 직접 다시 시도해 주세요."
    : "You are offline. Reconnect and try again.";
}

export function createOfflineApiError(lang?: UiLanguage): ApiRequestError {
  return new ApiRequestError(0, "offline", offlineActionErrorMessage(lang));
}

export function isDuplicateHostReauthError(error?: unknown): boolean {
  if (!useConnectionStore.getState().hostOriginExpired) return false;
  if (error === undefined) return true;
  return (
    error instanceof ApiRequestError &&
    (error.code === "forbidden_host" || error.code === "offline")
  );
}

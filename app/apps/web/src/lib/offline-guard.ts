import type { UiLanguage } from "@codeden/contracts";
import { ApiRequestError } from "@/lib/api/http";
import { useConnectionStore } from "@/stores/connection";
import { useLocaleStore } from "@/stores/locale";

function isBrowserOffline(): boolean {
  return typeof navigator !== "undefined" && navigator.onLine === false;
}

export function isClientDisconnected(): boolean {
  return isBrowserOffline() || useConnectionStore.getState().disconnected;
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

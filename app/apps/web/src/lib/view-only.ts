import { useConnectionStore } from "@/stores/connection";
import { useI18n } from "./i18n";
import { offlineActionErrorMessage, useClientDisconnected } from "./offline-guard";

export const VIEW_ONLY_SEND_REASON = "보기만 권한에서는 메시지를 보낼 수 없습니다.";
export const VIEW_ONLY_CHANGE_REASON = "보기만 권한에서는 변경할 수 없습니다.";
const OTHER_DEVICE_REASON = "연결된 기기에서는 할 수 없는 작업입니다.";

const DEVICE_REFUSAL = "This endpoint is not permitted for this mobile session.";
const STANDARD_DEVICE_PATH =
  /^\/api\/(?:bots(?:\/|$)|schedules\/parse$|sessions\/[^/]+\/work-items(?:\/|$))/;
const MESSAGE_PATH = /^\/api\/bots\/(?:rooms\/)?[^/]+\/messages$/;
const CLOSED_TO_EVERY_DEVICE = /^\/api\/bots\/(?:import|packs|templates|backups)(?:\/|$)/;

const sentInPeriod = new WeakMap<Response, number>();

export async function botFetch(input: string, init?: RequestInit): Promise<Response> {
  const period = useConnectionStore.getState().connectionPeriod;
  const response = await fetch(input, init);
  sentInPeriod.set(response, period);
  return response;
}

export function isViewOnlyReason(text: string | null): boolean {
  return text === VIEW_ONLY_SEND_REASON || text === VIEW_ONLY_CHANGE_REASON;
}

export function useReadOnlyReason(): string | null {
  const { t } = useI18n();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  return viewOnly ? t("connection.viewOnlyReadonly") : null;
}

export function useWriteBlockedReason(callerDisconnected = false): string | null {
  const { lang, t } = useI18n();
  const connDisconnected = useClientDisconnected();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  if (callerDisconnected || connDisconnected) return offlineActionErrorMessage(lang);
  if (viewOnly) return t("connection.viewOnlyReadonly");
  return null;
}

export function explainDeviceRefusal(
  res: Response,
  code: string | null | undefined,
  message: string | null | undefined,
): string | null {
  if (res.status !== 403) return null;
  const readonlyRefusal = code === "readonly_forbidden";
  if (!readonlyRefusal && !(code === "forbidden" && message === DEVICE_REFUSAL)) return null;
  const { pathname } = new URL(res.url, window.location.href);
  if (
    !readonlyRefusal &&
    (!STANDARD_DEVICE_PATH.test(pathname) || CLOSED_TO_EVERY_DEVICE.test(pathname))
  ) {
    return OTHER_DEVICE_REASON;
  }
  useConnectionStore.getState().setViewOnly(sentInPeriod.get(res));
  return MESSAGE_PATH.test(pathname) ? VIEW_ONLY_SEND_REASON : VIEW_ONLY_CHANGE_REASON;
}

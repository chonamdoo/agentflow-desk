import { useConnectionStore } from "@/stores/connection";

export const VIEW_ONLY_SEND_REASON = "보기만 권한에서는 메시지를 보낼 수 없습니다.";
export const VIEW_ONLY_CHANGE_REASON = "보기만 권한에서는 변경할 수 없습니다.";
const OTHER_DEVICE_REASON = "연결된 기기에서는 할 수 없는 작업입니다.";

const DEVICE_REFUSAL = "This endpoint is not permitted for this mobile session.";
const CLOSED_TO_EVERY_DEVICE = /^\/api\/bots\/(?:import|packs|templates|backups)(?:\/|$)/;

export function isViewOnlyReason(text: string | null): boolean {
  return text === VIEW_ONLY_SEND_REASON || text === VIEW_ONLY_CHANGE_REASON;
}

export function explainDeviceRefusal(
  res: Response,
  code: string | null | undefined,
  message: string | null | undefined,
): string | null {
  if (res.status !== 403) return null;
  if (code !== "readonly_forbidden" && !(code === "forbidden" && message === DEVICE_REFUSAL)) {
    return null;
  }
  const { pathname } = new URL(res.url, window.location.href);
  if (!pathname.startsWith("/api/bots") || CLOSED_TO_EVERY_DEVICE.test(pathname)) {
    return OTHER_DEVICE_REASON;
  }
  useConnectionStore.getState().setViewOnly();
  return pathname.endsWith("/messages") ? VIEW_ONLY_SEND_REASON : VIEW_ONLY_CHANGE_REASON;
}

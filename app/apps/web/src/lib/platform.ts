import { copyText } from "./clipboard";

/**
 * PlatformBridge (§13): every browser platform feature the UI uses goes through this interface.
 */
export interface PlatformBridge {
  notificationPermission(): NotificationPermission | "unsupported";
  requestNotificationPermission(): Promise<NotificationPermission | "unsupported">;
  notify(title: string, opts?: { body?: string; tag?: string; onClick?: () => void }): boolean;
  openExternal(url: string): void;
  /** Unread count on the app icon (or the tab title as a fallback). */
  setBadge(count: number): void;
  /** Copies text, also on insecure origins (phones on the LAN); false when it failed. Never rejects. */
  writeClipboard(text: string): Promise<boolean>;
  isFocused(): boolean;
}

const baseTitle = typeof document !== "undefined" ? document.title : "Nara";

type BadgeNavigator = Navigator & {
  setAppBadge?: (n: number) => Promise<void>;
  clearAppBadge?: () => Promise<void>;
};

function notificationApi(): typeof Notification | null {
  if (typeof window === "undefined" || !("Notification" in window)) return null;
  const api = window.Notification;
  return typeof api === "function" ? api : null;
}

export function createWebPlatform(): PlatformBridge {
  const nav = (typeof navigator !== "undefined" ? navigator : undefined) as
    | BadgeNavigator
    | undefined;
  return {
    notificationPermission: () => {
      const api = notificationApi();
      return api ? api.permission : "unsupported";
    },
    async requestNotificationPermission() {
      const api = notificationApi();
      if (!api) return "unsupported";
      try {
        return await api.requestPermission();
      } catch {
        return api.permission;
      }
    },
    notify(title, opts) {
      const api = notificationApi();
      if (api?.permission !== "granted") return false;
      try {
        const n = new api(title, { body: opts?.body, tag: opts?.tag, icon: "/favicon.svg" });
        n.onclick = () => {
          window.focus();
          opts?.onClick?.();
          n.close();
        };
        return true;
      } catch {
        return false;
      }
    },
    openExternal(url) {
      window.open(url, "_blank", "noopener,noreferrer");
    },
    setBadge(count) {
      document.title = count > 0 ? `(${count}) ${baseTitle}` : baseTitle;
      if (nav?.setAppBadge) void (count > 0 ? nav.setAppBadge(count) : nav.clearAppBadge?.());
    },
    writeClipboard: (text) => copyText(text),
    isFocused: () => document.hasFocus() && document.visibilityState === "visible",
  };
}

export const platform: PlatformBridge = createWebPlatform();

export type NotificationChannelOutcome = "system" | "in_app" | "in_app_fallback" | "none";

export interface DeliveryChannelInput {
  focused: boolean;
  toasts: boolean;
  browser: boolean;
  allowSystemWhenFocused?: boolean;
  sendSystem: () => boolean;
  sendInApp: () => void;
}

export function deliverNotificationChannel(
  input: DeliveryChannelInput,
): NotificationChannelOutcome {
  if (input.focused) {
    if (input.toasts) {
      input.sendInApp();
      return "in_app";
    }
    if (input.allowSystemWhenFocused && input.browser && input.sendSystem()) {
      return "system";
    }
    return "none";
  }
  if (input.browser) {
    if (input.sendSystem()) {
      return "system";
    }
    if (input.toasts) {
      input.sendInApp();
      return "in_app_fallback";
    }
    return "none";
  }
  if (input.toasts) {
    input.sendInApp();
    return "in_app";
  }
  return "none";
}

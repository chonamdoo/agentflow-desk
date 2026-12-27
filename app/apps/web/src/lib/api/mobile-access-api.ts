import { z } from "zod";
import type { Fetcher } from "./http";

const MobileAccessSchema = z.object({
  mobile: z.object({ allowAccountManagement: z.boolean().default(false) }).prefault({}),
});

export const mobileAccountManagementKey = ["mobile-access", "account-management"] as const;

export interface MobileAccessApi {
  getAccountManagement(signal?: AbortSignal): Promise<boolean>;
  setAccountManagement(enabled: boolean): Promise<boolean>;
}

const readAccountManagement = (value: unknown): boolean =>
  MobileAccessSchema.parse(value).mobile.allowAccountManagement;

export function httpMobileAccessApi(http: Fetcher): MobileAccessApi {
  return {
    getAccountManagement: (signal) =>
      http.get("/settings", readAccountManagement, signal ? { signal } : undefined),
    setAccountManagement: (enabled) =>
      http.call(
        "PATCH",
        "/settings",
        { mobile: { allowAccountManagement: enabled } },
        readAccountManagement,
      ),
  };
}

export function mockMobileAccessApi(): MobileAccessApi {
  let allowed = false;
  return {
    async getAccountManagement() {
      return allowed;
    },
    async setAccountManagement(enabled) {
      allowed = enabled;
      return allowed;
    },
  };
}

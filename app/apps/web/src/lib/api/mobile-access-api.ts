import { z } from "zod";
import type { Fetcher } from "./http";

const MobileAccessSchema = z.object({
  mobile: z.object({ allowAccountManagement: z.boolean().default(false) }).prefault({}),
});

export interface MobileAccessApi {
  getAccountManagement(): Promise<boolean>;
  setAccountManagement(enabled: boolean): Promise<boolean>;
}

const readAccountManagement = (value: unknown): boolean =>
  MobileAccessSchema.parse(value).mobile.allowAccountManagement;

export function httpMobileAccessApi(http: Fetcher): MobileAccessApi {
  return {
    getAccountManagement: () => http.get("/settings", readAccountManagement),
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

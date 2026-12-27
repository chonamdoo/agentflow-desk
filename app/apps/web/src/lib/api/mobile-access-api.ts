import { z } from "zod";
import type { Fetcher } from "./http";

const MobileAccessSchema = z.object({
  mobile: z
    .object({
      allowAccountManagement: z.boolean().default(false),
      allowSecretRequests: z.boolean().default(false),
    })
    .prefault({}),
});

type MobileAllowance = keyof z.infer<typeof MobileAccessSchema>["mobile"];

export const mobileAccessKey = ["mobile-access"] as const;
export const mobileAccountManagementKey = [...mobileAccessKey, "account-management"] as const;
export const mobileSecretRequestsKey = [...mobileAccessKey, "secret-requests"] as const;

export interface MobileAccessApi {
  getAccountManagement(signal?: AbortSignal): Promise<boolean>;
  setAccountManagement(enabled: boolean): Promise<boolean>;
  getSecretRequests(signal?: AbortSignal): Promise<boolean>;
  setSecretRequests(enabled: boolean): Promise<boolean>;
}

const readAllowance =
  (name: MobileAllowance) =>
  (value: unknown): boolean =>
    MobileAccessSchema.parse(value).mobile[name];

export function httpMobileAccessApi(http: Fetcher): MobileAccessApi {
  const read = (name: MobileAllowance, signal?: AbortSignal) =>
    http.get("/settings", readAllowance(name), signal ? { signal } : undefined);
  const write = (name: MobileAllowance, enabled: boolean) =>
    http.call("PATCH", "/settings", { mobile: { [name]: enabled } }, readAllowance(name));
  return {
    getAccountManagement: (signal) => read("allowAccountManagement", signal),
    setAccountManagement: (enabled) => write("allowAccountManagement", enabled),
    getSecretRequests: (signal) => read("allowSecretRequests", signal),
    setSecretRequests: (enabled) => write("allowSecretRequests", enabled),
  };
}

export function mockMobileAccessApi(): MobileAccessApi {
  const allowed: Record<MobileAllowance, boolean> = {
    allowAccountManagement: false,
    allowSecretRequests: false,
  };
  const write = (name: MobileAllowance, enabled: boolean) => {
    allowed[name] = enabled;
    return enabled;
  };
  return {
    getAccountManagement: async () => allowed.allowAccountManagement,
    setAccountManagement: async (enabled) => write("allowAccountManagement", enabled),
    getSecretRequests: async () => allowed.allowSecretRequests,
    setSecretRequests: async (enabled) => write("allowSecretRequests", enabled),
  };
}

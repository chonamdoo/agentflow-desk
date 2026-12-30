import {
  RemoteWorkLeasesResponse,
  RemoteWorkPlansResponse,
  RemoteWorkStatusResponse,
  RemoteWorkStopLeaseResponse,
  RemoteWorkSweepResponse,
} from "@codeden/contracts";
import { ApiRequestError, type Fetcher } from "./http";

export type RemoteWorkUnavailableKind =
  | "disabled"
  | "not_mounted"
  | "unauthorized"
  | "forbidden_non_owner"
  | "network_error"
  | "request_error";

export interface RemoteWorkLeaseFilter {
  readonly projectId?: string;
  readonly sessionId?: string;
}

export interface RemoteWorkApi {
  getStatus(signal?: AbortSignal): Promise<RemoteWorkStatusResponse>;
  listPlans(signal?: AbortSignal): Promise<RemoteWorkPlansResponse>;
  listLeases(
    filter?: RemoteWorkLeaseFilter,
    signal?: AbortSignal,
  ): Promise<RemoteWorkLeasesResponse>;
  stopLease(leaseId: string): Promise<RemoteWorkStopLeaseResponse>;
  sweepExpiredLeases(): Promise<RemoteWorkSweepResponse>;
}

const REMOTE_ENCRYPTED_CAPABILITY_ID = "remote.encrypted";

export function classifyRemoteWorkUnavailableError(error: unknown): RemoteWorkUnavailableKind {
  if (error instanceof ApiRequestError) {
    if (error.status === 0 || error.code === "network") {
      return "network_error";
    }
    if (error.code === "encrypted_remote_disabled") {
      return "disabled";
    }
    if (error.code === "capability_unavailable") {
      return !error.capability || error.capability === REMOTE_ENCRYPTED_CAPABILITY_ID
        ? "disabled"
        : "request_error";
    }
    if (error.status === 503) {
      return "disabled";
    }
    if (error.status === 404) {
      return "not_mounted";
    }
    if (error.status === 401) {
      return "unauthorized";
    }
    if (error.status === 403) {
      return "forbidden_non_owner";
    }
    return "request_error";
  }
  return "request_error";
}

export const remoteWorkKeys = {
  all: ["remote-work"] as const,
  host: (hostInstanceId?: string | null) => [...remoteWorkKeys.all, hostInstanceId ?? ""] as const,
  status: (hostInstanceId?: string | null) =>
    [...remoteWorkKeys.host(hostInstanceId), "status"] as const,
  plans: (hostInstanceId?: string | null) =>
    [...remoteWorkKeys.host(hostInstanceId), "plans"] as const,
  leases: (hostInstanceId: string | null | undefined, filter: RemoteWorkLeaseFilter) =>
    [
      ...remoteWorkKeys.host(hostInstanceId),
      "leases",
      filter.projectId ?? "",
      filter.sessionId ?? "",
    ] as const,
};

export function httpRemoteWorkApi(http: Fetcher): RemoteWorkApi {
  return {
    getStatus: (signal) =>
      http.get("/remote-work/status", RemoteWorkStatusResponse.parse, signal ? { signal } : {}),
    listPlans: (signal) =>
      http.get("/remote-work/plans", RemoteWorkPlansResponse.parse, signal ? { signal } : {}),
    listLeases: (filter = {}, signal) => {
      const params = new URLSearchParams();
      if (filter.projectId) params.set("projectId", filter.projectId);
      if (filter.sessionId) params.set("sessionId", filter.sessionId);
      const qs = params.size > 0 ? `?${params.toString()}` : "";
      return http.get(
        `/remote-work/leases${qs}`,
        RemoteWorkLeasesResponse.parse,
        signal ? { signal } : {},
      );
    },
    stopLease: (leaseId) =>
      http.post(
        `/remote-work/leases/${encodeURIComponent(leaseId)}/stop`,
        {},
        RemoteWorkStopLeaseResponse.parse,
      ),
    sweepExpiredLeases: () =>
      http.post("/remote-work/leases/sweep", {}, RemoteWorkSweepResponse.parse),
  };
}

function disabledError(): ApiRequestError {
  return new ApiRequestError(
    503,
    "capability_unavailable",
    "Encrypted remote ingress is disabled.",
    {
      capability: REMOTE_ENCRYPTED_CAPABILITY_ID,
      capabilityReason: "disabled",
    },
  );
}

export function mockRemoteWorkApi(): RemoteWorkApi {
  return {
    getStatus: async () => {
      throw disabledError();
    },
    listPlans: async () => {
      throw disabledError();
    },
    listLeases: async () => {
      throw disabledError();
    },
    stopLease: async () => {
      throw disabledError();
    },
    sweepExpiredLeases: async () => {
      throw disabledError();
    },
  };
}

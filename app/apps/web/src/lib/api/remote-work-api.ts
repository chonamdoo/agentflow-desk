import {
  RemoteWorkLeasesResponse,
  RemoteWorkPlansResponse,
  RemoteWorkStatusResponse,
  RemoteWorkStopLeaseResponse,
  RemoteWorkSweepResponse,
} from "@codeden/contracts";
import { z } from "zod";
import { serverOrigin } from "@/lib/api";
import { explainDeviceRefusal, botFetch as fetch } from "@/lib/view-only";
import { useConnectionStore } from "@/stores/connection";

const ErrorEnvelopeSchema = z.object({
  error: z
    .object({
      code: z.string().optional(),
      message: z.string().optional(),
    })
    .optional(),
});

export class RemoteWorkApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "RemoteWorkApiError";
  }
}

export type RemoteWorkUnavailableKind =
  | "disabled"
  | "not_mounted"
  | "forbidden_non_owner"
  | "network_error";

export function classifyRemoteWorkUnavailableError(
  error: unknown,
): RemoteWorkUnavailableKind | null {
  if (!(error instanceof RemoteWorkApiError)) {
    return error instanceof Error ? "network_error" : null;
  }
  if (
    error.code === "encrypted_remote_disabled" ||
    error.code === "capability_unavailable" ||
    error.status === 503
  ) {
    return "disabled";
  }
  if (error.status === 404) {
    return "not_mounted";
  }
  if (error.status === 403) {
    return "forbidden_non_owner";
  }
  return null;
}

export const remoteWorkKeys = {
  all: ["remote-work"] as const,
  status: () => [...remoteWorkKeys.all, "status"] as const,
  plans: () => [...remoteWorkKeys.all, "plans"] as const,
  leases: (filter: { projectId?: string; sessionId?: string }) =>
    [...remoteWorkKeys.all, "leases", filter.projectId ?? "", filter.sessionId ?? ""] as const,
};

async function parseRemoteWorkResponse<T>(res: Response, schema: z.ZodType<T>): Promise<T> {
  if (res.status === 401) {
    useConnectionStore.getState().setAuth("unauthorized");
  }
  const raw: unknown = await res.json().catch(() => null);
  if (!res.ok) {
    const parsedErr = ErrorEnvelopeSchema.safeParse(raw);
    const code =
      parsedErr.success && parsedErr.data.error?.code
        ? parsedErr.data.error.code
        : `http_${res.status}`;
    const message =
      parsedErr.success && parsedErr.data.error?.message
        ? parsedErr.data.error.message
        : `Request failed with HTTP ${res.status}`;
    explainDeviceRefusal(res, code, message);
    throw new RemoteWorkApiError(res.status, code, message);
  }
  const parsed = schema.safeParse(raw);
  if (!parsed.success) {
    throw new RemoteWorkApiError(
      res.status,
      "invalid_response",
      "Invalid remote-work server payload",
    );
  }
  return parsed.data;
}

export async function getRemoteWorkStatus(signal?: AbortSignal): Promise<RemoteWorkStatusResponse> {
  const res = await fetch(`${serverOrigin}/api/remote-work/status`, {
    credentials: "include",
    signal,
  });
  return parseRemoteWorkResponse(res, RemoteWorkStatusResponse);
}

export async function listRemoteWorkPlans(signal?: AbortSignal): Promise<RemoteWorkPlansResponse> {
  const res = await fetch(`${serverOrigin}/api/remote-work/plans`, {
    credentials: "include",
    signal,
  });
  return parseRemoteWorkResponse(res, RemoteWorkPlansResponse);
}

export async function listRemoteWorkLeases(
  filter: { projectId?: string; sessionId?: string } = {},
  signal?: AbortSignal,
): Promise<RemoteWorkLeasesResponse> {
  const params = new URLSearchParams();
  if (filter.projectId) params.set("projectId", filter.projectId);
  if (filter.sessionId) params.set("sessionId", filter.sessionId);
  const qs = params.size > 0 ? `?${params.toString()}` : "";
  const res = await fetch(`${serverOrigin}/api/remote-work/leases${qs}`, {
    credentials: "include",
    signal,
  });
  return parseRemoteWorkResponse(res, RemoteWorkLeasesResponse);
}

export async function stopRemoteWorkLease(leaseId: string): Promise<RemoteWorkStopLeaseResponse> {
  const res = await fetch(
    `${serverOrigin}/api/remote-work/leases/${encodeURIComponent(leaseId)}/stop`,
    {
      method: "POST",
      credentials: "include",
    },
  );
  return parseRemoteWorkResponse(res, RemoteWorkStopLeaseResponse);
}

export async function sweepRemoteWorkLeases(): Promise<RemoteWorkSweepResponse> {
  const res = await fetch(`${serverOrigin}/api/remote-work/leases/sweep`, {
    method: "POST",
    credentials: "include",
  });
  return parseRemoteWorkResponse(res, RemoteWorkSweepResponse);
}

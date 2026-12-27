import type { SecretRequestRecord, SessionSecretRequestUpdatedPayload } from "@codeden/contracts";
import type { QueryClient } from "@tanstack/react-query";
import { ApiRequestError } from "@/lib/api/http";
import type { MessageKey } from "@/lib/i18n";

export type SecretRequestLock = "owner" | "readonly" | "replayed";

export const allSecretRequestsKey = ["session-secret-requests"] as const;

export const secretRequestsKey = (sessionId: string) =>
  [...allSecretRequestsKey, sessionId] as const;

const allLiveSecretRequestsKey = ["session-secret-request-live"] as const;

export const liveSecretRequestKey = (sessionId: string) =>
  [...allLiveSecretRequestsKey, sessionId] as const;

export async function reloadSecretRequests(
  queryClient: QueryClient,
  sessionId: string,
): Promise<void> {
  const queryKey = secretRequestsKey(sessionId);
  await queryClient.cancelQueries({ queryKey });
  await queryClient.invalidateQueries({ queryKey });
}

export function applySecretRequestUpdate(
  queryClient: QueryClient,
  update: SessionSecretRequestUpdatedPayload,
): void {
  queryClient.setQueryData<SessionSecretRequestUpdatedPayload>(
    liveSecretRequestKey(update.sessionId),
    update,
  );
  void reloadSecretRequests(queryClient, update.sessionId);
}

export function patchSecretRequest(
  queryClient: QueryClient,
  sessionId: string,
  requestId: string,
  patch: Pick<SecretRequestRecord, "status" | "answeredAt">,
): void {
  queryClient.setQueryData<SecretRequestRecord[]>(secretRequestsKey(sessionId), (records) =>
    records?.map((record) => (record.requestId === requestId ? { ...record, ...patch } : record)),
  );
}

export function forgetSecretRequests(queryClient: QueryClient, sessionId: string): void {
  queryClient.removeQueries({ queryKey: secretRequestsKey(sessionId) });
  queryClient.removeQueries({ queryKey: liveSecretRequestKey(sessionId) });
}

export function secretRequestLockFrom(error: unknown): SecretRequestLock | null {
  if (!(error instanceof ApiRequestError) || error.status !== 403) return null;
  return error.code === "owner_required" ? "owner" : "readonly";
}

export function resetLockedSecretRequests(queryClient: QueryClient): void {
  void queryClient.resetQueries({ queryKey: allLiveSecretRequestsKey });
  void queryClient.resetQueries({
    queryKey: allSecretRequestsKey,
    predicate: (query) => secretRequestLockFrom(query.state.error) !== null,
  });
}

const ERROR_KEYS: Readonly<Record<string, MessageKey>> = {
  not_found: "secretRequest.error.notFound",
  already_answered: "secretRequest.error.alreadyAnswered",
  agent_stopped: "secretRequest.error.agentStopped",
  expired: "secretRequest.error.expired",
  fields_mismatch: "secretRequest.error.invalid",
  invalid_value: "secretRequest.error.invalid",
  owner_required: "secretRequest.lock.owner",
  forbidden: "secretRequest.lock.readonly",
  store_failed: "secretRequest.error.storeFailed",
  network: "secretRequest.error.network",
};

export function secretRequestErrorKey(error: unknown): MessageKey {
  const code = error instanceof ApiRequestError ? error.code : "";
  return Object.hasOwn(ERROR_KEYS, code)
    ? (ERROR_KEYS[code] as MessageKey)
    : "secretRequest.error.storeFailed";
}

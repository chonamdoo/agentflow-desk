import type { Snapshot } from "@codeden/contracts";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";

type SnapshotLoader = () => Promise<Snapshot>;

const inFlightByOwner = new WeakMap<object, Map<string, Promise<Snapshot>>>();

function snapshotRequestScopeKey(): string {
  const conn = useConnectionStore.getState();
  const accountScope = conn.draftScope?.accountScope ?? conn.accountScope ?? "";
  const hostInstanceId = conn.hostInstanceId ?? "";
  return `${getComposerDraftAuthEpoch()}\0${hostInstanceId}\0${accountScope}\0${conn.connectionPeriod}`;
}

export function coalesceSnapshotRequest(
  owner: object,
  load: SnapshotLoader,
  scopeKey = snapshotRequestScopeKey(),
): Promise<Snapshot> {
  let byScope = inFlightByOwner.get(owner);
  if (!byScope) {
    byScope = new Map();
    inFlightByOwner.set(owner, byScope);
  }
  const existing = byScope.get(scopeKey);
  if (existing) return existing;
  let promise: Promise<Snapshot>;
  try {
    promise = load();
  } catch (error) {
    return Promise.reject(error);
  }
  if (!byScope.has(scopeKey)) {
    const tracked = promise.finally(() => {
      if (byScope?.get(scopeKey) === tracked) {
        byScope.delete(scopeKey);
      }
    });
    byScope.set(scopeKey, tracked);
    return tracked;
  }
  return promise;
}

export function clearSnapshotCoalesce(owner: object): void {
  inFlightByOwner.delete(owner);
}

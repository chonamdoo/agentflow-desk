import type { Snapshot } from "@codeden/contracts";
import { queryOptions, replaceEqualDeep } from "@tanstack/react-query";
import type { CodeDenClient } from "./api/client";

export const snapshotKey = ["snapshot"] as const;

export function newerSnapshot(current: Snapshot | undefined, incoming: Snapshot): Snapshot {
  if (
    current &&
    (current.seq > incoming.seq ||
      (current.seq === incoming.seq && current.generatedAt > incoming.generatedAt))
  ) {
    return current;
  }
  return incoming;
}

export function snapshotQuery(client: CodeDenClient) {
  return queryOptions({
    queryKey: snapshotKey,
    queryFn: async ({ signal }) => {
      signal.throwIfAborted();
      return client.getSnapshot();
    },
    structuralSharing: (current, incoming) =>
      replaceEqualDeep(
        current,
        newerSnapshot(current as Snapshot | undefined, incoming as Snapshot),
      ),
    staleTime: Infinity,
  });
}

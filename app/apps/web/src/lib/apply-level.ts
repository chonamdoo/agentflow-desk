import type { Session, Snapshot } from "@codeden/contracts";
import type { QueryClient } from "@tanstack/react-query";
import type { CodeDenClient } from "@/lib/api";
import type { LevelChange } from "@/lib/project-permissions";
import { snapshotKey } from "@/lib/queries";

export interface LevelOutcome {
  change: LevelChange;
  updated?: Session;
  error?: string;
}

export async function applyLevels(
  client: CodeDenClient,
  queryClient: QueryClient,
  changes: readonly LevelChange[],
): Promise<LevelOutcome[]> {
  const outcomes = await Promise.all(
    changes.map(
      (change): Promise<LevelOutcome> =>
        client.updateSession(change.session.id, { autonomy: change.to }).then(
          (updated) => ({ change, updated }),
          (e: unknown) => ({ change, error: e instanceof Error ? e.message : String(e) }),
        ),
    ),
  );
  const updated = new Map(outcomes.flatMap((o) => (o.updated ? [[o.updated.id, o.updated]] : [])));
  queryClient.setQueryData<Snapshot>(snapshotKey, (s) =>
    s ? { ...s, sessions: s.sessions.map((x) => updated.get(x.id) ?? x) } : s,
  );
  return outcomes;
}

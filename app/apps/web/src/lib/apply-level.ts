import type { Session } from "@codeden/contracts";
import type { QueryClient } from "@tanstack/react-query";
import { applySession } from "@/components/composer/session-account";
import type { CodeDenClient } from "@/lib/api";
import type { LevelChange } from "@/lib/project-permissions";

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
  for (const { updated } of outcomes) if (updated) applySession(queryClient, updated);
  return outcomes;
}

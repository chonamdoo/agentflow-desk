import {
  CHECK_RUN_NOTICE,
  CheckRunData,
  COMPLETION_CHECK_KIND,
  checkRunItemId,
  type ItemOf,
} from "@codeden/contracts";
import type { TranscriptState } from "./reducer";

export function checkReturnOf(
  state: TranscriptState,
  item: ItemOf<"user_message">,
  turnId: string,
): { attempt: number | null } | null {
  const { origin, from } = item.input;
  if (origin !== undefined && origin !== COMPLETION_CHECK_KIND) return null;
  let attempt: number | null = null;
  for (const { item: other } of Object.values(state.items)) {
    if (other.kind !== COMPLETION_CHECK_KIND) continue;
    const index = other.autoTurnIds.indexOf(turnId);
    if (index >= 0) attempt = index + 1;
  }
  const bySender = from === undefined;
  const marked =
    origin === COMPLETION_CHECK_KIND ||
    (bySender && (attempt !== null || state.turns[turnId]?.kind === COMPLETION_CHECK_KIND));
  return marked ? { attempt } : null;
}

/** The check run a card shows (§9 Project checks), or null for any other notice. */
export function checkRunOf(item: ItemOf<"notice">): CheckRunData | null {
  if (item.code !== CHECK_RUN_NOTICE) return null;
  const parsed = CheckRunData.safeParse(item.data);
  return parsed.success ? parsed.data : null;
}

/**
 * Whether the session's checks are running after the thread's latest turn: its card is still
 * in progress. The session is idle meanwhile, and Stop ends the run.
 */
export function checksRunning(state: TranscriptState, threadId: string): boolean {
  const last = state.threads[threadId]?.turnIds.at(-1);
  if (!last) return false;
  const item = state.items[checkRunItemId(last)]?.item;
  return item?.kind === "notice" && item.status === "in_progress" && checkRunOf(item) !== null;
}

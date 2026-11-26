import type { DatabaseSync } from "node:sqlite";
import type { BotRealtimeBroadcaster } from "../../realtime/bot-events";
import type { ArtifactVault } from "../receipts/receipt-validators";
import {
  type BotModelExecutor,
  type ExecuteBotRunLiveResult,
  executeBotRunLive,
  reconstructPersistedPrompt,
} from "./bot-live-run";
import { collectPendingOwnerMessages } from "./owner-messages";
import { BotRunRuntime } from "./run-fsm";

export type ResumeOutcome =
  | { readonly resumed: true; readonly result: ExecuteBotRunLiveResult }
  | { readonly resumed: false; readonly reason: string };

/**
 * Gives a run that is waiting on the owner (`WAITING_APPROVAL`, e.g. after it showed a form or an
 * approval was denied) its next turn once owner input is waiting in the run log. The turn reads
 * that input as `ownerMessages`; the run's own prompt is replayed unchanged, so the step input
 * digest still matches. Does nothing for any other state: a run in `NEEDS_YOU` is resumed only
 * through its explicit `resume_run` approval.
 */
export async function resumeRunWithOwnerInput(opts: {
  readonly db: DatabaseSync;
  readonly botId: string;
  readonly runId: string;
  readonly actorId: string;
  readonly modelExecutor: BotModelExecutor;
  readonly vault?: ArtifactVault;
  readonly broadcaster?: BotRealtimeBroadcaster;
  readonly instructionsMd?: string;
}): Promise<ResumeOutcome> {
  const runtime = new BotRunRuntime(opts.db, {
    vault: { get: () => null },
    skipSchemaInit: true,
    approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
  });
  const run = runtime.getRun(opts.runId);
  if (!run || run.botId !== opts.botId) return { resumed: false, reason: "run_not_found" };
  if (run.state !== "WAITING_APPROVAL") return { resumed: false, reason: "run_not_waiting" };
  if (collectPendingOwnerMessages(runtime, opts.runId).messages.length === 0) {
    return { resumed: false, reason: "no_owner_input" };
  }
  const prompt = reconstructPersistedPrompt(runtime, opts.runId);
  if (prompt.length === 0) return { resumed: false, reason: "no_persisted_prompt" };
  const result = await executeBotRunLive({
    db: opts.db,
    botId: opts.botId,
    runId: opts.runId,
    prompt,
    actorId: opts.actorId,
    modelExecutor: opts.modelExecutor,
    ...(opts.vault ? { vault: opts.vault } : {}),
    ...(opts.broadcaster ? { broadcaster: opts.broadcaster } : {}),
    ...(opts.instructionsMd !== undefined ? { instructionsMd: opts.instructionsMd } : {}),
  });
  return { resumed: true, result };
}

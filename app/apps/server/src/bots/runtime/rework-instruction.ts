import type { DatabaseSync } from "node:sqlite";
import { redactSecrets } from "@codeden/contracts";
import { BotRunRuntime, TERMINAL_BOT_RUN_STATES } from "./run-fsm";

/** Run-log event that carries an owner's reason for denying an approval, as rework input. */
export const REWORK_INSTRUCTION_EVENT = "run.rework_instruction";
const REWORK_INSTRUCTION_MAX_CHARS = 2000;

function sanitizeReworkInstruction(raw: string): string {
  return redactSecrets(raw)
    .replace(/\p{Cc}/gu, " ")
    .trim()
    .slice(0, REWORK_INSTRUCTION_MAX_CHARS);
}

/**
 * Appends the owner's deny reason to the bot run's event log so the next turn of that run reads
 * it as an instruction (see `reconstructPersistedPrompt`). Returns false when there is nothing to
 * forward to: no run, a finished run, or an empty reason.
 */
export function recordReworkInstruction(
  db: DatabaseSync,
  input: {
    readonly runId: string;
    readonly botId: string;
    readonly approvalId: string;
    readonly reason: string;
    readonly by: string;
    readonly channel: string;
    readonly nowMs: number;
  },
): boolean {
  const instruction = sanitizeReworkInstruction(input.reason);
  if (instruction.length === 0) return false;
  const runtime = new BotRunRuntime(db, {
    vault: { get: () => null },
    now: () => input.nowMs,
    skipSchemaInit: true,
    approvalConsumer: { consume: () => ({ consumed: false, reason: "unused" }) },
  });
  const run = runtime.getRun(input.runId);
  if (!run || run.botId !== input.botId || TERMINAL_BOT_RUN_STATES.has(run.state)) return false;
  runtime.appendEvent(input.runId, REWORK_INSTRUCTION_EVENT, {
    approvalId: input.approvalId,
    instruction,
    source: "approval_deny",
    by: input.by,
    channel: input.channel,
  });
  return true;
}

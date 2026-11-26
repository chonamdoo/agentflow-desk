import { REWORK_INSTRUCTION_EVENT } from "./rework-instruction";
import type { BotRunRuntime } from "./run-fsm";

/** Run-log event: what the owner submitted through an approved GenUI form. */
export const GENUI_SUBMISSION_EVENT = "run.genui_submission";
const OWNER_MESSAGES_DELIVERED_EVENT = "run.owner_messages_delivered";

export interface PendingOwnerMessages {
  /** Highest event seq the messages cover; pass it back to `markOwnerMessagesDelivered`. */
  readonly upToSeq: number;
  readonly messages: readonly string[];
}

function render(type: string, payloadJson: string): string | null {
  try {
    const payload = JSON.parse(payloadJson) as Record<string, unknown>;
    if (type === REWORK_INSTRUCTION_EVENT && typeof payload.instruction === "string") {
      return `[Owner rework instruction]\n${payload.instruction}`;
    }
    if (type === GENUI_SUBMISSION_EVENT && payload.values && typeof payload.values === "object") {
      const lines = Object.entries(payload.values as Record<string, unknown>)
        .filter((entry): entry is [string, string] => typeof entry[1] === "string")
        .map(([field, value]) => `- ${field}: ${value}`);
      const title = typeof payload.title === "string" ? ` "${payload.title}"` : "";
      return `[Owner form submission${title}]\n${lines.join("\n")}`;
    }
  } catch {
    return null;
  }
  return null;
}

/**
 * Owner input recorded in the run log that no turn has read yet, as separate user messages. These
 * are deliberately not part of `run.prompt*`, which the step input digest is computed over, so a
 * deny or form approval that lands while a turn is in flight cannot trip that integrity check.
 */
export function collectPendingOwnerMessages(
  runtime: BotRunRuntime,
  runId: string,
): PendingOwnerMessages {
  const events = runtime.listRunEvents(runId);
  let deliveredUpTo = 0;
  for (const event of events) {
    if (event.type !== OWNER_MESSAGES_DELIVERED_EVENT) continue;
    try {
      const upToSeq = (JSON.parse(event.payloadJson) as { upToSeq?: unknown }).upToSeq;
      if (typeof upToSeq === "number") deliveredUpTo = Math.max(deliveredUpTo, upToSeq);
    } catch {
      // an unreadable marker delivers nothing and hides nothing
    }
  }
  const messages: string[] = [];
  let upToSeq = deliveredUpTo;
  for (const event of events) {
    if (event.seq <= deliveredUpTo) continue;
    const text = render(event.type, event.payloadJson);
    if (text === null) continue;
    messages.push(text);
    upToSeq = Math.max(upToSeq, event.seq);
  }
  return { upToSeq, messages };
}

export function markOwnerMessagesDelivered(
  runtime: BotRunRuntime,
  runId: string,
  pending: PendingOwnerMessages,
): void {
  if (pending.messages.length === 0) return;
  runtime.appendEvent(runId, OWNER_MESSAGES_DELIVERED_EVENT, { upToSeq: pending.upToSeq });
}

/** The model-facing turn text: the run's own prompt, then each owner message as its own block. */
export function composeTurnPrompt(prompt: string, ownerMessages: readonly string[] | undefined) {
  if (!ownerMessages || ownerMessages.length === 0) return prompt;
  return `${prompt}\n\n${ownerMessages.map((m) => `---\n${m}`).join("\n\n")}`;
}

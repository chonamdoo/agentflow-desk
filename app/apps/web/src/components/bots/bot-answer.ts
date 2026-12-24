import { type BotAnsweredBy, BotAnsweredBySchema } from "@codeden/contracts/bots";

export interface BotAnswerView {
  readonly bindingId: string | null;
  readonly bindingGeneration: number;
  readonly answeredBy: BotAnsweredBy;
}

export function readBotAnswer(row: {
  readonly bindingId?: string | null;
  readonly bindingGeneration?: number;
  readonly answeredBy?: unknown;
}): BotAnswerView | undefined {
  const answeredBy = BotAnsweredBySchema.safeParse(row.answeredBy);
  if (!answeredBy.success || row.bindingGeneration === undefined) return undefined;
  return {
    bindingId: row.bindingId ?? null,
    bindingGeneration: row.bindingGeneration,
    answeredBy: answeredBy.data,
  };
}

export function answerModelLabel({ answeredBy }: BotAnswerView): string {
  return answeredBy.source === "default"
    ? "default"
    : (answeredBy.model ?? answeredBy.providerLabel ?? "default");
}

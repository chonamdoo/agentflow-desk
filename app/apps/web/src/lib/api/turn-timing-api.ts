import { z } from "zod";
import type { Fetcher } from "./http";

const TurnTimingSchema = z.object({
  turnId: z.string(),
  startedAtMs: z.number(),
  startedAtSource: z.string(),
  budgetMs: z.number().nonnegative().nullable(),
  inactivityBudgetMs: z.number().nonnegative().nullable(),
  isRunDoneTruth: z.literal(false),
});

export type TurnTiming = z.infer<typeof TurnTimingSchema>;

function parseTurnTiming(response: unknown): TurnTiming | null {
  const parsed = z.object({ turnTiming: TurnTimingSchema }).safeParse(response);
  return parsed.success ? parsed.data.turnTiming : null;
}

export interface TurnTimingApi {
  get(sessionId: string, signal?: AbortSignal): Promise<TurnTiming | null>;
}

export function httpTurnTimingApi(http: Fetcher): TurnTimingApi {
  return {
    get: (sessionId, signal) =>
      http.get(
        `/sessions/${encodeURIComponent(sessionId)}/snapshot?turns=1&countEarlier=false`,
        parseTurnTiming,
        signal ? { signal } : undefined,
      ),
  };
}

export function mockTurnTimingApi(): TurnTimingApi {
  return {
    async get() {
      return null;
    },
  };
}

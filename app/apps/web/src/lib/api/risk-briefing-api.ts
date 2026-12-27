import { z } from "zod";

const HardToUndoPathSchema = z.object({
  path: z.string(),
  reason: z.string(),
  matchedGlob: z.string().optional(),
});

const ScopeCheckSchema = z.object({
  command: z.string().nullish(),
  status: z.string(),
  reason: z.string().nullish(),
  chainId: z.string().nullish(),
  originTurnId: z.string().nullish(),
});

const RiskBriefingSchema = z.object({
  schema: z.literal(1),
  riskTier: z.enum(["low", "standard", "human_required"]),
  hardestToUndoPaths: z.array(HardToUndoPathSchema),
  hardestToUndoTotalCount: z.number().int().nonnegative(),
  diffIncomplete: z.boolean(),
  verifiedScope: z.array(ScopeCheckSchema),
  unverifiedScope: z.array(ScopeCheckSchema),
  verifiedTruncated: z.boolean(),
  unverifiedTruncated: z.boolean(),
});

export type RiskBriefing = z.infer<typeof RiskBriefingSchema>;

export function parseRiskBriefing(response: unknown): RiskBriefing | undefined {
  const parsed = z.object({ riskBriefing: RiskBriefingSchema }).safeParse(response);
  return parsed.success ? parsed.data.riskBriefing : undefined;
}

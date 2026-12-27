import { InboxItem } from "@codeden/contracts";
import { z } from "zod";
import type { Fetcher } from "./http";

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

const ConflictSessionSchema = z.object({
  id: z.string(),
  title: z.string(),
});

const WorktreeConflictsSchema = z.object({
  conflicts: z.array(
    z.object({
      sessionA: ConflictSessionSchema,
      sessionB: ConflictSessionSchema,
      sameWorktree: z.boolean(),
      overlappingPaths: z.array(z.string()),
      overlappingCount: z.number().int().nonnegative(),
    }),
  ),
  truncated: z.boolean(),
});

export type WorktreeConflicts = z.infer<typeof WorktreeConflictsSchema>;

const PrFeedbackFixSchema = z.object({
  ok: z.literal(true),
  duplicate: z.boolean(),
  inboxItem: InboxItem,
  isRunDoneTruth: z.literal(false),
});

export type PrFeedbackFix = z.infer<typeof PrFeedbackFixSchema>;

export interface WorkAssistApi {
  getTurnTiming(sessionId: string): Promise<TurnTiming | null>;
  getWorktreeConflicts(projectId: string): Promise<WorktreeConflicts>;
  startPrFeedbackFix(inboxItemId: string): Promise<PrFeedbackFix>;
}

export function httpWorkAssistApi(http: Fetcher): WorkAssistApi {
  return {
    getTurnTiming: (sessionId) =>
      http.get(
        `/sessions/${encodeURIComponent(sessionId)}/snapshot?turns=1&countEarlier=false`,
        parseTurnTiming,
      ),
    getWorktreeConflicts: (projectId) =>
      http.get(`/projects/${encodeURIComponent(projectId)}/worktree-conflicts`, (v) =>
        WorktreeConflictsSchema.parse(v),
      ),
    startPrFeedbackFix: (inboxItemId) =>
      http.post(`/inbox/${encodeURIComponent(inboxItemId)}/pr-feedback/fix`, {}, (v) =>
        PrFeedbackFixSchema.parse(v),
      ),
  };
}

export function mockWorkAssistApi(): WorkAssistApi {
  return {
    async getTurnTiming() {
      return null;
    },
    async getWorktreeConflicts() {
      return { conflicts: [], truncated: false };
    },
    async startPrFeedbackFix() {
      throw new Error("Pull request fix turns need a running server");
    },
  };
}

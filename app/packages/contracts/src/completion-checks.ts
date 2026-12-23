import { z } from "zod";
import { Id } from "./common";

export const COMPLETION_CHECKS_CAPABILITY = "sessions.completion_checks";
export const COMPLETION_CHECK_MAX_RETURNS = 3;
export const COMPLETION_CHECK_KIND = "completion_check";

export const CompletionCheckFailure = z.object({
  index: z.int().nonnegative(),
  command: z.string(),
  exitCode: z.int().nullable(),
  timedOut: z.boolean(),
  logTailBytes: z.int().nonnegative(),
});
export type CompletionCheckFailure = z.infer<typeof CompletionCheckFailure>;

export const CompletionCheckItem = z.object({
  id: Id,
  kind: z.literal(COMPLETION_CHECK_KIND),
  chainId: Id,
  originTurnId: z.string(),
  state: z.string(),
  status: z.string().nullable(),
  reason: z.string().nullable(),
  stoppedBy: z.string().nullable(),
  stopDetail: z.string().nullable(),
  returnedCount: z.int().nonnegative(),
  maxReturns: z.int().nonnegative(),
  commandsHash: z.string(),
  failures: z.array(CompletionCheckFailure),
  autoTurnIds: z.array(z.string()),
  updatedAt: z.string(),
});
export type CompletionCheckItem = z.infer<typeof CompletionCheckItem>;

export const CompletionCheckCommand = z.object({
  index: z.int().nonnegative(),
  command: z.string(),
  timeoutSec: z.int().positive(),
});
export type CompletionCheckCommand = z.infer<typeof CompletionCheckCommand>;

export const CompletionChecksSettings = z.object({
  schema: z.int().positive(),
  projectId: Id,
  enabled: z.boolean(),
  approval: z.object({
    state: z.string(),
    approvedHash: z.string().nullable(),
    approvedAt: z.string().nullable(),
  }),
  current: z
    .object({
      source: z.string(),
      hash: z.string(),
      checks: z.array(CompletionCheckCommand),
    })
    .nullable(),
  unavailableReason: z.string().nullable(),
  maxReturns: z.int().nonnegative(),
  duplicateHookNotice: z.boolean(),
});
export type CompletionChecksSettings = z.infer<typeof CompletionChecksSettings>;

export type CompletionChecksUpdate = { enabled: true; approvedHash: string } | { enabled: false };

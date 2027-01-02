import { z } from "zod";
import { GitHubPrRef, Id, ProviderId, Role, Timestamp } from "./common";

/**
 * Usage and cost reports (§12.6). The server keeps a ledger with one row per turn: the
 * turn's own token counts (never a running total) plus who and what the work was for.
 * Costs are labelled honestly: `reported` when the provider returned a USD figure,
 * `estimated` when CodeDen priced the tokens from its price table, `unpriced` when neither.
 */

/** Where a cost figure came from. */
export const CostSource = z.enum(["reported", "estimated", "unpriced"]);
export type CostSource = z.infer<typeof CostSource>;

/**
 * How a provider is paid for. `subscription` (a claude.ai or ChatGPT login) shows costs as
 * "API-equivalent": what the same work would cost on API credits, not a bill.
 */
export const BillingMode = z.enum(["api", "subscription", "unknown"]);
export type BillingMode = z.infer<typeof BillingMode>;

/** Who started the work a ledger row belongs to. `factory`: software- and dark-factory work. */
export const UsageSource = z.enum(["user", "orchestrator", "pm", "automation", "factory", "utility"]);
export type UsageSource = z.infer<typeof UsageSource>;

/** Token counts in the four billed categories, plus reasoning. */
export const TokenCounts = z.object({
  /** Uncached input tokens (excludes cache reads and writes). */
  inputTokens: z.int().nonnegative(),
  outputTokens: z.int().nonnegative(),
  cacheReadTokens: z.int().nonnegative(),
  cacheWriteTokens: z.int().nonnegative(),
  /**
   * Reasoning/thinking tokens where reported. Installed CLIs count them in `outputTokens`; direct
   * API runtimes report them outside it.
   */
  reasoningTokens: z.int().nonnegative(),
});
export type TokenCounts = z.infer<typeof TokenCounts>;

/** One turn's usage as stored in the ledger. */
export const UsageEntry = z.object({
  ...TokenCounts.shape,
  sessionId: Id,
  turnId: Id,
  projectId: Id.nullable(),
  provider: ProviderId,
  accountId: z.string().min(1).max(80).optional(),
  model: z.string(),
  role: Role,
  source: UsageSource,
  automationId: Id.nullable(),
  /** USD the provider reported for this turn, when it reports one. */
  reportedCostUsd: z.number().nonnegative().nullable(),
  /** The figure used in reports (reported, else estimated from the price table). */
  costUsd: z.number().nonnegative(),
  costSource: CostSource,
  /** When the turn first reported usage. */
  ts: Timestamp,
});
export type UsageEntry = z.infer<typeof UsageEntry>;

/** Price of a model in USD per million tokens. */
export const ModelPrice = z.object({
  provider: ProviderId,
  /** Model id or alias; matched exactly, then as a prefix (`claude-sonnet-4-5` matches dated ids). */
  model: z.string().min(1),
  label: z.string().optional(),
  inputPerMTok: z.number().nonnegative(),
  outputPerMTok: z.number().nonnegative(),
  cacheReadPerMTok: z.number().nonnegative(),
  cacheWritePerMTok: z.number().nonnegative(),
  /** Date the list price was checked (YYYY-MM-DD). */
  asOf: z.iso.date(),
  /** Where the price came from. */
  sourceUrl: z.url().optional(),
});
export type ModelPrice = z.infer<typeof ModelPrice>;

/** A spend alert: daily or monthly, for everything or one project. */
export const UsageBudget = z.object({
  id: Id,
  projectId: Id.nullable(),
  period: z.enum(["daily", "monthly"]),
  limitUsd: z.number().positive(),
  /** Warn once spend reaches this share of the limit (and again when it is exceeded). */
  warnAtPercent: z.int().min(1).max(100).default(80),
  enabled: z.boolean().default(true),
});
export type UsageBudget = z.infer<typeof UsageBudget>;
export type UsageBudgetInit = z.input<typeof UsageBudget>;

/** User-editable usage settings (`usage-settings.json` in the data directory). */
export const UsageSettings = z.object({
  /** Price overrides and additions; they win over the bundled table for the same model. */
  prices: z.array(ModelPrice).default([]),
  budgets: z.array(UsageBudget).default([]),
  /** Raise an inbox item when a rate-limit window reaches this percentage. */
  rateLimitWarnPercent: z.int().min(1).max(100).default(85),
  /** IANA timezone that days and months are counted in; the machine's when null. */
  timezone: z.string().nullable().default(null),
});
export type UsageSettings = z.infer<typeof UsageSettings>;
export type UsageSettingsInit = z.input<typeof UsageSettings>;

/** `GET /api/usage/settings` and `PUT /api/usage/settings`. */
export const UsageSettingsResponse = z.object({
  settings: UsageSettings,
  /** The bundled list prices (read-only; override them in `settings.prices`). */
  bundledPrices: z.array(ModelPrice),
});
export type UsageSettingsResponse = z.infer<typeof UsageSettingsResponse>;

/** Range and filters for report queries. Dates are inclusive local days (YYYY-MM-DD). */
export const UsageQuery = z.object({
  from: z.iso.date(),
  to: z.iso.date(),
  tzOffsetMinutes: z.int().min(-840).max(840).optional(),
  hostId: z.string().min(1).optional(),
  projectId: Id.optional(),
  provider: ProviderId.optional(),
  accountId: z.string().min(1).max(80).optional(),
  model: z.string().optional(),
  role: Role.optional(),
  source: UsageSource.optional(),
});
export type UsageQuery = z.infer<typeof UsageQuery>;

/** Totals over a set of ledger rows. */
export const UsageCostStatus = z.enum(["no_data", "unknown", "partial", "estimated", "reported"]);
export type UsageCostStatus = z.infer<typeof UsageCostStatus>;

export const UsageDataStatus = z.enum(["no_data", "observed"]);
export type UsageDataStatus = z.infer<typeof UsageDataStatus>;

export const ContextUsageStatus = z.enum(["unknown", "observed"]);
export type ContextUsageStatus = z.infer<typeof ContextUsageStatus>;

export const CompactionOwner = z.enum(["session", "user", "provider", "desk"]);
export type CompactionOwner = z.infer<typeof CompactionOwner>;

export const CompactionSource = z.enum([
  "session_override",
  "session_provider_delegation",
  "user_setting",
  "provider_default",
  "desk_bot_window",
  "desk_bot_threshold",
]);
export type CompactionSource = z.infer<typeof CompactionSource>;

export const CompactionInheritedFrom = z.enum(["global", "provider"]);
export type CompactionInheritedFrom = z.infer<typeof CompactionInheritedFrom>;

export const CompactionScope = z.enum(["session", "conversation"]);
export type CompactionScope = z.infer<typeof CompactionScope>;

export const CompactionCountStatus = z.enum(["exact", "partial", "unknown"]);
export type CompactionCountStatus = z.infer<typeof CompactionCountStatus>;

export const UsageTotals = z.object({
  ...TokenCounts.shape,
  /** Output to show: `outputTokens` plus any reasoning reported outside it. */
  displayOutputTokens: z.int().nonnegative(),
  /** Input, cache reads, cache writes and `displayOutputTokens` together. */
  totalTokens: z.int().nonnegative(),
  /** Turns whose provider reported no token counts; their tokens are unknown, not zero. */
  unknownTokenTurns: z.int().nonnegative(),
  costUsd: z.number().nonnegative(),
  resolvedCostUsd: z.number().nonnegative().nullable().optional(),
  costStatus: UsageCostStatus.optional(),
  usageStatus: UsageDataStatus.optional(),
  estimatedCostUsd: z.number().nonnegative(),
  unpricedTurns: z.int().nonnegative(),
  turns: z.int().nonnegative(),
  sessions: z.int().nonnegative(),
  cacheHitRate: z.number().min(0).max(1).nullable(),
});
export type UsageTotals = z.infer<typeof UsageTotals>;

/** Dimensions reports break down by. */
export const UsageDimension = z.enum(["provider", "model", "project", "role", "source"]);
export type UsageDimension = z.infer<typeof UsageDimension>;

/** One value of a dimension with its daily cost and tokens (aligned with `UsageReport.days`). */
export const UsageSeries = z.object({
  key: z.string(),
  label: z.string(),
  provider: z.string().optional(),
  accountId: z.string().optional(),
  accountSource: z.string().optional(),
  costUsd: z.number().nonnegative(),
  resolvedCostUsd: z.number().nonnegative().nullable().optional(),
  costStatus: UsageCostStatus.optional(),
  unpricedTurns: z.int().nonnegative().optional(),
  estimatedCostUsd: z.number().nonnegative(),
  tokens: z.int().nonnegative(),
  unknownTokenTurns: z.int().nonnegative(),
  turns: z.int().nonnegative(),
  sessions: z.int().nonnegative(),
  dailyCostUsd: z.array(z.number().nonnegative()),
  dailyResolvedCostUsd: z.array(z.number().nonnegative().nullable()).optional(),
  dailyTokens: z.array(z.int().nonnegative()),
});
export type UsageSeries = z.infer<typeof UsageSeries>;

export const UsageAccountBucket = z.object({
  key: z.string(),
  hostId: z.string().optional(),
  provider: z.string(),
  accountId: z.string(),
  label: z.string(),
  accountSource: z.string().optional(),
  totals: UsageTotals,
});
export type UsageAccountBucket = z.infer<typeof UsageAccountBucket>;

export const UsageDailyAccountRow = z.object({
  date: z.iso.date(),
  hostId: z.string().optional(),
  provider: z.string(),
  accountId: z.string(),
  label: z.string(),
  accountSource: z.string().optional(),
  totals: UsageTotals,
});
export type UsageDailyAccountRow = z.infer<typeof UsageDailyAccountRow>;

/** A session ranked by cost. */
export const UsageSessionRow = z.object({
  sessionId: Id,
  title: z.string(),
  projectId: Id.nullable(),
  projectName: z.string().nullable(),
  provider: ProviderId,
  accountId: z.string().optional(),
  model: z.string(),
  role: Role,
  source: UsageSource,
  costUsd: z.number().nonnegative(),
  estimated: z.boolean(),
  tokens: z.int().nonnegative(),
  unknownTokenTurns: z.int().nonnegative(),
  turns: z.int().nonnegative(),
  lastAt: Timestamp,
  pr: GitHubPrRef.nullable(),
});
export type UsageSessionRow = z.infer<typeof UsageSessionRow>;

/** Spend of one automation. */
export const AutomationSpend = z.object({
  automationId: Id,
  name: z.string(),
  costUsd: z.number().nonnegative(),
  sessions: z.int().nonnegative(),
});
export type AutomationSpend = z.infer<typeof AutomationSpend>;

export const UsageInitiatorKind = z.enum([
  "owner",
  "owner_routine",
  "automation",
  "agent",
  "non_owner",
  "unknown",
]);
export type UsageInitiatorKind = z.infer<typeof UsageInitiatorKind>;

export const UsageInitiatorBucket = z.object({
  key: UsageInitiatorKind.catch("unknown"),
  label: z.string(),
  totals: UsageTotals,
});
export type UsageInitiatorBucket = z.infer<typeof UsageInitiatorBucket>;

/** `GET /api/usage/report`. */
export const UsageReport = z.object({
  query: UsageQuery,
  hostId: z.string().optional(),
  timezone: z.string(),
  /** Local days in the range, oldest first. */
  days: z.array(z.iso.date()),
  totals: UsageTotals,
  /** The same totals for the equally long range just before (for trend arrows). */
  previousTotals: UsageTotals,
  series: z.record(UsageDimension, z.array(UsageSeries)),
  accountSeries: z.array(UsageSeries).default([]).optional(),
  byAccount: z.array(UsageAccountBucket).default([]).optional(),
  dailyByAccount: z.array(UsageDailyAccountRow).default([]).optional(),
  topSessions: z.array(UsageSessionRow),
  automations: z.object({
    manualCostUsd: z.number().nonnegative(),
    automationCostUsd: z.number().nonnegative(),
    factoryCostUsd: z.number().nonnegative(),
    byAutomation: z.array(AutomationSpend),
  }),
  averages: z.object({
    perSessionUsd: z.number().nonnegative().nullable(),
    /** Spend of sessions whose PR merged, divided by the merged PRs (null with none). */
    perMergedPrUsd: z.number().nonnegative().nullable(),
    mergedPrs: z.int().nonnegative(),
  }),
  /** How each provider in the range is billed, for the "API-equivalent" label. */
  billing: z.record(ProviderId, BillingMode),
  byInitiatorKind: z.array(UsageInitiatorBucket).default([]),
});
export type UsageReport = z.infer<typeof UsageReport>;

/** One turn's usage for the turn footer. */
export const TurnUsage = z.object({
  ...TokenCounts.shape,
  turnId: Id,
  costUsd: z.number().nonnegative(),
  costSource: CostSource,
});
export type TurnUsage = z.infer<typeof TurnUsage>;

/** One model's share of a subagent run's cost. */
export const SubagentModelCost = z.object({
  ...TokenCounts.shape,
  /** The model the tokens were priced as (the session's model when the provider named none). */
  model: z.string(),
  /** The price table's name for the model, when it has one. */
  label: z.string().optional(),
  costUsd: z.number().nonnegative(),
  costSource: CostSource,
});
export type SubagentModelCost = z.infer<typeof SubagentModelCost>;

/**
 * What a finished subagent run cost, priced from `SubagentStats.usage` when read (§7.3). Display
 * only: the run's tokens are already in its session's turns, so this is never added to totals.
 * `reported` when every model's cost came from the provider, `unpriced` when no model could be
 * priced, else `estimated`.
 */
export const SubagentCost = z.object({
  /** The `subagent` item. */
  itemId: Id,
  costUsd: z.number().nonnegative(),
  costSource: CostSource,
  models: z.array(SubagentModelCost),
});
export type SubagentCost = z.infer<typeof SubagentCost>;

export const SessionIdleCompaction = z.object({
  owner: z.literal("user"),
  source: z.literal("user_idle_setting"),
  minUsedPercent: z.int().min(40).max(90),
  minUsedTokens: z.int().nonnegative().nullable(),
  cacheLifetimeMs: z.int().positive().nullable(),
  wouldTrigger: z.boolean().nullable(),
  blockedReason: z.string().min(1).nullable(),
  idleCompactCount: z.int().nonnegative(),
});
export type SessionIdleCompaction = z.infer<typeof SessionIdleCompaction>;

export const SessionCompactionPolicy = z.object({
  owner: CompactionOwner,
  source: CompactionSource,
  inheritedFrom: CompactionInheritedFrom.nullable(),
  thresholdPercent: z.int().min(1).max(100).nullable(),
  thresholdTokens: z.int().nonnegative().nullable(),
  wouldTrigger: z.boolean().nullable(),
  recentMessagesWindow: z.int().positive().nullable().optional(),
  scope: CompactionScope.nullable().optional(),
  conversationId: z.string().min(1).nullable().optional(),
  autoCompactCount: z.int().nonnegative(),
  manualCompactCount: z.int().nonnegative(),
  totalCompactCount: z.int().nonnegative(),
  deskCompactCount: z.int().nonnegative().optional(),
  providerCompactCount: z.int().nonnegative().optional(),
  countStatus: CompactionCountStatus.nullable().optional(),
  idle: SessionIdleCompaction.nullable().optional(),
});
export type SessionCompactionPolicy = z.infer<typeof SessionCompactionPolicy>;

export const SessionContextUsage = z
  .object({
    model: z.string().nullable(),
    usageStatus: ContextUsageStatus,
    usedTokens: z.int().nonnegative().nullable(),
    remainingTokens: z.int().nonnegative().nullable(),
    contextWindowTokens: z.int().nonnegative().nullable(),
    usedPercent: z.number().nonnegative().nullable(),
    compaction: SessionCompactionPolicy,
  })
  .superRefine((value, ctx) => {
    if (value.usageStatus === "unknown") {
      if (value.usedTokens !== null) {
        ctx.addIssue({
          code: "custom",
          path: ["usedTokens"],
          message: "unknown context usage must have null usedTokens",
        });
      }
      if (value.remainingTokens !== null) {
        ctx.addIssue({
          code: "custom",
          path: ["remainingTokens"],
          message: "unknown context usage must have null remainingTokens",
        });
      }
      if (value.usedPercent !== null) {
        ctx.addIssue({
          code: "custom",
          path: ["usedPercent"],
          message: "unknown context usage must have null usedPercent",
        });
      }
      return;
    }
    if (value.usedTokens === null) {
      ctx.addIssue({
        code: "custom",
        path: ["usedTokens"],
        message: "observed context usage must include numeric usedTokens",
      });
    }
  });
export type SessionContextUsage = z.infer<typeof SessionContextUsage>;

export const SessionCheckUsage = z.object({
  turns: z.int().nonnegative(),
  unknownTurns: z.int().nonnegative(),
  usageStatus: z.enum(["observed", "partial", "unknown"]),
  totals: UsageTotals.nullable(),
});
export type SessionCheckUsage = z.infer<typeof SessionCheckUsage>;

export const SessionUsage = z.object({
  sessionId: Id,
  totals: UsageTotals,
  billing: BillingMode.default("unknown"),
  turns: z
    .union([z.array(TurnUsage), z.int().nonnegative()])
    .transform((value) => (Array.isArray(value) ? value : [])),
  subagents: z.array(SubagentCost).default([]),
  usageComplete: z.boolean().optional(),
  latestTurnContextTokens: z.int().nonnegative().optional(),
  contextUsage: SessionContextUsage.optional(),
  completionChecks: SessionCheckUsage.optional(),
});
export type SessionUsage = z.infer<typeof SessionUsage>;

const NonEmptyText = z.string().refine((value) => value.trim().length > 0, {
  message: "must not be empty",
});

function normalizeProviderKey(raw: string): string {
  const trimmed = raw.trim().toLowerCase();
  if (trimmed === "claude-code") return "claude";
  if (trimmed === "antigravity") return "agy";
  return trimmed;
}

export function validateLimitingFields(
  value: {
    limitingWindowId: string | null;
    limitingRemainingPercent: number | null;
    limitingResetsAt: string | null;
    limitingUsedPercentAt: string | null;
  },
  ctx: z.RefinementCtx,
): void {
  if (value.limitingRemainingPercent !== null) {
    if (value.limitingWindowId === null) {
      ctx.addIssue({
        code: "custom",
        path: ["limitingWindowId"],
        message: "limitingWindowId is required when limitingRemainingPercent is present",
      });
    }
    return;
  }
  if (value.limitingWindowId !== null) {
    ctx.addIssue({
      code: "custom",
      path: ["limitingWindowId"],
      message: "limitingWindowId must be null when limitingRemainingPercent is null",
    });
  }
  if (value.limitingResetsAt !== null) {
    ctx.addIssue({
      code: "custom",
      path: ["limitingResetsAt"],
      message: "limitingResetsAt must be null when limitingRemainingPercent is null",
    });
  }
  if (value.limitingUsedPercentAt !== null) {
    ctx.addIssue({
      code: "custom",
      path: ["limitingUsedPercentAt"],
      message: "limitingUsedPercentAt must be null when limitingRemainingPercent is null",
    });
  }
}

export const OptionalLimitingWindowSummaryShape = {
  limitingWindowId: NonEmptyText.nullable().optional(),
  limitingRemainingPercent: z.number().min(0).max(100).nullable().optional(),
  limitingResetsAt: Timestamp.nullable().optional(),
  limitingUsedPercentAt: Timestamp.nullable().optional(),
  earliestResetsAt: Timestamp.nullable().optional(),
  authGeneration: z.int().nonnegative().nullable().optional(),
};

export function validateOptionalLimitingSummaryFields(
  value: {
    limitingWindowId?: string | null;
    limitingRemainingPercent?: number | null;
    limitingResetsAt?: string | null;
    limitingUsedPercentAt?: string | null;
  },
  ctx: z.RefinementCtx,
): void {
  const hasAny =
    value.limitingWindowId !== undefined ||
    value.limitingRemainingPercent !== undefined ||
    value.limitingResetsAt !== undefined ||
    value.limitingUsedPercentAt !== undefined;
  if (!hasAny) return;
  validateLimitingFields(
    {
      limitingWindowId: value.limitingWindowId ?? null,
      limitingRemainingPercent: value.limitingRemainingPercent ?? null,
      limitingResetsAt: value.limitingResetsAt ?? null,
      limitingUsedPercentAt: value.limitingUsedPercentAt ?? null,
    },
    ctx,
  );
}

export const RateLimitWindowStatus = z.enum([
  "ok",
  "warning",
  "limited",
  "restricted",
  "stale",
  "expired",
  "unknown",
]);
export type RateLimitWindowStatus = z.infer<typeof RateLimitWindowStatus>;

export const QuotaOrigin = z.enum(["measured", "shared", "stale", "zero", "unknown"]);
export type QuotaOrigin = z.infer<typeof QuotaOrigin>;

export const QuotaScope = z.enum(["account", "shared_host", "shared_account_pool", "unknown"]);
export type QuotaScope = z.infer<typeof QuotaScope>;

export const RateLimitObservationSource = z.enum([
  "official_cli",
  "rate_limit_header",
  "synthetic",
  "legacy_unverified",
]);
export type RateLimitObservationSource = z.infer<typeof RateLimitObservationSource>;

export const UsageValidity = z.enum(["fresh", "stale", "expired", "unavailable"]);
export type UsageValidity = z.infer<typeof UsageValidity>;

export const HeadroomEligibility = z.enum(["eligible", "unknown", "blocked"]);
export type HeadroomEligibility = z.infer<typeof HeadroomEligibility>;

export const HeadroomReason = z.enum([
  "provider_disabled",
  "not_subscription_cli",
  "not_tracked",
  "account_selection_required",
  "account_unavailable",
  "identity_unverified",
  "login_required",
  "auth_generation_mismatch",
  "unverified_observation_source",
  "usage_unavailable",
  "usage_stale",
  "usage_expired",
  "missing_reset_time",
  "missing_measured_at",
  "exhausted",
  "model_scope_unknown",
  "manual_only",
]);
export type HeadroomReason = z.infer<typeof HeadroomReason>;

export const HeadroomState = z.enum(["recommended", "insufficient_data", "tie", "unavailable"]);
export type HeadroomState = z.infer<typeof HeadroomState>;

export const HeadroomQueryMode = z.enum(["new_task"]);
export type HeadroomQueryMode = z.infer<typeof HeadroomQueryMode>;

export const NewTaskHeadroomQuery = z.object({
  headroom: HeadroomQueryMode.optional(),
  projectId: NonEmptyText.optional(),
});
export type NewTaskHeadroomQuery = z.infer<typeof NewTaskHeadroomQuery>;

export const LimitingWindowSummary = z
  .object({
    limitingWindowId: NonEmptyText.nullable(),
    limitingRemainingPercent: z.number().min(0).max(100).nullable(),
    limitingResetsAt: Timestamp.nullable(),
    limitingUsedPercentAt: Timestamp.nullable(),
    earliestResetsAt: Timestamp.nullable(),
    authGeneration: z.int().nonnegative().nullable(),
  })
  .superRefine((value, ctx) => {
    validateLimitingFields(value, ctx);
  });
export type LimitingWindowSummary = z.infer<typeof LimitingWindowSummary>;

export const ProviderHeadroomCandidate = z
  .object({
    provider: NonEmptyText,
    eligibility: HeadroomEligibility,
    reason: HeadroomReason.nullable(),
    limitingWindowId: NonEmptyText.nullable(),
    limitingRemainingPercent: z.number().min(0).max(100).nullable(),
    limitingResetsAt: Timestamp.nullable(),
    limitingUsedPercentAt: Timestamp.nullable(),
    earliestResetsAt: Timestamp.nullable(),
    authGeneration: z.int().nonnegative().nullable(),
    validity: UsageValidity,
  })
  .superRefine((value, ctx) => {
    validateLimitingFields(value, ctx);
    if (value.eligibility === "eligible") {
      if (value.reason !== null) {
        ctx.addIssue({
          code: "custom",
          path: ["reason"],
          message: "eligible candidate must not carry an exclusion reason",
        });
      }
      if (value.validity !== "fresh") {
        ctx.addIssue({
          code: "custom",
          path: ["validity"],
          message: "eligible candidate must have fresh validity",
        });
      }
      if (value.limitingWindowId === null) {
        ctx.addIssue({
          code: "custom",
          path: ["limitingWindowId"],
          message: "eligible candidate requires limitingWindowId",
        });
      }
      if (value.limitingRemainingPercent === null) {
        ctx.addIssue({
          code: "custom",
          path: ["limitingRemainingPercent"],
          message: "eligible candidate requires limitingRemainingPercent",
        });
      } else if (value.limitingRemainingPercent <= 0) {
        ctx.addIssue({
          code: "custom",
          path: ["limitingRemainingPercent"],
          message: "eligible candidate must have limitingRemainingPercent > 0",
        });
      }
      if (value.limitingResetsAt === null) {
        ctx.addIssue({
          code: "custom",
          path: ["limitingResetsAt"],
          message: "eligible candidate requires limitingResetsAt",
        });
      }
      if (value.limitingUsedPercentAt === null) {
        ctx.addIssue({
          code: "custom",
          path: ["limitingUsedPercentAt"],
          message: "eligible candidate requires limitingUsedPercentAt",
        });
      }
      if (value.authGeneration === null) {
        ctx.addIssue({
          code: "custom",
          path: ["authGeneration"],
          message: "eligible candidate requires authGeneration",
        });
      } else if (value.authGeneration < 1) {
        ctx.addIssue({
          code: "custom",
          path: ["authGeneration"],
          message: "eligible candidate must have authGeneration >= 1",
        });
      }
    } else if (value.reason === null) {
      ctx.addIssue({
        code: "custom",
        path: ["reason"],
        message: "non-eligible candidate must include a reason",
      });
    }
  });
export type ProviderHeadroomCandidate = z.infer<typeof ProviderHeadroomCandidate>;

export const NewTaskHeadroom = z
  .object({
    state: HeadroomState,
    evaluatedAt: Timestamp,
    recommendedProvider: NonEmptyText.nullable(),
    candidates: z.array(ProviderHeadroomCandidate),
  })
  .superRefine((value, ctx) => {
    const seenProviders = new Set<string>();
    const eligibleProviders = new Set<string>();
    const eligibleScores: Array<{ provider: string; remaining: number }> = [];
    for (let i = 0; i < value.candidates.length; i += 1) {
      const candidate = value.candidates[i];
      if (!candidate) continue;
      const normalized = normalizeProviderKey(candidate.provider);
      if (seenProviders.has(normalized)) {
        ctx.addIssue({
          code: "custom",
          path: ["candidates", i, "provider"],
          message: `duplicate headroom candidate provider: ${normalized}`,
        });
      } else {
        seenProviders.add(normalized);
      }
      if (candidate.eligibility === "eligible" && candidate.limitingRemainingPercent !== null) {
        eligibleProviders.add(normalized);
        eligibleScores.push({
          provider: normalized,
          remaining: candidate.limitingRemainingPercent,
        });
      }
    }

    let maxRemaining = Number.NEGATIVE_INFINITY;
    for (const score of eligibleScores) {
      if (score.remaining > maxRemaining) {
        maxRemaining = score.remaining;
      }
    }
    const topProviders = eligibleScores
      .filter((score) => score.remaining === maxRemaining)
      .map((score) => score.provider);

    if (value.state === "recommended") {
      if (eligibleProviders.size < 2) {
        ctx.addIssue({
          code: "custom",
          path: ["candidates"],
          message: "recommended headroom requires at least two eligible providers",
        });
      }
      if (topProviders.length !== 1) {
        ctx.addIssue({
          code: "custom",
          path: ["candidates"],
          message: "recommended headroom requires a unique highest limitingRemainingPercent",
        });
      }
      if (value.recommendedProvider === null) {
        ctx.addIssue({
          code: "custom",
          path: ["recommendedProvider"],
          message: "recommended headroom requires recommendedProvider",
        });
      } else {
        const normalizedRecommended = normalizeProviderKey(value.recommendedProvider);
        if (!eligibleProviders.has(normalizedRecommended)) {
          ctx.addIssue({
            code: "custom",
            path: ["recommendedProvider"],
            message: `recommendedProvider is not an eligible candidate: ${normalizedRecommended}`,
          });
        } else if (topProviders.length === 1 && topProviders[0] !== normalizedRecommended) {
          ctx.addIssue({
            code: "custom",
            path: ["recommendedProvider"],
            message: `recommendedProvider does not have the highest limitingRemainingPercent: ${normalizedRecommended}`,
          });
        }
      }
    } else if (value.state === "tie") {
      if (value.recommendedProvider !== null) {
        ctx.addIssue({
          code: "custom",
          path: ["recommendedProvider"],
          message: "recommendedProvider must be null unless state is recommended",
        });
      }
      if (eligibleProviders.size < 2 || topProviders.length < 2) {
        ctx.addIssue({
          code: "custom",
          path: ["candidates"],
          message:
            "tie headroom requires at least two eligible providers tied for the highest limitingRemainingPercent",
        });
      }
    } else if (value.state === "insufficient_data") {
      if (value.recommendedProvider !== null) {
        ctx.addIssue({
          code: "custom",
          path: ["recommendedProvider"],
          message: "recommendedProvider must be null unless state is recommended",
        });
      }
      if (eligibleProviders.size >= 2) {
        ctx.addIssue({
          code: "custom",
          path: ["candidates"],
          message: "insufficient_data headroom must have fewer than two eligible providers",
        });
      }
    } else if (value.recommendedProvider !== null) {
      ctx.addIssue({
        code: "custom",
        path: ["recommendedProvider"],
        message: "recommendedProvider must be null unless state is recommended",
      });
    }
  });
export type NewTaskHeadroom = z.infer<typeof NewTaskHeadroom>;

export const NewTaskHeadroomSelection = z.strictObject({
  provider: NonEmptyText,
  limitingWindowId: NonEmptyText,
  limitingUsedPercentAt: Timestamp,
  authGeneration: z.int().min(1),
  evaluatedAt: Timestamp,
});
export type NewTaskHeadroomSelection = z.infer<typeof NewTaskHeadroomSelection>;

/** A provider rate-limit window as last reported. */
export const RateLimitWindow = z.object({
  hostId: z.string().optional(),
  provider: ProviderId,
  accountId: z.string().min(1).max(80).optional(),
  accountLabel: z.string().optional(),
  /** Window id from the provider: `5h`, `weekly`, `weekly-opus`, ... */
  windowId: z.string(),
  label: z.string(),
  status: RateLimitWindowStatus,
  /**
   * The share used, from the latest reading that had one; null when none has been read in the
   * current window. Claude often reports only the status, so this can be older than the status.
   */
  usedPercent: z.number().min(0).max(100).nullable(),
  /** When `usedPercent` was read (null without one); can be earlier than `observedAt`. */
  usedPercentAt: Timestamp.nullable(),
  resetsAt: Timestamp.nullable(),
  windowMinutes: z.number().int().positive().nullable().optional(),
  /** When the latest reading (status, reset time) arrived. */
  observedAt: Timestamp,
  /** The window has reset since this reading, so the percentage is out of date. */
  stale: z.boolean(),
  authGeneration: z.int().nonnegative().nullable().optional(),
  observationSource: RateLimitObservationSource.nullable().optional(),
  quotaOrigin: QuotaOrigin.catch("unknown").optional(),
  quotaScope: QuotaScope.catch("unknown").optional(),
  sharedPoolId: z.string().nullable().optional(),
  remainingIsZero: z.boolean().nullable().optional(),
});
export type RateLimitWindow = z.infer<typeof RateLimitWindow>;

export const RateLimitSummaryEntry = z
  .object({
    hostId: z.string().optional(),
    provider: z.string().min(1),
    accountId: z.string().min(1),
    displayName: z.string().min(1),
    accountLabel: z.string().nullable(),
    source: z.enum(["host", "account"]),
    state: z.string(),
    remainingPercent: z.int().min(0).max(100).nullable(),
    observedAt: z.string().nullable(),
    resetsAt: z.string().nullable(),
    windowId: z.string().nullable(),
    dataSource: z.string().nullable().optional(),
    fetchedAt: z.string().nullable().optional(),
    nextFetchAllowedAt: z.string().nullable().optional(),
    validity: z.string().nullable().optional(),
    unavailableReason: z.string().nullable().optional(),
    manualRefreshAllowed: z.boolean().optional(),
    quotaOrigin: QuotaOrigin.catch("unknown").optional(),
    quotaScope: QuotaScope.catch("unknown").optional(),
    sharedPoolId: z.string().min(1).nullable().optional(),
    sharedAccountCount: z.int().nonnegative().nullable().optional(),
    remainingIsZero: z.boolean().nullable().optional(),
    ...OptionalLimitingWindowSummaryShape,
  })
  .superRefine((value, ctx) => {
    validateOptionalLimitingSummaryFields(value, ctx);
  });
export type RateLimitSummaryEntry = z.infer<typeof RateLimitSummaryEntry>;

/** `GET /api/usage/limits`. */
export const RateLimitsResponse = z.object({
  hostId: z.string().optional(),
  summary: z
    .object({
      refreshAfterSeconds: z.int().positive().max(86400),
      entries: z.array(RateLimitSummaryEntry),
    })
    .optional(),
  windows: z.array(RateLimitWindow),
  warnPercent: z.int(),
  billing: z.record(ProviderId, BillingMode),
  headroom: NewTaskHeadroom.nullable().optional(),
});
export type RateLimitsResponse = z.infer<typeof RateLimitsResponse>;

/** Where a budget stands in its current period. */
export const BudgetStatus = z.object({
  budget: UsageBudget,
  periodStart: z.iso.date(),
  spentUsd: z.number().nonnegative(),
  percent: z.number().nonnegative(),
  state: z.enum(["ok", "warning", "exceeded"]),
  costStatus: UsageCostStatus.optional(),
});
export type BudgetStatus = z.infer<typeof BudgetStatus>;

/** `GET /api/usage/budgets`. */
export const BudgetsResponse = z.object({ budgets: z.array(BudgetStatus) });
export type BudgetsResponse = z.infer<typeof BudgetsResponse>;

export const AfRunUsageRow = z.object({
  afRun: z.string(),
  afTask: z.string().nullable().optional(),
  projectId: z.string().nullable().optional(),
  projectName: z.string().nullable().optional(),
  completed: z.boolean(),
  runState: z.string().nullable().optional(),
  inputTokens: z.int().nonnegative(),
  outputTokens: z.int().nonnegative(),
  cacheReadTokens: z.int().nonnegative(),
  cacheWriteTokens: z.int().nonnegative(),
  reasoningTokens: z.int().nonnegative(),
  totalTokens: z.int().nonnegative(),
  unknownTokenTurns: z.int().nonnegative(),
  costUsd: z.number().nonnegative().nullable(),
  knownCostUsd: z.number().nonnegative(),
  estimatedCostUsd: z.number().nonnegative(),
  unpricedTurns: z.int().nonnegative(),
  turns: z.int().nonnegative(),
  sessions: z.int().nonnegative(),
  cacheHitRate: z.number().min(0).max(1).nullable().optional(),
});
export type AfRunUsageRow = z.infer<typeof AfRunUsageRow>;

export const AfTaskUsageRow = z.object({
  afRun: z.string().default(""),
  afTask: z.string(),
  afRuns: z.array(z.string()),
  projectId: z.string().nullable().optional(),
  projectName: z.string().nullable().optional(),
  completed: z.boolean(),
  runs: z.int().nonnegative(),
  completedRuns: z.int().nonnegative(),
  inputTokens: z.int().nonnegative(),
  outputTokens: z.int().nonnegative(),
  cacheReadTokens: z.int().nonnegative(),
  cacheWriteTokens: z.int().nonnegative(),
  reasoningTokens: z.int().nonnegative(),
  totalTokens: z.int().nonnegative(),
  unknownTokenTurns: z.int().nonnegative(),
  costUsd: z.number().nonnegative().nullable(),
  knownCostUsd: z.number().nonnegative(),
  estimatedCostUsd: z.number().nonnegative(),
  unpricedTurns: z.int().nonnegative(),
  turns: z.int().nonnegative(),
  sessions: z.int().nonnegative(),
  cacheHitRate: z.number().min(0).max(1).nullable().optional(),
});
export type AfTaskUsageRow = z.infer<typeof AfTaskUsageRow>;

export const AfRunUsageSummary = z.object({
  totalRuns: z.int().nonnegative(),
  completedRuns: z.int().nonnegative(),
  totalTasks: z.int().nonnegative(),
  completedTasks: z.int().nonnegative(),
  totalTokens: z.int().nonnegative(),
  unknownTokenTurns: z.int().nonnegative(),
  completedRunTokens: z.int().nonnegative(),
  completedTaskTokens: z.int().nonnegative(),
  tokensPerCompletedRun: z.number().nonnegative().nullable(),
  tokensPerCompletedTask: z.number().nonnegative().nullable(),
  costUsd: z.number().nonnegative().nullable(),
  knownCostUsd: z.number().nonnegative(),
  estimatedCostUsd: z.number().nonnegative(),
  unpricedTurns: z.int().nonnegative(),
  turns: z.int().nonnegative(),
  sessions: z.int().nonnegative(),
});
export type AfRunUsageSummary = z.infer<typeof AfRunUsageSummary>;

export const UsageBreakdownGroupBy = z.enum([
  "provider",
  "model",
  "project",
  "day",
  "account",
  "by_account",
  "account_day",
  "by_account_day",
  "af_run",
  "af_task",
  "initiator_kind",
]);
export type UsageBreakdownGroupBy = z.infer<typeof UsageBreakdownGroupBy>;

export const UsageBreakdownQuery = z.object({
  groupBy: UsageBreakdownGroupBy.optional(),
  from: z.iso.date(),
  to: z.iso.date(),
  hostId: z.string().min(1).optional(),
  projectId: Id.optional(),
  provider: ProviderId.optional(),
  accountId: z.string().min(1).max(80).optional(),
  model: z.string().optional(),
  role: Role.optional(),
  source: UsageSource.optional(),
});
export type UsageBreakdownQuery = z.infer<typeof UsageBreakdownQuery>;

export const UsageBreakdownResponse = z.object({
  groupBy: z.string(),
  from: z.string(),
  to: z.string(),
  afRuns: z.array(AfRunUsageRow).default([]),
  afTasks: z.array(AfTaskUsageRow).default([]),
  afRunSummary: AfRunUsageSummary.optional(),
});
export type UsageBreakdownResponse = z.infer<typeof UsageBreakdownResponse>;

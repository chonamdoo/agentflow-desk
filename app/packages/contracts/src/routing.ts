import { z } from "zod";
import { ProviderId, ReasoningEffort } from "./common";
import { ProviderAccountId } from "./provider-accounts";

/** Default timeout for a bot one-shot model call (ms). */
export const DEFAULT_BOT_ONESHOT_TIMEOUT_MS = 60_000;

/** Maximum allowed timeout for a bot one-shot model call (ms), matching `provider.oneShot`. */
export const MAX_BOT_ONESHOT_TIMEOUT_MS = 300_000;

/** `auto` lets AgentFlow pick the first eligible provider in configured auto order. */
export const ProviderChoice = z.union([z.literal("auto"), ProviderId]);
export type ProviderChoice = z.infer<typeof ProviderChoice>;

/** A model named by its provider, provider model id, optional effort, and optional account id. */
export const ModelRef = z.object({
  provider: ProviderId,
  model: z.string().min(1),
  effort: ReasoningEffort.optional(),
  accountId: ProviderAccountId.optional(),
});
export type ModelRef = z.infer<typeof ModelRef>;
export const AccountModelRef = ModelRef;
export type AccountModelRef = ModelRef;

/** Logical execution slot routed through the lane-pinned route resolver. */
export const RouteSlot = z.enum([
  "orchestrator",
  "pm",
  "code_implement",
  "code_review",
  "code_propose",
  "bot_turn",
  "bot_draft",
  "bot_polish",
]);
export type RouteSlot = z.infer<typeof RouteSlot>;

/** Execution lane pinned to each `RouteSlot`, plus `bot_media` for HTTP media steps. */
export const RouteLane = z.enum(["af_scoped", "session_unscoped", "bot_oneshot", "bot_media"]);
export type RouteLane = z.infer<typeof RouteLane>;

/** Immutable mapping from logical `RouteSlot` to its required `RouteLane`. */
export const LANE_FOR_SLOT: Readonly<Record<RouteSlot, RouteLane>> = Object.freeze({
  orchestrator: "session_unscoped",
  pm: "session_unscoped",
  code_implement: "af_scoped",
  code_review: "af_scoped",
  code_propose: "session_unscoped",
  bot_turn: "bot_oneshot",
  bot_draft: "bot_oneshot",
  bot_polish: "bot_oneshot",
});

/** Precedence tier that selected a resolved execution route. */
export const RouteTier = z.enum([
  "call_override",
  "unit_preset",
  "project_default",
  "global_default",
]);
export type RouteTier = z.infer<typeof RouteTier>;

/** Validated bot one-shot timeout in milliseconds: `(0, 300_000]`. */
export const BotOneShotTimeoutMs = z.int().positive().max(MAX_BOT_ONESHOT_TIMEOUT_MS);
export type BotOneShotTimeoutMs = z.infer<typeof BotOneShotTimeoutMs>;

/** Caller- or profile-supplied routing specification for a single slot. */
export const RouteSpec = z.object({
  provider: ProviderChoice,
  accountId: ProviderAccountId.optional(),
  model: z.string().min(1).optional(),
  effort: ReasoningEffort.optional(),
  fallback: z.array(ModelRef).max(6).optional(),
  timeoutMs: BotOneShotTimeoutMs.optional(),
});
export type RouteSpec = z.infer<typeof RouteSpec>;

/** Partial per-slot override stored under `settings.providers.projects[projectId]`. */
export const ProviderSlotOverride = z.object({
  provider: ProviderChoice.optional(),
  accountId: ProviderAccountId.nullable().optional(),
  model: z.string().min(1).nullable().optional(),
  effort: ReasoningEffort.nullable().optional(),
  fallback: z.array(ModelRef).max(6).optional(),
  timeoutMs: BotOneShotTimeoutMs.optional(),
});
export type ProviderSlotOverride = z.infer<typeof ProviderSlotOverride>;

/** Per-project partial slot overrides; unset slots fall back to global defaults. */
export const ProjectProvidersOverride = z.partialRecord(RouteSlot, ProviderSlotOverride);
export type ProjectProvidersOverride = z.infer<typeof ProjectProvidersOverride>;

/** Concrete execution route emitted by `resolveExecutionRoute`. */
export const ResolvedRoute = z.object({
  slot: RouteSlot,
  lane: RouteLane,
  provider: ProviderId,
  accountId: ProviderAccountId.optional(),
  accountLabel: z.string().optional(),
  model: z.string().min(1).optional(),
  effort: ReasoningEffort.optional(),
  tier: RouteTier,
  usedFallback: z.boolean(),
  timeoutMs: BotOneShotTimeoutMs.optional(),
});
export type ResolvedRoute = z.infer<typeof ResolvedRoute>;

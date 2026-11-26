import {
  LANE_FOR_SLOT,
  MAX_BOT_ONESHOT_TIMEOUT_MS,
  type ModelRef,
  type ProviderCapabilities,
  type ProviderChoice,
  type ProviderInfo,
  type ReasoningEffort,
  type ResolvedRoute,
  type RoleDefaults,
  type RouteLane,
  type RouteSlot,
  type RouteSpec,
  type RouteTier,
  type Settings,
} from "@codeden/contracts";
import { scopeTierForProvider } from "@codeden/providers";
import { autoOrder } from "../sessions/provider-order";

export type RouteAvailabilityErrorCode =
  | "provider_unavailable"
  | "provider_disabled"
  | "usage_limit";

export type RouteResolutionErrorCode =
  | RouteAvailabilityErrorCode
  | "lane_scope_required"
  | "capability_unavailable"
  | "invalid_timeout";

export interface RouteTierSpecInput {
  readonly provider?: ProviderChoice | null;
  readonly model?: string | null;
  readonly effort?: ReasoningEffort | null;
  readonly fallback?: readonly ModelRef[];
  readonly timeoutMs?: number;
}

export interface ResolveRouteContext {
  readonly provenance?: string;
  readonly callOverride?: RouteTierSpecInput | Partial<RouteSpec> | null;
  readonly unitPreset?: RouteTierSpecInput | Partial<RouteSpec> | null;
  readonly projectId?: string | null;
  readonly projectDefaultProvider?: string | null;
  readonly projectDefaultModel?: string | null;
  readonly projectDefaultEffort?: ReasoningEffort | null;
  readonly settings?: Partial<Settings["providers"]> | null;
  readonly utilityModel?: {
    readonly provider?: ProviderChoice;
    readonly model?: string | null;
  } | null;
  readonly providers: readonly ProviderInfo[];
  readonly ready?: ReadonlySet<string> | readonly string[] | null;
  readonly disabled?: ReadonlySet<string> | readonly string[];
  readonly limited?: ReadonlySet<string> | Readonly<Record<string, string>>;
  readonly now?: number;
  readonly hostHasRoleAfScope?: boolean;
  readonly requiresTools?: boolean;
  readonly requiredCapabilities?: readonly (keyof ProviderCapabilities)[];
  readonly fallback?: readonly ModelRef[];
}

export type ResolveRouteResult =
  | { readonly ok: true; readonly route: ResolvedRoute }
  | {
      readonly ok: false;
      readonly code: RouteResolutionErrorCode;
      readonly message: string;
      readonly slot: RouteSlot;
      readonly lane: RouteLane;
      readonly tier: RouteTier;
    };

interface NormalizedSpec {
  readonly tier: RouteTier;
  readonly provider?: ProviderChoice;
  readonly model?: string;
  readonly effort?: ReasoningEffort;
  readonly fallback?: readonly ModelRef[];
  readonly timeoutMs?: number;
}

const PRE_START_AVAILABILITY_CODES: ReadonlySet<RouteResolutionErrorCode> = new Set([
  "provider_unavailable",
  "provider_disabled",
  "usage_limit",
]);

function normalizeOptionalString(value: string | null | undefined): string | undefined {
  if (typeof value !== "string") return undefined;
  const trimmed = value.trim();
  return trimmed.length > 0 ? trimmed : undefined;
}

function toNormalizedSpec(
  tier: RouteTier,
  raw: RouteTierSpecInput | Partial<RouteSpec> | null | undefined,
): NormalizedSpec | null {
  if (!raw) return null;
  const provider = normalizeOptionalString(raw.provider ?? undefined) as ProviderChoice | undefined;
  const model = normalizeOptionalString(raw.model ?? undefined);
  const effort = raw.effort ?? undefined;
  const fallback = raw.fallback && raw.fallback.length > 0 ? raw.fallback.slice(0, 6) : undefined;
  const timeoutMs = raw.timeoutMs;
  if (
    provider === undefined &&
    model === undefined &&
    effort === undefined &&
    fallback === undefined &&
    timeoutMs === undefined
  ) {
    return null;
  }
  return {
    tier,
    ...(provider !== undefined ? { provider } : {}),
    ...(model !== undefined ? { model } : {}),
    ...(effort !== undefined ? { effort } : {}),
    ...(fallback !== undefined ? { fallback } : {}),
    ...(timeoutMs !== undefined ? { timeoutMs } : {}),
  };
}

function readGlobalSlotDefaults(slot: RouteSlot, context: ResolveRouteContext): NormalizedSpec {
  const settings = context.settings;
  let roleDefaults: RoleDefaults | undefined;
  switch (slot) {
    case "orchestrator":
      roleDefaults = settings?.orchestrator;
      break;
    case "pm":
      roleDefaults = settings?.pm;
      break;
    case "code_implement":
      roleDefaults = settings?.agent;
      break;
    case "code_review":
      roleDefaults = settings?.reviewer;
      break;
    case "code_propose":
      roleDefaults = settings?.proposer;
      break;
    case "bot_turn":
    case "bot_draft":
    case "bot_polish": {
      const utilityProvider = normalizeOptionalString(context.utilityModel?.provider) as
        | ProviderChoice
        | undefined;
      const utilityModel = normalizeOptionalString(context.utilityModel?.model ?? undefined);
      return {
        tier: "global_default",
        provider: utilityProvider ?? "auto",
        ...(utilityModel !== undefined ? { model: utilityModel } : {}),
      };
    }
  }
  const provider = (normalizeOptionalString(roleDefaults?.provider) ?? "auto") as ProviderChoice;
  const model = normalizeOptionalString(roleDefaults?.model ?? undefined);
  const effort = roleDefaults?.effort ?? undefined;
  return {
    tier: "global_default",
    provider,
    ...(model !== undefined ? { model } : {}),
    ...(effort !== undefined ? { effort } : {}),
  };
}

function readProjectTierSpec(slot: RouteSlot, context: ResolveRouteContext): NormalizedSpec | null {
  const projectId = normalizeOptionalString(context.projectId ?? undefined);
  const slotOverride =
    projectId && context.settings?.projects
      ? context.settings.projects[projectId]?.[slot]
      : undefined;
  const fromProjectMap = toNormalizedSpec("project_default", slotOverride);
  const projectProvider = normalizeOptionalString(context.projectDefaultProvider ?? undefined) as
    | ProviderChoice
    | undefined;
  const projectModel = normalizeOptionalString(context.projectDefaultModel ?? undefined);
  const projectEffort = context.projectDefaultEffort ?? undefined;

  if (!fromProjectMap && !projectProvider && !projectModel && !projectEffort) {
    return null;
  }

  const provider = fromProjectMap?.provider ?? projectProvider;
  const useFallbackMeta =
    fromProjectMap?.provider === undefined || fromProjectMap.provider === projectProvider;
  const model = fromProjectMap?.model ?? (useFallbackMeta ? projectModel : undefined);
  const effort = fromProjectMap?.effort ?? (useFallbackMeta ? projectEffort : undefined);

  return {
    tier: "project_default",
    ...(provider !== undefined ? { provider } : {}),
    ...(model !== undefined ? { model } : {}),
    ...(effort !== undefined ? { effort } : {}),
    ...(fromProjectMap?.fallback !== undefined ? { fallback: fromProjectMap.fallback } : {}),
    ...(fromProjectMap?.timeoutMs !== undefined ? { timeoutMs: fromProjectMap.timeoutMs } : {}),
  };
}

function buildDisabledSet(context: ResolveRouteContext): Set<string> {
  const out = new Set<string>();
  for (const id of context.settings?.disabled ?? []) out.add(id);
  if (context.disabled) {
    for (const id of context.disabled) out.add(id);
  }
  return out;
}

function buildReadySet(context: ResolveRouteContext): Set<string> | null {
  if (context.ready === undefined || context.ready === null) return null;
  return new Set(context.ready);
}

function isProviderLimited(
  providerId: string,
  limited: ResolveRouteContext["limited"],
  now: number,
): boolean {
  if (!limited) return false;
  if (typeof (limited as ReadonlySet<string>).has === "function") {
    return (limited as ReadonlySet<string>).has(providerId);
  }
  const until = (limited as Readonly<Record<string, string>>)[providerId];
  if (!until) return false;
  const parsed = Date.parse(until);
  return Number.isFinite(parsed) && parsed > now;
}

function checkLaneScope(
  slot: RouteSlot,
  lane: RouteLane,
  providerId: string,
  context: ResolveRouteContext,
): { readonly code: "lane_scope_required"; readonly message: string } | null {
  const scopeTier = scopeTierForProvider(providerId);
  if (scopeTier === "external") {
    return {
      code: "lane_scope_required",
      message: `Provider '${providerId}' is external-only and cannot run slot '${slot}'`,
    };
  }
  if (lane === "af_scoped" && scopeTier !== "scoped") {
    return {
      code: "lane_scope_required",
      message: `Slot '${slot}' requires a scoped provider for lane 'af_scoped', got '${providerId}' (tier: ${scopeTier})`,
    };
  }
  if (
    lane === "session_unscoped" &&
    (slot === "orchestrator" || slot === "pm") &&
    context.hostHasRoleAfScope === true &&
    scopeTier !== "scoped"
  ) {
    return {
      code: "lane_scope_required",
      message: `Role slot '${slot}' requires a scoped provider on a host with role afScope, got '${providerId}' (tier: ${scopeTier})`,
    };
  }
  return null;
}

function checkAvailability(
  providerId: string,
  byId: ReadonlyMap<string, ProviderInfo>,
  disabled: ReadonlySet<string>,
  ready: ReadonlySet<string> | null,
  limited: ResolveRouteContext["limited"],
  now: number,
):
  | { readonly ok: true; readonly info: ProviderInfo }
  | { readonly ok: false; readonly code: RouteAvailabilityErrorCode; readonly message: string } {
  if (disabled.has(providerId)) {
    return {
      ok: false,
      code: "provider_disabled",
      message: `Provider '${providerId}' is disabled in settings`,
    };
  }
  if (isProviderLimited(providerId, limited, now)) {
    return {
      ok: false,
      code: "usage_limit",
      message: `Provider '${providerId}' is currently at its usage limit`,
    };
  }
  const info = byId.get(providerId);
  if (!info) {
    return {
      ok: false,
      code: "provider_unavailable",
      message: `Provider '${providerId}' is not loaded on the runner`,
    };
  }
  if (ready !== null && !ready.has(providerId)) {
    return {
      ok: false,
      code: "provider_unavailable",
      message: `Provider '${providerId}' is not ready`,
    };
  }
  return { ok: true, info };
}

function checkCapabilities(
  slot: RouteSlot,
  lane: RouteLane,
  info: ProviderInfo,
  context: ResolveRouteContext,
): { readonly code: "capability_unavailable"; readonly message: string } | null {
  const caps = info.capabilities;
  if (lane === "session_unscoped") {
    if ((slot === "orchestrator" || slot === "pm") && caps.mcp !== true) {
      return {
        code: "capability_unavailable",
        message: `Provider '${info.id}' lacks required 'mcp' capability for slot '${slot}'`,
      };
    }
    if (caps.readOnly === false) {
      return {
        code: "capability_unavailable",
        message: `Provider '${info.id}' does not support read-only enforcement for slot '${slot}'`,
      };
    }
  }
  if (lane === "bot_oneshot") {
    if (caps.oneShot !== true) {
      return {
        code: "capability_unavailable",
        message: `Provider '${info.id}' lacks required 'oneShot' capability for slot '${slot}'`,
      };
    }
    if (context.requiresTools === true && caps.mcp !== true) {
      return {
        code: "capability_unavailable",
        message: `Provider '${info.id}' lacks required 'mcp' capability for tool-enabled bot slot '${slot}'`,
      };
    }
  }
  for (const required of context.requiredCapabilities ?? []) {
    if (caps[required] !== true) {
      return {
        code: "capability_unavailable",
        message: `Provider '${info.id}' lacks required capability '${String(required)}' for slot '${slot}'`,
      };
    }
  }
  return null;
}

function buildResolvedRoute(params: {
  readonly slot: RouteSlot;
  readonly lane: RouteLane;
  readonly info: ProviderInfo;
  readonly model?: string;
  readonly effort?: ReasoningEffort;
  readonly tier: RouteTier;
  readonly usedFallback: boolean;
  readonly timeoutMs?: number;
}): ResolvedRoute {
  const effectiveEffort =
    params.effort !== undefined && params.info.capabilities.reasoningEffort === true
      ? params.effort
      : undefined;
  return {
    slot: params.slot,
    lane: params.lane,
    provider: params.info.id,
    ...(params.model !== undefined ? { model: params.model } : {}),
    ...(effectiveEffort !== undefined ? { effort: effectiveEffort } : {}),
    tier: params.tier,
    usedFallback: params.usedFallback,
    ...(params.timeoutMs !== undefined ? { timeoutMs: params.timeoutMs } : {}),
  };
}

function collectFallbackCandidates(
  tiers: readonly NormalizedSpec[],
  slot: RouteSlot,
  context: ResolveRouteContext,
): ModelRef[] {
  const out: ModelRef[] = [];
  const seen = new Set<string>();
  const add = (list: readonly ModelRef[] | undefined) => {
    for (const entry of list ?? []) {
      const key = `${entry.provider}\0${entry.model}\0${entry.effort ?? ""}`;
      if (seen.has(key)) continue;
      seen.add(key);
      out.push(entry);
    }
  };
  for (const tier of tiers) {
    add(tier.fallback);
  }
  add(context.fallback);
  add(context.settings?.fallbacks?.[slot]);
  return out;
}

function tryExplicitFallbacks(params: {
  readonly slot: RouteSlot;
  readonly lane: RouteLane;
  readonly tier: RouteTier;
  readonly primaryProvider?: string;
  readonly timeoutMs?: number;
  readonly fallbacks: readonly ModelRef[];
  readonly byId: ReadonlyMap<string, ProviderInfo>;
  readonly disabled: ReadonlySet<string>;
  readonly ready: ReadonlySet<string> | null;
  readonly limited: ResolveRouteContext["limited"];
  readonly now: number;
  readonly context: ResolveRouteContext;
}): ResolvedRoute | null {
  for (const fb of params.fallbacks) {
    if (params.primaryProvider !== undefined && fb.provider === params.primaryProvider) {
      continue;
    }
    const scopeError = checkLaneScope(params.slot, params.lane, fb.provider, params.context);
    if (scopeError) continue;
    const availCheck = checkAvailability(
      fb.provider,
      params.byId,
      params.disabled,
      params.ready,
      params.limited,
      params.now,
    );
    if (!availCheck.ok) continue;
    const capError = checkCapabilities(params.slot, params.lane, availCheck.info, params.context);
    if (capError) continue;
    return buildResolvedRoute({
      slot: params.slot,
      lane: params.lane,
      info: availCheck.info,
      model: fb.model,
      effort: fb.effort,
      tier: params.tier,
      usedFallback: true,
      timeoutMs: params.timeoutMs,
    });
  }
  return null;
}

/**
 * Pure 4-tier lane-pinned execution route resolver.
 * Precedence: (1) call override (only when `provenance === "user"`),
 * (2) unit preset / bot route step, (3) project default, (4) global default.
 * Uses only declared provider capabilities and `scopeTierForProvider`.
 */
export function resolveExecutionRoute(
  slot: RouteSlot,
  context: ResolveRouteContext,
): ResolveRouteResult {
  const lane = LANE_FOR_SLOT[slot];
  const now = context.now ?? Date.now();
  const byId = new Map<string, ProviderInfo>(context.providers.map((p) => [p.id, p]));
  const disabled = buildDisabledSet(context);
  const ready = buildReadySet(context);

  const activeTiers: NormalizedSpec[] = [];
  if (context.provenance === "user") {
    const t1 = toNormalizedSpec("call_override", context.callOverride);
    if (t1) activeTiers.push(t1);
  }
  const t2 = toNormalizedSpec("unit_preset", context.unitPreset);
  if (t2) activeTiers.push(t2);
  const t3 = readProjectTierSpec(slot, context);
  if (t3) activeTiers.push(t3);
  const t4 = readGlobalSlotDefaults(slot, context);
  activeTiers.push(t4);

  let effectiveTimeoutMs: number | undefined;
  for (const spec of activeTiers) {
    if (spec.timeoutMs !== undefined) {
      effectiveTimeoutMs = spec.timeoutMs;
      break;
    }
  }

  const providerOwner = activeTiers.find((spec) => spec.provider !== undefined) ?? t4;
  const highestMetaOwner =
    activeTiers.find(
      (spec) =>
        spec.provider !== undefined || spec.model !== undefined || spec.effort !== undefined,
    ) ?? providerOwner;

  const chosenTier = highestMetaOwner.tier;
  const chosenProvider = providerOwner.provider ?? "auto";
  const chosenModel =
    highestMetaOwner.model ??
    (highestMetaOwner.tier !== providerOwner.tier ? providerOwner.model : undefined);
  const chosenEffort =
    highestMetaOwner.effort ??
    (highestMetaOwner.tier !== providerOwner.tier ? providerOwner.effort : undefined);

  if (
    effectiveTimeoutMs !== undefined &&
    (!Number.isInteger(effectiveTimeoutMs) ||
      effectiveTimeoutMs <= 0 ||
      effectiveTimeoutMs > MAX_BOT_ONESHOT_TIMEOUT_MS)
  ) {
    return {
      ok: false,
      code: "invalid_timeout",
      message: `timeoutMs must be an integer between 1 and ${MAX_BOT_ONESHOT_TIMEOUT_MS}`,
      slot,
      lane,
      tier: chosenTier,
    };
  }

  const fallbacks = collectFallbackCandidates(activeTiers, slot, context);

  if (chosenProvider === "auto") {
    const orderedIds = autoOrder(context.providers.map((p) => p.id));
    let firstFailure: {
      readonly code: RouteResolutionErrorCode;
      readonly message: string;
    } | null = null;

    for (const candidateId of orderedIds) {
      const scopeError = checkLaneScope(slot, lane, candidateId, context);
      if (scopeError) {
        firstFailure ??= scopeError;
        continue;
      }
      const availCheck = checkAvailability(
        candidateId,
        byId,
        disabled,
        ready,
        context.limited,
        now,
      );
      if (!availCheck.ok) {
        firstFailure ??= availCheck;
        continue;
      }
      const capError = checkCapabilities(slot, lane, availCheck.info, context);
      if (capError) {
        firstFailure ??= capError;
        continue;
      }
      return {
        ok: true,
        route: buildResolvedRoute({
          slot,
          lane,
          info: availCheck.info,
          model: chosenModel,
          effort: chosenEffort,
          tier: chosenTier,
          usedFallback: false,
          timeoutMs: effectiveTimeoutMs,
        }),
      };
    }

    const fbRoute = tryExplicitFallbacks({
      slot,
      lane,
      tier: chosenTier,
      timeoutMs: effectiveTimeoutMs,
      fallbacks,
      byId,
      disabled,
      ready,
      limited: context.limited,
      now,
      context,
    });
    if (fbRoute) {
      return { ok: true, route: fbRoute };
    }

    return {
      ok: false,
      code: firstFailure?.code ?? "provider_unavailable",
      message:
        firstFailure?.message ?? `No eligible provider is available for slot '${slot}' (${lane})`,
      slot,
      lane,
      tier: chosenTier,
    };
  }

  const scopeError = checkLaneScope(slot, lane, chosenProvider, context);
  if (scopeError) {
    return {
      ok: false,
      code: scopeError.code,
      message: scopeError.message,
      slot,
      lane,
      tier: chosenTier,
    };
  }

  const availCheck = checkAvailability(chosenProvider, byId, disabled, ready, context.limited, now);
  if (!availCheck.ok) {
    if (PRE_START_AVAILABILITY_CODES.has(availCheck.code)) {
      const fbRoute = tryExplicitFallbacks({
        slot,
        lane,
        tier: chosenTier,
        primaryProvider: chosenProvider,
        timeoutMs: effectiveTimeoutMs,
        fallbacks,
        byId,
        disabled,
        ready,
        limited: context.limited,
        now,
        context,
      });
      if (fbRoute) {
        return { ok: true, route: fbRoute };
      }
    }
    return {
      ok: false,
      code: availCheck.code,
      message: availCheck.message,
      slot,
      lane,
      tier: chosenTier,
    };
  }

  const capError = checkCapabilities(slot, lane, availCheck.info, context);
  if (capError) {
    return {
      ok: false,
      code: capError.code,
      message: capError.message,
      slot,
      lane,
      tier: chosenTier,
    };
  }

  return {
    ok: true,
    route: buildResolvedRoute({
      slot,
      lane,
      info: availCheck.info,
      model: chosenModel,
      effort: chosenEffort,
      tier: chosenTier,
      usedFallback: false,
      timeoutMs: effectiveTimeoutMs,
    }),
  };
}

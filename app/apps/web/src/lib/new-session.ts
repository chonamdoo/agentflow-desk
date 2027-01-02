import {
  type AutonomyLevel,
  type ConflictRecord,
  DEFAULT_CHECK_ROUNDS,
  type GitHubIssueRef,
  type MaterialRef,
  type NewTaskHeadroom,
  type NewTaskHeadroomSelection,
  type ProviderInfo,
  type QuoteRef,
  type ReasoningEffort,
  type StartSessionRequestInit,
  type StartWorkResult,
  type UserInputInit,
} from "@codeden/contracts";
import {
  clampServiceTier,
  resolveModel,
  speedTiers,
} from "@/components/composer/model-picker/logic";
import { dedupeSkillIds } from "@/components/composer/skill-selection";
import type { RecallBlockReason } from "@/lib/recall";

/**
 * The New session draft (§13): a session view whose first send starts the session. These are
 * its pure rules: the defaults it starts from and the start request it sends.
 */

/** Conflicts not persisted by the server (no `conflictId`) are retried with a fresh start. */
export const LOCAL_CONFLICT_PREFIX = "local:";

/** What the user picked in the draft; `null` means "the default". */
export interface DraftChoice {
  provider: string | null;
  accountId?: string | null;
  model: string | null;
  effort: ReasoningEffort | null;
  serviceTier?: string | null;
  autonomy: AutonomyLevel | null;
  /**
   * Start in plan mode: the user's choice, kept across provider switches, but sent only when the
   * provider reports `capabilities.planMode`.
   */
  planMode: boolean;
  /**
   * Keep going until checks pass (§9 Project checks); offered only when the project has checks.
   * Absent on drafts saved before it existed: off.
   */
  untilChecksPass?: boolean;
  /** Automatic rounds for `untilChecksPass`; absent: the default. */
  checkRounds?: number;
}

export const emptyChoice: DraftChoice = {
  provider: null,
  model: null,
  effort: null,
  autonomy: null,
  planMode: false,
};

/** A default provider with the model and effort that go with it (model ids are per provider). */
export interface DefaultAgent {
  /** A provider id; `auto` (Settings) or null names none. */
  provider: string | null;
  model: string | null;
  effort: ReasoningEffort | null;
}

/** Where the defaults come from: the runner's providers, the project and Settings. */
export interface DraftDefaults {
  providers: ProviderInfo[];
  project:
    | {
        defaultProvider: string | null;
        defaultModel: string | null;
        defaultEffort: ReasoningEffort | null;
        autonomy: AutonomyLevel | null;
        /** False when the project folder isn't a git repository (`Project.isGitRepo`). */
        isGitRepo?: boolean;
      }
    | undefined;
  /** Settings → Providers → Agent sessions. */
  agent: DefaultAgent | null;
  /** Settings → Autonomy default. */
  defaultAutonomy: AutonomyLevel;
}

/** The draft's choice with its defaults filled in: what the pickers show and the start sends. */
export interface ResolvedDraft {
  provider: ProviderInfo | undefined;
  accountId?: string | null;
  model: string | null;
  /** Sent only when the provider reports `capabilities.reasoningEffort`. */
  effort: ReasoningEffort | null;
  serviceTier?: string | null;
  autonomy: AutonomyLevel;
  /** On only where the provider supports plan mode. */
  planMode: boolean;
  /** Off at Read-only, where the agent can't fix anything. */
  untilChecksPass: boolean;
  checkRounds: number;
  workspace: "worktree" | "repo_root";
}

export function resolveDraftChoice(choice: DraftChoice, defaults: DraftDefaults): ResolvedDraft {
  const { providers, project } = defaults;
  const known = (id: string | null | undefined) =>
    id && providers.some((p) => p.id === id) ? id : null;
  const providerId =
    known(choice.provider) ??
    known(project?.defaultProvider) ??
    known(defaults.agent?.provider) ??
    providers[0]?.id ??
    null;
  const provider = providers.find((p) => p.id === providerId);
  // What was picked for another provider (one that is gone now) doesn't carry over.
  const mine = provider !== undefined && (choice.provider ?? provider.id) === provider.id;
  const projectAgent: DefaultAgent | null = project
    ? {
        provider: project.defaultProvider,
        model: project.defaultModel,
        effort: project.defaultEffort,
      }
    : null;
  const preset = [projectAgent, defaults.agent].find(
    (d) => d && d.provider === provider?.id && (d.model !== null || d.effort !== null),
  );
  const fallback = provider?.models.find((m) => m.isDefault) ?? provider?.models[0];
  const resolvedModelId = (mine ? choice.model : null) ?? preset?.model ?? fallback?.id ?? null;
  const resolvedModel = resolveModel(provider, resolvedModelId).model;
  const autonomy = choice.autonomy ?? project?.autonomy ?? defaults.defaultAutonomy;
  return {
    provider,
    ...(mine && choice.accountId ? { accountId: choice.accountId } : {}),
    model: resolvedModelId,
    effort: provider?.capabilities.reasoningEffort
      ? ((mine ? choice.effort : null) ?? preset?.effort ?? null)
      : null,
    serviceTier: clampServiceTier(speedTiers(resolvedModel), mine ? choice.serviceTier : null),
    autonomy,
    planMode: choice.planMode && (provider?.capabilities.planMode ?? false),
    untilChecksPass: (choice.untilChecksPass ?? false) && autonomy !== "read_only",
    checkRounds: choice.checkRounds ?? DEFAULT_CHECK_ROUNDS,
    workspace: "repo_root",
  };
}

/**
 * The choice after the model picker changed provider, model or effort. Plan stays as chosen: on
 * a provider without plan mode it is off (`resolveDraftChoice`, so the start request leaves it
 * out) and the Plan control says so, and picking a provider that can plan turns it back on.
 */
export function pickModel(
  choice: DraftChoice,
  next: {
    provider: string;
    accountId?: string | null;
    model: string | null;
    effort: ReasoningEffort | null;
    serviceTier?: string | null;
  },
): DraftChoice {
  const switchingProvider = choice.provider !== next.provider;
  if (switchingProvider && next.accountId === undefined) {
    const { accountId: _prevAccountId, ...rest } = choice;
    return { ...rest, ...next };
  }
  return { ...choice, ...next };
}

/** `POST /api/sessions` for the draft's first message. */
export interface StartRecall {
  quoteRefs?: readonly QuoteRef[];
  excludeMemoryIds?: readonly string[];
  verify?: () => Promise<RecallBlockReason | null>;
}

export interface HeadroomProviderDescriptor {
  readonly id: string;
  readonly aliases?: readonly string[];
  readonly minUsageIntervalSecs?: number;
}

const DEFAULT_HEADROOM_FRESHNESS_MS = 60_000;

export function normalizeHeadroomProvider(
  provider: string,
  providers?: readonly HeadroomProviderDescriptor[],
): string {
  const normalized = provider.trim().toLowerCase();
  if (!providers || providers.length === 0) return normalized;
  for (const descriptor of providers) {
    if (descriptor.id.trim().toLowerCase() === normalized) {
      return descriptor.id;
    }
    if (descriptor.aliases?.some((alias) => alias.trim().toLowerCase() === normalized)) {
      return descriptor.id;
    }
  }
  return normalized;
}

export function buildHeadroomSelection(
  headroom: NewTaskHeadroom,
  providers?: readonly HeadroomProviderDescriptor[],
): NewTaskHeadroomSelection | null {
  if (headroom.state !== "recommended" || !headroom.recommendedProvider) return null;
  const target = normalizeHeadroomProvider(headroom.recommendedProvider, providers);
  const candidate = headroom.candidates.find(
    (entry) =>
      entry.eligibility === "eligible" &&
      normalizeHeadroomProvider(entry.provider, providers) === target,
  );
  if (
    !candidate?.limitingWindowId ||
    !candidate.limitingUsedPercentAt ||
    candidate.authGeneration === null ||
    candidate.authGeneration < 1
  ) {
    return null;
  }
  return {
    provider: candidate.provider,
    limitingWindowId: candidate.limitingWindowId,
    limitingUsedPercentAt: candidate.limitingUsedPercentAt,
    authGeneration: candidate.authGeneration,
    evaluatedAt: headroom.evaluatedAt,
  };
}

export function isHeadroomSelectionExpired(
  selection: NewTaskHeadroomSelection,
  nowMs = Date.now(),
  providers?: readonly HeadroomProviderDescriptor[],
): boolean {
  const evaluatedMs = Date.parse(selection.evaluatedAt);
  if (!Number.isFinite(evaluatedMs)) return true;
  const target = normalizeHeadroomProvider(selection.provider, providers);
  const descriptor = providers?.find((entry) => entry.id === target);
  const freshnessWindowMs =
    descriptor?.minUsageIntervalSecs !== undefined && descriptor.minUsageIntervalSecs > 0
      ? descriptor.minUsageIntervalSecs * 1000
      : DEFAULT_HEADROOM_FRESHNESS_MS;
  return nowMs - evaluatedMs > freshnessWindowMs;
}

export function applyHeadroomProvider(
  choice: DraftChoice,
  provider: string,
  currentProviderId?: string | null,
  providers?: readonly HeadroomProviderDescriptor[],
): DraftChoice {
  const sameProvider =
    currentProviderId !== undefined &&
    currentProviderId !== null &&
    normalizeHeadroomProvider(currentProviderId, providers) ===
      normalizeHeadroomProvider(provider, providers);
  if (sameProvider) {
    return {
      ...choice,
      provider,
      accountId: null,
    };
  }
  return {
    ...choice,
    provider,
    accountId: null,
    model: null,
    effort: null,
  };
}

export function buildStartRequest(
  projectId: string,
  input: UserInputInit,
  resolved: ResolvedDraft,
  workKey: string,
  issue?: GitHubIssueRef | null,
  materialRef?: MaterialRef | null,
  recall?: StartRecall,
  headroomSelection?: NewTaskHeadroomSelection | null,
  providers?: readonly HeadroomProviderDescriptor[],
  pinnedSkills?: readonly string[],
): StartSessionRequestInit {
  const key = workKey.trim();
  const dedupedSkills = pinnedSkills ? dedupeSkillIds(pinnedSkills) : [];
  const validHeadroom =
    !key &&
    headroomSelection &&
    resolved.provider &&
    normalizeHeadroomProvider(headroomSelection.provider, providers) ===
      normalizeHeadroomProvider(resolved.provider.id, providers)
      ? headroomSelection
      : undefined;
  return {
    projectId,
    role: "agent",
    input,
    autonomy: resolved.autonomy,
    ...(resolved.planMode ? { planMode: true } : {}),
    untilChecksPass: resolved.untilChecksPass,
    ...(resolved.untilChecksPass ? { checkRounds: resolved.checkRounds } : {}),
    ...(resolved.provider ? { provider: resolved.provider.id } : {}),
    ...(resolved.accountId ? { accountId: resolved.accountId } : {}),
    ...(resolved.model ? { model: resolved.model } : {}),
    ...(resolved.effort ? { effort: resolved.effort } : {}),
    ...(resolved.serviceTier ? { serviceTier: resolved.serviceTier } : {}),
    ...(key ? { workKey: key } : {}),
    ...(issue ? { issue } : {}),
    ...(materialRef ? { materialRef } : {}),
    ...(recall?.quoteRefs?.length ? { quoteRefs: [...recall.quoteRefs] } : {}),
    ...(recall?.excludeMemoryIds?.length ? { excludeMemoryIds: [...recall.excludeMemoryIds] } : {}),
    ...(validHeadroom ? { headroomSelection: validHeadroom } : {}),
    ...(dedupedSkills.length > 0 ? { startMeta: { pinnedSkills: dedupedSkills } } : {}),
    ...(resolved.workspace === "repo_root" ? { workspace: { mode: "repo_root" as const } } : {}),
  };
}

/**
 * The purpose a start takes from its text, as the server derives it: the first line that isn't
 * blank, shortened to 120 characters. `null` for a draft without text.
 */
export function draftPurpose(text: string): string | null {
  const line = text
    .split(/\r?\n/)
    .find((l) => l.trim())
    ?.trim();
  if (!line) return null;
  return line.length > 120 ? `${line.slice(0, 117)}...` : line;
}

/**
 * A conflict the server did not persist (no `conflictId`), shown and resolved like a persisted
 * one: its decisions retry the start request.
 */
export function localConflict(
  request: StartSessionRequestInit,
  result: Extract<StartWorkResult, { status: "conflict" }>,
  now = new Date(),
): ConflictRecord {
  return {
    id: `${LOCAL_CONFLICT_PREFIX}${now.getTime()}`,
    projectId: request.projectId,
    request: {
      purpose: draftPurpose(request.input?.text ?? "") ?? "New session",
      workKey: request.workKey || result.existing[0]?.workKey || "request:new",
      startedBy: { kind: "user" },
    },
    existing: result.existing,
    supportedResolutions: result.supportedResolutions,
    start: JSON.parse(JSON.stringify(request)),
    status: "open",
    resolution: null,
    outcome: null,
    createdAt: now.toISOString(),
    resolvedAt: null,
  };
}

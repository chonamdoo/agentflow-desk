import type {
  ErrorInfo,
  ModelRef,
  ProviderAccount,
  ProviderCapabilities,
  ProviderFailoverPayload,
  ProviderInfo,
  RateLimitWindow,
  ReasoningEffort,
  Settings,
} from "@codeden/contracts";
import { isAfdeskBOff } from "../../afdesk-flags";
import type { EventStore } from "../../events/store";
import { RunnerCommandError } from "../../runner/client";
import { autoOrder } from "../sessions/provider-order";
import { proactiveQuotaExhaustion, type QuotaCooldownRegistry } from "./quota-cooldown";

export type FailoverScope = ProviderFailoverPayload["scope"];

export interface FailoverCandidate {
  readonly providerId: string;
  readonly accountId: string;
  readonly accountLabel: string;
  readonly model?: string;
  readonly effort?: ReasoningEffort;
}

export interface QuotaFailoverDeps {
  readonly settings: () => Settings;
  readonly accounts: () => readonly ProviderAccount[];
  readonly loadedProviders: () => readonly ProviderInfo[];
  readonly isAccountReady?: (account: ProviderAccount) => boolean;
  readonly rateLimitWindows: () => readonly RateLimitWindow[];
  readonly cooldowns: QuotaCooldownRegistry;
  readonly store?: Pick<EventStore, "append">;
  readonly env?: Readonly<Record<string, string | undefined>>;
  readonly now?: () => number;
}

const AF_SCOPED_PROVIDERS: ReadonlySet<string> = new Set(["claude", "codex"]);
const MAX_SWITCHES_PER_ATTEMPT = 4;

export function isUsageLimitError(error: unknown): {
  readonly isLimit: boolean;
  readonly retryAt: string | null;
} {
  if (error instanceof RunnerCommandError) {
    return {
      isLimit: error.kind === "usage_limit",
      retryAt: error.retryAt ?? null,
    };
  }
  if (error && typeof error === "object") {
    const obj = error as Partial<ErrorInfo> & { readonly kind?: string; readonly retryAt?: string };
    return {
      isLimit: obj.kind === "usage_limit",
      retryAt: typeof obj.retryAt === "string" ? obj.retryAt : null,
    };
  }
  return { isLimit: false, retryAt: null };
}

export class QuotaFailoverCoordinator {
  constructor(private readonly deps: QuotaFailoverDeps) {}

  isEnabledFor(scope: FailoverScope): boolean {
    if (isAfdeskBOff(this.deps.env)) return false;
    const providers = this.deps.settings().providers;
    if (!providers.autoSwitchOnLimit) return false;
    switch (scope) {
      case "role":
        return providers.autoFailoverScopes.roles;
      case "bot":
        return providers.autoFailoverScopes.bots;
      case "session":
        return providers.autoFailoverScopes.sessions;
      case "af_prestart":
        return providers.autoFailoverScopes.afPreStart;
    }
  }

  private capabilitiesOk(
    info: ProviderInfo,
    opts?: {
      readonly afScoped?: boolean;
      readonly requiredCapabilities?: readonly (keyof ProviderCapabilities)[];
      readonly requireOneShot?: boolean;
    },
  ): boolean {
    if (opts?.afScoped && !AF_SCOPED_PROVIDERS.has(info.id)) return false;
    if (opts?.requireOneShot && info.capabilities.oneShot === false) return false;
    if (opts?.requiredCapabilities) {
      for (const cap of opts.requiredCapabilities) {
        if (info.capabilities[cap] !== true) return false;
      }
    }
    return true;
  }

  isCandidateHealthy(accountId: string, providerId: string): boolean {
    if (this.deps.cooldowns.isCoolingDown(accountId)) return false;
    const windows = this.deps.rateLimitWindows();
    return !proactiveQuotaExhaustion(accountId, providerId, windows).exhausted;
  }

  orderedCandidates(opts: {
    readonly scope: FailoverScope;
    readonly slotFallbacks?: readonly ModelRef[];
    readonly preferredPrimary?: {
      readonly providerId: string;
      readonly accountId?: string;
      readonly model?: string;
      readonly effort?: ReasoningEffort;
    };
    readonly afScoped?: boolean;
    readonly requiredCapabilities?: readonly (keyof ProviderCapabilities)[];
    readonly requireOneShot?: boolean;
    readonly visitedAccountIds?: ReadonlySet<string>;
  }): FailoverCandidate[] {
    const settings = this.deps.settings().providers;
    const disabled = new Set(settings.disabled);
    const loadedById = new Map(this.deps.loadedProviders().map((p) => [p.id, p]));
    const allAccounts = this.deps.accounts().filter((a) => a.enabled && !a.archivedAt);
    const byId = new Map(allAccounts.map((a) => [a.id, a]));
    const seen = new Set<string>(opts.visitedAccountIds ?? []);
    const out: FailoverCandidate[] = [];

    const pushAccount = (acc: ProviderAccount, model?: string, effort?: ReasoningEffort) => {
      if (seen.has(acc.id)) return;
      if (disabled.has(acc.providerKind)) return;
      const info = loadedById.get(acc.providerKind);
      if (!info || !this.capabilitiesOk(info, opts)) return;
      if (this.deps.isAccountReady && !this.deps.isAccountReady(acc)) return;
      seen.add(acc.id);
      out.push({
        providerId: acc.providerKind,
        accountId: acc.id,
        accountLabel: acc.label,
        model: model ?? acc.defaultModel ?? undefined,
        effort: effort ?? acc.defaultEffort ?? undefined,
      });
    };

    const pushRef = (ref: {
      readonly provider: string;
      readonly accountId?: string;
      readonly model?: string;
      readonly effort?: ReasoningEffort;
    }) => {
      if (ref.accountId) {
        const specific = byId.get(ref.accountId);
        if (specific && specific.providerKind === ref.provider) {
          pushAccount(specific, ref.model, ref.effort);
        }
        return;
      }
      const matching = allAccounts
        .filter((a) => a.providerKind === ref.provider)
        .sort((a, b) => a.priority - b.priority);
      if (matching.length === 0) {
        const info = loadedById.get(ref.provider);
        if (!info || disabled.has(ref.provider) || !this.capabilitiesOk(info, opts)) return;
        const syntheticId = `default:${ref.provider}`;
        if (seen.has(syntheticId)) return;
        seen.add(syntheticId);
        out.push({
          providerId: ref.provider,
          accountId: syntheticId,
          accountLabel: info.displayName,
          model: ref.model,
          effort: ref.effort,
        });
        return;
      }
      for (const acc of matching) {
        pushAccount(acc, ref.model, ref.effort);
      }
    };

    if (opts.preferredPrimary) {
      pushRef({
        provider: opts.preferredPrimary.providerId,
        accountId: opts.preferredPrimary.accountId,
        model: opts.preferredPrimary.model,
        effort: opts.preferredPrimary.effort,
      });
    }

    for (const ref of opts.slotFallbacks ?? []) {
      pushRef(ref);
    }

    for (const ref of settings.failoverChain) {
      pushRef(ref);
    }

    for (const providerId of autoOrder([...loadedById.keys()])) {
      pushRef({ provider: providerId });
    }

    return out;
  }

  pickNextHealthy(opts: {
    readonly scope: FailoverScope;
    readonly slotFallbacks?: readonly ModelRef[];
    readonly afScoped?: boolean;
    readonly requiredCapabilities?: readonly (keyof ProviderCapabilities)[];
    readonly requireOneShot?: boolean;
    readonly visitedAccountIds?: ReadonlySet<string>;
  }): FailoverCandidate | null {
    const candidates = this.orderedCandidates(opts);
    return candidates.find((c) => this.isCandidateHealthy(c.accountId, c.providerId)) ?? null;
  }

  pickAfPreStartProvider(requested: string): {
    readonly providerId: string;
    readonly switched: boolean;
  } {
    if (!this.isEnabledFor("af_prestart")) {
      return { providerId: requested, switched: false };
    }
    const matching = this.deps
      .accounts()
      .filter((a) => a.enabled && !a.archivedAt && a.providerKind === requested);
    const hasHealthyPrimary =
      matching.length > 0
        ? matching.some((a) => this.isCandidateHealthy(a.id, requested))
        : this.isCandidateHealthy(`default:${requested}`, requested);
    if (hasHealthyPrimary) {
      return { providerId: requested, switched: false };
    }
    const next = this.pickNextHealthy({ scope: "af_prestart", afScoped: true });
    if (!next || next.providerId === requested) {
      return { providerId: requested, switched: false };
    }
    const primaryAcc = matching[0];
    const fromAccountId = primaryAcc?.id ?? `default:${requested}`;
    const resetsAt =
      proactiveQuotaExhaustion(fromAccountId, requested, this.deps.rateLimitWindows()).resetsAt ??
      this.deps.cooldowns.cooldownUntil(fromAccountId);
    this.emitFailoverEvent({
      scope: "af_prestart",
      reason: "proactive_quota",
      from: {
        provider: requested,
        accountId: fromAccountId,
        ...(primaryAcc?.label ? { accountLabel: primaryAcc.label } : {}),
      },
      to: {
        provider: next.providerId,
        accountId: next.accountId,
        accountLabel: next.accountLabel,
      },
      resetsAt,
      targetId: "af:start",
      projectId: null,
    });
    return { providerId: next.providerId, switched: true };
  }

  recordExhausted(
    accountId: string,
    providerId: string,
    retryAt: string | null | undefined,
  ): string {
    const cooldownMs = this.deps.settings().providers.failoverCooldownMs;
    return this.deps.cooldowns.markLimited(accountId, providerId, retryAt, cooldownMs);
  }

  emitFailoverEvent(payload: ProviderFailoverPayload): void {
    this.deps.store?.append([
      {
        type: "provider.failover",
        sessionId: null,
        payload,
      },
    ]);
  }

  async runWithFailover<T>(opts: {
    readonly scope: FailoverScope;
    readonly targetId: string;
    readonly projectId: string | null;
    readonly primary: {
      readonly providerId: string;
      readonly accountId?: string;
      readonly model?: string;
      readonly effort?: ReasoningEffort;
    };
    readonly slotFallbacks?: readonly ModelRef[];
    readonly requiredCapabilities?: readonly (keyof ProviderCapabilities)[];
    readonly requireOneShot?: boolean;
    readonly allowSwitch: boolean;
    readonly hasStreamedDelta?: () => boolean;
    readonly execute: (candidate: FailoverCandidate) => Promise<T>;
  }): Promise<T> {
    const candidates = this.orderedCandidates({
      scope: opts.scope,
      preferredPrimary: opts.primary,
      slotFallbacks: opts.slotFallbacks,
      requiredCapabilities: opts.requiredCapabilities,
      requireOneShot: opts.requireOneShot,
    });
    const first = candidates[0] ?? {
      providerId: opts.primary.providerId,
      accountId: opts.primary.accountId ?? `default:${opts.primary.providerId}`,
      accountLabel: opts.primary.providerId,
      model: opts.primary.model,
      effort: opts.primary.effort,
    };

    if (!opts.allowSwitch || !this.isEnabledFor(opts.scope)) {
      return opts.execute(first);
    }

    const healthy = candidates.filter((c) => this.isCandidateHealthy(c.accountId, c.providerId));
    const sequence = healthy.length > 0 ? healthy.slice(0, MAX_SWITCHES_PER_ATTEMPT + 1) : [first];
    if (healthy.length > 0 && sequence[0] && sequence[0].accountId !== first.accountId) {
      const proactive = proactiveQuotaExhaustion(
        first.accountId,
        first.providerId,
        this.deps.rateLimitWindows(),
      );
      this.emitFailoverEvent({
        scope: opts.scope,
        reason: "proactive_quota",
        from: {
          provider: first.providerId,
          accountId: first.accountId,
          accountLabel: first.accountLabel,
          model: first.model,
        },
        to: {
          provider: sequence[0].providerId,
          accountId: sequence[0].accountId,
          accountLabel: sequence[0].accountLabel,
          model: sequence[0].model,
        },
        resetsAt: proactive.resetsAt ?? this.deps.cooldowns.cooldownUntil(first.accountId),
        targetId: opts.targetId,
        projectId: opts.projectId,
      });
    }

    let lastError: unknown;
    let tried = 0;
    for (let i = 0; i < sequence.length; i += 1) {
      const candidate = sequence[i];
      if (!candidate) continue;
      tried += 1;
      try {
        return await opts.execute(candidate);
      } catch (err) {
        lastError = err;
        const limitCheck = isUsageLimitError(err);
        if (!limitCheck.isLimit || opts.hasStreamedDelta?.()) {
          throw err;
        }
        const untilIso = this.recordExhausted(
          candidate.accountId,
          candidate.providerId,
          limitCheck.retryAt,
        );
        const next = sequence[i + 1] ?? null;
        if (next) {
          this.emitFailoverEvent({
            scope: opts.scope,
            reason: "usage_limit",
            from: {
              provider: candidate.providerId,
              accountId: candidate.accountId,
              accountLabel: candidate.accountLabel,
              model: candidate.model,
            },
            to: {
              provider: next.providerId,
              accountId: next.accountId,
              accountLabel: next.accountLabel,
              model: next.model,
            },
            resetsAt: limitCheck.retryAt ?? untilIso,
            targetId: opts.targetId,
            projectId: opts.projectId,
          });
          continue;
        }
        const earliest =
          this.deps.cooldowns.earliestReset(candidates.map((c) => c.accountId)) ?? untilIso;
        this.emitFailoverEvent({
          scope: opts.scope,
          reason: "all_exhausted",
          from: {
            provider: candidate.providerId,
            accountId: candidate.accountId,
            accountLabel: candidate.accountLabel,
            model: candidate.model,
          },
          to: null,
          resetsAt: earliest,
          targetId: opts.targetId,
          projectId: opts.projectId,
        });
        throw err;
      }
    }

    if (tried === 0) {
      return opts.execute(first);
    }
    throw lastError;
  }
}

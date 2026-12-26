import type { AfPresetSummary, ProviderInfo, ReasoningEffort, Snapshot } from "@codeden/contracts";

export interface AfProviderDescriptorModel {
  readonly id: string;
  readonly label?: string;
  readonly resolvedId?: string;
  readonly defaultEffort?: ReasoningEffort;
  readonly efforts?: readonly ReasoningEffort[];
}

export interface AfProviderDescriptorCapability {
  readonly id: string;
  readonly displayName?: string;
  readonly aliases?: readonly string[];
  readonly enabled?: boolean;
  readonly usageMode?: string;
  readonly defaultModel?: string;
  readonly efforts?: readonly ReasoningEffort[];
  readonly models?: readonly AfProviderDescriptorModel[];
  readonly capabilities?: {
    readonly af_coding_delegation?: boolean;
    readonly afCodingDelegation?: boolean;
    readonly managed_cost_unobserved?: boolean;
    readonly managedCostUnobserved?: boolean;
  };
}

export interface AfStartProviderBlock {
  readonly code: string;
  readonly provider: string;
  readonly title: string;
  readonly reason: string;
}

interface DelegationSupport {
  readonly supported: boolean;
  readonly explicit: boolean;
}

function normAfProjectPath(path?: string | null): string {
  return (path || "").replace(/\\/g, "/").replace(/\/+$/, "");
}

function matchDescriptorByRaw(
  providerDescriptors: readonly AfProviderDescriptorCapability[] | undefined,
  lower: string,
): AfProviderDescriptorCapability | undefined {
  return providerDescriptors?.find(
    (entry) =>
      entry.id.toLowerCase() === lower ||
      (entry.aliases?.some((alias) => alias.toLowerCase() === lower) ?? false),
  );
}

export function normalizeAfStartProvider(
  raw: string | null | undefined,
  providerDescriptors?: readonly AfProviderDescriptorCapability[],
): string {
  const trimmed = raw?.trim() ?? "";
  if (!trimmed) return "";
  const lower = trimmed.toLowerCase();
  if (lower === "auto") return "";
  const matched = matchDescriptorByRaw(providerDescriptors, lower);
  if (matched) return matched.id;
  return trimmed;
}

export function formatAfProviderDisplayName(
  providerId: string,
  providerDescriptors?: readonly AfProviderDescriptorCapability[],
  runnerProviders?: readonly ProviderInfo[],
): string {
  const normalized = normalizeAfStartProvider(providerId, providerDescriptors);
  if (!normalized) return providerId;
  const descriptor = findDescriptor(providerDescriptors, normalized);
  if (descriptor?.displayName?.trim()) return descriptor.displayName.trim();
  const runner = runnerProviders?.find(
    (entry) => normalizeAfStartProvider(entry.id, providerDescriptors) === normalized,
  );
  if (runner?.displayName?.trim()) return runner.displayName.trim();
  return providerId;
}

export function resolveAfStartProviderId(
  selected: string,
  presets: readonly AfPresetSummary[],
  providerDescriptors?: readonly AfProviderDescriptorCapability[],
): string {
  const normalized = normalizeAfStartProvider(selected, providerDescriptors);
  if (normalized && findDescriptor(providerDescriptors, normalized)) {
    return normalized;
  }
  const matchedPreset = presets.find((p) => p.name === selected);
  if (matchedPreset) {
    return normalizeAfStartProvider(matchedPreset.provider, providerDescriptors);
  }
  return normalized;
}

function readOptionalBoolean(value: unknown): boolean | undefined {
  return typeof value === "boolean" ? value : undefined;
}

function readOptionalStringArray(value: unknown): readonly string[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const out = value.filter((item): item is string => typeof item === "string" && item.length > 0);
  return out.length > 0 ? out : undefined;
}

function readOptionalDescriptorModels(
  value: unknown,
): readonly AfProviderDescriptorModel[] | undefined {
  if (!Array.isArray(value)) return undefined;
  const out: AfProviderDescriptorModel[] = [];
  for (const raw of value) {
    if (typeof raw !== "object" || raw === null) continue;
    const record = raw as Record<string, unknown>;
    if (typeof record.id !== "string" || record.id.trim().length === 0) continue;
    out.push({
      id: record.id,
      label: typeof record.label === "string" ? record.label : undefined,
      resolvedId: typeof record.resolvedId === "string" ? record.resolvedId : undefined,
      defaultEffort:
        typeof record.defaultEffort === "string"
          ? (record.defaultEffort as ReasoningEffort)
          : undefined,
      efforts: Array.isArray(record.efforts)
        ? record.efforts.filter((e): e is ReasoningEffort => typeof e === "string")
        : undefined,
    });
  }
  return out.length > 0 ? out : undefined;
}

export function readSnapshotProviderDescriptors(
  snapshot: Snapshot | undefined,
): readonly AfProviderDescriptorCapability[] | undefined {
  if (!snapshot || !Array.isArray(snapshot.providers)) return undefined;
  const out: AfProviderDescriptorCapability[] = [];
  for (const item of snapshot.providers) {
    if (typeof item.id !== "string" || item.id.trim().length === 0) continue;
    const record = item as Record<string, unknown>;
    const caps = item.capabilities as Record<string, unknown> | undefined;
    const descriptor: AfProviderDescriptorCapability = {
      id: item.id,
      ...(typeof item.displayName === "string" ? { displayName: item.displayName } : {}),
      ...(readOptionalStringArray(item.aliases)
        ? { aliases: readOptionalStringArray(item.aliases) }
        : {}),
      enabled: readOptionalBoolean(item.enabled),
      ...(typeof record.usageMode === "string" ? { usageMode: record.usageMode } : {}),
      ...(typeof record.defaultModel === "string" ? { defaultModel: record.defaultModel } : {}),
      ...(Array.isArray(record.efforts)
        ? {
            efforts: record.efforts.filter((e): e is ReasoningEffort => typeof e === "string"),
          }
        : {}),
      ...(readOptionalDescriptorModels(record.models)
        ? { models: readOptionalDescriptorModels(record.models) }
        : {}),
      capabilities: caps
        ? {
            af_coding_delegation: readOptionalBoolean(caps.af_coding_delegation),
            afCodingDelegation: readOptionalBoolean(caps.afCodingDelegation),
            ...(readOptionalBoolean(caps.managed_cost_unobserved) !== undefined
              ? { managed_cost_unobserved: readOptionalBoolean(caps.managed_cost_unobserved) }
              : {}),
            ...(readOptionalBoolean(caps.managedCostUnobserved) !== undefined
              ? { managedCostUnobserved: readOptionalBoolean(caps.managedCostUnobserved) }
              : {}),
          }
        : undefined,
    };
    out.push(descriptor);
  }
  return out;
}

export function lookupProjectDefaultProvider(
  snapshot: Snapshot,
  projectId: string,
): string | null | undefined {
  const direct = snapshot.projects.find((p) => p.id === projectId);
  if (direct) return direct.defaultProvider;
  const afProj = snapshot.af?.projects.find((p) => p.id === projectId);
  if (!afProj) return undefined;
  const afPath = normAfProjectPath(afProj.path);
  return snapshot.projects.find((p) => normAfProjectPath(p.path) === afPath)?.defaultProvider;
}

type MatrixDecisionMap = Readonly<
  Record<
    string,
    {
      readonly workflow?: {
        readonly allowed: boolean;
        readonly code: string | null;
        readonly reason: string | null;
      };
    }
  >
>;

function matrixWorkflowDecision(
  executionMatrix: Snapshot["executionMatrix"] | undefined,
  providerId: string,
) {
  if (!executionMatrix || !Object.hasOwn(executionMatrix, providerId)) return undefined;
  return (executionMatrix as MatrixDecisionMap)[providerId]?.workflow;
}

export function findDescriptor(
  providerDescriptors: readonly AfProviderDescriptorCapability[] | undefined,
  normalizedProviderId: string,
): AfProviderDescriptorCapability | undefined {
  return providerDescriptors?.find(
    (entry) => normalizeAfStartProvider(entry.id, providerDescriptors) === normalizedProviderId,
  );
}

export function isAfStartModelHidden(
  providerId: string,
  unverifiedStartModelsAvailable: boolean,
  providerDescriptors?: readonly AfProviderDescriptorCapability[],
): boolean {
  if (unverifiedStartModelsAvailable) return false;
  const normalized = normalizeAfStartProvider(providerId, providerDescriptors);
  if (!normalized) return false;
  const descriptor = findDescriptor(providerDescriptors, normalized);
  const explicit =
    descriptor?.capabilities?.managed_cost_unobserved ??
    descriptor?.capabilities?.managedCostUnobserved;
  if (typeof explicit === "boolean") return explicit;
  if (descriptor?.usageMode !== undefined) {
    return descriptor.usageMode === "cumulative_thread";
  }
  return false;
}

export function collectAuthoritativeProviders({
  providerDescriptors,
  runnerProviders = [],
  executionMatrix,
}: {
  readonly providerDescriptors?: readonly AfProviderDescriptorCapability[];
  readonly runnerProviders?: readonly ProviderInfo[];
  readonly executionMatrix?: Snapshot["executionMatrix"];
} = {}): readonly string[] {
  const seen = new Set<string>();
  const ordered: string[] = [];
  const push = (raw: string) => {
    const id = normalizeAfStartProvider(raw, providerDescriptors);
    if (id && !seen.has(id)) {
      seen.add(id);
      ordered.push(id);
    }
  };

  if (providerDescriptors !== undefined) {
    for (const descriptor of providerDescriptors) {
      push(descriptor.id);
    }
    return ordered;
  }

  for (const runner of runnerProviders) {
    push(runner.id);
  }
  if (executionMatrix) {
    for (const id of Object.keys(executionMatrix)) {
      push(id);
    }
  }
  return ordered;
}

function readRunnerDelegationFlag(
  runnerProviders: readonly ProviderInfo[],
  normalizedProviderId: string,
  providerDescriptors?: readonly AfProviderDescriptorCapability[],
): boolean | undefined {
  const runner = runnerProviders.find(
    (entry) => normalizeAfStartProvider(entry.id, providerDescriptors) === normalizedProviderId,
  );
  const caps = runner?.capabilities as Record<string, unknown> | undefined;
  return (
    readOptionalBoolean(caps?.af_coding_delegation) ?? readOptionalBoolean(caps?.afCodingDelegation)
  );
}

function resolveAfCodingDelegationSupport(
  normalizedProviderId: string,
  providerDescriptors?: readonly AfProviderDescriptorCapability[],
  runnerProviders: readonly ProviderInfo[] = [],
): DelegationSupport {
  const descriptor = findDescriptor(providerDescriptors, normalizedProviderId);
  const serverDelegation =
    descriptor?.capabilities?.af_coding_delegation ?? descriptor?.capabilities?.afCodingDelegation;
  if (typeof serverDelegation === "boolean") {
    return { supported: serverDelegation, explicit: true };
  }
  const runnerDelegation = readRunnerDelegationFlag(
    runnerProviders,
    normalizedProviderId,
    providerDescriptors,
  );
  if (typeof runnerDelegation === "boolean") {
    return { supported: runnerDelegation, explicit: true };
  }
  return {
    supported: false,
    explicit: false,
  };
}

function isProviderSettingsDisabled(
  normalizedProviderId: string,
  disabledProviders: readonly string[],
  providerDescriptors?: readonly AfProviderDescriptorCapability[],
): boolean {
  const descriptor = findDescriptor(providerDescriptors, normalizedProviderId);
  return disabledProviders.includes(normalizedProviderId) || descriptor?.enabled === false;
}

export function evaluateAfStartProviderBlock({
  providerId,
  disabledProviders,
  runnerProviders = [],
  executionMatrix,
  providerDescriptors,
}: {
  readonly providerId: string;
  readonly disabledProviders: readonly string[];
  readonly runnerProviders?: readonly ProviderInfo[];
  readonly executionMatrix?: Snapshot["executionMatrix"];
  readonly providerDescriptors?: readonly AfProviderDescriptorCapability[];
}): AfStartProviderBlock | null {
  const normalized = normalizeAfStartProvider(providerId, providerDescriptors);
  const candidates = collectAuthoritativeProviders({
    providerDescriptors,
    runnerProviders,
    executionMatrix,
  });

  if (!normalized) {
    const allDisabled =
      candidates.length > 0 &&
      candidates.every((id) =>
        isProviderSettingsDisabled(id, disabledProviders, providerDescriptors),
      );
    if (allDisabled) {
      return {
        code: "all_providers_disabled",
        provider: "",
        title: "모든 프로바이더가 비활성화되어 있습니다",
        reason:
          "설정에서 모든 프로바이더가 비활성화되어 있어 코딩 작업을 시작할 수 없습니다. 사용할 프로바이더를 활성화해 주세요.",
      };
    }
    return {
      code: "no_eligible_af_coding_provider",
      provider: "",
      title: "실행 가능한 코딩 프로바이더가 없습니다",
      reason:
        "서버가 제공한 프로바이더 목록과 실행 정책 기준으로 코딩 작업판에서 시작할 수 있는 프로바이더가 없습니다. 후보를 임의로 합성하거나 다른 프로바이더로 자동 대체하지 않습니다.",
    };
  }

  const displayLabel = formatAfProviderDisplayName(
    normalized,
    providerDescriptors,
    runnerProviders,
  );
  const delegation = resolveAfCodingDelegationSupport(
    normalized,
    providerDescriptors,
    runnerProviders,
  );
  if (!candidates.includes(normalized)) {
    return {
      code: "unknown_provider",
      provider: normalized,
      title: "서버 목록에 없는 프로바이더입니다",
      reason: `서버가 제공한 프로바이더 목록에 '${displayLabel}'가 없어 시작할 수 없습니다. 후보를 임의로 합성하거나 다른 프로바이더로 자동 대체하지 않습니다.`,
    };
  }

  if (!delegation.supported) {
    return {
      code: "unsupported_af_coding_provider",
      provider: normalized,
      title: "이 프로바이더로는 코딩 작업을 시작할 수 없습니다",
      reason: delegation.explicit
        ? `서버가 프로바이더 '${displayLabel}'의 코딩 작업판 위임을 비활성화해 시작할 수 없습니다. 다른 프로바이더로 자동 대체하지 않습니다.`
        : `프로바이더 '${displayLabel}'는 \`af start --provider\` 코딩 위임을 지원하지 않아 시작할 수 없습니다. 다른 프로바이더로 자동 대체하지 않습니다.`,
    };
  }

  const matrixDecision = matrixWorkflowDecision(executionMatrix, normalized);
  if (matrixDecision && !matrixDecision.allowed) {
    const code = matrixDecision.code ?? "policy_denied";
    return {
      code,
      provider: normalized,
      title:
        code === "provider_disabled"
          ? "비활성화된 프로바이더입니다"
          : "현재 실행 정책에서는 시작할 수 없습니다",
      reason:
        matrixDecision.reason ??
        `실행 정책에 의해 프로바이더 '${displayLabel}'로 시작할 수 없습니다. 다른 프로바이더로 자동 대체하지 않습니다.`,
    };
  }

  if (isProviderSettingsDisabled(normalized, disabledProviders, providerDescriptors)) {
    return {
      code: "provider_disabled",
      provider: normalized,
      title: "비활성화된 프로바이더입니다",
      reason: `프로바이더 '${displayLabel}'가 설정에서 비활성화되어 있어 시작할 수 없습니다. 다른 프로바이더로 자동 대체하지 않습니다.`,
    };
  }

  return null;
}

export function resolveInheritedAfProvider({
  cardProvider,
  presets = [],
  projectDefaultProvider,
  agentDefaultProvider,
  runnerProviders,
  disabledProviders,
  executionMatrix,
  providerDescriptors,
}: {
  readonly cardProvider?: string | null;
  readonly presets?: readonly AfPresetSummary[];
  readonly projectDefaultProvider?: string | null;
  readonly agentDefaultProvider?: string | null;
  readonly runnerProviders: readonly ProviderInfo[];
  readonly disabledProviders: readonly string[];
  readonly executionMatrix?: Snapshot["executionMatrix"];
  readonly providerDescriptors?: readonly AfProviderDescriptorCapability[];
}): string {
  const fromCard = normalizeAfStartProvider(cardProvider, providerDescriptors);
  if (fromCard) {
    const trimmedCard = cardProvider?.trim() ?? fromCard;
    if (
      !findDescriptor(providerDescriptors, fromCard) &&
      presets.some((preset) => preset.name === trimmedCard)
    ) {
      return trimmedCard;
    }
    return fromCard;
  }

  const fromProject = normalizeAfStartProvider(projectDefaultProvider, providerDescriptors);
  if (fromProject) {
    return fromProject;
  }

  const fromAgent = normalizeAfStartProvider(agentDefaultProvider, providerDescriptors);
  if (fromAgent) {
    return fromAgent;
  }

  const candidates = collectAuthoritativeProviders({
    providerDescriptors,
    runnerProviders,
    executionMatrix,
  });
  for (const candidate of candidates) {
    const block = evaluateAfStartProviderBlock({
      providerId: candidate,
      disabledProviders,
      runnerProviders,
      executionMatrix,
      providerDescriptors,
    });
    if (!block) return candidate;
  }

  const enabledCandidates = candidates.filter(
    (id) => !isProviderSettingsDisabled(id, disabledProviders, providerDescriptors),
  );
  if (enabledCandidates.length === 1) {
    return enabledCandidates[0] ?? "";
  }

  return "";
}

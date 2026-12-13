import type { AfPresetSummary, ProviderInfo, Snapshot } from "@codeden/contracts";

export type AfCodingProviderId = "claude" | "codex";

export interface AfProviderDescriptorCapability {
  readonly id: string;
  readonly enabled?: boolean;
  readonly capabilities?: {
    readonly af_coding_delegation?: boolean;
    readonly afCodingDelegation?: boolean;
  };
}

export interface AfStartProviderBlock {
  readonly code: string;
  readonly provider: string;
  readonly title: string;
  readonly reason: string;
}

function normAfProjectPath(path?: string | null): string {
  return (path || "").replace(/\\/g, "/").replace(/\/+$/, "");
}

export function isAfCodingProviderId(value: string): value is AfCodingProviderId {
  return value === "claude" || value === "codex";
}

export function normalizeAfStartProvider(raw: string | null | undefined): string {
  const trimmed = raw?.trim() ?? "";
  if (!trimmed) return "";
  const lower = trimmed.toLowerCase();
  if (lower === "auto") return "";
  if (lower === "claude" || lower === "claude-code") return "claude";
  if (lower === "codex") return "codex";
  if (lower === "agy" || lower === "antigravity") return "agy";
  return trimmed;
}

export function resolveAfStartProviderId(
  selected: string,
  presets: readonly AfPresetSummary[],
): string {
  const normalized = normalizeAfStartProvider(selected);
  if (normalized === "claude" || normalized === "codex" || normalized === "agy") {
    return normalized;
  }
  const matchedPreset = presets.find((p) => p.name === selected);
  if (matchedPreset) {
    return normalizeAfStartProvider(matchedPreset.provider);
  }
  return normalized;
}

export function readSnapshotProviderDescriptors(
  snapshot: Snapshot | undefined,
): readonly AfProviderDescriptorCapability[] | undefined {
  if (!snapshot || typeof snapshot !== "object") return undefined;
  const raw = (snapshot as Record<string, unknown>).providers;
  if (!Array.isArray(raw)) return undefined;
  const out: AfProviderDescriptorCapability[] = [];
  for (const item of raw) {
    if (!item || typeof item !== "object") continue;
    const rec = item as Record<string, unknown>;
    if (typeof rec.id !== "string" || rec.id.trim().length === 0) continue;
    const caps =
      rec.capabilities && typeof rec.capabilities === "object"
        ? (rec.capabilities as Record<string, unknown>)
        : undefined;
    out.push({
      id: rec.id,
      enabled: typeof rec.enabled === "boolean" ? rec.enabled : undefined,
      capabilities: caps
        ? {
            af_coding_delegation:
              typeof caps.af_coding_delegation === "boolean"
                ? caps.af_coding_delegation
                : undefined,
            afCodingDelegation:
              typeof caps.afCodingDelegation === "boolean" ? caps.afCodingDelegation : undefined,
          }
        : undefined,
    });
  }
  return out.length > 0 ? out : undefined;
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

function matrixWorkflowDecision(
  executionMatrix: Snapshot["executionMatrix"] | undefined,
  providerId: string,
) {
  if (providerId === "claude" || providerId === "codex" || providerId === "agy") {
    return executionMatrix?.[providerId]?.workflow;
  }
  return undefined;
}

export function evaluateAfStartProviderBlock({
  providerId,
  disabledProviders,
  executionMatrix,
  providerDescriptors,
}: {
  readonly providerId: string;
  readonly disabledProviders: readonly string[];
  readonly executionMatrix?: Snapshot["executionMatrix"];
  readonly providerDescriptors?: readonly AfProviderDescriptorCapability[];
}): AfStartProviderBlock | null {
  const normalized = normalizeAfStartProvider(providerId);
  if (!normalized) {
    return {
      code: "no_eligible_af_coding_provider",
      provider: "",
      title: "실행 가능한 코딩 프로바이더가 없습니다",
      reason:
        "서버 실행 정책과 비활성화 설정 기준으로 코딩 작업판에서 시작할 수 있는 프로바이더가 없습니다. 다른 프로바이더로 자동 대체하지 않습니다.",
    };
  }

  const descriptor = providerDescriptors?.find(
    (entry) => normalizeAfStartProvider(entry.id) === normalized,
  );
  const serverDelegationSupport =
    descriptor?.capabilities?.af_coding_delegation ?? descriptor?.capabilities?.afCodingDelegation;
  const supportsDelegation =
    serverDelegationSupport !== undefined
      ? serverDelegationSupport
      : isAfCodingProviderId(normalized);

  if (!supportsDelegation) {
    if (normalized === "agy") {
      return {
        code: "unsupported_af_coding_provider",
        provider: "agy",
        title: "Antigravity (agy)는 코딩 작업판 시작을 지원하지 않습니다",
        reason:
          "Antigravity (agy)는 `af start --provider` 코딩 위임을 지원하지 않아 시작할 수 없습니다. 다른 프로바이더로 자동 대체하지 않습니다. Claude 또는 Codex를 활성화해 직접 선택해 주세요.",
      };
    }
    return {
      code: "unsupported_af_coding_provider",
      provider: normalized,
      title: "이 프로바이더로는 코딩 작업을 시작할 수 없습니다",
      reason: `프로바이더 '${normalized}'는 \`af start --provider\` 코딩 위임을 지원하지 않아 시작할 수 없습니다. 다른 프로바이더로 자동 대체하지 않습니다.`,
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
        `실행 정책에 의해 프로바이더 '${normalized}'로 시작할 수 없습니다. 다른 프로바이더로 자동 대체하지 않습니다.`,
    };
  }

  if (disabledProviders.includes(normalized) || descriptor?.enabled === false) {
    return {
      code: "provider_disabled",
      provider: normalized,
      title: "비활성화된 프로바이더입니다",
      reason: `프로바이더 '${normalized}'가 설정에서 비활성화되어 있어 시작할 수 없습니다. 다른 프로바이더로 자동 대체하지 않습니다.`,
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
  const fromCard = normalizeAfStartProvider(cardProvider);
  if (fromCard) {
    if (fromCard === "claude" || fromCard === "codex" || fromCard === "agy") {
      return fromCard;
    }
    const trimmedCard = cardProvider?.trim() ?? fromCard;
    if (presets.some((preset) => preset.name === trimmedCard)) {
      return trimmedCard;
    }
    return fromCard;
  }

  const fromProject = normalizeAfStartProvider(projectDefaultProvider);
  if (fromProject) {
    return fromProject;
  }

  const fromAgent = normalizeAfStartProvider(agentDefaultProvider);
  if (fromAgent) {
    return fromAgent;
  }

  const runnerOnlyAgy =
    runnerProviders.length > 0 &&
    runnerProviders.every((p) => normalizeAfStartProvider(p.id) === "agy");
  if (runnerOnlyAgy) return "agy";

  const codingCandidates: readonly string[] = providerDescriptors
    ? providerDescriptors
        .filter((d) => {
          const cap = d.capabilities?.af_coding_delegation ?? d.capabilities?.afCodingDelegation;
          return cap === true;
        })
        .map((d) => normalizeAfStartProvider(d.id))
        .filter((id) => id.length > 0)
    : ["claude", "codex"];

  for (const candidate of codingCandidates) {
    const block = evaluateAfStartProviderBlock({
      providerId: candidate,
      disabledProviders,
      executionMatrix,
      providerDescriptors,
    });
    if (!block) return candidate;
  }

  const agyDescriptor = providerDescriptors?.find(
    (entry) => normalizeAfStartProvider(entry.id) === "agy",
  );
  const agyEnabled = !disabledProviders.includes("agy") && agyDescriptor?.enabled !== false;
  if (agyEnabled) {
    return "agy";
  }

  return "";
}

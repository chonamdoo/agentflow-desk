import {
  type AfCard,
  type AfPresetSummary,
  type AfStartRefusalDiagnostic,
  type AfWorkflowModelDefault,
  normalizeWorkflowDefaultKey,
  type ProviderInfo,
  type ReasoningEffort,
} from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import {
  AlertTriangle,
  ArrowUpCircle,
  FolderGit2,
  GitBranch,
  ShieldAlert,
  ShieldBan,
} from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { toast } from "sonner";
import { resolveProviderDiscoverySummary } from "@/components/composer/model-picker/discovery-status";
import { useHostControlLocks } from "@/components/shell/host-mode-banner";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useOptionalSnapshotData, useSnapshot, useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { useLocaleStore } from "@/stores/locale";
import type { ExecuteAf } from "./af-card-actions";
import { useAfKitUpgrade } from "./af-composition-helpers";
import {
  type AfProviderDescriptorCapability,
  type AfStartProviderBlock,
  collectAuthoritativeProviders,
  evaluateAfStartProviderBlock,
  findDescriptor,
  formatAfProviderDisplayName,
  isAfStartModelHidden,
  lookupProjectDefaultProvider,
  normalizeAfStartProvider,
  readSnapshotProviderDescriptors,
  resolveAfStartProviderId,
  resolveInheritedAfProvider,
} from "./af-provider-policy";
import { formatAfReviewPreflightText } from "./af-review-panel";
import { BEST_EFFORT_NOTICE } from "./af-scope-badge";
import {
  formatDispositionLabel,
  formatStageKindLabel,
  formatStartRefusal,
} from "./af-workflow-codec";

export interface AfStartRefusalState {
  readonly message: string;
  readonly status?: number;
  readonly code?: string;
  readonly exitCode?: number;
  readonly stdout?: string;
  readonly stderr?: string;
  readonly diagnostic?: AfStartRefusalDiagnostic;
}

interface AfModelOption {
  readonly id: string;
  readonly label: string;
  readonly resolvedId?: string;
  readonly defaultEffort?: ReasoningEffort;
  readonly efforts: readonly ReasoningEffort[];
}

export const EFFORT_LABELS: Readonly<Record<string, string>> = {
  minimal: "최소",
  low: "낮음",
  medium: "보통",
  high: "높음",
  xhigh: "매우 높음",
  max: "최대",
};

function startModelHiddenReason(providerId: string): string {
  return `${providerId} 관리 모드 비용 미관측`;
}

const EMPTY_WORKFLOW_DEFAULTS: Readonly<Record<string, AfWorkflowModelDefault>> = {};

const EMPTY_DISABLED_PROVIDERS: readonly string[] = [];

const EMPTY_PRESETS: readonly AfPresetSummary[] = [];

const EMPTY_ACTIVE_CARDS: readonly AfCard[] = [];

const EMPTY_RUNNER_PROVIDERS: readonly ProviderInfo[] = [];

export {
  type AfStartProviderBlock,
  collectAuthoritativeProviders,
  evaluateAfStartProviderBlock,
  normalizeAfStartProvider,
  resolveAfStartProviderId,
  resolveInheritedAfProvider as resolveInitialAfStartProvider,
};

function providerOptionLabel(label: string, block: AfStartProviderBlock | null): string {
  if (!block) return label;
  if (block.code === "unknown_provider") return `${label} (서버 목록에 없음)`;
  if (block.code === "provider_disabled") return `${label} (비활성화됨)`;
  if (block.code === "unsupported_af_coding_provider") return `${label} (코딩 작업판 미지원)`;
  return `${label} (실행 불가)`;
}

function resolveStartWorkflowModel(
  model: string | null | undefined,
  providerId: string,
  unverifiedStartModelsAvailable: boolean,
  runnerProviders: readonly ProviderInfo[],
  providerDescriptors?: readonly AfProviderDescriptorCapability[],
): string {
  if (!providerId) return "";
  if (isAfStartModelHidden(providerId, unverifiedStartModelsAvailable, providerDescriptors)) {
    return "";
  }
  const id = normalizeAfModelId(model);
  if (!id) return "";
  return (
    resolveAfProviderModels(runnerProviders, providerId, providerDescriptors).find(
      (m) => m.id === id || m.resolvedId === id,
    )?.id ?? ""
  );
}

function workflowDefaultProvider(
  saved: AfWorkflowModelDefault | undefined,
  initialProvider: string,
  presets: readonly AfPresetSummary[] = [],
  providerDescriptors?: readonly AfProviderDescriptorCapability[],
): string {
  if (saved?.provider) return normalizeAfStartProvider(saved.provider, providerDescriptors);
  return resolveAfStartProviderId(initialProvider, presets, providerDescriptors) || initialProvider;
}

function resolveWorkflowDefaultSelection(
  saved: AfWorkflowModelDefault | undefined,
  initialProvider: string,
  presets: readonly AfPresetSummary[],
  runnerProviders: readonly ProviderInfo[],
  unverifiedStartModelsAvailable: boolean,
  providerDescriptors?: readonly AfProviderDescriptorCapability[],
): { provider: string; model: string; effort: string; source: "none" | "workflow" } {
  const providerId = workflowDefaultProvider(saved, initialProvider, presets, providerDescriptors);
  const model = resolveStartWorkflowModel(
    saved?.model,
    providerId,
    unverifiedStartModelsAvailable,
    runnerProviders,
    providerDescriptors,
  );
  if (!saved || (!saved.provider && !model)) {
    return { provider: initialProvider, model: "", effort: "", source: "none" };
  }
  const models = providerId
    ? resolveAfProviderModels(runnerProviders, providerId, providerDescriptors)
    : [];
  const effort = model ? clampAfEffortForModel(models, model, saved.effort) : "";
  return {
    provider: saved.provider
      ? normalizeAfStartProvider(saved.provider, providerDescriptors)
      : initialProvider,
    model,
    effort,
    source: "workflow",
  };
}

export type AfModelListState =
  | { readonly kind: "ready" }
  | { readonly kind: "loading" }
  | { readonly kind: "unavailable"; readonly detail: string | null };

export function resolveAfModelListState(
  runnerProviders: readonly ProviderInfo[],
  providerId: string,
  providerDescriptors?: readonly AfProviderDescriptorCapability[],
): AfModelListState {
  const normalized = normalizeAfStartProvider(providerId, providerDescriptors);
  const provider = runnerProviders.find(
    (p) => normalizeAfStartProvider(p.id, providerDescriptors) === normalized,
  );
  const status = provider?.capabilities.discoveryStatus;
  const lang = useLocaleStore.getState().language === "ko" ? "ko" : "en";
  const discovery = resolveProviderDiscoverySummary(provider?.capabilities, lang);
  const detail =
    discovery.kind === "auth_required" ||
    discovery.kind === "all_omitted" ||
    discovery.kind === "unavailable"
      ? `${discovery.title}${discovery.detail ? ` · ${discovery.detail}` : ""}`
      : provider?.capabilities.discoveryError?.trim() || null;
  if (status === "failed") return { kind: "unavailable", detail };
  if (status === "pending") return { kind: "loading" };
  if (resolveAfProviderModels(runnerProviders, providerId, providerDescriptors).length > 0) {
    return { kind: "ready" };
  }
  return { kind: "unavailable", detail: null };
}

export function normalizeAfModelId(model: string | null | undefined): string {
  const trimmed = model?.trim() ?? "";
  if (!trimmed || trimmed.toLowerCase() === "default") return "";
  return trimmed;
}

export function resolveAfProviderModels(
  runnerProviders: readonly ProviderInfo[],
  providerId: string,
  providerDescriptors?: readonly AfProviderDescriptorCapability[],
): readonly AfModelOption[] {
  const normalized = normalizeAfStartProvider(providerId, providerDescriptors);
  const fromRunner = (
    runnerProviders.find((p) => normalizeAfStartProvider(p.id, providerDescriptors) === normalized)
      ?.models ?? []
  ).filter((m) => m.id.trim().toLowerCase() !== "default");
  if (fromRunner.length > 0) {
    return fromRunner.map((m) => ({
      id: m.id,
      label: m.label,
      resolvedId: m.resolvedId,
      defaultEffort: m.defaultEffort,
      efforts: m.efforts,
    }));
  }
  const descriptor = findDescriptor(providerDescriptors, normalized);
  const descriptorEfforts = descriptor?.efforts ?? [];
  const fromDescriptor = (descriptor?.models ?? []).filter(
    (m) => m.id.trim().toLowerCase() !== "default",
  );
  if (fromDescriptor.length > 0) {
    return fromDescriptor.map((m) => ({
      id: m.id,
      label: m.label ?? m.id,
      resolvedId: m.resolvedId,
      defaultEffort: m.defaultEffort,
      efforts: m.efforts ?? descriptorEfforts,
    }));
  }
  if (descriptor?.defaultModel && descriptor.defaultModel.trim().toLowerCase() !== "default") {
    return [
      {
        id: descriptor.defaultModel,
        label: descriptor.defaultModel,
        efforts: descriptorEfforts,
      },
    ];
  }
  return [];
}

export function clampAfEffortForModel(
  models: readonly AfModelOption[],
  modelId: string,
  requestedEffort: string | null | undefined,
): string {
  if (!modelId || !requestedEffort) return "";
  const matched = models.find((m) => m.id === modelId || m.resolvedId === modelId);
  if (!matched) return requestedEffort;
  if (matched.efforts.length === 0) return "";
  if (matched.efforts.includes(requestedEffort as ReasoningEffort)) {
    return requestedEffort;
  }
  if (matched.defaultEffort && matched.efforts.includes(matched.defaultEffort)) {
    return matched.defaultEffort;
  }
  if (matched.efforts.includes("medium")) {
    return "medium";
  }
  return matched.efforts[0] ?? "";
}

export function lookupWorkflowDefault(
  workflowDefaults: Readonly<Record<string, AfWorkflowModelDefault>>,
  selectorOrId: string,
): AfWorkflowModelDefault | undefined {
  const key = normalizeWorkflowDefaultKey(selectorOrId);
  if (!key) return undefined;
  if (Object.hasOwn(workflowDefaults, key)) return workflowDefaults[key];
  for (const [entryKey, entryValue] of Object.entries(workflowDefaults)) {
    if (normalizeWorkflowDefaultKey(entryKey) === key) return entryValue;
  }
  return undefined;
}

export function formatWorkflowDefaultBadge(
  entry: AfWorkflowModelDefault | undefined,
  providerDescriptors?: readonly AfProviderDescriptorCapability[],
  runnerProviders?: readonly ProviderInfo[],
): string | null {
  if (!entry) return null;
  const rawModel = normalizeAfModelId(entry.model);
  if (!entry.provider && !rawModel) return null;
  const providerLabel = entry.provider
    ? formatAfProviderDisplayName(entry.provider, providerDescriptors, runnerProviders)
    : null;
  const modelLabel = rawModel
    ? rawModel === "opus"
      ? "Opus"
      : rawModel === "sonnet"
        ? "Sonnet"
        : rawModel === "haiku"
          ? "Haiku"
          : rawModel
    : null;
  if (providerLabel && modelLabel) return `${providerLabel} · ${modelLabel}`;
  return providerLabel ?? modelLabel;
}

export function AfStartDialog({
  projectId,
  card: startTargetCard,
  presets = EMPTY_PRESETS,
  activeCards = EMPTY_ACTIVE_CARDS,
  refusal = null,
  refusalMessage = null,
  busy,
  startLocked = false,
  bestEffortNotice = false,
  onOpenChange,
  onEditWorkflow,
  executeAf,
}: {
  projectId: string;
  card: AfCard | null;
  presets?: readonly AfPresetSummary[];
  activeCards?: readonly AfCard[];
  refusal?: AfStartRefusalState | null;
  refusalMessage?: string | null;
  busy: boolean;
  startLocked?: boolean;
  bestEffortNotice?: boolean;
  onOpenChange: (open: boolean) => void;
  onEditWorkflow?: (compositionId: string) => void;
  executeAf: ExecuteAf;
}) {
  const client = useClient();
  const hostLocks = useHostControlLocks();
  const effectiveStartLocked = startLocked || hostLocks.startLocked;
  const snapshotQuery = useSnapshot();
  const snapshotPending = snapshotQuery.isPending || !snapshotQuery.data;
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const stageModelsAvailable = isCapabilityAvailable(capabilities, "af.stage_models");
  const parallelReviewAvailable = isCapabilityAvailable(capabilities, "af.parallel_review");
  const effortMaxAvailable = isCapabilityAvailable(capabilities, "af.effort_max");
  const unverifiedStartModelsAvailable = isCapabilityAvailable(
    capabilities,
    "af.unverified_start_models",
  );
  const runnerProviders = useSnapshotData((s) => s.runner.providers, EMPTY_RUNNER_PROVIDERS);
  const disabledProviders = useSnapshotData(
    (s) => s.settings.providers.disabled,
    EMPTY_DISABLED_PROVIDERS,
  );
  const agentDefaultProvider = useSnapshotData((s) => s.settings.providers.agent.provider, "auto");
  const executionMatrix = useOptionalSnapshotData((s) => s.executionMatrix, undefined);
  const providerDescriptors = useOptionalSnapshotData(
    (s) => readSnapshotProviderDescriptors(s),
    undefined,
  );
  const workflowDefaults = useSnapshotData(
    (s) => s.settings?.af?.workflowDefaults ?? EMPTY_WORKFLOW_DEFAULTS,
    EMPTY_WORKFLOW_DEFAULTS,
  );
  const projectDefaultProvider = useSnapshotData(
    (s) => lookupProjectDefaultProvider(s, projectId),
    undefined,
  );

  const compositionsQuery = useQuery({
    queryKey: ["af-compositions", projectId],
    queryFn: () => client.listAfCompositions(projectId),
    enabled: projectId.length > 0,
    refetchOnMount: "always",
    retry: false,
  });
  const supportsReviewConfig = Boolean(
    compositionsQuery.data?.kit?.capabilities?.includes("afdesk/6"),
  );
  const reviewPreflightQuery = useQuery({
    queryKey: ["af-review-status-preflight", projectId],
    queryFn: () => client.getAfReviewStatus(projectId, { refresh: true }),
    enabled: parallelReviewAvailable && projectId.length > 0 && supportsReviewConfig,
    retry: false,
  });
  const reviewPreflightBanner = parallelReviewAvailable
    ? formatAfReviewPreflightText(reviewPreflightQuery.data)
    : null;

  const list = compositionsQuery.data;
  const canUpgradeKit = list?.kit.differsFromMachine === true && !list.hasLiveRuns;
  const builtins = list ? list.builtins : [];
  const supportsCustomReportWorkflows = list?.kit.supportsCustomReportWorkflows === true;
  const hasUnsupportedCustomReports = Boolean(
    list &&
      list.kit.supportsCustomWorkflows &&
      !supportsCustomReportWorkflows &&
      list.customs.some((item) => item.disposition === "report"),
  );
  const customs = useMemo(
    () =>
      list?.kit.supportsCustomWorkflows
        ? list.customs.filter(
            (item) => item.disposition !== "report" || supportsCustomReportWorkflows,
          )
        : [],
    [list, supportsCustomReportWorkflows],
  );
  const allCompositions = useMemo(() => [...builtins, ...customs], [builtins, customs]);
  const compositionsPaused = compositionsQuery.fetchStatus === "paused";
  const compositionsRefreshing =
    compositionsQuery.isPending ||
    compositionsQuery.isFetching ||
    !compositionsQuery.isFetchedAfterMount;
  const compositionsUnavailable =
    compositionsPaused ||
    compositionsRefreshing ||
    compositionsQuery.isError ||
    !list ||
    allCompositions.length === 0;

  const [startTitle, setStartTitle] = useState(
    startTargetCard?.title || startTargetCard?.key || "",
  );
  const [startTask, setStartTask] = useState(startTargetCard?.title || startTargetCard?.key || "");
  const initialProvider = useMemo(
    () =>
      resolveInheritedAfProvider({
        cardProvider: startTargetCard?.provider,
        presets,
        projectDefaultProvider,
        agentDefaultProvider,
        runnerProviders,
        disabledProviders,
        executionMatrix,
        providerDescriptors,
      }),
    [
      startTargetCard?.provider,
      presets,
      projectDefaultProvider,
      agentDefaultProvider,
      runnerProviders,
      disabledProviders,
      executionMatrix,
      providerDescriptors,
    ],
  );

  const [selectedComposition, setSelectedComposition] = useState<string>("core-stage1");
  const initialDefault = useMemo(() => {
    if (!stageModelsAvailable) {
      return {
        provider: initialProvider,
        model: "",
        effort: "",
        source: "none" as const,
      };
    }
    return resolveWorkflowDefaultSelection(
      lookupWorkflowDefault(workflowDefaults, "core-stage1"),
      initialProvider,
      presets,
      runnerProviders,
      unverifiedStartModelsAvailable,
      providerDescriptors,
    );
  }, [
    stageModelsAvailable,
    unverifiedStartModelsAvailable,
    workflowDefaults,
    presets,
    runnerProviders,
    providerDescriptors,
    initialProvider,
  ]);

  const [startProvider, setStartProvider] = useState<string>(initialDefault.provider);
  const [selectedModel, setSelectedModel] = useState<string>(initialDefault.model);
  const [selectedEffort, setSelectedEffort] = useState<string>(initialDefault.effort);
  const [modelSource, setModelSource] = useState<"none" | "workflow" | "manual">(
    initialDefault.source,
  );

  const applyWorkflowDefaultForSelector = (selector: string) => {
    const next = stageModelsAvailable
      ? resolveWorkflowDefaultSelection(
          lookupWorkflowDefault(workflowDefaults, selector),
          initialProvider,
          presets,
          runnerProviders,
          unverifiedStartModelsAvailable,
          providerDescriptors,
        )
      : { provider: initialProvider, model: "", effort: "", source: "none" as const };
    setStartProvider(next.provider);
    setSelectedModel(next.model);
    setSelectedEffort(next.effort);
    setModelSource(next.source);
  };

  const activeCompositionItem = useMemo(() => {
    const chosen = allCompositions.find(
      (item) => item.selector === selectedComposition || item.id === selectedComposition,
    );
    if (chosen && chosen.selectable !== false) return chosen;
    return allCompositions.find((item) => item.pinned && item.selectable !== false) ?? chosen;
  }, [allCompositions, selectedComposition]);

  const effectiveCompositionSelector = activeCompositionItem?.selector ?? selectedComposition;

  useEffect(() => {
    if (modelSource === "manual") return;
    const next = stageModelsAvailable
      ? resolveWorkflowDefaultSelection(
          lookupWorkflowDefault(workflowDefaults, effectiveCompositionSelector),
          initialProvider,
          presets,
          runnerProviders,
          unverifiedStartModelsAvailable,
          providerDescriptors,
        )
      : { provider: initialProvider, model: "", effort: "", source: "none" as const };
    setStartProvider(next.provider);
    setSelectedModel(next.model);
    setSelectedEffort(next.effort);
    setModelSource(next.source);
  }, [
    stageModelsAvailable,
    unverifiedStartModelsAvailable,
    modelSource,
    workflowDefaults,
    effectiveCompositionSelector,
    presets,
    runnerProviders,
    providerDescriptors,
    initialProvider,
  ]);

  const pin = list?.pinnedComposition;
  const pinBlocked = activeCompositionItem?.selectable === false;
  const resolvedProviderId = useMemo(
    () => resolveAfStartProviderId(startProvider, presets, providerDescriptors),
    [startProvider, presets, providerDescriptors],
  );

  const providerBlock = useMemo(
    () =>
      evaluateAfStartProviderBlock({
        providerId: resolvedProviderId,
        disabledProviders,
        runnerProviders,
        executionMatrix,
        providerDescriptors,
      }),
    [resolvedProviderId, disabledProviders, runnerProviders, executionMatrix, providerDescriptors],
  );

  const providerSelectOptions = useMemo(
    () =>
      collectAuthoritativeProviders({
        providerDescriptors,
        runnerProviders,
        executionMatrix,
      }).map((id) => ({
        id,
        label: providerOptionLabel(
          formatAfProviderDisplayName(id, providerDescriptors, runnerProviders),
          evaluateAfStartProviderBlock({
            providerId: id,
            disabledProviders,
            runnerProviders,
            executionMatrix,
            providerDescriptors,
          }),
        ),
      })),
    [disabledProviders, runnerProviders, executionMatrix, providerDescriptors],
  );

  const supportsModelSelection =
    resolvedProviderId.length > 0 &&
    providerBlock?.code !== "unsupported_af_coding_provider" &&
    providerBlock?.code !== "unknown_provider";
  const startModelHidden = isAfStartModelHidden(
    resolvedProviderId,
    unverifiedStartModelsAvailable,
    providerDescriptors,
  );

  const modelOptions = useMemo(
    () =>
      supportsModelSelection
        ? resolveAfProviderModels(runnerProviders, resolvedProviderId, providerDescriptors)
        : [],
    [supportsModelSelection, runnerProviders, resolvedProviderId, providerDescriptors],
  );

  const modelListState = useMemo(
    () =>
      supportsModelSelection
        ? resolveAfModelListState(runnerProviders, resolvedProviderId, providerDescriptors)
        : ({ kind: "unavailable", detail: null } as const),
    [supportsModelSelection, runnerProviders, resolvedProviderId, providerDescriptors],
  );

  const listedModel =
    !supportsModelSelection || startModelHidden
      ? undefined
      : modelOptions.find((m) => m.id === selectedModel);
  const effectiveSelectedModel = listedModel?.id ?? "";
  const effortOptions = (listedModel?.efforts ?? []).filter(
    (level) => effortMaxAvailable || level !== "max",
  );
  const effectiveSelectedEffort = effortOptions.find((level) => level === selectedEffort) ?? "";

  const upgradeKitMutation = useAfKitUpgrade(projectId);

  const normalizedTitle = startTitle.trim().toLowerCase();
  const duplicateCard = activeCards.find(
    (item) =>
      (startTargetCard && item.key === startTargetCard.key) ||
      (normalizedTitle.length > 0 && (item.title ?? "").trim().toLowerCase() === normalizedTitle),
  );
  const workKeyLabel = startTargetCard?.origin ?? startTargetCard?.key ?? "신규 작업 키 자동 생성";

  const hasRefusal = Boolean(refusal || refusalMessage);
  const formattedRefusal = useMemo(
    () =>
      hasRefusal
        ? formatStartRefusal(
            refusal?.diagnostic,
            refusal?.message ?? refusalMessage,
            refusal?.code,
            refusal?.stdout,
          )
        : null,
    [hasRefusal, refusal, refusalMessage],
  );

  const onStartSubmit = async () => {
    if (
      busy ||
      effectiveStartLocked ||
      snapshotPending ||
      compositionsUnavailable ||
      !activeCompositionItem ||
      pinBlocked ||
      providerBlock
    ) {
      return;
    }
    if (!startTitle.trim()) {
      toast.error("제목을 입력해주세요.");
      return;
    }
    if (!startTask.trim()) {
      toast.error("작업 내용을 입력해주세요.");
      return;
    }
    const cardKey = startTargetCard?.origin?.startsWith("card:")
      ? startTargetCard.origin.slice("card:".length)
      : undefined;

    const payload: Record<string, unknown> = {
      project: projectId,
      card: cardKey,
      title: startTitle.trim(),
      task: startTask.trim(),
      provider: startModelHidden ? resolvedProviderId : startProvider,
      composition: activeCompositionItem.selector,
    };

    const normalizedModel = normalizeAfModelId(effectiveSelectedModel);
    if (normalizedModel) {
      payload.provider = resolvedProviderId;
      payload.model = normalizedModel;
      payload.managed = true;
      if (effectiveSelectedEffort) {
        payload.effort = `worker=${effectiveSelectedEffort}`;
      }
    }

    const started = await executeAf("start", payload, "작업을 시작했습니다.");
    if (started) onOpenChange(false);
  };

  const previewNodes =
    activeCompositionItem?.nodesSummary ??
    activeCompositionItem?.nodes?.map((n) => ({
      name: n.name,
      kind: n.kind,
      collector: n.collector,
    })) ??
    [];

  return (
    <Dialog open onOpenChange={onOpenChange}>
      <DialogContent
        data-testid="af-start-dialog"
        className="bg-popover shadow-[var(--lift-3)] sm:max-w-140"
      >
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            {startTargetCard && (
              <span className="chip t-3xs py-0.5 font-mono">{startTargetCard.key}</span>
            )}
            <span>{startTargetCard ? "작업 시작" : "새 Nara 작업 시작"}</span>
          </DialogTitle>
          <DialogDescription className="text-[var(--fg3)]">
            실행 위치·작업 흐름·모델·권한을 확인한 뒤 시작합니다. 보내는 순간 값이 고정됩니다.
          </DialogDescription>
        </DialogHeader>
        {duplicateCard && (
          <div
            role="status"
            data-testid="af-start-duplicate-notice"
            className="flex items-start gap-2 rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--needs)_42%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] px-3 py-2.5 text-xs text-[var(--fg2)]"
          >
            <AlertTriangle className="mt-0.5 size-4 shrink-0 text-[var(--needs)]" />
            <div>
              <p className="font-medium text-[var(--fg)]">같은 작업이 이미 진행 중입니다</p>
              <p className="mt-0.5 font-mono text-3xs text-[var(--fg3)]">
                {duplicateCard.title || duplicateCard.key} · {duplicateCard.card_state}
              </p>
            </div>
          </div>
        )}
        {formattedRefusal && (
          <div
            role="alert"
            data-testid="af-start-refusal-notice"
            className="space-y-2 rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--refusal)_38%,transparent)] bg-[color-mix(in_oklch,var(--refusal)_12%,var(--s1))] px-3 py-2.5 text-xs text-[var(--fg)]"
          >
            <div className="flex items-start gap-2 text-[var(--refusal)]">
              <ShieldBan className="mt-0.5 size-4 shrink-0" />
              <div className="min-w-0 flex-1 space-y-1">
                <div className="font-semibold">{formattedRefusal.title}</div>
                <div className="text-[var(--fg2)]">{formattedRefusal.summary}</div>
                {formattedRefusal.findings.length > 0 && (
                  <ul className="list-disc space-y-0.5 pl-4 text-[length:var(--t-2xs)] text-[var(--fg2)]">
                    {formattedRefusal.findings.map((finding) => (
                      <li key={finding.detail}>{finding.summary}</li>
                    ))}
                  </ul>
                )}
              </div>
            </div>
            {formattedRefusal.actionKind !== "none" && (
              <div className="flex flex-wrap gap-2 pl-6">
                {formattedRefusal.actionKind === "edit_workflow" && onEditWorkflow && (
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    data-testid="af-start-refusal-edit-workflow"
                    onClick={() => onEditWorkflow(activeCompositionItem?.id ?? selectedComposition)}
                  >
                    <GitBranch className="mr-1 size-3.5" />
                    작업 흐름 편집
                  </Button>
                )}
                {formattedRefusal.actionKind === "upgrade_kit" && canUpgradeKit && (
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    disabled={upgradeKitMutation.isPending}
                    data-testid="af-start-refusal-upgrade-kit"
                    onClick={() => upgradeKitMutation.mutate()}
                  >
                    <ArrowUpCircle className="mr-1 size-3.5" />
                    프로젝트 엔진 업데이트
                  </Button>
                )}
              </div>
            )}
            {(refusal?.diagnostic || refusal?.stderr || refusal?.exitCode !== undefined) && (
              <details
                data-diagnostics-drawer="true"
                data-testid="af-start-refusal-diagnostics"
                className="rounded-[var(--r-sm)] border border-[var(--line)] bg-[var(--s1)]/80 px-2.5 py-1.5 text-[length:var(--t-2xs)]"
              >
                <summary className="cursor-pointer select-none font-semibold text-[var(--fg3)] hover:text-[var(--fg)]">
                  문제 해결 정보
                </summary>
                <div className="mt-1.5 space-y-1 border-t border-[var(--line)] pt-1.5 font-mono text-[var(--fg2)]">
                  {refusal?.code && <div>code: {refusal.code}</div>}
                  {refusal?.exitCode !== undefined && <div>exitCode: {refusal.exitCode}</div>}
                  {refusal?.diagnostic?.message && (
                    <div className="break-all">diagnostic: {refusal.diagnostic.message}</div>
                  )}
                  {formattedRefusal.findings.map((finding) => (
                    <div key={`diag-${finding.detail}`} className="break-all">
                      {finding.detail}
                    </div>
                  ))}
                  {refusal?.stderr && <div className="break-all">stderr: {refusal.stderr}</div>}
                </div>
              </details>
            )}
          </div>
        )}
        {bestEffortNotice && (
          <div
            role="alert"
            data-testid="af-start-best-effort-notice"
            className="flex items-start gap-2 rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--needs)_40%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] px-3 py-2 text-xs text-[var(--needs)]"
          >
            <ShieldAlert className="mt-0.5 size-4 shrink-0" />
            <span>{BEST_EFFORT_NOTICE}</span>
          </div>
        )}
        <dl className="kv rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] px-3.5 py-2.5">
          <dt>작업 키</dt>
          <dd className="text-[var(--fg)]">{workKeyLabel}</dd>
          <dt>실행 위치</dt>
          <dd className="inline-flex items-center gap-1.5 text-[var(--fg2)]">
            <FolderGit2 className="size-3.5 text-[var(--fg4)]" />새 워크트리
          </dd>
          <dt>권한</dt>
          <dd className="text-[var(--fg2)]">프로젝트 기본값 · 검사 검증 적용</dd>
        </dl>
        <div className="space-y-3 py-1 text-sm">
          <div className="space-y-1">
            <label htmlFor="af-task-title" className="text-xs font-medium text-[var(--fg2)]">
              작업 제목
            </label>
            <Input
              id="af-task-title"
              data-testid="af-task-title-input"
              value={startTitle}
              onChange={(e) => setStartTitle(e.target.value)}
              placeholder="예: 카드 목록 화면 구현"
            />
          </div>
          <div className="space-y-1">
            <label htmlFor="af-task-desc" className="text-xs font-medium text-[var(--fg2)]">
              작업 내용 (Task)
            </label>
            <Input
              id="af-task-desc"
              data-testid="af-task-desc-input"
              value={startTask}
              onChange={(e) => setStartTask(e.target.value)}
              placeholder="실행할 작업을 상세히 입력하세요"
            />
          </div>
          <div className="space-y-1.5">
            <div className="flex items-center justify-between gap-2">
              <label
                htmlFor="af-task-composition"
                className="text-xs font-medium text-[var(--fg2)]"
              >
                작업 흐름
              </label>
              {onEditWorkflow && (
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  data-testid="af-start-edit-workflow"
                  className="h-6 px-2 text-2xs"
                  onClick={() => onEditWorkflow(activeCompositionItem?.id ?? selectedComposition)}
                >
                  <GitBranch className="mr-1 size-3" />
                  작업 흐름 편집
                </Button>
              )}
            </div>
            <select
              id="af-task-composition"
              data-testid="af-task-composition-select"
              value={activeCompositionItem?.selector ?? ""}
              onChange={(e) => {
                const next = e.target.value;
                setSelectedComposition(next);
                applyWorkflowDefaultForSelector(next);
              }}
              className="in w-full px-3 py-1.5 text-xs outline-none focus:ring-2 focus:ring-[var(--ring)]"
            >
              {!activeCompositionItem && <option value="">작업 흐름을 다시 선택하세요</option>}
              <optgroup label="내장 흐름">
                {builtins.map((item) => (
                  <option
                    key={item.selector}
                    value={item.selector}
                    disabled={item.selectable === false}
                  >
                    {item.label} ({formatDispositionLabel(item.disposition)})
                  </option>
                ))}
              </optgroup>
              {customs.length > 0 && (
                <optgroup label="이 저장소의 흐름">
                  {customs.map((item) => (
                    <option
                      key={item.selector}
                      value={item.selector}
                      disabled={item.selectable === false}
                    >
                      {item.label}
                      {item.valid ? "" : " (오류 확인 필요)"}
                    </option>
                  ))}
                </optgroup>
              )}
            </select>
            {pin && (
              <p
                role="status"
                data-testid="af-start-team-pin"
                className="mt-[var(--s1u)] break-words text-2xs text-[var(--fg2)]"
              >
                팀 설정(.agent-flow/team.yaml)이 작업 흐름을 '{pin.label}'(으)로 고정했어요.
                {pin.reason ? ` ${pin.reason}` : ""}
                {pinBlocked && activeCompositionItem?.blockedReason
                  ? ` ${activeCompositionItem.blockedReason}`
                  : ""}
              </p>
            )}
            {compositionsPaused && (
              <p
                role="alert"
                data-testid="af-start-compositions-paused"
                className="mt-[var(--s1u)] rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--refusal)_38%,transparent)] bg-[color-mix(in_oklch,var(--refusal)_10%,var(--s1))] px-[var(--s3u)] py-[var(--s2u)] text-2xs text-[var(--refusal)]"
              >
                오프라인 상태라 서버의 최신 작업 흐름 목록을 확인할 수 없어 시작할 수 없습니다.
                캐시된 목록으로 제출하지 않습니다.
              </p>
            )}
            {!compositionsPaused && compositionsRefreshing && (
              <p
                role="status"
                data-testid="af-start-compositions-loading"
                className="mt-[var(--s1u)] text-2xs text-[var(--fg3)]"
              >
                {list
                  ? "서버가 허용한 최신 작업 흐름 목록을 다시 확인하는 중입니다."
                  : "서버가 허용한 작업 흐름 목록을 불러오는 중입니다."}
              </p>
            )}
            {!compositionsPaused && !compositionsRefreshing && compositionsQuery.isError && (
              <p
                role="alert"
                data-testid="af-start-compositions-error"
                className="mt-[var(--s1u)] text-2xs text-[var(--refusal)]"
              >
                작업 흐름 목록을 불러오지 못해 시작할 수 없습니다. 서버가 허용하지 않은 작업 흐름을
                대신 보내지 않습니다.
              </p>
            )}
            {!compositionsPaused &&
              !compositionsRefreshing &&
              !compositionsQuery.isError &&
              list &&
              allCompositions.length === 0 && (
                <p
                  role="alert"
                  data-testid="af-start-no-compositions"
                  className="mt-[var(--s1u)] text-2xs text-[var(--refusal)]"
                >
                  서버가 허용한 작업 흐름이 없어 시작할 수 없습니다.
                </p>
              )}
            {list &&
              ((!list.kit.supportsCustomWorkflows && list.customs.length > 0) ||
                hasUnsupportedCustomReports) && (
                <div className="flex items-center gap-2">
                  <p role="status" className="text-2xs text-[var(--fg3)]">
                    {!list.kit.supportsCustomWorkflows
                      ? "이 프로젝트 엔진 버전에서는 사용자 정의 작업 흐름을 시작할 수 없습니다."
                      : "이 프로젝트 엔진 버전에서는 사용자 정의 보고서 작업 흐름을 시작할 수 없습니다(afdesk/12 필요)."}
                  </p>
                  {canUpgradeKit && (
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      disabled={upgradeKitMutation.isPending}
                      onClick={() => upgradeKitMutation.mutate()}
                    >
                      프로젝트 엔진 업데이트
                    </Button>
                  )}
                </div>
              )}
            <div className="flex flex-wrap gap-1.5" data-testid="af-start-flow-chips">
              {allCompositions.map((item) => {
                const active =
                  (activeCompositionItem?.selector ?? selectedComposition) === item.selector;
                const savedDefault = lookupWorkflowDefault(workflowDefaults, item.selector);
                const badge = formatWorkflowDefaultBadge(
                  savedDefault &&
                    !resolveStartWorkflowModel(
                      savedDefault.model,
                      workflowDefaultProvider(
                        savedDefault,
                        initialProvider,
                        presets,
                        providerDescriptors,
                      ),
                      unverifiedStartModelsAvailable,
                      runnerProviders,
                      providerDescriptors,
                    )
                    ? { ...savedDefault, model: null }
                    : savedDefault,
                  providerDescriptors,
                  runnerProviders,
                );
                return (
                  <button
                    key={item.selector}
                    type="button"
                    data-testid={`af-start-flow-chip-${item.id}`}
                    disabled={item.selectable === false}
                    title={item.blockedReason ?? undefined}
                    onClick={() => {
                      setSelectedComposition(item.selector);
                      applyWorkflowDefaultForSelector(item.selector);
                    }}
                    className={cn(
                      "inline-flex items-center gap-1.5 rounded-[var(--r-md)] border px-2 py-1 text-[length:var(--t-2xs)] transition-colors",
                      active
                        ? "border-[var(--ember)] bg-[var(--s2)] font-medium text-[var(--fg)]"
                        : "border-[var(--line)] bg-[var(--sunk)] text-[var(--fg2)] hover:bg-[var(--s2)]/70",
                      "disabled:cursor-not-allowed disabled:opacity-50",
                    )}
                  >
                    <span>{item.label}</span>
                    {stageModelsAvailable && badge && (
                      <Badge tone="idle" data-testid={`af-start-flow-badge-${item.id}`}>
                        {badge}
                      </Badge>
                    )}
                  </button>
                );
              })}
            </div>
            {activeCompositionItem && (
              <div
                data-testid="af-start-composition-preview"
                className="space-y-1.5 rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] px-3 py-2 text-xs"
              >
                <div className="text-[var(--fg2)]">{activeCompositionItem.summary}</div>
                {previewNodes.length > 0 && (
                  <div className="flex flex-wrap items-center gap-1 text-[length:var(--t-2xs)]">
                    {previewNodes.map((node, idx) => (
                      <span key={node.name} className="inline-flex items-center gap-1">
                        <span className="chip t-3xs py-0 text-[var(--fg2)]">
                          {formatStageKindLabel(node.kind)}
                        </span>
                        {idx < previewNodes.length - 1 && (
                          <span className="text-[var(--fg4)]">→</span>
                        )}
                      </span>
                    ))}
                  </div>
                )}
              </div>
            )}
          </div>
          <div className="space-y-1">
            <div className="flex items-center justify-between gap-2">
              <label htmlFor="af-task-provider" className="text-xs font-medium text-[var(--fg2)]">
                프로바이더 / 프리셋
              </label>
              {stageModelsAvailable && modelSource === "workflow" && (
                <Badge tone="done" data-testid="af-start-model-source-badge">
                  흐름 기본값 적용됨
                </Badge>
              )}
              {stageModelsAvailable && modelSource === "manual" && (
                <Badge tone="needs" data-testid="af-start-model-source-badge">
                  이 실행에서 직접 변경됨
                </Badge>
              )}
            </div>
            <select
              id="af-task-provider"
              data-testid="af-task-provider-select"
              value={startProvider}
              onChange={(e) => {
                setStartProvider(e.target.value);
                setSelectedModel("");
                setSelectedEffort("");
                setModelSource("manual");
              }}
              className="in w-full px-3 py-1.5 text-xs outline-none focus:ring-2 focus:ring-[var(--ring)]"
            >
              {startProvider === "" && (
                <option value="">
                  {providerBlock?.code === "all_providers_disabled"
                    ? "모든 프로바이더 비활성화됨"
                    : "실행 가능한 프로바이더 없음"}
                </option>
              )}
              {providerSelectOptions.map((opt) => (
                <option key={opt.id} value={opt.id}>
                  {opt.label}
                </option>
              ))}
              {startProvider !== "" &&
                !providerSelectOptions.some((opt) => opt.id === startProvider) &&
                !presets.some((preset) => preset.name === startProvider) && (
                  <option value={startProvider}>
                    {providerOptionLabel(
                      formatAfProviderDisplayName(
                        startProvider,
                        providerDescriptors,
                        runnerProviders,
                      ),
                      providerBlock,
                    )}
                  </option>
                )}
              {presets.length > 0 && (
                <optgroup label="프리셋">
                  {presets.map((preset) => {
                    const hidePresetModel = isAfStartModelHidden(
                      preset.provider,
                      unverifiedStartModelsAvailable,
                      providerDescriptors,
                    );
                    return (
                      <option key={preset.name} value={preset.name}>
                        {preset.name} ({preset.provider}
                        {!hidePresetModel && preset.model ? ` · ${preset.model}` : ""}
                        {!hidePresetModel && preset.effort ? ` · ${preset.effort}` : ""})
                      </option>
                    );
                  })}
                </optgroup>
              )}
            </select>
          </div>
          {effectiveStartLocked && (
            <div
              role="alert"
              data-testid="af-start-readonly-locked"
              className="flex items-start gap-[var(--s2u)] rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--refusal)_38%,transparent)] bg-[color-mix(in_oklch,var(--refusal)_10%,var(--s1))] px-[var(--s3u)] py-[var(--s2u)] text-xs text-[var(--refusal)]"
            >
              <ShieldBan className="mt-[var(--s1u)] size-4 shrink-0" />
              <span>읽기 전용·잠금 또는 연결 끊김 상태에서는 작업을 시작할 수 없습니다.</span>
            </div>
          )}
          {snapshotPending && (
            <p
              role="status"
              data-testid="af-start-snapshot-loading"
              className="mt-[var(--s1u)] text-2xs text-[var(--fg3)]"
            >
              서버의 프로바이더 목록과 권한 정책을 확인하는 중입니다.
            </p>
          )}
          {!snapshotPending && providerBlock && (
            <div
              role="alert"
              data-testid="af-start-provider-blocked"
              data-block-code={providerBlock.code}
              data-provider={providerBlock.provider}
              className="flex items-start gap-[var(--s2u)] rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--refusal)_38%,transparent)] bg-[color-mix(in_oklch,var(--refusal)_12%,var(--s1))] px-[var(--s3u)] py-[var(--s2u)] text-xs text-[var(--fg)]"
            >
              <ShieldBan className="mt-[var(--s1u)] size-4 shrink-0 text-[var(--refusal)]" />
              <div className="flex min-w-0 flex-1 flex-col gap-[var(--s1u)]">
                <p className="font-semibold text-[var(--refusal)]">{providerBlock.title}</p>
                <p className="text-[var(--fg2)]">{providerBlock.reason}</p>
              </div>
            </div>
          )}
          {!supportsModelSelection ? null : startModelHidden ? (
            <div
              role="note"
              data-testid="af-start-codex-model-hidden"
              className="flex items-start gap-2 rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] px-3 py-2 text-xs text-[var(--fg2)]"
            >
              <ShieldAlert className="mt-0.5 size-4 shrink-0 text-[var(--fg3)]" />
              <div className="min-w-0 flex-1 space-y-0.5">
                <p className="font-medium text-[var(--fg)]">모델 선택 숨김</p>
                <p data-testid="af-start-codex-model-hidden-reason">
                  {startModelHiddenReason(resolvedProviderId)}
                </p>
                <p className="text-[var(--fg3)]">모델 없이 host 세션 워커로 시작합니다.</p>
              </div>
            </div>
          ) : (
            <>
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                <div className="space-y-1">
                  <label htmlFor="af-task-model" className="text-xs font-medium text-[var(--fg2)]">
                    모델 (선택)
                  </label>
                  <select
                    id="af-task-model"
                    data-testid="af-task-model-select"
                    value={effectiveSelectedModel}
                    onChange={(e) => {
                      const next = e.target.value;
                      setSelectedModel(next);
                      setSelectedEffort(
                        next ? clampAfEffortForModel(modelOptions, next, selectedEffort) : "",
                      );
                      setModelSource("manual");
                    }}
                    className="in w-full px-3 py-1.5 text-xs outline-none focus:ring-2 focus:ring-[var(--ring)]"
                  >
                    <option value="">기본값 사용</option>
                    {modelOptions.map((model) => (
                      <option key={model.id} value={model.id}>
                        {model.label}
                      </option>
                    ))}
                  </select>
                </div>
                <div className="space-y-1">
                  <label htmlFor="af-task-effort" className="text-xs font-medium text-[var(--fg2)]">
                    추론 강도 (선택)
                  </label>
                  <select
                    id="af-task-effort"
                    data-testid="af-task-effort-select"
                    disabled={!effectiveSelectedModel || effortOptions.length === 0}
                    value={effectiveSelectedEffort}
                    onChange={(e) => {
                      setSelectedEffort(e.target.value);
                      setModelSource("manual");
                    }}
                    className="in w-full px-3 py-1.5 text-xs outline-none focus:ring-2 focus:ring-[var(--ring)] disabled:opacity-50"
                  >
                    <option value="">
                      {effectiveSelectedModel ? "기본값 사용" : "모델 선택 시 지정 가능"}
                    </option>
                    {effortOptions.map((effort) => (
                      <option key={effort} value={effort}>
                        {EFFORT_LABELS[effort] ?? effort}
                      </option>
                    ))}
                  </select>
                </div>
              </div>
              {modelListState.kind !== "ready" && (
                <p
                  role="status"
                  data-testid="af-start-model-list-state"
                  data-state={modelListState.kind}
                  className="text-2xs text-[var(--fg3)]"
                >
                  {modelListState.kind === "loading"
                    ? "모델 목록을 불러오는 중"
                    : modelOptions.length > 0
                      ? "모델 목록 갱신 실패 · 마지막 조회 목록을 표시합니다."
                      : "모델 목록을 받지 못함"}
                  {modelListState.kind === "unavailable" && modelListState.detail && (
                    <span className="ml-1 font-mono break-all">({modelListState.detail})</span>
                  )}
                </p>
              )}
              {effectiveSelectedModel && (
                <div
                  role="status"
                  data-testid="af-start-managed-notice"
                  className="flex items-start gap-2 rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--running)_40%,transparent)] bg-[color-mix(in_oklch,var(--running)_10%,var(--s1))] px-3 py-2 text-xs text-[var(--fg2)]"
                >
                  <ShieldAlert className="mt-0.5 size-4 shrink-0 text-[var(--running)]" />
                  <div className="min-w-0 flex-1 space-y-0.5">
                    <p className="font-medium text-[var(--fg)]">관리 모드로 실행</p>
                    <p>제어기가 선택한 모델로 워커를 시작합니다.</p>
                  </div>
                </div>
              )}
            </>
          )}
        </div>
        <DialogFooter>
          {reviewPreflightBanner && (
            <div
              data-testid="af-review-preflight-banner"
              className="mr-auto rounded-[var(--r-sm)] border border-[color-mix(in_oklch,var(--needs)_35%,transparent)] bg-[var(--s1)] px-2.5 py-1.5 text-2xs text-[var(--needs)]"
            >
              {reviewPreflightBanner}
            </div>
          )}
          <Button variant="outline" onClick={() => onOpenChange(false)}>
            취소
          </Button>
          <Button
            data-testid="af-start-dialog-submit"
            className="bg-[var(--action)] text-[var(--action-ink)] shadow-[var(--lift-1)] hover:bg-[color-mix(in_oklch,var(--action)_90%,var(--bg))]"
            onClick={onStartSubmit}
            disabled={
              busy ||
              effectiveStartLocked ||
              snapshotPending ||
              compositionsUnavailable ||
              !activeCompositionItem ||
              pinBlocked ||
              Boolean(providerBlock)
            }
          >
            시작하기
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

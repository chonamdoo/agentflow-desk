import {
  type AfCheckCompositionResponse,
  type AfCompositionDisposition,
  type AfCompositionFinding,
  type AfCompositionItem,
  AfCustomCompositionId,
  type AfReviewStatusResponse,
  type AfWorkflowModelDefault,
  defaultSettings,
  normalizeWorkflowDefaultKey,
  type ReasoningEffort,
  type SettingsPatch,
  type Snapshot,
} from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  ArrowUpCircle,
  CheckCircle2,
  Copy,
  FileCode2,
  GitBranch,
  Plus,
  RefreshCw,
  RotateCcw,
  Save,
  ShieldAlert,
  Trash2,
  Wrench,
} from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { toast } from "sonner";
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
import { Switch } from "@/components/ui/switch";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { Textarea } from "@/components/ui/textarea";
import { ApiRequestError, useClient } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { snapshotKey, useOptionalSnapshotData, useSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";
import { buildBuiltinCompositionItems, useAfKitUpgrade } from "./af-composition-helpers";
import { AfMinApprovalsField } from "./af-min-approvals-field";
import {
  collectAuthoritativeProviders,
  evaluateAfStartProviderBlock,
  findDescriptor,
  formatAfProviderDisplayName,
  lookupProjectDefaultProvider,
  normalizeAfStartProvider,
  readSnapshotProviderDescriptors,
  resolveInheritedAfProvider,
} from "./af-provider-policy";
import { AfReviewPanel, formatAfReviewStageSummary } from "./af-review-panel";
import {
  clampAfEffortForModel,
  EFFORT_LABELS,
  formatWorkflowDefaultBadge,
  lookupWorkflowDefault,
  normalizeAfModelId,
  resolveAfProviderModels,
} from "./af-start-dialog";
import {
  AF_MODEL_PRIORITY_SUMMARY,
  AF_OUTCOME_KEY_OPTIONS,
  AF_STAGE_KIND_OPTIONS,
  type AfWorkflowDocument,
  type AfWorkflowStage,
  applyCollectorToStage,
  DEFAULT_REVIEW_MIN_APPROVALS,
  defaultPolicyRoundsKey,
  defaultStageForKind,
  formatCompositionFinding,
  formatDispositionLabel,
  formatRouteKeyLabel,
  formatStageKindLabel,
  parseAfWorkflowYaml,
  pickCycleCollectorTarget,
  serializeAfWorkflowYaml,
  suggestClonedCompositionId,
} from "./af-workflow-codec";

export interface AfWorkflowDialogProps {
  readonly open?: boolean;
  readonly projectId: string;
  readonly initialCompositionId?: string | null;
  readonly onOpenChange: (open: boolean) => void;
  readonly onSaved?: (id: string, selector: string) => void;
}

const FALLBACK_SETTINGS = defaultSettings();

const EMPTY_WORKFLOW_DEFAULTS: Readonly<Record<string, AfWorkflowModelDefault>> = {};

const FALLBACK_BUILTINS: readonly AfCompositionItem[] = buildBuiltinCompositionItems();

interface DraftState {
  readonly id: string;
  readonly isNew: boolean;
  readonly readOnly: boolean;
  readonly relPath: string | null;
  readonly selector: string;
  readonly expectedSha256: string | null;
  readonly rawYaml: string;
}

function draftFromItem(item: AfCompositionItem): DraftState {
  return {
    id: item.id,
    isNew: false,
    readOnly: item.readOnly,
    relPath: item.relPath,
    selector: item.selector,
    expectedSha256: item.sha256,
    rawYaml: item.yaml ?? "",
  };
}

function updateYamlIdPreservingDocument(yaml: string, nextId: string): string {
  const parsed = parseAfWorkflowYaml(yaml);
  if (parsed.ok) {
    if (parsed.doc.id === nextId) return yaml;
    return serializeAfWorkflowYaml({ ...parsed.doc, id: nextId });
  }
  if (/^id\s*:/m.test(yaml)) {
    return yaml.replace(/^id\s*:.*$/m, `id: ${nextId}`);
  }
  return `id: ${nextId}\n${yaml}`;
}

export function AfWorkflowDialog({
  open = true,
  projectId,
  initialCompositionId = null,
  onOpenChange,
  onSaved,
}: AfWorkflowDialogProps) {
  const client = useClient();
  const queryClient = useQueryClient();
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const stageModelsAvailable = isCapabilityAvailable(capabilities, "af.stage_models");
  const parallelReviewAvailable = isCapabilityAvailable(capabilities, "af.parallel_review");
  const effortMaxAvailable = isCapabilityAvailable(capabilities, "af.effort_max");
  const runnerProviders = useSnapshotData((s) => s.runner.providers, []);
  const roleDefaults = useSnapshotData((s) => s.settings.providers, FALLBACK_SETTINGS.providers);
  const disabledProviders = roleDefaults.disabled;
  const agentDefaultProvider = roleDefaults.agent.provider;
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
  const presets = useSnapshotData((s) => s.af?.presets, []);
  const projectDisplayName = useSnapshotData(
    (s) => s.projects.find((p) => p.id === projectId)?.name,
    undefined,
  );

  const compositionsQuery = useQuery({
    queryKey: ["af-compositions", projectId],
    queryFn: () => client.listAfCompositions(projectId),
    enabled: open && projectId.length > 0,
    retry: false,
  });
  const supportsReviewConfig = Boolean(
    compositionsQuery.data?.kit?.capabilities?.includes("afdesk/6"),
  );
  const reviewStatusQuery = useQuery({
    queryKey: ["af-review-status", projectId],
    queryFn: () => client.getAfReviewStatus(projectId),
    enabled: parallelReviewAvailable && open && projectId.length > 0 && supportsReviewConfig,
    retry: false,
  });
  const [overrideReviewStatus, setOverrideReviewStatus] = useState<AfReviewStatusResponse | null>(
    null,
  );
  const reviewStatus = overrideReviewStatus ?? reviewStatusQuery.data ?? null;
  const reviewStageSummary = parallelReviewAvailable
    ? formatAfReviewStageSummary(reviewStatus)
    : "";

  const builtins = compositionsQuery.data?.builtins ?? FALLBACK_BUILTINS;
  const customs = compositionsQuery.data?.customs ?? [];
  const allItems = useMemo(() => [...builtins, ...customs], [builtins, customs]);
  const cloneTemplates = useMemo(() => builtins.filter((item) => item.cloneable), [builtins]);

  const [draft, setDraft] = useState<DraftState | null>(null);
  const [activeTab, setActiveTab] = useState<"stages" | "yaml">("stages");
  const [selectedStageName, setSelectedStageName] = useState<string | null>(null);
  const [newStageKind, setNewStageKind] = useState<string>("agent_step");
  const [newRouteKey, setNewRouteKey] = useState<string>("exited");
  const [checkResult, setCheckResult] = useState<AfCheckCompositionResponse | null>(null);
  const [conflictSha, setConflictSha] = useState<string | null | undefined>(undefined);
  const [tabLockError, setTabLockError] = useState<string | null>(null);
  const [trackedContext, setTrackedContext] = useState<string>("");
  const [defaultProviderChoice, setDefaultProviderChoice] = useState<string>("follow");
  const [defaultModelId, setDefaultModelId] = useState<string>("");
  const [defaultEffort, setDefaultEffort] = useState<string>("");
  const [modelDefaultDirty, setModelDefaultDirty] = useState<boolean>(false);
  const [trackedModelFlowKey, setTrackedModelFlowKey] = useState<string>("");

  const contextKey = `${projectId}:${open ? "open" : "closed"}:${initialCompositionId ?? ""}`;
  if (trackedContext !== contextKey) {
    setTrackedContext(contextKey);
    setDraft(null);
    setCheckResult(null);
    setConflictSha(undefined);
    setTabLockError(null);
    setActiveTab("stages");
    setModelDefaultDirty(false);
    setTrackedModelFlowKey("");
  }

  useEffect(() => {
    if (!open || draft !== null) return;
    if (compositionsQuery.isLoading && !compositionsQuery.data) return;
    const requested = initialCompositionId
      ? allItems.find(
          (item) => item.id === initialCompositionId || item.selector === initialCompositionId,
        )
      : undefined;
    const initial = requested ?? customs[0] ?? builtins[0];
    if (!initial) return;
    setDraft(draftFromItem(initial));
    if (initial.errors.length > 0) {
      setCheckResult({
        ok: initial.valid,
        errors: initial.errors,
        nodes: initial.nodes,
        edges: initial.edges,
      });
    }
  }, [
    open,
    draft,
    compositionsQuery.isLoading,
    compositionsQuery.data,
    initialCompositionId,
    allItems,
    customs,
    builtins,
  ]);

  const parsed = useMemo(() => (draft ? parseAfWorkflowYaml(draft.rawYaml) : null), [draft]);

  useEffect(() => {
    if (!parsed?.ok) return;
    const exists = parsed.doc.stages.some((s) => s.name === selectedStageName);
    if (!exists) {
      setSelectedStageName(parsed.doc.stages[0]?.name ?? null);
    }
  }, [parsed, selectedStageName]);

  const selectedStage = useMemo(() => {
    if (!parsed?.ok) return null;
    return (
      parsed.doc.stages.find((s) => s.name === selectedStageName) ?? parsed.doc.stages[0] ?? null
    );
  }, [parsed, selectedStageName]);

  useEffect(() => {
    if (!selectedStage) return;
    const option = AF_STAGE_KIND_OPTIONS.find((opt) => opt.kind === selectedStage.kind);
    const firstMissing = option?.defaultRoutes.find((key) => !(key in selectedStage.routes));
    if (firstMissing) {
      setNewRouteKey(firstMissing);
    }
  }, [selectedStage]);

  const selectedFlowKey = draft
    ? normalizeWorkflowDefaultKey(draft.isNew ? draft.id : draft.selector || draft.id)
    : "";

  const savedFlowDefault = useMemo(
    () => (selectedFlowKey ? lookupWorkflowDefault(workflowDefaults, selectedFlowKey) : undefined),
    [workflowDefaults, selectedFlowKey],
  );

  useEffect(() => {
    if (!selectedFlowKey) return;
    const savedModel = normalizeAfModelId(savedFlowDefault?.model);
    const savedProvider = savedFlowDefault?.provider
      ? normalizeAfStartProvider(savedFlowDefault.provider, providerDescriptors)
      : "follow";
    if (trackedModelFlowKey !== selectedFlowKey) {
      setTrackedModelFlowKey(selectedFlowKey);
      setDefaultProviderChoice(savedProvider || "follow");
      setDefaultModelId(savedModel);
      setDefaultEffort(savedModel ? (savedFlowDefault?.effort ?? "") : "");
      setModelDefaultDirty(false);
      return;
    }
    if (!modelDefaultDirty) {
      setDefaultProviderChoice(savedProvider || "follow");
      setDefaultModelId(savedModel);
      setDefaultEffort(savedModel ? (savedFlowDefault?.effort ?? "") : "");
    }
  }, [
    selectedFlowKey,
    trackedModelFlowKey,
    savedFlowDefault,
    modelDefaultDirty,
    providerDescriptors,
  ]);

  const inheritedFollowProvider = useMemo(
    () =>
      resolveInheritedAfProvider({
        presets,
        projectDefaultProvider,
        agentDefaultProvider,
        runnerProviders,
        disabledProviders,
        executionMatrix,
        providerDescriptors,
      }),
    [
      presets,
      projectDefaultProvider,
      agentDefaultProvider,
      runnerProviders,
      disabledProviders,
      executionMatrix,
      providerDescriptors,
    ],
  );

  const selectedWorkflowProvider =
    defaultProviderChoice === "follow" ? inheritedFollowProvider : defaultProviderChoice;

  const workflowProviderBlock = useMemo(
    () =>
      evaluateAfStartProviderBlock({
        providerId: selectedWorkflowProvider,
        disabledProviders,
        runnerProviders,
        executionMatrix,
        providerDescriptors,
      }),
    [
      selectedWorkflowProvider,
      disabledProviders,
      runnerProviders,
      executionMatrix,
      providerDescriptors,
    ],
  );

  const effectiveDefaultProviderId = useMemo<string | null>(
    () => (selectedWorkflowProvider ? selectedWorkflowProvider : null),
    [selectedWorkflowProvider],
  );

  const workflowProviderChoices = useMemo(() => {
    const ids = collectAuthoritativeProviders({
      providerDescriptors,
      runnerProviders,
      executionMatrix,
    });
    const list: Array<{ readonly id: string; readonly label: string }> = [
      { id: "follow", label: "기본값 따름" },
      ...ids.map((id) => ({
        id,
        label: formatAfProviderDisplayName(id, providerDescriptors, runnerProviders),
      })),
    ];
    if (defaultProviderChoice !== "follow" && !ids.includes(defaultProviderChoice)) {
      list.push({
        id: defaultProviderChoice,
        label: formatAfProviderDisplayName(
          defaultProviderChoice,
          providerDescriptors,
          runnerProviders,
        ),
      });
    }
    return list;
  }, [providerDescriptors, runnerProviders, executionMatrix, defaultProviderChoice]);

  const defaultModelOptions = useMemo(
    () =>
      effectiveDefaultProviderId
        ? resolveAfProviderModels(runnerProviders, effectiveDefaultProviderId, providerDescriptors)
        : [],
    [runnerProviders, effectiveDefaultProviderId, providerDescriptors],
  );

  const hasCustomDefaultModel = useMemo(
    () =>
      Boolean(
        defaultModelId &&
          !defaultModelOptions.some(
            (m) => m.id === defaultModelId || m.resolvedId === defaultModelId,
          ),
      ),
    [defaultModelOptions, defaultModelId],
  );

  const defaultEffortOptions = useMemo(() => {
    if (!defaultModelId) return [] as readonly ReasoningEffort[];
    const matched = defaultModelOptions.find(
      (m) => m.id === defaultModelId || m.resolvedId === defaultModelId,
    );
    const descriptorEfforts = effectiveDefaultProviderId
      ? findDescriptor(providerDescriptors, effectiveDefaultProviderId)?.efforts
      : undefined;
    const raw = matched
      ? matched.efforts
      : descriptorEfforts && descriptorEfforts.length > 0
        ? descriptorEfforts
        : (["low", "medium", "high", "xhigh", "max"] as const);
    return effortMaxAvailable ? raw : raw.filter((level) => level !== "max");
  }, [
    defaultModelOptions,
    defaultModelId,
    effortMaxAvailable,
    effectiveDefaultProviderId,
    providerDescriptors,
  ]);

  const effectiveDefaultEffort =
    !effortMaxAvailable && defaultEffort === "max" ? "" : defaultEffort;

  const allFlowKeys = useMemo(() => {
    const keys = new Set<string>();
    for (const item of allItems) {
      const key = normalizeWorkflowDefaultKey(item.selector || item.id);
      if (key) keys.add(key);
    }
    if (draft?.isNew && selectedFlowKey) {
      keys.add(selectedFlowKey);
    }
    return [...keys];
  }, [allItems, draft?.isNew, selectedFlowKey]);

  const buildDraftModelDefaultPayload = (): AfWorkflowModelDefault | null => {
    const provider = defaultProviderChoice === "follow" ? null : defaultProviderChoice;
    const model = normalizeAfModelId(defaultModelId) || null;
    const effort =
      model && effectiveDefaultEffort ? (effectiveDefaultEffort as ReasoningEffort) : null;
    return provider === null && model === null ? null : { provider, model, effort };
  };

  const modelDefaultMutation = useMutation({
    mutationFn: async (opts: {
      entries: Record<string, AfWorkflowModelDefault | null>;
      scope: "single" | "all";
    }) => {
      const patch = {
        af: {
          workflowDefaults: opts.entries,
        },
      } as unknown as SettingsPatch;
      return client.updateSettings(patch);
    },
    onSuccess: (updatedSettings, vars) => {
      let hadSnapshot = false;
      queryClient.setQueryData<Snapshot>(snapshotKey, (s) => {
        if (!s) return s;
        hadSnapshot = true;
        return { ...s, settings: updatedSettings };
      });
      if (!hadSnapshot) {
        void queryClient.invalidateQueries({ queryKey: snapshotKey });
      }
      setModelDefaultDirty(false);
      const isReset = Object.values(vars.entries).every((v) => v === null);
      if (isReset) {
        setDefaultProviderChoice("follow");
        setDefaultModelId("");
        setDefaultEffort("");
        toast.success(
          vars.scope === "all"
            ? "모든 작업 흐름의 기본 모델을 초기화했습니다."
            : "이 흐름의 기본 모델을 초기화했습니다.",
        );
      } else {
        toast.success(
          vars.scope === "all"
            ? "모든 작업 흐름에 기본 모델을 적용했습니다."
            : "이 흐름의 기본 모델을 저장했습니다.",
        );
      }
    },
    onError: (err) => {
      toast.error("기본 모델 저장 실패", {
        description: err instanceof Error ? err.message : String(err),
      });
    },
  });

  const installMutation = useAfKitUpgrade(projectId);

  const checkMutation = useMutation({
    mutationFn: (yaml: string) => client.checkAfComposition(projectId, yaml),
    onSuccess: (res) => {
      setCheckResult(res);
      if (res.ok) {
        toast.success("작업 흐름 검사를 통과했습니다.");
      }
    },
    onError: (err) => {
      toast.error("작업 흐름 검사 실패", {
        description: err instanceof Error ? err.message : String(err),
      });
    },
  });

  const saveMutation = useMutation({
    mutationFn: async (current: DraftState) => {
      const idCheck = AfCustomCompositionId.safeParse(current.id);
      if (!idCheck.success) {
        throw new Error(
          "흐름 이름(ID)은 영문 소문자·숫자·하이픈만 사용할 수 있으며 내장 흐름 이름은 쓸 수 없습니다.",
        );
      }
      const nextYaml = updateYamlIdPreservingDocument(current.rawYaml, current.id);
      return client.saveAfComposition(projectId, current.id, {
        yaml: nextYaml,
        expectedSha256: current.expectedSha256,
      });
    },
    onSuccess: async (res) => {
      setConflictSha(undefined);
      setCheckResult(res.check);
      setDraft((prev) =>
        prev
          ? {
              ...prev,
              id: res.id,
              isNew: false,
              readOnly: false,
              relPath: res.relPath,
              selector: res.selector,
              expectedSha256: res.sha256,
              rawYaml: updateYamlIdPreservingDocument(prev.rawYaml, res.id),
            }
          : prev,
      );
      await queryClient.invalidateQueries({ queryKey: ["af-compositions", projectId] });
      toast.success("작업 흐름을 저장했습니다.");
      onSaved?.(res.id, res.selector);
    },
    onError: (err) => {
      if (err instanceof ApiRequestError && err.status === 409) {
        setConflictSha(err.currentSha256 ?? null);
        return;
      }
      toast.error("작업 흐름 저장 실패", {
        description: err instanceof Error ? err.message : String(err),
      });
    },
  });

  const deleteMutation = useMutation({
    mutationFn: (id: string) => client.deleteAfComposition(projectId, id),
    onSuccess: async (res) => {
      setConflictSha(undefined);
      setCheckResult(null);
      await queryClient.invalidateQueries({ queryKey: ["af-compositions", projectId] });
      toast.success(`"${res.id}" 작업 흐름을 삭제했습니다.`);
      const remaining = builtins[0];
      if (remaining) {
        setDraft(draftFromItem(remaining));
      }
    },
    onError: (err) => {
      toast.error("작업 흐름 삭제 실패", {
        description: err instanceof Error ? err.message : String(err),
      });
    },
  });

  const selectExistingItem = (item: AfCompositionItem) => {
    setDraft(draftFromItem(item));
    setConflictSha(undefined);
    setTabLockError(null);
    setCheckResult(
      item.errors.length > 0
        ? { ok: item.valid, errors: item.errors, nodes: item.nodes, edges: item.edges }
        : null,
    );
  };

  const cloneTemplate = (template: AfCompositionItem) => {
    const usedIds = allItems.map((item) => item.id);
    const nextId = suggestClonedCompositionId(template.id, usedIds);
    const nextYaml = updateYamlIdPreservingDocument(
      template.cloneYaml ?? template.yaml ?? "",
      nextId,
    );
    setDraft({
      id: nextId,
      isNew: true,
      readOnly: false,
      relPath: `.agent-flow/compositions/${nextId}.yaml`,
      selector: `.agent-flow/compositions/${nextId}.yaml`,
      expectedSha256: null,
      rawYaml: nextYaml,
    });
    setActiveTab("stages");
    setConflictSha(undefined);
    setTabLockError(null);
    setCheckResult(null);
  };

  const handleRefresh = async () => {
    setConflictSha(undefined);
    setTabLockError(null);
    const result = await compositionsQuery.refetch();
    const list = result.data;
    if (!list || !draft) return;
    if (!draft.isNew) {
      const updated = [...list.builtins, ...list.customs].find((item) => item.id === draft.id);
      if (updated) {
        setDraft(draftFromItem(updated));
        setCheckResult(
          updated.errors.length > 0
            ? {
                ok: updated.valid,
                errors: updated.errors,
                nodes: updated.nodes,
                edges: updated.edges,
              }
            : null,
        );
      }
    }
  };

  const commitDocumentEdit = (updater: (doc: AfWorkflowDocument) => AfWorkflowDocument) => {
    if (!draft || draft.readOnly || !parsed || !parsed.ok) return;
    const nextDoc = updater(parsed.doc);
    const nextYaml = serializeAfWorkflowYaml(nextDoc);
    setDraft({ ...draft, rawYaml: nextYaml });
    setTabLockError(null);
  };

  const updateStage = (stageName: string, updater: (stage: AfWorkflowStage) => AfWorkflowStage) => {
    commitDocumentEdit((doc) => ({
      ...doc,
      stages: doc.stages.map((stage) => (stage.name === stageName ? updater(stage) : stage)),
    }));
  };

  const moveStage = (index: number, delta: -1 | 1) => {
    commitDocumentEdit((doc) => {
      const targetIndex = index + delta;
      if (targetIndex < 0 || targetIndex >= doc.stages.length) return doc;
      const copy = [...doc.stages];
      const moved = copy[index];
      if (!moved) return doc;
      copy.splice(index, 1);
      copy.splice(targetIndex, 0, moved);
      return { ...doc, stages: copy };
    });
  };

  const removeStage = (stageName: string) => {
    commitDocumentEdit((doc) => {
      if (doc.stages.length <= 1) return doc;
      const stages = doc.stages
        .filter((stage) => stage.name !== stageName)
        .map((stage) => {
          const nextRoutes: Record<string, string> = {};
          for (const [k, v] of Object.entries(stage.routes)) {
            if (v !== stageName) nextRoutes[k] = v;
          }
          return { ...stage, routes: nextRoutes };
        });
      const entry = doc.entry === stageName ? (stages[0]?.name ?? "") : doc.entry;
      return { ...doc, entry, stages };
    });
  };

  const addStage = () => {
    if (!parsed?.ok) return;
    const created = defaultStageForKind(
      newStageKind,
      parsed.doc.stages.map((s) => s.name),
    );
    commitDocumentEdit((doc) => ({
      ...doc,
      stages: [...doc.stages, created],
    }));
    setSelectedStageName(created.name);
  };

  const switchTab = (nextTab: "stages" | "yaml") => {
    if (nextTab === "stages" && parsed && !parsed.ok) {
      setTabLockError(
        parsed.line
          ? `${parsed.line}번째 줄의 YAML 문법 오류를 먼저 수정해야 단계 구성 탭을 열 수 있습니다. (${parsed.error})`
          : `YAML 문법 오류를 먼저 수정해야 단계 구성 탭을 열 수 있습니다. (${parsed.error})`,
      );
      return;
    }
    setTabLockError(null);
    setActiveTab(nextTab);
  };

  const handleApplyCycleFix = (finding: AfCompositionFinding) => {
    if (!draft || draft.readOnly || !parsed || !parsed.ok) return;
    const targetName = pickCycleCollectorTarget(parsed.doc, finding);
    if (!targetName) return;
    const updatedDoc = applyCollectorToStage(parsed.doc, targetName);
    const nextYaml = serializeAfWorkflowYaml(updatedDoc);
    setDraft({ ...draft, rawYaml: nextYaml });
    setSelectedStageName(targetName);
    toast.success(`"${targetName}" 단계의 반복 허용을 켰습니다.`);
    checkMutation.mutate(nextYaml);
  };

  const activeItem = useMemo(
    () => (draft ? (allItems.find((item) => item.id === draft.id) ?? null) : null),
    [allItems, draft],
  );

  const rawYamlLines = useMemo(() => (draft?.rawYaml ?? "").split("\n"), [draft?.rawYaml]);
  const lineCount = rawYamlLines.length;
  const activeYamlPath = draft
    ? (draft.relPath ??
      (draft.readOnly ? `builtin:${draft.id}` : `.agent-flow/compositions/${draft.id}.yaml`))
    : "";

  const modelSummaryRows = useMemo(() => {
    const rows: Array<{
      readonly provider: string;
      readonly model: string;
      readonly role: string;
    }> = [];
    const roleLabelMap: ReadonlyArray<{
      readonly key: "agent" | "pm" | "orchestrator";
      readonly label: string;
    }> = [
      { key: "agent", label: "작업 실행 (기본)" },
      { key: "pm", label: "프로젝트 관리" },
      { key: "orchestrator", label: "전체 조율" },
    ];
    for (const item of roleLabelMap) {
      const cfg = roleDefaults[item.key];
      const providerInfo = runnerProviders.find((p) => p.id === cfg.provider);
      rows.push({
        provider:
          cfg.provider === "auto" ? "자동 선택" : (providerInfo?.displayName ?? cfg.provider),
        model: cfg.model ?? "프로바이더 기본 모델",
        role: item.label,
      });
    }
    for (const preset of presets ?? []) {
      rows.push({
        provider: formatAfProviderDisplayName(
          preset.provider,
          providerDescriptors,
          runnerProviders,
        ),
        model: preset.model ?? "프리셋 기본 모델",
        role: `프리셋 · ${preset.name}`,
      });
    }
    return rows;
  }, [roleDefaults, runnerProviders, presets, providerDescriptors]);

  const busy =
    installMutation.isPending ||
    checkMutation.isPending ||
    saveMutation.isPending ||
    deleteMutation.isPending ||
    modelDefaultMutation.isPending;

  const formattedFindings = useMemo(
    () =>
      (checkResult?.errors ?? []).map((finding) => ({
        finding,
        formatted: formatCompositionFinding(finding),
      })),
    [checkResult],
  );

  const needsCustomKitUpgrade = Boolean(
    compositionsQuery.data && !compositionsQuery.data.kit.supportsCustomWorkflows,
  );
  const currentDraftIsReport = Boolean(
    draft &&
      !draft.readOnly &&
      parsed?.ok &&
      parsed.doc.stages.some((s) => s.kind === "done" && s.disposition === "report"),
  );
  const needsReportKitUpgrade = Boolean(
    compositionsQuery.data &&
      compositionsQuery.data.kit.supportsCustomWorkflows &&
      !compositionsQuery.data.kit.supportsCustomReportWorkflows &&
      (customs.some((item) => item.disposition === "report") || currentDraftIsReport),
  );

  const stageKindChoices = useMemo(() => {
    if (!selectedStage) return AF_STAGE_KIND_OPTIONS;
    if (AF_STAGE_KIND_OPTIONS.some((opt) => opt.kind === selectedStage.kind)) {
      return AF_STAGE_KIND_OPTIONS;
    }
    return [
      ...AF_STAGE_KIND_OPTIONS,
      {
        kind: selectedStage.kind,
        label: formatStageKindLabel(selectedStage.kind),
        defaultPhase: selectedStage.phase,
        defaultScope: selectedStage.scope,
        defaultRoutes: [],
      },
    ];
  }, [selectedStage]);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        data-testid="af-workflow-dialog"
        className="border-[var(--line-2)] bg-[var(--s1)] shadow-[var(--lift-3)] sm:max-w-240"
      >
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <GitBranch className="size-4 text-[var(--ember)]" />
            <span>코딩 작업 흐름 편집</span>
            {projectDisplayName && (
              <span className="chip t-3xs py-0.5 text-[var(--fg3)]">{projectDisplayName}</span>
            )}
          </DialogTitle>
          <DialogDescription className="text-[var(--fg3)]">
            단계 순서와 분기 조건을 확인하거나 내장 흐름을 복제해 저장소 전용 작업 흐름을 만듭니다.
          </DialogDescription>
        </DialogHeader>

        <div className="space-y-2">
          <div
            role="status"
            data-testid="af-workflow-immutability-notice"
            className="flex items-center justify-between gap-2 rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] px-3 py-2 text-xs text-[var(--fg2)]"
          >
            <span>변경한 흐름은 다음 작업부터 적용됩니다.</span>
            {compositionsQuery.data?.hasLiveRuns && (
              <Badge tone="running">진행 중 {compositionsQuery.data.activeRunCount}건 유지</Badge>
            )}
          </div>

          {(needsCustomKitUpgrade || needsReportKitUpgrade) && (
            <div
              role="alert"
              data-testid="af-workflow-kit-upgrade-banner"
              className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--needs)_42%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] px-3 py-2 text-xs text-[var(--fg2)]"
            >
              <div className="flex items-center gap-2">
                <ShieldAlert className="size-4 shrink-0 text-[var(--needs)]" />
                <span>
                  {needsCustomKitUpgrade
                    ? "이 프로젝트의 실행 엔진이 구버전이라 사용자 정의 작업 흐름을 시작할 수 없습니다."
                    : "이 프로젝트의 실행 엔진이 구버전(afdesk/12 미지원)이라 사용자 정의 보고서 작업 흐름을 시작할 수 없습니다."}
                </span>
              </div>
              <Button
                size="sm"
                variant="outline"
                disabled={installMutation.isPending}
                data-testid="af-workflow-upgrade-kit"
                onClick={() => installMutation.mutate()}
              >
                <ArrowUpCircle className="mr-1 size-3.5" />
                프로젝트 엔진 업데이트
              </Button>
            </div>
          )}
        </div>

        <div className="grid min-h-105 grid-cols-1 gap-4 md:grid-cols-[240px_1fr]">
          <aside className="flex flex-col gap-3 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--sunk)] p-3">
            <div className="space-y-1.5">
              <div className="t-3xs caps font-semibold text-[var(--fg4)]">
                템플릿 복제로 새로 만들기
              </div>
              <div className="grid gap-1">
                {cloneTemplates.map((tpl) => (
                  <Button
                    key={tpl.id}
                    type="button"
                    size="sm"
                    variant="outline"
                    data-testid={`af-workflow-clone-${tpl.id}`}
                    className="justify-start text-xs"
                    onClick={() => cloneTemplate(tpl)}
                  >
                    <Copy className="mr-1.5 size-3 shrink-0" />
                    <span className="truncate">{tpl.label} 복제</span>
                  </Button>
                ))}
              </div>
            </div>

            <div className="space-y-1">
              <div className="t-3xs caps font-semibold text-[var(--fg4)]">
                내장 흐름 (읽기 전용)
              </div>
              <div className="space-y-1" data-testid="af-workflow-builtins-list">
                {builtins.map((item) => {
                  const selected = draft?.id === item.id && !draft.isNew;
                  const modelBadge = formatWorkflowDefaultBadge(
                    lookupWorkflowDefault(workflowDefaults, item.selector),
                    providerDescriptors,
                    runnerProviders,
                  );
                  return (
                    <button
                      key={item.id}
                      type="button"
                      data-testid={`af-workflow-item-${item.id}`}
                      onClick={() => selectExistingItem(item)}
                      className={cn(
                        "flex w-full flex-col gap-1 rounded-[var(--r-md)] px-2.5 py-1.5 text-left text-xs transition-colors",
                        selected
                          ? "bg-[var(--s2)] font-medium text-[var(--fg)] ring-1 ring-[var(--line-2)]"
                          : "text-[var(--fg2)] hover:bg-[var(--s2)]/60",
                      )}
                    >
                      <span className="flex w-full min-w-0 items-center justify-between gap-2">
                        <span className="min-w-0 truncate">{item.label}</span>
                        <span className="chip t-3xs shrink-0 py-0 text-[var(--fg4)]">
                          읽기 전용
                        </span>
                      </span>
                      {stageModelsAvailable && modelBadge && (
                        <Badge
                          tone="done"
                          data-testid={`af-workflow-item-model-${item.id}`}
                          className="max-w-full self-start break-all whitespace-normal"
                        >
                          {modelBadge}
                        </Badge>
                      )}
                    </button>
                  );
                })}
              </div>
            </div>

            <div className="space-y-1">
              <div className="t-3xs caps font-semibold text-[var(--fg4)]">이 저장소의 흐름</div>
              <div className="space-y-1" data-testid="af-workflow-customs-list">
                {customs.length === 0 ? (
                  <p className="rounded-[var(--r-md)] border border-dashed border-[var(--line)] px-2.5 py-2 text-[length:var(--t-2xs)] text-[var(--fg4)]">
                    저장된 사용자 정의 흐름이 없습니다.
                  </p>
                ) : (
                  customs.map((item) => {
                    const selected = draft?.id === item.id && !draft.isNew;
                    const modelBadge = formatWorkflowDefaultBadge(
                      lookupWorkflowDefault(workflowDefaults, item.selector),
                      providerDescriptors,
                      runnerProviders,
                    );
                    return (
                      <button
                        key={item.id}
                        type="button"
                        data-testid={`af-workflow-item-${item.id}`}
                        onClick={() => selectExistingItem(item)}
                        className={cn(
                          "flex w-full flex-col gap-1 rounded-[var(--r-md)] px-2.5 py-1.5 text-left text-xs transition-colors",
                          selected
                            ? "bg-[var(--s2)] font-medium text-[var(--fg)] ring-1 ring-[var(--line-2)]"
                            : "text-[var(--fg2)] hover:bg-[var(--s2)]/60",
                        )}
                      >
                        <span className="flex w-full min-w-0 items-center justify-between gap-2">
                          <span className="min-w-0 truncate font-mono">{item.id}</span>
                          <Badge tone={item.valid ? "done" : "failed"} className="shrink-0">
                            {item.valid ? "유효" : "오류"}
                          </Badge>
                        </span>
                        {stageModelsAvailable && modelBadge && (
                          <Badge
                            tone="done"
                            data-testid={`af-workflow-item-model-${item.id}`}
                            className="max-w-full self-start break-all whitespace-normal"
                          >
                            {modelBadge}
                          </Badge>
                        )}
                      </button>
                    );
                  })
                )}
              </div>
            </div>
          </aside>

          <div className="flex min-w-0 flex-col gap-3">
            {draft && (
              <>
                <div className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--line)] pb-2.5">
                  <div className="flex min-w-0 items-center gap-2">
                    {draft.isNew ? (
                      <div className="flex items-center gap-2">
                        <label
                          htmlFor="af-workflow-id-input"
                          className="text-xs font-medium text-[var(--fg3)]"
                        >
                          흐름 이름 (ID)
                        </label>
                        <Input
                          id="af-workflow-id-input"
                          data-testid="af-workflow-id-input"
                          value={draft.id}
                          onChange={(e) => setDraft({ ...draft, id: e.target.value })}
                          className="h-7 w-48 font-mono text-xs"
                          placeholder="custom-flow"
                        />
                      </div>
                    ) : (
                      <div className="flex items-center gap-2">
                        <span className="font-semibold text-[var(--fg)]">
                          {activeItem?.label ?? draft.id}
                        </span>
                        <Badge tone={draft.readOnly ? "idle" : "done"}>
                          {draft.readOnly ? "읽기 전용" : "편집 가능"}
                        </Badge>
                      </div>
                    )}
                  </div>

                  <div className="seg" role="tablist" aria-label="작업 흐름 편집 보기">
                    <button
                      type="button"
                      role="tab"
                      aria-selected={activeTab === "stages"}
                      aria-disabled={parsed !== null && !parsed.ok}
                      data-testid="af-workflow-tab-stages"
                      onClick={() => switchTab("stages")}
                      className={cn(
                        activeTab === "stages" &&
                          "bg-[var(--s2)] font-semibold text-[var(--fg)] [box-shadow:inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line)]",
                        parsed !== null && !parsed.ok && "opacity-55",
                      )}
                    >
                      단계 구성
                    </button>
                    <button
                      type="button"
                      role="tab"
                      aria-selected={activeTab === "yaml"}
                      data-testid="af-workflow-tab-yaml"
                      onClick={() => switchTab("yaml")}
                      className={cn(
                        activeTab === "yaml" &&
                          "bg-[var(--s2)] font-semibold text-[var(--fg)] [box-shadow:inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line)]",
                      )}
                    >
                      YAML 원문
                    </button>
                  </div>
                </div>

                {(tabLockError || (parsed && !parsed.ok)) && (
                  <div
                    role="alert"
                    data-testid="af-workflow-yaml-syntax-error"
                    className="flex items-start gap-2 rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,var(--s1))] px-3 py-2 text-xs text-[var(--failed)]"
                  >
                    <AlertTriangle className="mt-0.5 size-4 shrink-0" />
                    <span>
                      {tabLockError ??
                        (parsed && !parsed.ok
                          ? parsed.line
                            ? `${parsed.line}번째 줄 YAML 문법 오류: ${parsed.error}`
                            : `YAML 문법 오류: ${parsed.error}`
                          : "")}
                    </span>
                  </div>
                )}

                {conflictSha !== undefined && (
                  <div
                    role="alert"
                    data-testid="af-workflow-conflict-banner"
                    className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--needs)_42%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] px-3 py-2 text-xs text-[var(--fg2)]"
                  >
                    <span>
                      다른 곳에서 이 파일이 변경되어 저장하지 못했습니다. 최신 내용을 불러온 뒤 다시
                      저장해 주세요.
                    </span>
                    <Button
                      size="sm"
                      variant="outline"
                      data-testid="af-workflow-conflict-reload"
                      onClick={() => void handleRefresh()}
                    >
                      <RefreshCw className="mr-1 size-3" />
                      새로고침
                    </Button>
                  </div>
                )}

                {checkResult && (
                  <div
                    role={checkResult.ok ? "status" : "alert"}
                    data-testid="af-workflow-check-result"
                    className={cn(
                      "space-y-2 rounded-[var(--r-md)] border px-3 py-2.5 text-xs",
                      checkResult.ok
                        ? "border-[color-mix(in_oklch,var(--done)_35%,transparent)] bg-[color-mix(in_oklch,var(--done)_8%,var(--s1))] text-[var(--fg)]"
                        : "border-[color-mix(in_oklch,var(--failed)_38%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,var(--s1))] text-[var(--fg)]",
                    )}
                  >
                    {checkResult.ok ? (
                      <div className="flex items-center gap-2 font-medium text-[var(--done)]">
                        <CheckCircle2 className="size-4 shrink-0" />
                        <span>검사를 통과했습니다. ({checkResult.nodes?.length ?? 0}단계)</span>
                      </div>
                    ) : (
                      <div className="space-y-1.5">
                        <div className="font-medium text-[var(--failed)]">
                          작업 흐름 검사에서 수정이 필요한 항목이 발견되었습니다.
                        </div>
                        {formattedFindings.map(({ finding, formatted }) => (
                          <div
                            key={formatted.detail}
                            className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-sm)] bg-[var(--s1)]/70 px-2.5 py-1.5"
                          >
                            <span>{formatted.summary}</span>
                            {formatted.isCycle && !draft.readOnly && (
                              <Button
                                type="button"
                                size="sm"
                                variant="outline"
                                data-testid="af-workflow-fix-cycle"
                                className="h-6 px-2 text-2xs"
                                onClick={() => handleApplyCycleFix(finding)}
                              >
                                <Wrench className="mr-1 size-3" />
                                반복 허용 켜기
                              </Button>
                            )}
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                )}

                {activeTab === "stages" && parsed && parsed.ok ? (
                  <div className="space-y-4">
                    <div className="grid grid-cols-1 gap-3 lg:grid-cols-[1fr_300px]">
                      <div className="space-y-2" data-testid="af-workflow-stages">
                        <div className="flex items-center justify-between">
                          <span className="text-xs font-medium text-[var(--fg2)]">
                            실행 단계 ({parsed.doc.stages.length}단계)
                          </span>
                          <span className="text-[length:var(--t-2xs)] text-[var(--fg4)]">
                            완료 방식:{" "}
                            {formatDispositionLabel(
                              parsed.doc.stages.find((s) => s.kind === "done")?.disposition ??
                                undefined,
                            )}
                          </span>
                        </div>
                        <div className="space-y-1">
                          {parsed.doc.stages.map((stage, idx) => {
                            const selected = selectedStage?.name === stage.name;
                            return (
                              <div key={stage.name} className="flex flex-col items-stretch">
                                <div
                                  data-testid={`af-workflow-stage-${stage.name}`}
                                  className={cn(
                                    "flex items-center justify-between gap-2 rounded-[var(--r-md)] border px-3 py-2 text-xs transition-colors",
                                    selected
                                      ? "border-[var(--ember)] bg-[var(--s2)] shadow-[var(--lift-1)]"
                                      : "border-[var(--line)] bg-[var(--sunk)] hover:bg-[var(--s2)]/60",
                                  )}
                                >
                                  <button
                                    type="button"
                                    onClick={() => setSelectedStageName(stage.name)}
                                    className="min-w-0 flex-1 text-left"
                                  >
                                    <div className="flex flex-wrap items-center gap-1.5">
                                      <span className="chip t-3xs py-0 font-mono">{idx + 1}</span>
                                      <span className="font-medium text-[var(--fg)]">
                                        {formatStageKindLabel(stage.kind)}
                                      </span>
                                      <span className="font-mono text-[length:var(--t-2xs)] text-[var(--fg4)]">
                                        {stage.name}
                                      </span>
                                      {parsed.doc.entry === stage.name && (
                                        <Badge tone="running">시작</Badge>
                                      )}
                                      {stage.collector && <Badge tone="needs">반복 허용</Badge>}
                                      {stage.kind === "review" && reviewStageSummary && (
                                        <span
                                          data-testid="af-review-stage-summary"
                                          className="text-[length:var(--t-2xs)] text-[var(--fg3)]"
                                        >
                                          {reviewStageSummary}
                                        </span>
                                      )}
                                    </div>
                                  </button>
                                  {!draft.readOnly && (
                                    <div className="flex shrink-0 items-center gap-1">
                                      <Button
                                        type="button"
                                        size="icon-sm"
                                        variant="ghost"
                                        disabled={idx === 0}
                                        aria-label={`${stage.name} 위로 이동`}
                                        data-testid={`af-stage-up-${stage.name}`}
                                        onClick={() => moveStage(idx, -1)}
                                      >
                                        <ArrowUp className="size-3.5" />
                                      </Button>
                                      <Button
                                        type="button"
                                        size="icon-sm"
                                        variant="ghost"
                                        disabled={idx === parsed.doc.stages.length - 1}
                                        aria-label={`${stage.name} 아래로 이동`}
                                        data-testid={`af-stage-down-${stage.name}`}
                                        onClick={() => moveStage(idx, 1)}
                                      >
                                        <ArrowDown className="size-3.5" />
                                      </Button>
                                      <Button
                                        type="button"
                                        size="icon-sm"
                                        variant="ghost"
                                        disabled={parsed.doc.stages.length <= 1}
                                        aria-label={`${stage.name} 삭제`}
                                        data-testid={`af-stage-remove-${stage.name}`}
                                        onClick={() => removeStage(stage.name)}
                                      >
                                        <Trash2 className="size-3.5 text-[var(--failed)]" />
                                      </Button>
                                    </div>
                                  )}
                                </div>
                                {idx < parsed.doc.stages.length - 1 && (
                                  <div
                                    data-testid="af-stage-connector"
                                    className="flex justify-center py-0.5 text-xs text-[var(--fg4)]"
                                  >
                                    ↓
                                  </div>
                                )}
                              </div>
                            );
                          })}
                        </div>

                        {!draft.readOnly && (
                          <div className="flex items-center gap-2 pt-1">
                            <select
                              aria-label="추가할 단계 유형"
                              data-testid="af-stage-add-kind"
                              value={newStageKind}
                              onChange={(e) => setNewStageKind(e.target.value)}
                              className="in h-8 flex-1 px-2.5 text-xs outline-none focus:ring-2 focus:ring-[var(--ring)]"
                            >
                              {AF_STAGE_KIND_OPTIONS.map((opt) => (
                                <option key={opt.kind} value={opt.kind}>
                                  {opt.label}
                                </option>
                              ))}
                            </select>
                            <Button
                              type="button"
                              size="sm"
                              variant="outline"
                              data-testid="af-stage-add-btn"
                              onClick={addStage}
                            >
                              <Plus className="mr-1 size-3.5" />
                              단계 추가
                            </Button>
                          </div>
                        )}
                      </div>

                      {selectedStage && (
                        <div
                          data-testid="af-workflow-inspector"
                          className="space-y-3 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--sunk)] p-3 text-xs"
                        >
                          <div className="flex items-center justify-between border-b border-[var(--line)] pb-2">
                            <span className="font-semibold text-[var(--fg)]">
                              단계 설정 · {selectedStage.name}
                            </span>
                            {!draft.readOnly && parsed.doc.entry !== selectedStage.name && (
                              <Button
                                type="button"
                                size="sm"
                                variant="ghost"
                                className="h-6 px-2 text-2xs"
                                onClick={() =>
                                  commitDocumentEdit((doc) => ({
                                    ...doc,
                                    entry: selectedStage.name,
                                  }))
                                }
                              >
                                시작 단계로 지정
                              </Button>
                            )}
                          </div>

                          <div className="space-y-1">
                            <label
                              htmlFor="af-inspector-kind"
                              className="text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]"
                            >
                              단계 유형
                            </label>
                            <select
                              id="af-inspector-kind"
                              data-testid="af-inspector-kind"
                              disabled={draft.readOnly}
                              value={selectedStage.kind}
                              onChange={(e) => {
                                const nextKind = e.target.value;
                                const opt = AF_STAGE_KIND_OPTIONS.find((o) => o.kind === nextKind);
                                updateStage(selectedStage.name, (stage) => ({
                                  ...stage,
                                  kind: nextKind,
                                  phase: opt?.defaultPhase ?? stage.phase,
                                  scope: opt?.defaultScope ?? stage.scope,
                                  disposition:
                                    nextKind === "done" ? (stage.disposition ?? "pr") : null,
                                  minApprovals:
                                    nextKind === "review"
                                      ? (stage.minApprovals ?? DEFAULT_REVIEW_MIN_APPROVALS)
                                      : null,
                                  promptRef:
                                    nextKind === "agent_step"
                                      ? (stage.promptRef ?? "prompts/work.md")
                                      : null,
                                }));
                              }}
                              className="in h-8 w-full px-2.5 text-xs outline-none focus:ring-2 focus:ring-[var(--ring)]"
                            >
                              {stageKindChoices.map((opt) => (
                                <option key={opt.kind} value={opt.kind}>
                                  {opt.label}
                                </option>
                              ))}
                            </select>
                          </div>

                          <div className="flex items-center justify-between gap-2">
                            <div>
                              <div className="font-medium text-[var(--fg2)]">반복 허용</div>
                              <div className="text-[length:var(--t-2xs)] text-[var(--fg4)]">
                                이후 단계에서 이 단계로 되돌아올 수 있습니다.
                              </div>
                            </div>
                            <Switch
                              checked={selectedStage.collector}
                              disabled={draft.readOnly || selectedStage.kind === "done"}
                              data-testid="af-inspector-collector"
                              aria-label="반복 허용"
                              onCheckedChange={(checked) => {
                                updateStage(selectedStage.name, (stage) => ({
                                  ...stage,
                                  collector: checked,
                                  roundsMax: checked
                                    ? (stage.roundsMax ?? defaultPolicyRoundsKey(stage.kind))
                                    : null,
                                }));
                              }}
                            />
                          </div>

                          {selectedStage.collector && (
                            <div className="space-y-2 rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-2.5">
                              <div className="flex items-center justify-between gap-2">
                                <span className="font-medium text-[var(--fg2)]">
                                  최대 반복 횟수
                                </span>
                                <label className="flex items-center gap-1.5 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                                  <input
                                    type="checkbox"
                                    disabled={draft.readOnly}
                                    data-testid="af-inspector-rounds-policy"
                                    checked={typeof selectedStage.roundsMax === "string"}
                                    onChange={(e) => {
                                      const usePolicy = e.target.checked;
                                      updateStage(selectedStage.name, (stage) => ({
                                        ...stage,
                                        roundsMax: usePolicy
                                          ? defaultPolicyRoundsKey(stage.kind)
                                          : 3,
                                      }));
                                    }}
                                  />
                                  정책 기본
                                </label>
                              </div>
                              {typeof selectedStage.roundsMax === "string" ? (
                                <div className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                                  정책 기본값 사용
                                </div>
                              ) : (
                                <Input
                                  type="number"
                                  min={1}
                                  max={10}
                                  disabled={draft.readOnly}
                                  data-testid="af-inspector-rounds-max"
                                  value={selectedStage.roundsMax ?? 3}
                                  onChange={(e) => {
                                    const num = Number.parseInt(e.target.value, 10);
                                    if (Number.isNaN(num)) return;
                                    const clamped = Math.max(1, Math.min(10, num));
                                    updateStage(selectedStage.name, (stage) => ({
                                      ...stage,
                                      roundsMax: clamped,
                                    }));
                                  }}
                                  className="h-7 text-xs"
                                />
                              )}
                            </div>
                          )}

                          {selectedStage.kind === "review" && (
                            <div className="space-y-2">
                              <AfMinApprovalsField
                                value={selectedStage.minApprovals}
                                disabled={draft.readOnly}
                                onChange={(minApprovals) =>
                                  updateStage(selectedStage.name, (stage) => ({
                                    ...stage,
                                    minApprovals,
                                  }))
                                }
                              />
                              <AfReviewPanel
                                projectId={projectId}
                                status={reviewStatus}
                                onStatusChange={setOverrideReviewStatus}
                              />
                            </div>
                          )}

                          {(selectedStage.kind === "agent_step" ||
                            selectedStage.promptRef !== null) && (
                            <div className="space-y-1">
                              <label
                                htmlFor="af-inspector-prompt-ref"
                                className="text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]"
                              >
                                안내 문서 경로
                              </label>
                              <Input
                                id="af-inspector-prompt-ref"
                                disabled={draft.readOnly}
                                data-testid="af-inspector-prompt-ref"
                                value={selectedStage.promptRef ?? ""}
                                placeholder="prompts/work.md"
                                onChange={(e) => {
                                  const val = e.target.value;
                                  updateStage(selectedStage.name, (stage) => ({
                                    ...stage,
                                    promptRef: val.trim().length > 0 ? val : null,
                                  }));
                                }}
                                className="h-7 font-mono text-xs"
                              />
                            </div>
                          )}

                          {selectedStage.kind === "done" && (
                            <div className="space-y-1">
                              <label
                                htmlFor="af-inspector-disposition"
                                className="text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]"
                              >
                                완료 결과 형태
                              </label>
                              <select
                                id="af-inspector-disposition"
                                disabled={draft.readOnly}
                                data-testid="af-inspector-disposition"
                                value={selectedStage.disposition ?? "pr"}
                                onChange={(e) => {
                                  const nextDisp = e.target.value as AfCompositionDisposition;
                                  updateStage(selectedStage.name, (stage) => ({
                                    ...stage,
                                    disposition: nextDisp,
                                  }));
                                }}
                                className="in h-8 w-full px-2.5 text-xs outline-none focus:ring-2 focus:ring-[var(--ring)]"
                              >
                                <option value="pr">PR 완료</option>
                                <option value="report">보고서 완료</option>
                              </select>
                            </div>
                          )}

                          {selectedStage.kind !== "done" && (
                            <div className="space-y-2 border-t border-[var(--line)] pt-2">
                              <div className="font-medium text-[var(--fg2)]">결과별 다음 단계</div>
                              {Object.entries(selectedStage.routes).length === 0 ? (
                                <p className="text-[length:var(--t-2xs)] text-[var(--fg4)]">
                                  연결된 분기 경로가 없습니다.
                                </p>
                              ) : (
                                <div className="space-y-1.5">
                                  {Object.entries(selectedStage.routes).map(([key, target]) => (
                                    <div key={key} className="flex items-center gap-1.5">
                                      <span className="w-28 shrink-0 truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                                        {formatRouteKeyLabel(key)}
                                      </span>
                                      <select
                                        aria-label={`${selectedStage.name} ${key} 다음 단계`}
                                        disabled={draft.readOnly}
                                        data-testid={`af-inspector-route-${key}`}
                                        value={target}
                                        onChange={(e) => {
                                          const nextTarget = e.target.value;
                                          updateStage(selectedStage.name, (stage) => ({
                                            ...stage,
                                            routes: {
                                              ...stage.routes,
                                              [key]: nextTarget,
                                            },
                                          }));
                                        }}
                                        className="in h-7 flex-1 px-2 text-xs outline-none focus:ring-2 focus:ring-[var(--ring)]"
                                      >
                                        {parsed.doc.stages.map((candidate) => (
                                          <option key={candidate.name} value={candidate.name}>
                                            {candidate.name} ({formatStageKindLabel(candidate.kind)}
                                            )
                                          </option>
                                        ))}
                                        <option value="@blocked">작업 중단</option>
                                      </select>
                                      {!draft.readOnly && (
                                        <Button
                                          type="button"
                                          size="icon-sm"
                                          variant="ghost"
                                          aria-label={`${key} 경로 제거`}
                                          onClick={() =>
                                            updateStage(selectedStage.name, (stage) => {
                                              const nextRoutes = { ...stage.routes };
                                              delete nextRoutes[key];
                                              return { ...stage, routes: nextRoutes };
                                            })
                                          }
                                        >
                                          <Trash2 className="size-3" />
                                        </Button>
                                      )}
                                    </div>
                                  ))}
                                </div>
                              )}
                              {!draft.readOnly && (
                                <div className="flex items-center gap-1.5 pt-1">
                                  <select
                                    aria-label="추가할 결과 키"
                                    value={newRouteKey}
                                    onChange={(e) => setNewRouteKey(e.target.value)}
                                    className="in h-7 flex-1 px-2 text-[length:var(--t-2xs)] outline-none focus:ring-2 focus:ring-[var(--ring)]"
                                  >
                                    {AF_OUTCOME_KEY_OPTIONS.map((opt) => (
                                      <option key={opt.key} value={opt.key}>
                                        {opt.label}
                                      </option>
                                    ))}
                                  </select>
                                  <Button
                                    type="button"
                                    size="sm"
                                    variant="outline"
                                    className="h-7 px-2 text-2xs"
                                    onClick={() => {
                                      const fallbackTarget =
                                        parsed.doc.stages.find((s) => s.name !== selectedStage.name)
                                          ?.name ?? "@blocked";
                                      updateStage(selectedStage.name, (stage) => ({
                                        ...stage,
                                        routes: {
                                          ...stage.routes,
                                          [newRouteKey]:
                                            stage.routes[newRouteKey] ?? fallbackTarget,
                                        },
                                      }));
                                    }}
                                  >
                                    경로 추가
                                  </Button>
                                </div>
                              )}
                            </div>
                          )}
                        </div>
                      )}
                    </div>

                    {stageModelsAvailable && (
                      <div
                        data-testid="af-workflow-model-summary"
                        className="space-y-3 rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--sunk)] p-3"
                      >
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <div className="flex items-center gap-2">
                            <span
                              data-testid="af-wf-default-title"
                              className="text-xs font-semibold text-[var(--fg)]"
                            >
                              {draft.isNew
                                ? draft.id.trim() || "새 흐름"
                                : (activeItem?.label ?? draft.id)}{" "}
                              기본 모델
                            </span>
                            {formatWorkflowDefaultBadge(
                              savedFlowDefault,
                              providerDescriptors,
                              runnerProviders,
                            ) ? (
                              <Badge tone="done" data-testid="af-wf-default-active-badge">
                                {formatWorkflowDefaultBadge(
                                  savedFlowDefault,
                                  providerDescriptors,
                                  runnerProviders,
                                )}
                              </Badge>
                            ) : (
                              <Badge tone="idle" data-testid="af-wf-default-active-badge">
                                기본값 따름
                              </Badge>
                            )}
                          </div>
                          <div className="flex flex-wrap items-center gap-1.5">
                            <Button
                              type="button"
                              size="sm"
                              variant="outline"
                              disabled={!selectedFlowKey || modelDefaultMutation.isPending}
                              data-testid="af-wf-default-reset"
                              className="h-7 px-2 text-2xs"
                              onClick={() => {
                                if (!selectedFlowKey) return;
                                modelDefaultMutation.mutate({
                                  entries: { [selectedFlowKey]: null },
                                  scope: "single",
                                });
                              }}
                            >
                              <RotateCcw className="mr-1 size-3" />
                              초기화
                            </Button>
                            <Button
                              type="button"
                              size="sm"
                              variant="outline"
                              disabled={allFlowKeys.length === 0 || modelDefaultMutation.isPending}
                              data-testid="af-wf-default-apply-all"
                              className="h-7 px-2 text-2xs"
                              onClick={() => {
                                if (allFlowKeys.length === 0) return;
                                const payload = buildDraftModelDefaultPayload();
                                const entries: Record<string, AfWorkflowModelDefault | null> = {};
                                for (const key of allFlowKeys) {
                                  entries[key] = payload;
                                }
                                modelDefaultMutation.mutate({ entries, scope: "all" });
                              }}
                            >
                              모든 흐름에 적용
                            </Button>
                            <Button
                              type="button"
                              size="sm"
                              variant="default"
                              disabled={!selectedFlowKey || modelDefaultMutation.isPending}
                              data-testid="af-wf-default-save"
                              className="h-7 bg-[var(--action)] px-2.5 text-2xs text-[var(--action-ink)] hover:bg-[color-mix(in_oklch,var(--action)_90%,var(--bg))]"
                              onClick={() => {
                                if (!selectedFlowKey) return;
                                modelDefaultMutation.mutate({
                                  entries: { [selectedFlowKey]: buildDraftModelDefaultPayload() },
                                  scope: "single",
                                });
                              }}
                            >
                              <Save className="mr-1 size-3" />이 흐름만 저장
                            </Button>
                          </div>
                        </div>

                        <p
                          data-testid="af-wf-model-priority-summary"
                          className="text-[length:var(--t-2xs)] text-[var(--fg3)]"
                        >
                          {AF_MODEL_PRIORITY_SUMMARY}
                        </p>

                        <div className="space-y-2">
                          <div className="space-y-1">
                            <span className="text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]">
                              프로바이더
                            </span>
                            <div className="flex flex-wrap gap-1.5">
                              {workflowProviderChoices.map((opt) => {
                                const active = defaultProviderChoice === opt.id;
                                return (
                                  <button
                                    key={opt.id}
                                    type="button"
                                    data-testid={`af-wf-default-provider-${opt.id}`}
                                    data-inherited-provider={
                                      opt.id === "follow" ? inheritedFollowProvider : undefined
                                    }
                                    onClick={() => {
                                      const nextEffective =
                                        opt.id === "follow"
                                          ? inheritedFollowProvider || null
                                          : opt.id;
                                      setDefaultProviderChoice(opt.id);
                                      if (nextEffective !== effectiveDefaultProviderId) {
                                        setDefaultModelId("");
                                        setDefaultEffort("");
                                      }
                                      setModelDefaultDirty(true);
                                    }}
                                    className={cn(
                                      "rounded-[var(--r-md)] border px-2.5 py-1 text-xs transition-colors",
                                      active
                                        ? "border-[var(--ember)] bg-[var(--s2)] font-medium text-[var(--fg)]"
                                        : "border-[var(--line)] bg-[var(--s1)] text-[var(--fg2)] hover:bg-[var(--s2)]/70",
                                    )}
                                  >
                                    {opt.label}
                                  </button>
                                );
                              })}
                            </div>
                            <p
                              data-testid="af-wf-provider-scope-hint"
                              className="text-[length:var(--t-2xs)] text-[var(--fg3)]"
                            >
                              코딩 작업 흐름(af)은 서버가 코딩 위임을 허용한 프로바이더로
                              실행됩니다.
                            </p>
                            {workflowProviderBlock && (
                              <p
                                role="alert"
                                data-testid={
                                  defaultProviderChoice === "follow" &&
                                  workflowProviderBlock.code === "unsupported_af_coding_provider"
                                    ? "af-wf-provider-agy-warning"
                                    : "af-wf-provider-blocked"
                                }
                                data-block-code={workflowProviderBlock.code}
                                data-provider={workflowProviderBlock.provider}
                                className="mt-[var(--s1u)] text-[length:var(--t-2xs)] text-[var(--refusal)]"
                              >
                                {workflowProviderBlock.title}: {workflowProviderBlock.reason}
                              </p>
                            )}
                          </div>

                          <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                            <div className="space-y-1">
                              <label
                                htmlFor="af-wf-default-model"
                                className="text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]"
                              >
                                기본 모델
                              </label>
                              <select
                                id="af-wf-default-model"
                                data-testid="af-wf-default-model-select"
                                value={defaultModelId}
                                onChange={(e) => {
                                  const next = e.target.value;
                                  setDefaultModelId(next);
                                  setDefaultEffort(
                                    next
                                      ? clampAfEffortForModel(
                                          defaultModelOptions,
                                          next,
                                          defaultEffort,
                                        )
                                      : "",
                                  );
                                  setModelDefaultDirty(true);
                                }}
                                className="in h-8 w-full px-2.5 text-xs outline-none focus:ring-2 focus:ring-[var(--ring)]"
                              >
                                <option value="">기본값 따름</option>
                                {hasCustomDefaultModel && (
                                  <option value={defaultModelId}>{defaultModelId}</option>
                                )}
                                {defaultModelOptions.map((model) => (
                                  <option key={model.id} value={model.id}>
                                    {model.label}
                                  </option>
                                ))}
                              </select>
                            </div>

                            <div className="space-y-1">
                              <label
                                htmlFor="af-wf-default-effort"
                                className="text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]"
                              >
                                추론 강도
                              </label>
                              <select
                                id="af-wf-default-effort"
                                data-testid="af-wf-default-effort-select"
                                disabled={!defaultModelId || defaultEffortOptions.length === 0}
                                value={effectiveDefaultEffort}
                                onChange={(e) => {
                                  setDefaultEffort(e.target.value);
                                  setModelDefaultDirty(true);
                                }}
                                className="in h-8 w-full px-2.5 text-xs outline-none focus:ring-2 focus:ring-[var(--ring)] disabled:opacity-50"
                              >
                                <option value="">
                                  {defaultModelId ? "기본값 따름" : "모델 선택 시 지정 가능"}
                                </option>
                                {defaultEffortOptions.map((effort) => (
                                  <option key={effort} value={effort}>
                                    {EFFORT_LABELS[effort] ?? effort}
                                  </option>
                                ))}
                              </select>
                            </div>
                          </div>
                        </div>

                        <div
                          data-testid="af-wf-defaults-overview"
                          className="space-y-1.5 rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)]/70 p-2.5"
                        >
                          <div className="text-[length:var(--t-2xs)] font-medium text-[var(--fg2)]">
                            흐름별 적용 현황
                          </div>
                          <div className="flex flex-wrap gap-1.5">
                            {allItems.map((item) => {
                              const itemBadge = formatWorkflowDefaultBadge(
                                lookupWorkflowDefault(workflowDefaults, item.selector),
                                providerDescriptors,
                                runnerProviders,
                              );
                              const active = draft.id === item.id && !draft.isNew;
                              return (
                                <button
                                  key={`overview-${item.id}`}
                                  type="button"
                                  data-testid={`af-wf-overview-item-${item.id}`}
                                  onClick={() => selectExistingItem(item)}
                                  className={cn(
                                    "inline-flex items-center gap-1.5 rounded-[var(--r-md)] border px-2 py-1 text-[length:var(--t-2xs)] transition-colors",
                                    active
                                      ? "border-[var(--ember)] bg-[var(--s2)] font-medium text-[var(--fg)]"
                                      : "border-[var(--line)] bg-[var(--s1)] text-[var(--fg2)] hover:bg-[var(--s2)]/70",
                                  )}
                                >
                                  <span>{item.label}</span>
                                  <Badge
                                    tone={itemBadge ? "done" : "idle"}
                                    data-testid={`af-wf-overview-badge-${item.id}`}
                                  >
                                    {itemBadge ?? "기본값 따름"}
                                  </Badge>
                                </button>
                              );
                            })}
                          </div>
                        </div>

                        <details className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)]/70 px-2.5 py-2 text-xs">
                          <summary className="cursor-pointer select-none font-medium text-[var(--fg3)] hover:text-[var(--fg)]">
                            역할별 폴백 우선순위 요약
                          </summary>
                          <div className="mt-2">
                            <Table>
                              <TableHeader>
                                <TableRow>
                                  <TableHead>프로바이더</TableHead>
                                  <TableHead>모델</TableHead>
                                  <TableHead>역할</TableHead>
                                </TableRow>
                              </TableHeader>
                              <TableBody>
                                {modelSummaryRows.map((row) => (
                                  <TableRow key={`${row.role}:${row.provider}:${row.model}`}>
                                    <TableCell className="text-xs">{row.provider}</TableCell>
                                    <TableCell className="font-mono text-xs">{row.model}</TableCell>
                                    <TableCell className="text-xs text-[var(--fg2)]">
                                      {row.role}
                                    </TableCell>
                                  </TableRow>
                                ))}
                              </TableBody>
                            </Table>
                          </div>
                        </details>
                      </div>
                    )}
                  </div>
                ) : (
                  <div className="flex flex-col overflow-hidden rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--sunk)]">
                    <div
                      data-testid="af-yaml-header"
                      className="flex flex-wrap items-center justify-between gap-2 border-b border-[var(--line)] bg-[var(--s2)] px-3 py-2 text-xs"
                    >
                      <div className="flex items-center gap-2">
                        <FileCode2 className="size-3.5 text-[var(--fg3)]" />
                        <span className="font-mono font-medium text-[var(--fg)]">
                          {draft.id}.yaml
                        </span>
                        <Badge tone={draft.readOnly ? "idle" : "done"}>
                          {draft.readOnly ? "읽기 전용" : "편집 가능"}
                        </Badge>
                        <span className="text-[length:var(--t-2xs)] text-[var(--fg4)]">
                          {lineCount}줄
                        </span>
                      </div>
                      <span className="font-mono text-[length:var(--t-2xs)] text-[var(--fg3)]">
                        {draft.relPath ?? `.agent-flow/compositions/${draft.id}.yaml`}
                      </span>
                    </div>
                    <div className="flex max-h-85 min-h-65 overflow-auto">
                      <div
                        aria-hidden="true"
                        data-testid="af-yaml-line-numbers"
                        className="select-none border-r border-[var(--line)] bg-[var(--s2)]/40 px-2.5 py-2 text-right font-mono text-[length:var(--t-2xs)] leading-5 text-[var(--fg4)]"
                      >
                        {Array.from({ length: rawYamlLines.length }, (_v, n) => n + 1).map(
                          (lineNo) => (
                            <div key={`ln-${lineNo}`}>{lineNo}</div>
                          ),
                        )}
                      </div>
                      <Textarea
                        aria-label="YAML 원문"
                        data-testid="af-workflow-yaml-textarea"
                        readOnly={draft.readOnly}
                        value={draft.rawYaml}
                        onChange={(e) => {
                          setDraft({ ...draft, rawYaml: e.target.value });
                          setTabLockError(null);
                        }}
                        className="min-h-65 flex-1 resize-none rounded-none border-0 bg-transparent px-3 py-2 font-mono text-xs leading-5 focus-visible:ring-0"
                      />
                    </div>
                  </div>
                )}

                <details
                  data-diagnostics-drawer="true"
                  data-testid="af-workflow-diagnostics"
                  className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] px-3 py-2 text-xs"
                >
                  <summary className="cursor-pointer select-none font-semibold text-[var(--fg3)] hover:text-[var(--fg)]">
                    문제 해결 정보
                  </summary>
                  <div className="mt-2 space-y-1 border-t border-[var(--line)] pt-2 font-mono text-[length:var(--t-2xs)] text-[var(--fg2)]">
                    <div>id: {draft.id}</div>
                    <div>selector: {draft.selector}</div>
                    <div>path: {activeYamlPath}</div>
                    <div>sha256: {draft.expectedSha256 ?? "unsaved"}</div>
                    {checkResult?.digestExpanded && (
                      <div>digestExpanded: {checkResult.digestExpanded}</div>
                    )}
                    {checkResult?.fuelBound !== undefined && (
                      <div>fuelBound: {checkResult.fuelBound}</div>
                    )}
                    {formattedFindings.map(({ formatted }) => (
                      <div
                        key={`diag-${formatted.detail}`}
                        className="break-all text-[var(--failed)]"
                      >
                        {formatted.detail}
                      </div>
                    ))}
                  </div>
                </details>
              </>
            )}
          </div>
        </div>

        <DialogFooter className="flex-wrap items-center justify-between gap-2 sm:justify-between">
          <div className="flex flex-wrap items-center gap-2">
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={compositionsQuery.isFetching || busy}
              data-testid="af-workflow-refresh"
              onClick={() => void handleRefresh()}
            >
              <RefreshCw className="mr-1 size-3.5" />
              새로고침
            </Button>
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={!draft || busy}
              data-testid="af-workflow-check"
              onClick={() => {
                if (!draft) return;
                checkMutation.mutate(updateYamlIdPreservingDocument(draft.rawYaml, draft.id));
              }}
            >
              <CheckCircle2 className="mr-1 size-3.5" />
              검사
            </Button>
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={!draft || draft.readOnly || draft.isNew || busy}
              data-testid="af-workflow-delete"
              className="text-[var(--failed)] hover:text-[var(--failed)]"
              onClick={() => {
                if (!draft || draft.readOnly || draft.isNew) return;
                deleteMutation.mutate(draft.id);
              }}
            >
              <Trash2 className="mr-1 size-3.5" />
              삭제
            </Button>
          </div>
          <div className="flex items-center gap-2">
            <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
              닫기
            </Button>
            <Button
              type="button"
              disabled={!draft || draft.readOnly || busy}
              data-testid="af-workflow-save"
              className="bg-[var(--action)] text-[var(--action-ink)] shadow-[var(--lift-1)] hover:bg-[color-mix(in_oklch,var(--action)_90%,var(--bg))]"
              onClick={() => {
                if (!draft || draft.readOnly) return;
                saveMutation.mutate(draft);
              }}
            >
              <Save className="mr-1 size-3.5" />
              저장
            </Button>
          </div>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

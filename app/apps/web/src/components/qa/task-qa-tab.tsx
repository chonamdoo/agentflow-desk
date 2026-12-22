import type { AfPr, QaAttempt, QaPlatform, QaRequest } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertCircle,
  Check,
  Clock,
  HelpCircle,
  Info,
  Loader2,
  Plus,
  RotateCcw,
  ShieldCheck,
  Smartphone,
  Wifi,
  WifiOff,
  X,
} from "lucide-react";
import { type CSSProperties, useId, useMemo, useState } from "react";
import { QaEvidencePanel } from "@/components/harness-progress";
import { useClient } from "@/lib/api";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { MobileDeviceInspector } from "./mobile-device-inspector";
import { QaEvidenceViewer, type SelectedEvidenceTarget } from "./qa-evidence-viewer";
import {
  canMutateQaSession,
  createQaRequestId,
  evaluateQaOverallVerdict,
  formatQaNodeSummary,
  formatQaPlatformList,
  hasOnlineQaNode,
  hasOnlineQaNodesForAll,
  matchingQaNodes,
  QA_BINDING_LINKS,
  QA_SUITE_OPTIONS,
  QA_VERDICT_LABELS,
  type QaNodeAvailability,
  type QaOverallVerdict,
  type QaSessionScope,
  REAL_DEVICE_MANUAL_CHECKS,
  resolveCancelNotice,
  resolveRunPrCommit,
  shortSha,
  supportedQaPlatforms,
} from "./qa-helpers";
import { QaLocalSessionsPanel } from "./qa-local-sessions-panel";
import { QaPlatformCard } from "./qa-platform-card";

export interface TaskQaTabProps {
  readonly projectId: string;
  readonly afRun: string;
  readonly prs?: readonly AfPr[];
  readonly sessionScope?: QaSessionScope | null;
  readonly draftBotNote?: string | null;
}

function overallTone(verdict: QaOverallVerdict): {
  readonly tone?: string;
  readonly open?: boolean;
  readonly subtitle: string;
} {
  if (verdict === "PASS") {
    return {
      tone: "var(--done)",
      subtitle: "필수 플랫폼 최신 시도가 모두 통과했습니다 · 병합·완료 승인 아님",
    };
  }
  if (verdict === "FAIL") {
    return {
      tone: "var(--failed)",
      subtitle:
        "하나 이상의 필수 플랫폼이 실패했습니다 — 하나라도 통과가 아니면 전체 통과가 아닙니다",
    };
  }
  if (verdict === "BLOCKED") {
    return {
      tone: "var(--refusal)",
      subtitle: "필수 플랫폼 중 판정할 수 없는 항목이 있습니다 — 전체 통과가 아닙니다",
    };
  }
  if (verdict === "unknown") {
    return {
      open: true,
      subtitle: "실행 상태를 확인하지 못한 플랫폼이 있습니다. 아직 끝난 작업이 아닙니다",
    };
  }
  return {
    tone: "var(--idle)",
    subtitle: "필수 플랫폼 결과를 기다리고 있습니다",
  };
}

function OverallVerdictIcon({ verdict }: { readonly verdict: QaOverallVerdict }) {
  if (verdict === "PASS") return <Check className="size-3.5" />;
  if (verdict === "FAIL") return <X className="size-3.5" />;
  if (verdict === "BLOCKED") return <AlertCircle className="size-3.5" />;
  if (verdict === "unknown") return <HelpCircle className="size-3.5" />;
  return <Clock className="size-3.5" />;
}

const QA_ACTIVE_POLL_INTERVAL_MS = 2_000;
const QA_NODE_POLL_INTERVAL_MS = 15_000;
const QA_NODE_REQUEST_TIMEOUT_MS = 8_000;
const QA_NODE_FRESH_GRACE_MS = 1_000;
const QA_NODE_FRESH_MS =
  QA_NODE_POLL_INTERVAL_MS + QA_NODE_REQUEST_TIMEOUT_MS + QA_NODE_FRESH_GRACE_MS;

async function requestWithQaNodeTimeout<T>(
  querySignal: AbortSignal,
  request: (signal: AbortSignal) => Promise<T>,
): Promise<T> {
  const abortReason = () => querySignal.reason ?? new DOMException("Aborted", "AbortError");
  if (querySignal.aborted) throw abortReason();
  const controller = new AbortController();
  let abortRequest = () => {};
  let timer: ReturnType<typeof setTimeout> | undefined;
  const interruption = new Promise<never>((_resolve, reject) => {
    timer = setTimeout(() => {
      const timeoutError = new Error("QA 노드 응답이 8초 안에 오지 않았습니다");
      timeoutError.name = "TimeoutError";
      reject(timeoutError);
      controller.abort();
    }, QA_NODE_REQUEST_TIMEOUT_MS);
    abortRequest = () => {
      const reason = abortReason();
      reject(reason);
      controller.abort(reason);
    };
  });
  querySignal.addEventListener("abort", abortRequest, { once: true });
  try {
    return await Promise.race([request(controller.signal), interruption]);
  } finally {
    clearTimeout(timer);
    querySignal.removeEventListener("abort", abortRequest);
  }
}

function isAttemptActive(attempt: QaAttempt): boolean {
  return attempt.state === "queued" || attempt.state === "leased" || attempt.state === "running";
}

function hasUnfinishedQaWork(requests: readonly QaRequest[]): boolean {
  return requests.some(
    (req) =>
      (req.state === "approved" && req.attempts.length === 0) || req.attempts.some(isAttemptActive),
  );
}

function QaRequestCreateCard({
  title,
  testId,
  prCommit,
  selectedSuiteId,
  onSelectSuite,
  selectedPlatforms,
  onTogglePlatform,
  canMutate,
  canStartSelectedPlatforms,
  pendingCreate,
  onCreate,
  onCancel,
}: {
  readonly title: string;
  readonly testId: string;
  readonly prCommit: ReturnType<typeof resolveRunPrCommit>;
  readonly selectedSuiteId: string;
  readonly onSelectSuite: (suiteId: string) => void;
  readonly selectedPlatforms: readonly QaPlatform[];
  readonly onTogglePlatform: (platform: QaPlatform) => void;
  readonly canMutate: boolean;
  readonly canStartSelectedPlatforms: boolean;
  readonly pendingCreate: boolean;
  readonly onCreate: () => void;
  readonly onCancel?: () => void;
}) {
  return (
    <div className="space-y-3" data-testid={testId}>
      <div className="card rise flex flex-col items-center gap-3 px-5 py-7 text-center">
        <Smartphone className="size-5 text-[var(--fg3)]" />
        <div className="space-y-1">
          <p className="t-title text-[var(--fg)]">{title}</p>
          <p className="t-2xs ink3 max-w-md">
            후보 빌드를 전용 Android AVD와 iOS Simulator에 올려 고정 테스트를 돌립니다. 결과는 이
            탭으로 돌아옵니다.
          </p>
        </div>

        {prCommit && (
          <dl className="kv w-full max-w-md rounded-[var(--r-md)] bg-[var(--sunk)] px-3.5 py-2.5 text-left [box-shadow:inset_0_0_0_1px_var(--line)]">
            <dt>대상 커밋</dt>
            <dd className="text-[var(--fg)]" data-testid="qa-pr-commit-sha">
              {shortSha(prCommit.sha, 12)} (PR head)
            </dd>
            <dt>스위트</dt>
            <dd>
              <select
                aria-label="QA 스위트 선택"
                data-testid="qa-suite-select"
                value={selectedSuiteId}
                onChange={(event) => onSelectSuite(event.target.value)}
                className="in min-h-[28px] py-1"
              >
                {QA_SUITE_OPTIONS.map((suite) => (
                  <option key={suite.id} value={suite.id}>
                    {suite.label} — {suite.description}
                  </option>
                ))}
              </select>
            </dd>
            <dt>필수 플랫폼</dt>
            <dd className="flex flex-wrap gap-1.5 pt-0.5">
              {(["android", "ios"] as const).map((platform) => {
                const active = selectedPlatforms.includes(platform);
                return (
                  <button
                    key={platform}
                    type="button"
                    aria-pressed={active}
                    data-testid={`qa-create-platform-${platform}`}
                    className="chip t-3xs py-0.5"
                    onClick={() => onTogglePlatform(platform)}
                  >
                    {platform}
                  </button>
                );
              })}
            </dd>
          </dl>
        )}

        {canMutate && (
          <div className="flex flex-wrap items-center justify-center gap-2">
            <button
              type="button"
              className="btn action"
              data-testid="qa-create-btn"
              disabled={!prCommit || pendingCreate || !canStartSelectedPlatforms}
              data-pending={pendingCreate ? "true" : undefined}
              onClick={onCreate}
            >
              <Plus className="size-4" />
              <span>모바일 QA 요청 만들기</span>
            </button>
            {onCancel && (
              <button
                type="button"
                className="btn"
                data-testid="qa-create-cancel-btn"
                onClick={onCancel}
              >
                닫기
              </button>
            )}
          </div>
        )}

        <p className="t-3xs ink4">커밋은 이 작업의 PR에서 고릅니다 — 직접 입력하지 않습니다</p>
      </div>

      {!prCommit && (
        <div data-testid="qa-no-pr-notice" data-t="off" className="qbar">
          <span className="g">
            <Info className="size-4 text-[var(--fg3)]" />
          </span>
          <p className="t-2xs ink3">
            PR이 아직 없는 작업에는 요청을 만들 수 없습니다. 노드가 가져갈 커밋이 원격에 없기
            때문입니다.
          </p>
        </div>
      )}
    </div>
  );
}

export function TaskQaTab({
  projectId,
  afRun,
  prs,
  sessionScope = "local_owner",
  draftBotNote = null,
}: TaskQaTabProps) {
  const client = useClient();
  const queryClient = useQueryClient();
  const authEpoch = useComposerDraftAuthEpoch();
  const normalizedProjectId = projectId.trim();
  const normalizedAfRun = afRun.trim();
  const canMutate = canMutateQaSession(sessionScope);
  const prCommit = resolveRunPrCommit(afRun, prs);

  const [selectedRequestId, setSelectedRequestId] = useState<string | null>(null);
  const [showCreateRequest, setShowCreateRequest] = useState(false);
  const [selectedSuiteId, setSelectedSuiteId] = useState<string>(
    QA_SUITE_OPTIONS[0]?.id ?? "p0-smoke",
  );
  const [selectedPlatforms, setSelectedPlatforms] = useState<QaPlatform[]>(["android", "ios"]);
  const [attemptByPlatform, setAttemptByPlatform] = useState<Partial<Record<QaPlatform, number>>>(
    {},
  );
  const [evidenceTarget, setEvidenceTarget] = useState<SelectedEvidenceTarget | null>(null);
  const [pendingAction, setPendingAction] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const nodeQueryOwnerId = useId();
  const [nodeQueryScope, setNodeQueryScope] = useState({
    projectId: normalizedProjectId,
    authEpoch,
    generation: 0,
  });
  const nodeQueryScopeChanged =
    nodeQueryScope.projectId !== normalizedProjectId || nodeQueryScope.authEpoch !== authEpoch;
  const nodeQueryGeneration = nodeQueryScopeChanged
    ? nodeQueryScope.generation + 1
    : nodeQueryScope.generation;
  if (nodeQueryScopeChanged) {
    setNodeQueryScope({
      projectId: normalizedProjectId,
      authEpoch,
      generation: nodeQueryGeneration,
    });
    setEvidenceTarget(null);
    setActionError(null);
  }

  const qaQueryKey = ["qa", "requests", projectId, afRun] as const;

  const nodesQuery = useQuery({
    queryKey: [
      "qa",
      "nodes",
      normalizedProjectId,
      authEpoch,
      nodeQueryOwnerId,
      nodeQueryGeneration,
    ] as const,
    queryFn: ({ signal }) =>
      requestWithQaNodeTimeout(signal, (requestSignal) =>
        client.qa.listNodes({ signal: requestSignal }),
      ),
    enabled: Boolean(normalizedProjectId),
    staleTime: QA_NODE_FRESH_MS,
    gcTime: 0,
    retry: false,
    refetchInterval: QA_NODE_POLL_INTERVAL_MS,
    refetchIntervalInBackground: false,
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
    refetchOnReconnect: "always",
  });

  const nodesDataFresh = nodesQuery.dataUpdatedAt > 0 && !nodesQuery.isStale;

  const nodeAvailability: QaNodeAvailability = useMemo(() => {
    if (!normalizedProjectId) {
      return { kind: "error", message: "프로젝트를 확인할 수 없습니다" };
    }
    if (nodesQuery.isPending || (nodesQuery.isFetching && nodesQuery.isError)) {
      return { kind: "loading" };
    }
    if (nodesQuery.isError) {
      const errorMessage =
        nodesQuery.error instanceof Error && nodesQuery.error.name === "ZodError"
          ? "QA 노드 응답 형식을 확인하지 못했습니다"
          : nodesQuery.error instanceof Error && nodesQuery.error.name === "TimeoutError"
            ? "QA 노드 응답이 8초 안에 오지 않았습니다"
            : nodesQuery.error instanceof Error
              ? nodesQuery.error.message
              : "QA 노드 상태를 확인하지 못했습니다";
      return {
        kind: "error",
        message: errorMessage,
      };
    }
    if (!nodesQuery.isFetchedAfterMount || nodesQuery.isPaused || !nodesDataFresh) {
      return { kind: "loading" };
    }
    const matched = matchingQaNodes(nodesQuery.data?.nodes ?? [], normalizedProjectId);
    if (matched.length === 0) {
      return { kind: "offline" };
    }
    return {
      kind: "online",
      nodes: matched,
      platforms: supportedQaPlatforms(matched),
    };
  }, [
    normalizedProjectId,
    nodesQuery.isPending,
    nodesQuery.isFetching,
    nodesQuery.isError,
    nodesQuery.error,
    nodesQuery.isFetchedAfterMount,
    nodesQuery.isPaused,
    nodesDataFresh,
    nodesQuery.data,
  ]);

  const { data, isLoading, error } = useQuery({
    queryKey: qaQueryKey,
    queryFn: () => client.qa.listRequests({ projectId, afRun }),
    refetchInterval: (query) =>
      hasUnfinishedQaWork(query.state.data?.requests ?? []) ? QA_ACTIVE_POLL_INTERVAL_MS : false,
  });

  const evidenceQuery = useQuery({
    queryKey: ["qa", "evidence", normalizedProjectId, normalizedAfRun, authEpoch] as const,
    queryFn: ({ signal }) =>
      client.qa.listEvidence(
        {
          projectId: normalizedProjectId,
          runId: normalizedAfRun,
        },
        { signal },
      ),
    enabled: Boolean(normalizedProjectId && normalizedAfRun),
    gcTime: 0,
    retry: false,
    refetchOnMount: "always",
  });

  const requests = data?.requests ?? [];
  const activeRequest: QaRequest | null = useMemo(() => {
    if (requests.length === 0) return null;
    if (selectedRequestId) {
      return requests.find((item) => item.requestId === selectedRequestId) ?? requests[0] ?? null;
    }
    return requests[0] ?? null;
  }, [requests, selectedRequestId]);

  const updateCachedRequest = (updated: QaRequest) => {
    queryClient.setQueryData(qaQueryKey, (prev: { requests: QaRequest[] } | undefined) => {
      const list = prev?.requests ?? [];
      const exists = list.some((item) => item.requestId === updated.requestId);
      return {
        requests: exists
          ? list.map((item) => (item.requestId === updated.requestId ? updated : item))
          : [updated, ...list],
      };
    });
    setSelectedRequestId(updated.requestId);
  };

  const updateCachedAttempt = (updatedAttempt: QaAttempt) => {
    queryClient.setQueryData(qaQueryKey, (prev: { requests: QaRequest[] } | undefined) => {
      const list = prev?.requests ?? [];
      return {
        requests: list.map((req) => {
          if (req.requestId !== updatedAttempt.requestId) return req;
          const exists = req.attempts.some(
            (item) =>
              item.platform === updatedAttempt.platform && item.attempt === updatedAttempt.attempt,
          );
          return {
            ...req,
            attempts: exists
              ? req.attempts.map((item) =>
                  item.platform === updatedAttempt.platform &&
                  item.attempt === updatedAttempt.attempt
                    ? updatedAttempt
                    : item,
                )
              : [...req.attempts, updatedAttempt],
          };
        }),
      };
    });
  };

  const createMutation = useMutation({
    mutationFn: () =>
      client.qa.createRequest({
        requestId: createQaRequestId(),
        projectId,
        afRun,
        suiteId: selectedSuiteId,
        requiredPlatforms: selectedPlatforms,
      }),
    onMutate: () => {
      setActionError(null);
      setPendingAction("create");
    },
    onSuccess: (created) => {
      setShowCreateRequest(false);
      updateCachedRequest(created);
      void queryClient.invalidateQueries({ queryKey: qaQueryKey });
    },
    onError: (err) => {
      setActionError(err instanceof Error ? err.message : "QA 요청을 만들지 못했습니다.");
    },
    onSettled: () => setPendingAction(null),
  });

  const approveMutation = useMutation({
    mutationFn: (req: QaRequest) =>
      client.qa.approveRequest(req.requestId, { expectedPayloadSha256: req.payloadSha256 }),
    onMutate: () => {
      setActionError(null);
      setPendingAction("approve");
    },
    onSuccess: (approved) => {
      updateCachedRequest(approved);
      void queryClient.invalidateQueries({ queryKey: qaQueryKey });
    },
    onError: (err) => {
      setActionError(err instanceof Error ? err.message : "승인 처리에 실패했습니다.");
    },
    onSettled: () => setPendingAction(null),
  });

  const cancelMutation = useMutation({
    mutationFn: ({
      requestId,
      platform,
      attempt,
    }: {
      requestId: string;
      platform: QaPlatform;
      attempt: number;
    }) => client.qa.cancelAttempt(requestId, platform, attempt),
    onMutate: ({ platform, attempt }) => {
      setActionError(null);
      setPendingAction(`cancel:${platform}:${attempt}`);
    },
    onSuccess: (updatedAttempt) => {
      updateCachedAttempt(updatedAttempt);
      void queryClient.invalidateQueries({ queryKey: qaQueryKey });
    },
    onError: (err) => {
      setActionError(err instanceof Error ? err.message : "취소 요청에 실패했습니다.");
    },
    onSettled: () => setPendingAction(null),
  });

  const rerunMutation = useMutation({
    mutationFn: ({ requestId, platform }: { requestId: string; platform: QaPlatform }) =>
      client.qa.rerunPlatform(requestId, platform),
    onMutate: ({ platform }) => {
      setActionError(null);
      setPendingAction(`rerun:${platform}`);
    },
    onSuccess: (createdAttempt, vars) => {
      setAttemptByPlatform((prev) => {
        const next = { ...prev };
        delete next[vars.platform];
        return next;
      });
      updateCachedAttempt(createdAttempt);
      void queryClient.invalidateQueries({ queryKey: qaQueryKey });
    },
    onError: (err) => {
      setActionError(err instanceof Error ? err.message : "다시 실행 요청에 실패했습니다.");
    },
    onSettled: () => setPendingAction(null),
  });

  const togglePlatform = (platform: QaPlatform) => {
    setSelectedPlatforms((prev) => {
      if (prev.includes(platform)) {
        if (prev.length === 1) return prev;
        return prev.filter((item) => item !== platform);
      }
      return [...prev, platform];
    });
  };

  const canStartSelectedPlatforms = hasOnlineQaNodesForAll(nodeAvailability, selectedPlatforms);
  const canApproveActiveRequest =
    activeRequest !== null &&
    hasOnlineQaNodesForAll(nodeAvailability, activeRequest.requiredPlatforms);

  const handleCreate = () => {
    if (!canMutate || !prCommit || !canStartSelectedPlatforms) return;
    createMutation.mutate();
  };

  const handleApprove = (req: QaRequest) => {
    if (!canMutate || !hasOnlineQaNodesForAll(nodeAvailability, req.requiredPlatforms)) return;
    approveMutation.mutate(req);
  };

  const handleRerun = (requestId: string, platform: QaPlatform) => {
    if (!canMutate || !hasOnlineQaNode(nodeAvailability, platform)) return;
    rerunMutation.mutate({ requestId, platform });
  };

  const overallVerdict = activeRequest
    ? evaluateQaOverallVerdict(activeRequest.requiredPlatforms, activeRequest.attempts)
    : null;
  const overallStyle = overallVerdict ? overallTone(overallVerdict) : null;
  const cancelNotice = activeRequest
    ? resolveCancelNotice(activeRequest.attempts, nodeAvailability)
    : null;
  const hasBindingMismatch = Boolean(
    activeRequest?.attempts.some((item) => item.result?.code === "binding_mismatch"),
  );
  const sortedHistory = useMemo(() => {
    if (!activeRequest) return [];
    return [...activeRequest.attempts].sort((a, b) => {
      if (b.attempt !== a.attempt) return b.attempt - a.attempt;
      return a.platform.localeCompare(b.platform);
    });
  }, [activeRequest]);

  const statusBarTone =
    nodeAvailability.kind === "online"
      ? "ok"
      : nodeAvailability.kind === "loading"
        ? "wait"
        : "off";

  return (
    <div data-testid="task-qa-tab" className="space-y-4">
      <div
        data-testid="qa-node-status-bar"
        data-t={statusBarTone}
        data-node-status={nodeAvailability.kind}
        className="qbar"
      >
        <span className="g">
          {nodeAvailability.kind === "online" ? (
            <Wifi className="size-4 text-[var(--done)]" />
          ) : nodeAvailability.kind === "loading" ? (
            <Loader2 className="size-4 animate-spin text-[var(--fg3)]" />
          ) : nodeAvailability.kind === "error" ? (
            <AlertCircle className="size-4 text-[var(--failed)]" />
          ) : (
            <WifiOff className="size-4 text-[var(--fg3)]" />
          )}
        </span>
        <div className="min-w-0 flex-1">
          <p className="t-ui text-[var(--fg)]">
            {nodeAvailability.kind === "online"
              ? `QA 노드 연결됨 — ${formatQaNodeSummary(nodeAvailability.nodes)}`
              : nodeAvailability.kind === "loading"
                ? "QA 노드 연결 확인 중"
                : nodeAvailability.kind === "error"
                  ? !normalizedProjectId
                    ? "프로젝트를 확인할 수 없습니다"
                    : "QA 노드 상태를 확인하지 못했습니다"
                  : "QA 노드 오프라인"}
          </p>
          <p className="t-2xs ink3">
            {nodeAvailability.kind === "online"
              ? `${formatQaPlatformList(nodeAvailability.platforms)} · 후보 빌드를 당겨 실행합니다`
              : nodeAvailability.kind === "loading"
                ? "실행 가능한 QA 노드 연결 상태를 확인하고 있습니다"
                : nodeAvailability.kind === "error"
                  ? !normalizedProjectId
                    ? "프로젝트 정보가 없어 QA 노드를 조회할 수 없습니다"
                    : nodeAvailability.message
                  : "노드가 돌아올 때까지 새 실행을 시작하지 않습니다"}
          </p>
        </div>
        {nodeAvailability.kind === "error" && Boolean(normalizedProjectId) && (
          <button
            type="button"
            className="btn sm"
            data-testid="qa-node-retry-btn"
            onClick={() => void nodesQuery.refetch()}
          >
            <RotateCcw className="size-3" />
            <span>다시 확인</span>
          </button>
        )}
        {!canMutate && (
          <span className="chip t-3xs py-0.5" data-testid="qa-readonly-badge">
            읽기 전용 세션
          </span>
        )}
      </div>

      {actionError && (
        <div
          role="alert"
          data-testid="qa-action-error"
          className="rounded-[var(--r-lg)] border border-[color-mix(in_oklch,var(--failed)_38%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,var(--s1))] px-3.5 py-2.5 text-xs text-[var(--failed)]"
        >
          {actionError}
        </div>
      )}

      {isLoading ? (
        <div className="card p-5 text-center text-xs text-[var(--fg3)]">
          모바일 QA 기록을 불러오는 중…
        </div>
      ) : error ? (
        <div className="card p-5 text-center text-xs text-[var(--failed)]">
          {error instanceof Error ? error.message : "QA 목록을 불러오지 못했습니다."}
        </div>
      ) : !activeRequest ? (
        <QaRequestCreateCard
          title="이 작업에 모바일 QA 요청이 없습니다"
          testId="qa-empty-state"
          prCommit={prCommit}
          selectedSuiteId={selectedSuiteId}
          onSelectSuite={setSelectedSuiteId}
          selectedPlatforms={selectedPlatforms}
          onTogglePlatform={togglePlatform}
          canMutate={canMutate}
          canStartSelectedPlatforms={canStartSelectedPlatforms}
          pendingCreate={pendingAction === "create"}
          onCreate={handleCreate}
        />
      ) : (
        <div className="space-y-4">
          {(requests.length > 1 || canMutate) && (
            <div className="flex flex-wrap items-center justify-between gap-2">
              {requests.length > 1 ? (
                <div
                  className="flex flex-wrap items-center gap-1.5"
                  data-testid="qa-request-switcher"
                >
                  {requests.map((item) => (
                    <button
                      key={item.requestId}
                      type="button"
                      aria-pressed={item.requestId === activeRequest.requestId}
                      className="chip t-3xs py-0.5 font-mono"
                      onClick={() => {
                        setSelectedRequestId(item.requestId);
                        setAttemptByPlatform({});
                        setEvidenceTarget(null);
                      }}
                    >
                      {item.requestId}
                    </button>
                  ))}
                </div>
              ) : (
                <span />
              )}
              {canMutate && (
                <button
                  type="button"
                  className="btn"
                  data-testid="qa-new-request-btn"
                  onClick={() => setShowCreateRequest((open) => !open)}
                >
                  <Plus className="size-3.5" />
                  <span>{showCreateRequest ? "새 요청 닫기" : "새 QA 요청"}</span>
                </button>
              )}
            </div>
          )}

          {showCreateRequest && (
            <QaRequestCreateCard
              title="새 모바일 QA 요청 만들기"
              testId="qa-new-request-card"
              prCommit={prCommit}
              selectedSuiteId={selectedSuiteId}
              onSelectSuite={setSelectedSuiteId}
              selectedPlatforms={selectedPlatforms}
              onTogglePlatform={togglePlatform}
              canMutate={canMutate}
              canStartSelectedPlatforms={canStartSelectedPlatforms}
              pendingCreate={pendingAction === "create"}
              onCreate={handleCreate}
              onCancel={() => setShowCreateRequest(false)}
            />
          )}

          {activeRequest.state === "draft" ? (
            <section className="card rise space-y-3 p-4" data-testid="qa-draft-card">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div>
                  <p className="t-title text-[var(--fg)]">모바일 QA 요청 · 초안</p>
                  <p className="t-3xs ink4 font-mono">{activeRequest.requestId}</p>
                </div>
                <span
                  className="badge"
                  style={{ "--tone": "var(--needs)" } as CSSProperties}
                  data-testid="qa-draft-badge"
                >
                  <Clock className="size-3" />
                  승인 대기
                </span>
              </div>

              <div className="authority" data-testid="qa-draft-authority">
                <div className="ah">
                  <ShieldCheck className="size-3.5 text-[var(--fg2)]" />
                  <span>AGENTFLOW 검증 요약 · 승인하면 이 해시가 고정됩니다</span>
                </div>
                <dl className="kv">
                  <dt>run</dt>
                  <dd className="text-[var(--fg)]">
                    {activeRequest.afRun} · {activeRequest.cardKey}
                  </dd>
                  <dt>commit</dt>
                  <dd className="text-[var(--fg)]">{shortSha(activeRequest.commitSha, 12)}</dd>
                  <dt>suite</dt>
                  <dd className="text-[var(--fg)]">
                    {activeRequest.suiteId} · {activeRequest.suiteVersion}
                  </dd>
                  <dt>platforms</dt>
                  <dd className="text-[var(--fg)]">{activeRequest.requiredPlatforms.join(", ")}</dd>
                  <dt>payload sha256</dt>
                  <dd className="text-[var(--fg2)]">{shortSha(activeRequest.payloadSha256, 16)}</dd>
                </dl>
              </div>

              {draftBotNote && (
                <div className="bot-prose" data-testid="qa-draft-bot-prose">
                  <span className="bh">봇이 쓴 글 (참고용, 판정 입력 아님)</span>
                  {draftBotNote}
                </div>
              )}

              {canMutate ? (
                <div className="space-y-1.5 pt-1">
                  <button
                    type="button"
                    className="btn action"
                    data-testid="qa-approve-btn"
                    disabled={pendingAction === "approve" || !canApproveActiveRequest}
                    data-pending={pendingAction === "approve" ? "true" : undefined}
                    onClick={() => handleApprove(activeRequest)}
                  >
                    <Check className="size-4" />
                    <span>승인하고 실행</span>
                  </button>
                  <p className="t-3xs ink4">통과해도 병합·완료는 승인되지 않습니다</p>
                </div>
              ) : (
                <p className="t-2xs ink3" data-testid="qa-approve-readonly-note">
                  승인은 데스크톱 소유자 또는 표준 모바일 세션에서만 할 수 있습니다.
                </p>
              )}
            </section>
          ) : (
            <>
              {overallVerdict && overallStyle && (
                <section
                  data-testid="qa-overall-verdict"
                  data-verdict={overallVerdict}
                  className="card rise flex flex-wrap items-center gap-3 p-4"
                >
                  <span
                    data-testid="qa-overall-verdict-badge"
                    data-open={overallStyle.open ? "" : undefined}
                    style={
                      overallStyle.tone
                        ? ({ "--qt": overallStyle.tone } as CSSProperties)
                        : undefined
                    }
                    className="qv"
                  >
                    <OverallVerdictIcon verdict={overallVerdict} />
                    <span>{QA_VERDICT_LABELS[overallVerdict]}</span>
                  </span>
                  <div className="min-w-0 flex-1">
                    <p className="t-ui text-[var(--fg)]">{QA_VERDICT_LABELS[overallVerdict]}</p>
                    <p className="t-2xs ink3">{overallStyle.subtitle}</p>
                  </div>
                  <span
                    data-testid="qa-not-af-run-done"
                    className="chip t-3xs py-0.5"
                    title="QA 결과는 작업 완료나 병합 승인 입력이 아닙니다"
                  >
                    완료 판정 별개 (자동 병합 아님)
                  </span>
                </section>
              )}

              <div className="flex flex-wrap items-center justify-between gap-2 px-0.5">
                <div className="min-w-0">
                  <p className="t-ui text-[var(--fg)]">
                    모바일 QA 요청 · <span className="font-mono">{activeRequest.requestId}</span>
                  </p>
                  <p className="t-3xs ink4 font-mono">
                    커밋 {shortSha(activeRequest.commitSha, 7)} · suite {activeRequest.suiteId}{" "}
                    {activeRequest.suiteVersion} · {activeRequest.requiredPlatforms.join(", ")}
                  </p>
                </div>
              </div>

              <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                {activeRequest.requiredPlatforms.map((platform) => (
                  <QaPlatformCard
                    key={`${activeRequest.requestId}-${platform}`}
                    request={activeRequest}
                    platform={platform}
                    selectedAttemptNumber={attemptByPlatform[platform]}
                    onSelectAttempt={(targetPlatform, attempt) => {
                      setAttemptByPlatform((prev) => ({ ...prev, [targetPlatform]: attempt }));
                      setEvidenceTarget(null);
                    }}
                    onOpenArtifact={(targetPlatform, attempt, artifact) =>
                      setEvidenceTarget({
                        requestId: activeRequest.requestId,
                        platform: targetPlatform,
                        attempt,
                        artifact,
                      })
                    }
                    canMutate={canMutate}
                    canStartPlatform={hasOnlineQaNode(nodeAvailability, platform)}
                    onCancelAttempt={(targetPlatform, attempt) =>
                      cancelMutation.mutate({
                        requestId: activeRequest.requestId,
                        platform: targetPlatform,
                        attempt,
                      })
                    }
                    onRerunPlatform={(targetPlatform) =>
                      handleRerun(activeRequest.requestId, targetPlatform)
                    }
                    pendingAction={pendingAction}
                  />
                ))}
              </div>

              {cancelNotice && (
                <div data-testid="qa-cancel-in-flight" data-t="wait" className="qbar">
                  <span className="g">
                    <AlertCircle className="size-4 text-[var(--needs)]" />
                  </span>
                  <div className="min-w-0 flex-1">
                    <p className="t-ui text-[var(--fg)]">{cancelNotice.label}</p>
                    <p className="t-2xs ink3">{cancelNotice.detail}</p>
                  </div>
                </div>
              )}

              <QaEvidenceViewer target={evidenceTarget} onClose={() => setEvidenceTarget(null)} />

              <div className="well flex items-center gap-2 px-3.5 py-2.5 text-xs text-[var(--fg3)]">
                <Info className="size-3.5 shrink-0" />
                <span>
                  이 통과·결과는 병합·완료·릴리스를 승인하지 않습니다. 코딩 쪽 완료 판정과는
                  별개입니다.
                </span>
              </div>
            </>
          )}

          <section data-testid="qa-real-device-manual-section" className="card space-y-2.5 p-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <p className="t-ui text-[var(--fg)]">실기기 확인 필요 (자동 판정 없음)</p>
              <span className="t-3xs ink4">Simulator · AVD 결과로 채워지지 않습니다</span>
            </div>
            <ul className="space-y-1.5">
              {REAL_DEVICE_MANUAL_CHECKS.map((item) => (
                <li
                  key={item.id}
                  data-testid={`qa-manual-check-${item.id}`}
                  data-auto-verdict="none"
                  className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-md)] bg-[var(--sunk)] px-3 py-2 [box-shadow:inset_0_0_0_1px_var(--line)]"
                >
                  <span className="t-2xs text-[var(--fg2)]">{item.label}</span>
                  <span className="flex items-center gap-2">
                    <span className="t-3xs ink4">{item.detail}</span>
                    <span className="qv" data-open="">
                      <Info className="size-3" />
                      <span>자동 판정 없음</span>
                    </span>
                  </span>
                </li>
              ))}
            </ul>
          </section>

          {sortedHistory.length > 0 && (
            <section data-testid="qa-attempt-history" className="card space-y-2.5 p-4">
              <div>
                <p className="t-ui text-[var(--fg)]">실행 이력</p>
                <p className="t-2xs ink3">
                  다시 실행은 사람이 누를 때만 그 플랫폼의 attempt가 늘어납니다. 지난 시도는 기록에
                  남되 현재 판정을 바꾸지 않습니다.
                </p>
              </div>
              <ul className="space-y-1.5">
                {sortedHistory.map((item) => {
                  const latestForPlatform = sortedHistory.find(
                    (candidate) => candidate.platform === item.platform,
                  )?.attempt;
                  const isPast = latestForPlatform !== item.attempt;
                  const isSelected =
                    (attemptByPlatform[item.platform] ?? latestForPlatform) === item.attempt;
                  return (
                    <li key={`${item.platform}-${item.attempt}`}>
                      <button
                        type="button"
                        aria-current={isSelected ? "true" : undefined}
                        className={`row-item items-center justify-between py-2 ${isPast ? "opacity-65" : ""}`}
                        onClick={() => {
                          setAttemptByPlatform((prev) => ({
                            ...prev,
                            [item.platform]: item.attempt,
                          }));
                          setEvidenceTarget(null);
                        }}
                      >
                        <div className="min-w-0">
                          <p className="t-2xs text-[var(--fg)]">
                            {item.platform === "android" ? "Android" : "iOS"} · attempt{" "}
                            {item.attempt}
                            {isPast ? " · 지난 시도" : ""}
                          </p>
                          <p className="t-3xs ink4 font-mono">
                            {item.result?.code ?? item.result?.failedStep ?? item.state}
                          </p>
                        </div>
                        <span className="chip t-3xs py-0.5 font-mono">
                          {item.state === "unknown"
                            ? QA_VERDICT_LABELS.unknown
                            : item.result?.status
                              ? QA_VERDICT_LABELS[item.result.status]
                              : item.state}
                        </span>
                      </button>
                    </li>
                  );
                })}
              </ul>
            </section>
          )}

          <section data-testid="qa-binding-chain" className="card space-y-2.5 p-4">
            <p className="t-2xs ink3 font-semibold">결속 — 이 결과가 어느 빌드의 것인가</p>
            <ul className="qchain">
              {QA_BINDING_LINKS.map((link, index) => (
                <li key={link.step} data-bad={hasBindingMismatch && index === 3 ? "" : undefined}>
                  <p className="n">{link.step}</p>
                  <p className="t">{link.detail}</p>
                </li>
              ))}
            </ul>
          </section>
        </div>
      )}

      <MobileDeviceInspector
        projectId={normalizedProjectId}
        afRun={afRun}
        sessionScope={sessionScope}
      />
      <QaLocalSessionsPanel projectId={normalizedProjectId} canMutate={canMutate} />
      {normalizedProjectId && normalizedAfRun ? (
        evidenceQuery.isPending || (evidenceQuery.isFetching && evidenceQuery.isError) ? (
          <section
            role="status"
            data-testid="qa-manual-evidence-loading"
            className="rounded-xl border border-border bg-card px-3.5 py-3 text-xs text-muted-foreground"
          >
            수동 관찰·심사 자료를 불러오는 중입니다.
          </section>
        ) : evidenceQuery.isError ? (
          <section
            role="alert"
            data-testid="qa-manual-evidence-error"
            className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-status-failed/40 bg-status-failed/10 px-3.5 py-3 text-xs text-status-failed"
          >
            <span>
              {evidenceQuery.error instanceof Error && evidenceQuery.error.name === "ZodError"
                ? "수동 관찰·심사 자료 응답 형식을 확인하지 못했습니다."
                : "수동 관찰·심사 자료를 불러오지 못했습니다."}
            </span>
            <button
              type="button"
              className="btn sm"
              data-testid="qa-manual-evidence-retry-btn"
              onClick={() => void evidenceQuery.refetch()}
            >
              <RotateCcw className="size-3" />
              <span>다시 시도</span>
            </button>
          </section>
        ) : (
          <QaEvidencePanel
            key={`${normalizedProjectId}:${normalizedAfRun}:${authEpoch}`}
            records={evidenceQuery.data?.records ?? []}
          />
        )
      ) : null}
    </div>
  );
}

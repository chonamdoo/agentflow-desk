import {
  FixedMacExecutor,
  hasActiveApprovedExecutor,
  isExecutorAllowedForRole,
  isWorkerInLane,
  type RemoteApprovedPlan,
  type RemoteWorkerSummary,
  type RemoteWorkLane,
  type RemoteWorkLease,
  recommendRemoteWorker,
  type WorkerNodeRole,
} from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { Cloud, Laptop, RefreshCw, ShieldAlert } from "lucide-react";
import { useMemo, useState } from "react";
import { NaraSheet } from "@/components/nara/nara-sheet";
import { Badge, type DsStatusTone } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle, Well } from "@/components/ui/card";
import { useClient } from "@/lib/api";
import {
  classifyRemoteWorkUnavailableError,
  getRemoteWorkStatus,
  listRemoteWorkLeases,
  listRemoteWorkPlans,
  type RemoteWorkUnavailableKind,
  remoteWorkKeys,
  stopRemoteWorkLease,
  sweepRemoteWorkLeases,
} from "@/lib/api/remote-work-api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useClientDisconnected } from "@/lib/offline-guard";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";

const ROLE_KEYS: Readonly<Record<WorkerNodeRole, MessageKey>> = {
  mac_worker: "executionComputer.role.mac_worker",
  mac_qa_node: "executionComputer.role.mac_qa_node",
  mac_surface: "executionComputer.role.mac_surface",
  cloud_sandbox: "executionComputer.role.cloud_sandbox",
};

const PLAN_STATUS_META: Readonly<
  Record<RemoteApprovedPlan["status"], { tone: DsStatusTone; key: MessageKey }>
> = {
  active: { tone: "done", key: "executionComputer.planStatus.active" },
  revoked: { tone: "refusal", key: "executionComputer.planStatus.revoked" },
  expired: { tone: "idle", key: "executionComputer.planStatus.expired" },
};

const LEASE_STATE_META: Readonly<
  Record<RemoteWorkLease["state"], { tone: DsStatusTone; key: MessageKey }>
> = {
  queued: { tone: "idle", key: "executionComputer.leaseState.queued" },
  leased: { tone: "running", key: "executionComputer.leaseState.leased" },
  running: { tone: "running", key: "executionComputer.leaseState.running" },
  reported: { tone: "needs", key: "executionComputer.leaseState.reported" },
  unknown: { tone: "refusal", key: "executionComputer.leaseState.unknown" },
  cancelled: { tone: "idle", key: "executionComputer.leaseState.cancelled" },
};

const RECOMMEND_REASON_KEYS: Readonly<
  Record<ReturnType<typeof recommendRemoteWorker>["reason"], MessageKey>
> = {
  matched: "executionComputer.recommend.matched",
  no_executor_contract: "executionComputer.recommend.noExecutorContract",
  no_workers_in_lane: "executionComputer.recommend.noWorkersInLane",
  no_online_worker: "executionComputer.recommend.noOnlineWorker",
  capability_mismatch: "executionComputer.recommend.capabilityMismatch",
  executor_not_allowed: "executionComputer.recommend.executorNotAllowed",
};

function unavailableKey(
  reason: "capability" | "non_loopback" | RemoteWorkUnavailableKind,
): MessageKey {
  switch (reason) {
    case "capability":
      return "executionComputer.unavailable.capability";
    case "non_loopback":
      return "executionComputer.unavailable.nonLoopback";
    case "disabled":
      return "executionComputer.unavailable.disabled";
    case "not_mounted":
      return "executionComputer.unavailable.notMounted";
    case "forbidden_non_owner":
      return "executionComputer.unavailable.forbidden";
    case "network_error":
      return "executionComputer.unavailable.network";
  }
}

function formatTimestamp(ms: number): string {
  try {
    return new Date(ms).toLocaleString();
  } catch {
    return String(ms);
  }
}

function shortHex(value: string): string {
  return value.length > 12 ? `${value.slice(0, 12)}…` : value;
}

function WorkerCard({
  worker,
  selected,
  selectable,
  onSelect,
  t,
}: {
  worker: RemoteWorkerSummary;
  selected: boolean;
  selectable: boolean;
  onSelect: () => void;
  t: (key: MessageKey, params?: Record<string, string | number>) => string;
}) {
  return (
    <button
      type="button"
      data-testid={`execution-computer-worker-${worker.nodeId}`}
      aria-pressed={selectable ? selected : undefined}
      disabled={!selectable}
      onClick={onSelect}
      className={cn(
        "nara-focus-inset flex w-full flex-col gap-[var(--s1u)] rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s2u)] text-left transition-colors",
        selectable && "hover:bg-[var(--hov)]",
        selected && "border-[var(--fg3)] bg-[var(--sel)]",
        !selectable && "cursor-default",
      )}
    >
      <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
        <span className="min-w-0 truncate font-mono text-[length:var(--t-ui)] font-medium text-[var(--fg)]">
          {worker.nodeId}
        </span>
        <div className="flex items-center gap-[var(--s1u)]">
          <Badge tone="idle">{t(ROLE_KEYS[worker.role])}</Badge>
          <Badge tone={worker.online ? "done" : "failed"}>
            {t(worker.online ? "executionComputer.online" : "executionComputer.offline")}
          </Badge>
        </div>
      </div>
      <div className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
        {t("executionComputer.workerEpoch", {
          hostEpoch: worker.hostKeyEpoch,
          deviceEpoch: worker.deviceKeyEpoch,
          permEpoch: worker.permissionEpoch,
        })}
      </div>
      <div className="flex flex-wrap gap-[var(--s1u)]">
        {worker.capabilities.map((cap) => (
          <Badge key={cap} tone="idle" plain>
            {cap}
          </Badge>
        ))}
      </div>
      <div className="text-[length:var(--t-2xs)] text-[var(--fg2)]">
        {worker.allowedExecutors.length > 0
          ? worker.allowedExecutors.join(", ")
          : t("executionComputer.workerNoExecutors")}
      </div>
    </button>
  );
}

export function ExecutionComputerPanel({
  open,
  onClose,
  projectId,
  sessionId,
}: {
  open: boolean;
  onClose: () => void;
  projectId?: string;
  sessionId?: string;
}) {
  const { t } = useI18n();
  const client = useClient();
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const capabilities = useCapabilities();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const offline = useClientDisconnected();

  const [lane, setLane] = useState<RemoteWorkLane>("mac_device");
  const [selectionMode, setSelectionMode] = useState<"auto" | "manual">("auto");
  const [selectedExecutor, setSelectedExecutor] = useState<FixedMacExecutor>("ios.simulator.qa");
  const [manualNodeId, setManualNodeId] = useState<string>("");
  const [actionNotice, setActionNotice] = useState<{
    tone: DsStatusTone;
    text: string;
  } | null>(null);

  const authQuery = useQuery({
    queryKey: ["auth", "status", "owner-settings"],
    queryFn: ({ signal }) => client.diagnostics.getRealtimeAuthContext({ signal }),
    enabled: open,
    staleTime: 30_000,
    retry: false,
  });

  const remoteCapAvailable = isCapabilityAvailable(capabilities, "remote.encrypted");
  const isLocalOwnerLoopback = authQuery.data?.mode === "loopback";
  const canQueryRemoteWork = open && remoteCapAvailable && isLocalOwnerLoopback && !offline;

  const statusQuery = useQuery({
    queryKey: remoteWorkKeys.status(),
    queryFn: ({ signal }) => getRemoteWorkStatus(signal),
    enabled: canQueryRemoteWork,
    retry: false,
  });

  const statusUnavailable = statusQuery.error
    ? classifyRemoteWorkUnavailableError(statusQuery.error)
    : null;
  const serverEnabled = statusQuery.data?.enabled === true;
  const canQueryDetails = canQueryRemoteWork && serverEnabled && !statusUnavailable;

  const plansQuery = useQuery({
    queryKey: remoteWorkKeys.plans(),
    queryFn: ({ signal }) => listRemoteWorkPlans(signal),
    enabled: canQueryDetails,
    retry: false,
  });

  const leaseFilter = useMemo(
    () => ({
      ...(projectId ? { projectId } : {}),
      ...(sessionId ? { sessionId } : {}),
    }),
    [projectId, sessionId],
  );

  const leasesQuery = useQuery({
    queryKey: remoteWorkKeys.leases(leaseFilter),
    queryFn: ({ signal }) => listRemoteWorkLeases(leaseFilter, signal),
    enabled: canQueryDetails,
    retry: false,
  });

  const canOperateOwner = canQueryDetails && !viewOnly && !offline;

  const stopMutation = useMutation({
    mutationFn: (leaseId: string) => stopRemoteWorkLease(leaseId),
    onSuccess: (res) => {
      setActionNotice({
        tone: "idle",
        text: `${res.lease.leaseId} · ${t("executionComputer.stopRequested")}`,
      });
      void queryClient.invalidateQueries({ queryKey: remoteWorkKeys.all });
    },
    onError: (err) => {
      setActionNotice({
        tone: "failed",
        text: t("executionComputer.actionFailed", {
          message: err instanceof Error ? err.message : String(err),
        }),
      });
    },
  });

  const sweepMutation = useMutation({
    mutationFn: () => sweepRemoteWorkLeases(),
    onSuccess: (res) => {
      setActionNotice({
        tone: "idle",
        text: t("executionComputer.sweepResult", {
          requeued: res.requeued,
          cancelled: res.cancelled,
          unknown: res.markedUnknown,
        }),
      });
      void queryClient.invalidateQueries({ queryKey: remoteWorkKeys.all });
    },
    onError: (err) => {
      setActionNotice({
        tone: "failed",
        text: t("executionComputer.actionFailed", {
          message: err instanceof Error ? err.message : String(err),
        }),
      });
    },
  });

  const workers = statusQuery.data?.workers ?? [];
  const cloudWorkers = workers.filter((w) => isWorkerInLane(w, "cloud_web"));
  const macWorkers = workers.filter((w) => isWorkerInLane(w, "mac_device"));
  const activeLaneWorkers = lane === "cloud_web" ? cloudWorkers : macWorkers;

  const projectPlans = (plansQuery.data?.plans ?? []).filter(
    (plan) => !projectId || plan.projectId === projectId,
  );
  const leases = leasesQuery.data?.leases ?? [];
  const executorCoveredByPlan = hasActiveApprovedExecutor(
    projectPlans,
    selectedExecutor,
    Date.now(),
  );

  const recommendation = recommendRemoteWorker({
    lane,
    workers,
    requiredCapabilities: lane === "cloud_web" ? ["web_e2e"] : [],
    requiredExecutor: lane === "mac_device" ? selectedExecutor : null,
  });

  const manualWorker = activeLaneWorkers.find((worker) => worker.nodeId === manualNodeId) ?? null;

  const unavailableReason: "capability" | "non_loopback" | RemoteWorkUnavailableKind | null =
    !remoteCapAvailable
      ? "capability"
      : authQuery.data && !isLocalOwnerLoopback
        ? "non_loopback"
        : statusUnavailable
          ? statusUnavailable
          : statusQuery.data && !statusQuery.data.enabled
            ? "disabled"
            : null;

  const handleLaneChange = (nextLane: RemoteWorkLane) => {
    setLane(nextLane);
    setManualNodeId("");
  };

  const handleRefresh = () => {
    void statusQuery.refetch();
    if (canQueryDetails) {
      void plansQuery.refetch();
      void leasesQuery.refetch();
    }
  };

  return (
    <NaraSheet
      open={open}
      title={t("executionComputer.title")}
      onClose={onClose}
      kind="overlay"
      full
      closeLabel={t("executionComputer.back")}
      className="max-md:inset-0 max-md:top-0 max-md:right-0 max-md:bottom-0 max-md:left-0 max-md:h-full max-md:max-h-full max-md:w-full max-md:transform-none max-md:rounded-none"
    >
      <div
        data-testid="execution-computer-panel"
        className="flex flex-col gap-[var(--s3u)] pb-[var(--s4u)]"
      >
        {offline && (
          <Well tone="failed" data-testid="execution-computer-offline-notice">
            <div className="flex items-start gap-[var(--s2u)] text-[length:var(--t-ui)] text-[var(--fg)]">
              <ShieldAlert
                className="mt-0.5 size-4 shrink-0 text-[var(--failed)]"
                aria-hidden="true"
              />
              <span>{t("executionComputer.offlineNotice")}</span>
            </div>
          </Well>
        )}

        <Card flat className="border border-[var(--line)] bg-[var(--s1)]">
          <CardHeader className="gap-[var(--s2u)] p-[var(--s3u)]">
            <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
              <div className="flex min-w-0 flex-col gap-0.5">
                <CardTitle className="text-[length:var(--t-body)]">
                  {t("executionComputer.canonicalHost")}
                </CardTitle>
                <span className="truncate font-mono text-[length:var(--t-ui)] text-[var(--fg2)]">
                  {statusQuery.data
                    ? `${statusQuery.data.hostId} (epoch ${statusQuery.data.hostKeyEpoch})`
                    : t("executionComputer.canonicalUnknown")}
                </span>
              </div>
              <div className="flex items-center gap-[var(--s2u)]">
                <Badge tone={serverEnabled ? "done" : "idle"}>
                  {t(
                    serverEnabled
                      ? "executionComputer.enabled"
                      : "executionComputer.defaultDisabled",
                  )}
                </Badge>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  data-testid="execution-computer-refresh"
                  disabled={!canQueryRemoteWork || statusQuery.isFetching}
                  onClick={handleRefresh}
                >
                  <RefreshCw className="size-3.5" aria-hidden="true" />
                  <span>{t("executionComputer.refresh")}</span>
                </Button>
              </div>
            </div>
            <p className="text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg3)]">
              {t("executionComputer.ledgerRule")}
            </p>
            {unavailableReason && (
              <Well tone="needs" data-testid="execution-computer-unavailable-reason">
                <p className="text-[length:var(--t-2xs)] text-[var(--fg2)]">
                  {t(unavailableKey(unavailableReason))}
                </p>
              </Well>
            )}
            {statusQuery.isLoading && canQueryRemoteWork && (
              <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {t("executionComputer.loading")}
              </p>
            )}
          </CardHeader>
        </Card>

        {actionNotice && (
          <Well tone={actionNotice.tone} data-testid="execution-computer-action-notice">
            <p className="text-[length:var(--t-2xs)] text-[var(--fg)]">{actionNotice.text}</p>
          </Well>
        )}

        <div className="grid gap-[var(--s3u)]">
          <Card
            flat
            data-testid="execution-computer-lane-cloud-web"
            className={cn(
              "border border-[var(--line)] bg-[var(--s1)]",
              lane === "cloud_web" && "border-[var(--fg3)]",
            )}
          >
            <CardHeader className="gap-[var(--s1u)] p-[var(--s3u)]">
              <div className="flex items-center justify-between gap-[var(--s2u)]">
                <CardTitle className="flex items-center gap-[var(--s1_5u)] text-[length:var(--t-ui)] font-semibold">
                  <Cloud className="size-4 text-[var(--fg3)]" aria-hidden="true" />
                  <span>{t("executionComputer.laneCloudWeb")}</span>
                </CardTitle>
                <Button
                  type="button"
                  size="xs"
                  variant={lane === "cloud_web" ? "default" : "secondary"}
                  data-testid="execution-computer-select-lane-cloud-web"
                  aria-pressed={lane === "cloud_web"}
                  onClick={() => handleLaneChange("cloud_web")}
                >
                  {t("executionComputer.selectionMode")}
                </Button>
              </div>
              <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {t("executionComputer.laneCloudWebNote")}
              </p>
            </CardHeader>
            <CardContent className="flex flex-col gap-[var(--s2u)] p-[var(--s3u)] pt-0">
              {cloudWorkers.length === 0 ? (
                <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                  {t("executionComputer.noDevices")}
                </p>
              ) : (
                cloudWorkers.map((worker) => (
                  <WorkerCard
                    key={worker.nodeId}
                    worker={worker}
                    selected={lane === "cloud_web" && manualNodeId === worker.nodeId}
                    selectable={lane === "cloud_web" && selectionMode === "manual"}
                    onSelect={() => setManualNodeId(worker.nodeId)}
                    t={t}
                  />
                ))
              )}
            </CardContent>
          </Card>

          <Card
            flat
            data-testid="execution-computer-lane-mac-device"
            className={cn(
              "border border-[var(--line)] bg-[var(--s1)]",
              lane === "mac_device" && "border-[var(--fg3)]",
            )}
          >
            <CardHeader className="gap-[var(--s1u)] p-[var(--s3u)]">
              <div className="flex items-center justify-between gap-[var(--s2u)]">
                <CardTitle className="flex items-center gap-[var(--s1_5u)] text-[length:var(--t-ui)] font-semibold">
                  <Laptop className="size-4 text-[var(--fg3)]" aria-hidden="true" />
                  <span>{t("executionComputer.laneMacDevice")}</span>
                </CardTitle>
                <Button
                  type="button"
                  size="xs"
                  variant={lane === "mac_device" ? "default" : "secondary"}
                  data-testid="execution-computer-select-lane-mac-device"
                  aria-pressed={lane === "mac_device"}
                  onClick={() => handleLaneChange("mac_device")}
                >
                  {t("executionComputer.selectionMode")}
                </Button>
              </div>
              <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {t("executionComputer.laneMacDeviceNote")}
              </p>
            </CardHeader>
            <CardContent className="flex flex-col gap-[var(--s2u)] p-[var(--s3u)] pt-0">
              {macWorkers.length === 0 ? (
                <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                  {t("executionComputer.noDevices")}
                </p>
              ) : (
                macWorkers.map((worker) => (
                  <WorkerCard
                    key={worker.nodeId}
                    worker={worker}
                    selected={lane === "mac_device" && manualNodeId === worker.nodeId}
                    selectable={lane === "mac_device" && selectionMode === "manual"}
                    onSelect={() => setManualNodeId(worker.nodeId)}
                    t={t}
                  />
                ))
              )}
            </CardContent>
          </Card>
        </div>

        <Card flat className="border border-[var(--line)] bg-[var(--s1)]">
          <CardHeader className="gap-[var(--s2u)] p-[var(--s3u)]">
            <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
              <CardTitle className="text-[length:var(--t-ui)] font-semibold">
                {t("executionComputer.selectionMode")}
              </CardTitle>
              <div className="flex items-center gap-[var(--s1u)]">
                <Button
                  type="button"
                  size="xs"
                  variant={selectionMode === "auto" ? "default" : "secondary"}
                  data-testid="execution-computer-mode-auto"
                  aria-pressed={selectionMode === "auto"}
                  onClick={() => setSelectionMode("auto")}
                >
                  {t("executionComputer.modeAuto")}
                </Button>
                <Button
                  type="button"
                  size="xs"
                  variant={selectionMode === "manual" ? "default" : "secondary"}
                  data-testid="execution-computer-mode-manual"
                  aria-pressed={selectionMode === "manual"}
                  onClick={() => setSelectionMode("manual")}
                >
                  {t("executionComputer.modeManual")}
                </Button>
              </div>
            </div>
            {lane === "mac_device" && (
              <label className="flex flex-col gap-[var(--s1u)] text-[length:var(--t-2xs)] text-[var(--fg3)]">
                <span>{t("executionComputer.executorLabel")}</span>
                <select
                  data-testid="execution-computer-executor-select"
                  value={selectedExecutor}
                  onChange={(event) => {
                    const parsed = FixedMacExecutor.safeParse(event.target.value);
                    if (parsed.success) setSelectedExecutor(parsed.data);
                  }}
                  className="nara-focus-inset h-[var(--sz-control-sm)] rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--bg)] px-[var(--s2u)] font-mono text-[length:var(--t-ui)] text-[var(--fg)]"
                >
                  {FixedMacExecutor.options.map((exec) => (
                    <option key={exec} value={exec}>
                      {exec}
                    </option>
                  ))}
                </select>
              </label>
            )}
          </CardHeader>
          <CardContent className="flex flex-col gap-[var(--s2u)] p-[var(--s3u)] pt-0">
            {selectionMode === "auto" ? (
              <p
                data-testid="execution-computer-recommendation"
                className="text-[length:var(--t-2xs)] text-[var(--fg2)]"
              >
                {t(
                  RECOMMEND_REASON_KEYS[recommendation.reason],
                  recommendation.recommended
                    ? { nodeId: recommendation.recommended.nodeId }
                    : undefined,
                )}
              </p>
            ) : (
              <p
                data-testid="execution-computer-manual-status"
                className="text-[length:var(--t-2xs)] text-[var(--fg2)]"
              >
                {!manualWorker
                  ? t("executionComputer.manualNone")
                  : !manualWorker.online
                    ? t("executionComputer.manualOffline")
                    : lane === "cloud_web"
                      ? t("executionComputer.recommend.noExecutorContract")
                      : !isExecutorAllowedForRole(manualWorker.role, selectedExecutor) ||
                          !manualWorker.allowedExecutors.includes(selectedExecutor)
                        ? t("executionComputer.manualDisallowed")
                        : t("executionComputer.manualReady")}
              </p>
            )}
            {lane === "mac_device" && (
              <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {t(
                  executorCoveredByPlan
                    ? "executionComputer.planCovers"
                    : "executionComputer.roleMissing",
                )}
              </p>
            )}
            <div className="flex flex-col gap-[var(--s1u)]">
              <Button
                type="button"
                size="sm"
                variant="secondary"
                disabled
                data-testid="execution-computer-dispatch-btn"
              >
                {t("executionComputer.dispatchDisabled")}
              </Button>
              <span className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {t("executionComputer.dispatchContractNote")}
              </span>
            </div>
          </CardContent>
        </Card>

        <Card
          flat
          data-testid="execution-computer-plans"
          className="border border-[var(--line)] bg-[var(--s1)]"
        >
          <CardHeader className="p-[var(--s3u)] pb-[var(--s2u)]">
            <CardTitle className="text-[length:var(--t-ui)] font-semibold">
              {t("executionComputer.approvalScopeTitle")}
            </CardTitle>
          </CardHeader>
          <CardContent className="flex flex-col gap-[var(--s2u)] p-[var(--s3u)] pt-0">
            {projectPlans.length === 0 ? (
              <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {t("executionComputer.noPlans")}
              </p>
            ) : (
              projectPlans.map((plan) => {
                const statusMeta = PLAN_STATUS_META[plan.status];
                return (
                  <div
                    key={plan.planId}
                    data-testid={`execution-computer-plan-${plan.planId}`}
                    className="flex flex-col gap-[var(--s1u)] rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--bg)] p-[var(--s2u)]"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
                      <span className="font-mono text-[length:var(--t-ui)] font-medium text-[var(--fg)]">
                        {plan.planId}
                      </span>
                      <Badge tone={statusMeta.tone}>{t(statusMeta.key)}</Badge>
                    </div>
                    <div className="text-[length:var(--t-2xs)] text-[var(--fg2)]">
                      {`${t("executionComputer.planCommit")}: ${shortHex(plan.allowedCommitSha)} · ${t("executionComputer.planEstop", { epoch: plan.estopEpoch })}`}
                    </div>
                    <div className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                      {t("executionComputer.planOwner", {
                        deviceId: plan.ownerDeviceId,
                        epoch: plan.ownerKeyEpoch,
                      })}
                    </div>
                    <div className="text-[length:var(--t-2xs)] font-mono text-[var(--fg2)]">
                      {plan.allowedExecutors.join(", ")}
                    </div>
                    {plan.revokedAtMs ? (
                      <div className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                        {`${t("executionComputer.planRevokedAt")}: ${formatTimestamp(plan.revokedAtMs)}`}
                      </div>
                    ) : null}
                  </div>
                );
              })
            )}
          </CardContent>
        </Card>

        <Card
          flat
          data-testid="execution-computer-leases"
          className="border border-[var(--line)] bg-[var(--s1)]"
        >
          <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-[var(--s2u)] p-[var(--s3u)] pb-[var(--s2u)]">
            <CardTitle className="text-[length:var(--t-ui)] font-semibold">
              {t("executionComputer.leasesTitle")}
            </CardTitle>
            <Button
              type="button"
              size="xs"
              variant="secondary"
              data-testid="execution-computer-sweep-btn"
              disabled={!canOperateOwner || sweepMutation.isPending}
              onClick={() => sweepMutation.mutate()}
            >
              {t("executionComputer.sweepExpired")}
            </Button>
          </CardHeader>
          <CardContent className="flex flex-col gap-[var(--s2u)] p-[var(--s3u)] pt-0">
            {leases.length === 0 ? (
              <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {t("executionComputer.noLeases")}
              </p>
            ) : (
              leases.map((lease) => {
                const stateMeta = LEASE_STATE_META[lease.state];
                const canStop =
                  canOperateOwner &&
                  (lease.state === "leased" || lease.state === "running") &&
                  !lease.stopRequested &&
                  !stopMutation.isPending;
                return (
                  <div
                    key={lease.leaseId}
                    data-testid={`execution-computer-lease-${lease.leaseId}`}
                    className="flex flex-col gap-[var(--s1_5u)] rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--bg)] p-[var(--s2u)]"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
                      <span className="font-mono text-[length:var(--t-ui)] font-medium text-[var(--fg)]">
                        {`${lease.targetNodeId} · ${lease.executor}`}
                      </span>
                      <Badge
                        tone={
                          lease.state === "reported" && lease.resultPassed === false
                            ? "failed"
                            : stateMeta.tone
                        }
                      >
                        {t(stateMeta.key)}
                      </Badge>
                    </div>
                    <div className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                      {`${lease.leaseId} · ${t("executionComputer.leaseAttempt", { attempt: lease.attempt })} · ${t("executionComputer.leaseEvidenceCount", { count: lease.evidence.length })}`}
                    </div>
                    {lease.state === "reported" && lease.resultPassed === true && (
                      <p
                        data-testid={`execution-computer-lease-note-${lease.leaseId}`}
                        className="text-[length:var(--t-2xs)] font-medium text-[var(--needs)]"
                      >
                        {t("executionComputer.leasePassedNotDone")}
                      </p>
                    )}
                    {lease.state === "reported" && lease.resultPassed === false && (
                      <p
                        data-testid={`execution-computer-lease-note-${lease.leaseId}`}
                        className="text-[length:var(--t-2xs)] font-medium text-[var(--failed)]"
                      >
                        {t("executionComputer.leaseFailedNeedsCheck")}
                      </p>
                    )}
                    {lease.state === "unknown" && (
                      <p
                        data-testid={`execution-computer-lease-note-${lease.leaseId}`}
                        className="text-[length:var(--t-2xs)] font-medium text-[var(--failed)]"
                      >
                        {t("executionComputer.leaseUnknownNoRetry")}
                      </p>
                    )}
                    {lease.terminalReason && (
                      <p className="text-[length:var(--t-2xs)] font-mono text-[var(--fg3)]">
                        {lease.terminalReason}
                      </p>
                    )}
                    {(lease.state === "leased" || lease.state === "running") && (
                      <div>
                        <Button
                          type="button"
                          size="xs"
                          variant="secondary"
                          data-testid={`execution-computer-stop-${lease.leaseId}`}
                          disabled={!canStop}
                          onClick={() => stopMutation.mutate(lease.leaseId)}
                        >
                          {t(
                            lease.stopRequested
                              ? "executionComputer.stopRequested"
                              : "executionComputer.stopLease",
                          )}
                        </Button>
                      </div>
                    )}
                  </div>
                );
              })
            )}
          </CardContent>
        </Card>

        <Button
          type="button"
          variant="ghost"
          size="sm"
          data-testid="execution-computer-manage-channels"
          onClick={() => {
            onClose();
            void navigate({ to: "/channels" });
          }}
          className="justify-between"
        >
          <span>{t("hostLocation.manageChannels")}</span>
        </Button>
      </div>
    </NaraSheet>
  );
}

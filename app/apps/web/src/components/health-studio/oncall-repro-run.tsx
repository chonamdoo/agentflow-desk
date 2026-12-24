import { useMutation, useQuery } from "@tanstack/react-query";
import { useId, useState } from "react";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import {
  Badge,
  Button,
  type DsStatusTone,
  KeyValueList,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Well,
} from "@/components/ui/design-system";
import { Label } from "@/components/ui/label";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData } from "@/lib/queries";
import {
  cleanupOncallReproRun,
  describeStudioError,
  isReproAttemptOpen,
  type OncallReproPlan,
  startOncallReproRun,
} from "./health-studio-api";

const ATTEMPT: Readonly<Record<string, { key: MessageKey; tone: DsStatusTone }>> = {
  queued: { key: "oncall.run.queued", tone: "idle" },
  leased: { key: "oncall.run.leased", tone: "running" },
  running: { key: "oncall.run.running", tone: "running" },
  cancelled: { key: "oncall.run.cancelled", tone: "idle" },
};

const OUTCOME: Readonly<Record<string, { key: MessageKey; tone: DsStatusTone }>> = {
  reproduced: { key: "oncall.run.reproduced", tone: "failed" },
  not_reproduced: { key: "oncall.run.notReproduced", tone: "done" },
  failed: { key: "oncall.run.failed", tone: "needs" },
  timed_out: { key: "oncall.run.timedOut", tone: "needs" },
};

interface OncallReproRunProps {
  readonly plan: OncallReproPlan;
  readonly onChanged: () => Promise<unknown>;
}

export function OncallReproRun({ plan, onChanged }: OncallReproRunProps) {
  const { t } = useI18n();
  const capabilities = useCapabilities();
  const canLease =
    isCapabilityAvailable(capabilities, "oncall.repro") &&
    isCapabilityAvailable(capabilities, "oncall.repro_mobile_lease");
  const mobile = plan.surface === "android" || plan.surface === "ios";

  if (mobile && canLease) {
    return <OncallReproRunControls plan={plan} onChanged={onChanged} />;
  }
  if (plan.approvalStatus !== "approved_for_sandbox") return null;
  return (
    <Well className="border border-line text-xs text-fg2" data-testid="oncall-run-unsupported">
      {t(mobile ? "oncall.run.unavailable" : "oncall.run.planOnly")}
    </Well>
  );
}

function OncallReproRunControls({ plan, onChanged }: OncallReproRunProps) {
  const client = useClient();
  const { t } = useI18n();
  const id = useId();
  const projects = useOptionalSnapshotData((s) => s.projects, []);
  const lease = plan.activeLease ?? null;
  const result = plan.executionResult ?? null;
  const open = isReproAttemptOpen(plan);
  const finished = result?.outcome === "reproduced" || result?.outcome === "not_reproduced";
  const [pickedProject, setPickedProject] = useState("");
  const [pickedNode, setPickedNode] = useState("");
  const [confirming, setConfirming] = useState(false);
  const runnable = !plan.cleanupReceipt && !finished;
  const nodesQuery = useQuery({
    networkMode: "always",
    refetchOnReconnect: "always",
    queryKey: ["qa", "nodes", "oncall-repro"],
    queryFn: ({ signal }) => client.qa.listNodes({ signal }),
    enabled: runnable || lease !== null,
    retry: false,
  });
  const start = useMutation({
    networkMode: "always",
    mutationFn: (input: { nodeId: string; projectId: string; forceReassign?: true }) =>
      startOncallReproRun(plan.planId, input),
    onSettled: onChanged,
  });
  const cleanup = useMutation({
    networkMode: "always",
    mutationFn: () => cleanupOncallReproRun(plan.planId),
    onSettled: onChanged,
  });

  if (plan.approvalStatus !== "approved_for_sandbox") return null;

  const activeProjects = projects.filter((project) => !project.archivedAt);
  const projectId = lease?.projectId || pickedProject || activeProjects[0]?.id || "";
  const matchingNodes = (nodesQuery.data?.nodes ?? []).filter(
    (node) =>
      node.platforms.some((platform) => platform === plan.surface) &&
      node.projectIds.includes(projectId),
  );
  const nodes = matchingNodes.filter((node) => node.state !== "revoked");
  const onlyRevokedNodes = nodes.length === 0 && matchingNodes.length > 0;
  const nodeId = nodes.some((node) => node.nodeId === pickedNode)
    ? pickedNode
    : ((nodes.find((node) => node.online) ?? nodes[0])?.nodeId ?? "");
  const nodeName = (value: string | null) => {
    if (!value) return "—";
    const found = nodesQuery.data?.nodes.find((node) => node.nodeId === value);
    if (!found) return t("oncall.run.unknownNode");
    return found.state === "revoked"
      ? `${found.label} · ${t("oncall.run.nodeRevoked")}`
      : found.label;
  };
  const reassignable = lease?.attemptState === "queued" || lease?.attemptState === "leased";
  const showPicker = runnable && (!open || reassignable);
  const pending = start.isPending || cleanup.isPending;
  const status = result
    ? OUTCOME[result.outcome]
    : lease?.attemptState
      ? ATTEMPT[lease.attemptState]
      : undefined;
  const attempted = Boolean(result ?? lease?.attemptState);
  const failure = start.error ?? cleanup.error ?? nodesQuery.error;

  return (
    <Well className="space-y-3 border border-line" data-testid="oncall-run">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="text-xs font-semibold text-fg">{t("oncall.run.title")}</h3>
        <Badge
          tone={plan.cleanupReceipt ? "idle" : (status?.tone ?? (attempted ? "needs" : "idle"))}
        >
          {plan.cleanupReceipt
            ? t("oncall.run.cleaned")
            : status
              ? t(status.key)
              : t(attempted ? "oncall.run.unknownState" : "oncall.run.notStarted")}
        </Badge>
      </div>
      <p className="text-2xs text-fg3">{t("oncall.run.notDone")}</p>

      {lease && (
        <KeyValueList
          items={[
            { key: "generation", label: t("oncall.run.attempt"), value: String(lease.generation) },
            { key: "node", label: t("oncall.run.node"), value: nodeName(lease.targetNodeId) },
            { key: "device", label: t("oncall.run.device"), value: lease.deviceId ?? "—" },
            { key: "commit", label: t("oncall.run.commit"), value: lease.commitSha.slice(0, 12) },
            ...(result?.code
              ? [{ key: "code", label: t("oncall.run.code"), value: result.code }]
              : []),
          ]}
        />
      )}

      {showPicker && (
        <div className="grid gap-3 sm:grid-cols-2">
          <div className="min-w-0 space-y-1.5">
            <Label htmlFor={`${id}-project`}>{t("oncall.run.project")}</Label>
            <Select
              value={projectId}
              onValueChange={setPickedProject}
              disabled={Boolean(lease) || pending}
            >
              <SelectTrigger id={`${id}-project`} className="w-full">
                <SelectValue placeholder={t("oncall.run.noProject")} />
              </SelectTrigger>
              <SelectContent>
                {activeProjects.map((project) => (
                  <SelectItem key={project.id} value={project.id}>
                    {project.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <div className="min-w-0 space-y-1.5">
            <Label htmlFor={`${id}-node`}>{t("oncall.run.node")}</Label>
            <Select value={nodeId} onValueChange={setPickedNode} disabled={!nodeId || pending}>
              <SelectTrigger id={`${id}-node`} className="w-full">
                <SelectValue placeholder={t("oncall.run.noNodeShort")} />
              </SelectTrigger>
              <SelectContent>
                {nodes.map((node) => (
                  <SelectItem key={node.nodeId} value={node.nodeId}>
                    {node.label}
                    {node.online ? "" : ` · ${t("oncall.run.nodeOffline")}`}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          {nodesQuery.isSuccess && !nodeId && (
            <p className="text-2xs text-fg3 sm:col-span-2" data-testid="oncall-run-no-node">
              {t(onlyRevokedNodes ? "oncall.run.onlyRevokedNodes" : "oncall.run.noNode")}
            </p>
          )}
        </div>
      )}

      {failure && (
        <p role="alert" className="text-xs break-words text-failed">
          {describeStudioError(failure, t)}
        </p>
      )}

      {!plan.cleanupReceipt && (
        <div className="flex flex-wrap items-center gap-2">
          {showPicker && (
            <Button
              size="sm"
              disabled={!nodeId || !projectId || pending}
              onClick={() => {
                cleanup.reset();
                start.mutate({
                  nodeId,
                  projectId,
                  ...(reassignable ? { forceReassign: true as const } : {}),
                });
              }}
            >
              {t(
                start.isPending
                  ? "oncall.run.starting"
                  : reassignable
                    ? "oncall.run.reassign"
                    : lease
                      ? "oncall.run.again"
                      : "oncall.run.start",
              )}
            </Button>
          )}
          <Button
            size="sm"
            variant="outline"
            disabled={pending}
            onClick={() => setConfirming(true)}
          >
            {t(cleanup.isPending ? "oncall.run.cleaning" : "oncall.run.cleanup")}
          </Button>
        </div>
      )}

      <AlertDialog open={confirming} onOpenChange={setConfirming}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("oncall.run.cleanupTitle")}</AlertDialogTitle>
            <AlertDialogDescription>{t("oncall.run.cleanupBody")}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("oncall.run.keep")}</AlertDialogCancel>
            <AlertDialogAction
              onClick={() => {
                start.reset();
                cleanup.mutate();
              }}
            >
              {t("oncall.run.cleanup")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </Well>
  );
}

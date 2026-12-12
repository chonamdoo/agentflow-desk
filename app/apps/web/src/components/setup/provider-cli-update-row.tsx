import type { ProviderCliUpdateOutcome, ProviderCliUpdateStatus } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowUpCircle, Check, Loader2, RefreshCw, TriangleAlert, X } from "lucide-react";
import { useState } from "react";
import { Badge, Button } from "@/components/ui/design-system";
import { ApiRequestError, useClient } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useOptionalSnapshotData } from "@/lib/queries";
import { cn } from "@/lib/utils";

function providerCliUpdateKey(providerId: string) {
  return ["setup", "provider-cli-update", providerId] as const;
}

function useProviderCliUpdate(providerId: string, enabled: boolean) {
  const client = useClient();
  return useQuery({
    queryKey: providerCliUpdateKey(providerId),
    queryFn: () => client.getProviderCliUpdate(providerId),
    enabled,
    refetchInterval: (query) => (query.state.data?.state === "updating" ? 700 : false),
  });
}

function useTriggerProviderCliUpdate(providerId: string) {
  const client = useClient();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: () => client.triggerProviderCliUpdate(providerId),
    onSuccess: (next) => {
      queryClient.setQueryData<ProviderCliUpdateStatus>(providerCliUpdateKey(providerId), next);
    },
  });
}

function useReinstallAfRoot(_providerId: string) {
  const client = useClient();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (root: string) => client.afOp("install", { path: root }),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["setup", "provider-cli-update"] });
    },
  });
}

function outcomeLabel(outcome: ProviderCliUpdateOutcome): string {
  switch (outcome) {
    case "updated":
      return "업데이트됨";
    case "unchanged":
      return "최신 상태";
    case "failed":
      return "업데이트 실패";
    case "unknown":
      return "결과 확인 불가";
  }
}

function outcomeTone(outcome: ProviderCliUpdateOutcome): "done" | "idle" | "failed" | "needs" {
  switch (outcome) {
    case "updated":
      return "done";
    case "unchanged":
      return "idle";
    case "failed":
      return "failed";
    case "unknown":
      return "needs";
  }
}

function formatTriggerError(error: unknown): string {
  if (error instanceof ApiRequestError) {
    if (error.deferReason === "af_run_active") {
      return "진행 중인 af 작업이 있어 업데이트를 미뤘습니다 (af_run_active)";
    }
    if (error.deferReason === "provider_turn_running") {
      return "이 프로바이더의 실행 중인 턴이 있어 업데이트를 미뤘습니다 (provider_turn_running)";
    }
    if (error.exitCode === 78) {
      return "진행 중인 af 작업이 있어 재설치할 수 없습니다. 작업을 마친 뒤 다시 시도해 주세요.";
    }
    switch (error.code) {
      case "host_boot_hold":
        return "호스트가 보류 상태여서 업데이트를 시작할 수 없습니다.";
      case "estop_active":
        return "전체 정지가 켜져 있어 업데이트를 시작할 수 없습니다.";
      case "provider_disabled":
        return "이 프로바이더가 꺼져 있어 업데이트할 수 없습니다.";
      case "provider_not_installed":
        return "프로바이더 CLI가 설치되어 있지 않습니다.";
      case "provider_update_in_progress":
        return "이미 이 프로바이더의 CLI 업데이트가 진행 중입니다.";
      case "kit_upgrade_blocked":
        return "진행 중인 af 작업이 있어 재설치가 차단되었습니다 (kit_upgrade_blocked).";
      default:
        return error.message;
    }
  }
  return error instanceof Error ? error.message : String(error);
}

export function ProviderCliUpdateRow({
  providerId,
  installed,
}: {
  providerId: string;
  installed: boolean;
}) {
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const cliUpdateAvailable = isCapabilityAvailable(capabilities, "providers.cli_update");
  const enabled = cliUpdateAvailable && installed;

  const { data, refetch, isFetching } = useProviderCliUpdate(providerId, enabled);
  const triggerMutation = useTriggerProviderCliUpdate(providerId);
  const reinstallMutation = useReinstallAfRoot(providerId);
  const [reinstallingRoot, setReinstallingRoot] = useState<string | null>(null);

  if (!enabled || data?.installed === false) return null;

  const isUpdating = data?.state === "updating" || triggerMutation.isPending;
  const lastUpdate = data?.lastUpdate ?? null;
  const markState = isUpdating
    ? "idle"
    : lastUpdate?.outcome === "failed"
      ? "no"
      : lastUpdate?.outcome === "updated"
        ? "ok"
        : "skip";

  const handleReinstall = (root: string) => {
    setReinstallingRoot(root);
    reinstallMutation.mutate(root, {
      onSettled: () => setReinstallingRoot((prev) => (prev === root ? null : prev)),
    });
  };

  return (
    <div
      className="wrow sub flex-wrap gap-y-2"
      data-check={`${providerId}-cli-update`}
      data-testid={`provider-cli-update-row-${providerId}`}
    >
      <span className="mk shrink-0 transition-all duration-300" data-r={markState}>
        {isUpdating ? (
          <Loader2 className="size-3.5 animate-spin" aria-hidden="true" />
        ) : lastUpdate?.outcome === "failed" ? (
          <X className="size-3.5" strokeWidth={2.75} aria-hidden="true" />
        ) : lastUpdate?.outcome === "updated" ? (
          <Check className="size-3.5" strokeWidth={2.75} aria-hidden="true" />
        ) : (
          <ArrowUpCircle className="size-3.5" aria-hidden="true" />
        )}
      </span>
      <div className="min-w-0 flex-1">
        <div className="t-2xs flex flex-wrap items-center gap-2 text-foreground">
          <span className="font-medium">CLI 업데이트</span>
          {data?.currentVersion ? (
            <span
              className="font-mono text-muted-foreground"
              data-testid={`provider-cli-current-version-${providerId}`}
            >
              {data.currentVersion}
            </span>
          ) : null}
          {data && data.latestVersion === null ? (
            <span className="ink3" data-testid={`provider-cli-latest-unknown-${providerId}`}>
              새 판 확인 불가
            </span>
          ) : data?.latestVersion ? (
            <span className="ink3 font-mono">최신: {data.latestVersion}</span>
          ) : null}
          {isUpdating ? (
            <Badge tone="idle" data-testid={`provider-cli-updating-badge-${providerId}`}>
              업데이트 중…
            </Badge>
          ) : lastUpdate ? (
            <Badge
              tone={outcomeTone(lastUpdate.outcome)}
              data-testid={`provider-cli-outcome-badge-${providerId}`}
            >
              {outcomeLabel(lastUpdate.outcome)}
            </Badge>
          ) : null}
        </div>
        {lastUpdate && (lastUpdate.beforeVersion || lastUpdate.afterVersion) ? (
          <div
            className="t-3xs ink3 mt-0.5 font-mono"
            data-testid={`provider-cli-version-transition-${providerId}`}
          >
            {lastUpdate.beforeVersion ?? "?"} → {lastUpdate.afterVersion ?? "?"}
          </div>
        ) : null}
        {triggerMutation.isError ? (
          <div
            className="t-2xs mt-1 text-status-failed/90"
            data-testid={`provider-cli-update-error-${providerId}`}
          >
            {formatTriggerError(triggerMutation.error)}
          </div>
        ) : null}
        {data?.afReinstallNeeded ? (
          <div
            className="mt-2 rounded-md border border-[color-mix(in_oklch,var(--needs)_40%,transparent)] bg-[color-mix(in_oklch,var(--needs)_8%,transparent)] p-2"
            data-testid={`provider-cli-reinstall-notice-${providerId}`}
          >
            <div className="t-2xs flex items-center gap-1.5 font-medium text-foreground">
              <TriangleAlert className="size-3.5 shrink-0 text-[var(--needs)]" aria-hidden="true" />
              <span>이 프로바이더를 쓰는 af 프로젝트는 재설치가 필요합니다</span>
            </div>
            {data.afReinstallRoots === null ? (
              <div className="mt-1.5">
                <Button
                  size="xs"
                  variant="outline"
                  disabled={isFetching}
                  data-testid={`provider-cli-reinstall-reload-${providerId}`}
                  onClick={() => void refetch()}
                >
                  <RefreshCw className={cn("size-3", isFetching && "animate-spin")} />
                  목록 다시 불러오기
                </Button>
              </div>
            ) : data.afReinstallRoots.length > 0 ? (
              <ul className="mt-1.5 space-y-1">
                {data.afReinstallRoots.map((root, idx) => {
                  const busy = reinstallingRoot === root && reinstallMutation.isPending;
                  return (
                    <li
                      key={root}
                      className="flex flex-wrap items-center justify-between gap-2"
                      data-testid={`provider-cli-reinstall-root-${providerId}-${idx}`}
                    >
                      <code className="t-3xs break-all font-mono text-muted-foreground">
                        {root}
                      </code>
                      <Button
                        size="xs"
                        variant="outline"
                        disabled={reinstallMutation.isPending}
                        data-testid={`provider-cli-reinstall-btn-${providerId}-${idx}`}
                        onClick={() => handleReinstall(root)}
                      >
                        <RefreshCw className={cn("size-3", busy && "animate-spin")} />
                        재설치
                      </Button>
                    </li>
                  );
                })}
              </ul>
            ) : null}
            {reinstallMutation.isError ? (
              <div
                className="t-3xs mt-1 text-status-failed/90"
                data-testid={`provider-cli-reinstall-error-${providerId}`}
              >
                {formatTriggerError(reinstallMutation.error)}
              </div>
            ) : null}
          </div>
        ) : null}
      </div>
      <div className="flex shrink-0 items-center gap-2">
        <Button
          size="xs"
          variant="outline"
          disabled={isUpdating}
          data-testid={`provider-cli-update-btn-${providerId}`}
          onClick={() => triggerMutation.mutate()}
        >
          {isUpdating ? (
            <Loader2 className="size-3.5 animate-spin" aria-hidden="true" />
          ) : (
            <ArrowUpCircle className="size-3.5" aria-hidden="true" />
          )}
          CLI 업데이트
        </Button>
      </div>
    </div>
  );
}

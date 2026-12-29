import type { ProviderCliUpdateStatus } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ArrowUpCircle,
  Check,
  Clock,
  Loader2,
  PauseCircle,
  RefreshCw,
  ShieldCheck,
  TriangleAlert,
  X,
} from "lucide-react";
import { useRef, useState } from "react";
import { useIsCoarsePointer } from "@/components/nara/nara-question-dock";
import { Badge, Button } from "@/components/ui/design-system";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Switch } from "@/components/ui/switch";
import { useClient } from "@/lib/api";
import { normalizeAccountFailoverProvider } from "@/lib/api/provider-accounts-api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useLiveConnectionLost } from "@/lib/live-connection";
import { snapshotKey, useOptionalSnapshotData } from "@/lib/queries";
import { updatesKey } from "@/lib/updates";
import { cn } from "@/lib/utils";
import { useViewport } from "@/lib/viewport";
import { useBrowserOnline, useUpdateNoticeStore } from "@/lib/web-update-policy";
import { useConnectionStore } from "@/stores/connection";
import {
  AUTO_UPDATE_CONSENT_RETRY_NOTE,
  AUTO_UPDATE_CONSENT_SUMMARY,
  autoPausedReasonLabel,
  buildPostUpdateCheckItems,
  buildRecoveryGuidance,
  checkStatusLabel,
  checkStatusTone,
  deferReasonLabel,
  formatCliUpdateError,
  formatIsoTimestamp,
  installMethodLabel,
  outcomeDetailLabel,
  outcomeLabel,
  outcomeTone,
  postUpdateCheckStatusLabel,
  resolveCheckStatus,
} from "./provider-cli-update-model";

export function providerCliUpdateKey(providerId: string) {
  return ["setup", "provider-cli-update", providerId] as const;
}

export function useProviderCliUpdate(providerId: string, enabled: boolean) {
  const client = useClient();
  const queryClient = useQueryClient();
  return useQuery({
    queryKey: providerCliUpdateKey(providerId),
    queryFn: async () => {
      const next = await client.getProviderCliUpdate(providerId);
      void queryClient.invalidateQueries({ queryKey: updatesKey });
      return next;
    },
    enabled,
    staleTime: (query) => (query.state.data?.state === "updating" ? 0 : 60_000),
    refetchInterval: (query) => (query.state.data?.state === "updating" ? 700 : false),
    refetchOnWindowFocus: false,
  });
}

function useTriggerProviderCliUpdate(providerId: string) {
  const client = useClient();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: () => client.triggerProviderCliUpdate(providerId),
    onSuccess: (next) => {
      queryClient.setQueryData<ProviderCliUpdateStatus>(providerCliUpdateKey(providerId), next);
      void queryClient.invalidateQueries({ queryKey: updatesKey });
    },
  });
}

function useSaveProviderAutoUpdate(providerId: string) {
  const client = useClient();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (
      enabled: boolean,
    ): Promise<{
      enabled: boolean;
      refreshed: ProviderCliUpdateStatus | null;
      refreshError: string | null;
    }> => {
      await client.updateSettings({
        providers: {
          cliAutoUpdate: {
            [providerId]: { enabled },
          },
        },
      });
      try {
        const refreshed = await client.getProviderCliUpdate(providerId);
        return { enabled, refreshed, refreshError: null };
      } catch (err) {
        return { enabled, refreshed: null, refreshError: formatCliUpdateError(err) };
      }
    },
    onSuccess: ({ enabled, refreshed }) => {
      if (refreshed) {
        queryClient.setQueryData<ProviderCliUpdateStatus>(
          providerCliUpdateKey(providerId),
          refreshed,
        );
      } else {
        queryClient.setQueryData<ProviderCliUpdateStatus>(
          providerCliUpdateKey(providerId),
          (prev) =>
            prev
              ? {
                  ...prev,
                  autoUpdate: {
                    enabled,
                    effectiveEnabled: enabled
                      ? (prev.autoUpdate?.effectiveEnabled ?? false)
                      : false,
                    eligible: prev.autoUpdate?.eligible ?? false,
                    deferReason: prev.autoUpdate?.deferReason ?? null,
                    nextEligibleAt: prev.autoUpdate?.nextEligibleAt ?? null,
                    retryCount: prev.autoUpdate?.retryCount ?? 0,
                    maxRetries: prev.autoUpdate?.maxRetries ?? 1,
                    autoPausedReason: prev.autoUpdate?.autoPausedReason ?? null,
                  },
                }
              : prev,
        );
      }
    },
    onSettled: (result, err) => {
      if (!err) {
        void queryClient.invalidateQueries({ queryKey: snapshotKey });
        if (result && !result.refreshed) {
          void queryClient.invalidateQueries({ queryKey: providerCliUpdateKey(providerId) });
        }
      }
    },
  });
}

function useReinstallAfRoot() {
  const client = useClient();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (root: string) => client.afOp("install", { path: root }),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["setup", "provider-cli-update"] });
    },
  });
}

export function useCliUpdateSummaryOnly() {
  const { phone } = useViewport();
  const touch = useIsCoarsePointer();
  return phone || touch;
}

export function ProviderCliUpdateRow({
  providerId,
  providerLabel,
  installed,
  showHeaderTitle = false,
}: {
  providerId: string;
  providerLabel?: string;
  installed: boolean;
  showHeaderTitle?: boolean;
}) {
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const descriptorCaps = useOptionalSnapshotData((s) => {
    const target = normalizeAccountFailoverProvider(providerId);
    const fromRegistered = s.providers?.find(
      (p) => normalizeAccountFailoverProvider(p.id) === target,
    )?.capabilities;
    if (fromRegistered) return fromRegistered;
    return (
      s.runner.providers.find((p) => normalizeAccountFailoverProvider(p.id) === target)
        ?.capabilities ?? null
    );
  }, null);
  const savedAutoSetting = useOptionalSnapshotData(
    (s) => s.settings?.providers?.cliAutoUpdate?.[providerId]?.enabled ?? false,
    false,
  );
  const online = useBrowserOnline();
  const connectionLost = useLiveConnectionLost();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const hostKey = useConnectionStore((s) => s.hostInstanceId ?? "local");
  const hostAvailable = online && !connectionLost;
  const activeHostKey = useUpdateNoticeStore((s) => s.activeHostKey);
  const deferredByItem = useUpdateNoticeStore((s) => s.deferredByItem);
  const deferItem = useUpdateNoticeStore((s) => s.deferItem);
  const clearItemDeferral = useUpdateNoticeStore((s) => s.clearItemDeferral);
  const serverLookupSupported = descriptorCaps?.latestVersionCheck !== false;
  const serverAutoUpdateSupported = descriptorCaps?.optInAutoUpdate === true;
  const cliUpdateAvailable = isCapabilityAvailable(capabilities, "providers.cli_update");
  const globalAutoUpdateAvailable = isCapabilityAvailable(
    capabilities,
    "providers.cli_auto_update",
  );
  const autoUpdateAvailable = globalAutoUpdateAvailable && serverAutoUpdateSupported;
  const enabled = cliUpdateAvailable && installed;

  const { data, refetch, isFetching, error: loadError } = useProviderCliUpdate(providerId, enabled);
  const triggerMutation = useTriggerProviderCliUpdate(providerId);
  const autoUpdateMutation = useSaveProviderAutoUpdate(providerId);
  const reinstallMutation = useReinstallAfRoot();
  const [reinstallingRoot, setReinstallingRoot] = useState<string | null>(null);
  const [consentOpen, setConsentOpen] = useState(false);
  const [confirmInstallOpen, setConfirmInstallOpen] = useState(false);
  const [recheckingDomain, setRecheckingDomain] = useState<string | null>(null);
  const triggerLockRef = useRef(false);
  const toggleLockRef = useRef(false);

  const summaryOnly = useCliUpdateSummaryOnly();
  const isSameHost = activeHostKey === null || activeHostKey === hostKey;
  if (
    (confirmInstallOpen || consentOpen) &&
    (summaryOnly ||
      !hostAvailable ||
      !isSameHost ||
      viewOnly ||
      !enabled ||
      data?.installed === false)
  ) {
    setConfirmInstallOpen(false);
    setConsentOpen(false);
  }

  if (!enabled || data?.installed === false) return null;

  const itemKey = `${hostKey}|cli:${providerId.trim().toLowerCase()}`;
  const isUpdating = data?.state === "updating" || triggerMutation.isPending;
  const lastUpdate = data?.lastUpdate ?? null;
  const checkStatus = resolveCheckStatus(data);
  const isUnsupportedMethod = checkStatus === "unsupported_install_method";
  const latestVersion = data?.latestVersion?.trim() || null;
  const isDeferredForVersion =
    isSameHost &&
    checkStatus === "update_available" &&
    latestVersion !== null &&
    deferredByItem[itemKey] === latestVersion;
  const autoUpdate = data?.autoUpdate ?? null;
  const autoEnabled = autoUpdate ? autoUpdate.enabled : savedAutoSetting;
  const deferText = deferReasonLabel(autoUpdate?.deferReason);
  const pausedText = autoPausedReasonLabel(autoUpdate?.autoPausedReason);
  const nextEligibleText = formatIsoTimestamp(autoUpdate?.nextEligibleAt);
  const checkedAtText = formatIsoTimestamp(data?.checkedAt);
  const methodText = installMethodLabel(data?.installMethod);
  const detailLabel = outcomeDetailLabel(lastUpdate?.outcomeDetail);
  const recoveryGuidance = buildRecoveryGuidance(lastUpdate, autoUpdate, checkStatus);
  const postUpdateCheck = data?.postUpdateCheck ?? null;
  const postCheckItems = buildPostUpdateCheckItems(postUpdateCheck);
  const postCheckMeta = postUpdateCheck ? postUpdateCheckStatusLabel(postUpdateCheck.status) : null;
  const hasLoginPostCheckFailure = postCheckItems.some(
    (item) => item.domain === "login" && item.state === "needs",
  );

  const markState = isUpdating
    ? "idle"
    : lastUpdate?.outcome === "failed" || isUnsupportedMethod
      ? "no"
      : lastUpdate?.outcome === "updated"
        ? "ok"
        : "skip";

  const handleManualUpdate = () => {
    if (
      !hostAvailable ||
      viewOnly ||
      !serverLookupSupported ||
      isUpdating ||
      isUnsupportedMethod ||
      triggerLockRef.current
    )
      return;
    setConfirmInstallOpen(true);
  };

  const handleConfirmManualUpdate = () => {
    if (
      !hostAvailable ||
      viewOnly ||
      !serverLookupSupported ||
      isUpdating ||
      isUnsupportedMethod ||
      triggerLockRef.current
    )
      return;
    setConfirmInstallOpen(false);
    triggerLockRef.current = true;
    triggerMutation.mutate(undefined, {
      onSettled: () => {
        triggerLockRef.current = false;
      },
    });
  };

  const handleToggleDefer = () => {
    if (!latestVersion) return;
    if (isDeferredForVersion) {
      clearItemDeferral(itemKey);
    } else {
      deferItem(itemKey, latestVersion);
    }
  };

  const handleAutoToggleChange = (nextChecked: boolean) => {
    if (!hostAvailable || viewOnly || autoUpdateMutation.isPending || toggleLockRef.current) return;
    if (nextChecked) {
      if (isUnsupportedMethod) return;
      setConsentOpen(true);
      return;
    }
    toggleLockRef.current = true;
    autoUpdateMutation.mutate(false, {
      onSettled: () => {
        toggleLockRef.current = false;
      },
    });
  };

  const handleConfirmAutoEnable = () => {
    if (
      !hostAvailable ||
      viewOnly ||
      isUnsupportedMethod ||
      autoUpdateMutation.isPending ||
      toggleLockRef.current
    )
      return;
    setConsentOpen(false);
    toggleLockRef.current = true;
    autoUpdateMutation.mutate(true, {
      onSettled: () => {
        toggleLockRef.current = false;
      },
    });
  };

  const handleReinstall = (root: string) => {
    if (!hostAvailable || viewOnly || reinstallMutation.isPending) return;
    setReinstallingRoot(root);
    reinstallMutation.mutate(root, {
      onSettled: () => setReinstallingRoot((prev) => (prev === root ? null : prev)),
    });
  };

  const handleRecheckDomain = (domain: string) => {
    if (isFetching) return;
    setRecheckingDomain(domain);
    void refetch().finally(() => {
      setRecheckingDomain((prev) => (prev === domain ? null : prev));
    });
  };

  const displayName = providerLabel ?? providerId;
  const summary = (
    <div className="t-2xs flex flex-wrap items-center gap-[var(--s2u)] text-foreground">
      <span className="font-medium">{showHeaderTitle ? `${displayName} CLI` : "CLI 업데이트"}</span>
      {data?.currentVersion ? (
        <span
          className="font-mono text-muted-foreground"
          data-testid={`provider-cli-current-version-${providerId}`}
        >
          {data.currentVersion}
        </span>
      ) : null}
      {data ? (
        !serverLookupSupported ? (
          <span className="ink3" data-testid={`provider-cli-lookup-unsupported-${providerId}`}>
            최신 버전 조회 미지원
          </span>
        ) : checkStatus === "unavailable" ? (
          <span className="ink3" data-testid={`provider-cli-latest-unknown-${providerId}`}>
            {checkStatusLabel(checkStatus, data.latestVersion)}
          </span>
        ) : (
          <Badge
            tone={checkStatusTone(checkStatus)}
            data-testid={`provider-cli-check-status-${providerId}`}
          >
            {checkStatusLabel(checkStatus, data.latestVersion)}
          </Badge>
        )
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
  );

  if (summaryOnly) {
    return (
      <div
        className="min-w-0 space-y-[var(--s1_5u)] py-[var(--s3u)]"
        data-check={`${providerId}-cli-update`}
        data-testid={`provider-cli-update-row-${providerId}`}
      >
        {!hostAvailable || !isSameHost || loadError || !data ? (
          <span className="t-2xs text-muted-foreground">
            {displayName} CLI ·{" "}
            {hostAvailable && isSameHost && !loadError ? "확인 중…" : "연결 후 다시 확인하세요"}
          </span>
        ) : (
          <>
            {summary}
            {autoUpdateAvailable && (
              <span className="t-2xs text-muted-foreground">
                자동 업데이트 {autoEnabled ? "켜짐" : "꺼짐"}
              </span>
            )}
          </>
        )}
      </div>
    );
  }

  return (
    <div
      className={cn(
        showHeaderTitle
          ? "flex flex-wrap items-start gap-[var(--s3u)] py-[var(--s3u)]"
          : "wrow sub max-sm:flex max-sm:flex-wrap max-sm:items-start max-sm:gap-x-[var(--s3u)] max-sm:gap-y-[var(--s2u)] max-sm:px-[var(--s4u)] max-sm:py-[var(--s3u)]",
      )}
      data-check={`${providerId}-cli-update`}
      data-testid={`provider-cli-update-row-${providerId}`}
    >
      <span className="mk shrink-0 transition-all duration-300" data-r={markState}>
        {isUpdating ? (
          <Loader2 className="size-3.5 animate-spin" aria-hidden="true" />
        ) : lastUpdate?.outcome === "failed" || isUnsupportedMethod ? (
          <X className="size-3.5" strokeWidth={2.75} aria-hidden="true" />
        ) : lastUpdate?.outcome === "updated" ? (
          <Check className="size-4" strokeWidth={2.75} aria-hidden="true" />
        ) : (
          <ArrowUpCircle className="size-3.5" aria-hidden="true" />
        )}
      </span>
      <div className="min-w-0 flex-1 space-y-[var(--s1_5u)]">
        {summary}

        {methodText || checkedAtText || data?.executablePath ? (
          <div
            className="t-3xs ink3 flex flex-wrap items-center gap-x-[var(--s3u)] gap-y-[var(--s1u)]"
            data-testid={`provider-cli-meta-${providerId}`}
          >
            {methodText ? <span>설치 방식: {methodText}</span> : null}
            {checkedAtText ? <span>확인 시각: {checkedAtText}</span> : null}
            {data?.executablePath ? (
              <code className="inline-block max-w-full overflow-x-auto whitespace-nowrap align-bottom font-mono text-muted-foreground scroll-thin">
                {data.executablePath}
              </code>
            ) : null}
          </div>
        ) : null}

        {lastUpdate && (lastUpdate.beforeVersion || lastUpdate.afterVersion) ? (
          <div
            className="t-3xs ink3 font-mono"
            data-testid={`provider-cli-version-transition-${providerId}`}
          >
            {lastUpdate.beforeVersion ?? "?"} → {lastUpdate.afterVersion ?? "?"}
            {detailLabel ? <span className="ml-[var(--s2u)] font-sans">{detailLabel}</span> : null}
          </div>
        ) : detailLabel ? (
          <div className="t-3xs ink3" data-testid={`provider-cli-outcome-detail-${providerId}`}>
            {detailLabel}
          </div>
        ) : null}

        {deferText ? (
          <div
            className="t-2xs flex flex-wrap items-center gap-[var(--s1_5u)] text-muted-foreground"
            data-testid={`provider-cli-defer-reason-${providerId}`}
          >
            <Clock className="size-3.5 shrink-0" aria-hidden="true" />
            <span>{deferText}</span>
            {nextEligibleText ? (
              <span className="font-mono text-muted-foreground">· 예정: {nextEligibleText}</span>
            ) : null}
          </div>
        ) : null}

        {pausedText ? (
          <div
            className="rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--needs)_40%,transparent)] bg-[color-mix(in_oklch,var(--needs)_8%,transparent)] px-[var(--s2_5u)] py-[var(--s2u)]"
            data-testid={`provider-cli-auto-paused-${providerId}`}
          >
            <div className="t-2xs flex items-center gap-[var(--s1_5u)] font-medium text-foreground">
              <PauseCircle className="size-3.5 shrink-0 text-[var(--needs)]" aria-hidden="true" />
              <span>{pausedText}</span>
            </div>
          </div>
        ) : null}

        {recoveryGuidance ? (
          <div
            className="t-2xs rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] px-[var(--s2_5u)] py-[var(--s2u)] text-foreground"
            data-testid={`provider-cli-recovery-guide-${providerId}`}
          >
            {recoveryGuidance}
          </div>
        ) : null}

        {loadError ? (
          <div
            className="t-2xs text-status-failed/90"
            data-testid={`provider-cli-load-error-${providerId}`}
          >
            {formatCliUpdateError(loadError)}
          </div>
        ) : null}

        {triggerMutation.isError ? (
          <div
            className="t-2xs text-status-failed/90"
            data-testid={`provider-cli-update-error-${providerId}`}
          >
            {formatCliUpdateError(triggerMutation.error)}
          </div>
        ) : null}

        {autoUpdateMutation.isError ? (
          <div
            className="t-2xs text-status-failed/90"
            data-testid={`provider-cli-auto-error-${providerId}`}
          >
            {`저장 실패: ${formatCliUpdateError(autoUpdateMutation.error)}`}
          </div>
        ) : autoUpdateMutation.data?.refreshError ? (
          <div
            className="t-2xs text-status-failed/90"
            data-testid={`provider-cli-auto-error-${providerId}`}
          >
            {`저장됨 · 상태 새로고침 실패: ${autoUpdateMutation.data.refreshError}`}
          </div>
        ) : null}

        {autoUpdateAvailable ? (
          <div
            className="flex flex-wrap items-center justify-between gap-[var(--s2u)] rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] px-[var(--s3u)] py-[var(--s2u)]"
            data-testid={`provider-cli-auto-row-${providerId}`}
          >
            <div className="min-w-0 flex-1">
              <div className="t-2xs font-medium text-foreground">자동 업데이트</div>
              <div className="t-3xs ink3 mt-[var(--s0_5u)]">
                {isUnsupportedMethod
                  ? autoEnabled
                    ? "지원하지 않는 설치 방식입니다. 동의를 철회(끄기)할 수 있습니다."
                    : "지원하지 않는 설치 방식에서는 자동 업데이트를 켤 수 없습니다."
                  : autoEnabled
                    ? autoUpdate && !autoUpdate.effectiveEnabled
                      ? "동의가 저장되었지만 현재 자동 설치가 비활성 상태입니다."
                      : "배포 24시간 뒤 작업·승인 대기가 없을 때 설치하며 일시 오류만 하루 뒤 1회 재시도합니다."
                    : "기본값은 꺼짐입니다. 켜면 공식 안정판 배포 24시간 뒤 유휴 상태에서 설치합니다."}
              </div>
            </div>
            <Switch
              aria-label={`${displayName} 자동 업데이트`}
              data-testid={`provider-cli-auto-toggle-${providerId}`}
              checked={autoEnabled}
              disabled={
                !hostAvailable ||
                viewOnly ||
                autoUpdateMutation.isPending ||
                (isUnsupportedMethod && !autoEnabled)
              }
              onCheckedChange={handleAutoToggleChange}
            />
          </div>
        ) : globalAutoUpdateAvailable && !serverAutoUpdateSupported ? (
          <div className="t-3xs ink3" data-testid={`provider-cli-auto-unsupported-${providerId}`}>
            {serverLookupSupported
              ? "이 제공자는 자동 업데이트를 지원하지 않아 수동 업데이트만 사용할 수 있습니다."
              : "이 제공자는 최신 버전 조회와 자동 업데이트를 지원하지 않습니다."}
          </div>
        ) : null}

        {postUpdateCheck && postCheckMeta ? (
          <div
            className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s2_5u)]"
            data-testid={`provider-cli-post-check-${providerId}`}
          >
            <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
              <div className="t-2xs flex items-center gap-[var(--s1_5u)] font-medium text-foreground">
                <ShieldCheck className="size-3.5 shrink-0" aria-hidden="true" />
                <span>설치 후 기능 확인 (버전 판정과 분리)</span>
              </div>
              <Badge
                tone={postCheckMeta.tone}
                data-testid={`provider-cli-post-check-status-${providerId}`}
              >
                {postCheckMeta.label}
              </Badge>
            </div>
            <div className="mt-[var(--s2u)] grid grid-cols-1 gap-[var(--s1_5u)] sm:grid-cols-2">
              {postCheckItems.map((item) => (
                <div
                  key={item.domain}
                  className="flex items-center justify-between gap-[var(--s2u)] rounded-[var(--r-sm)] border border-[var(--line)] px-[var(--s2u)] py-[var(--s1_5u)]"
                  data-testid={`provider-cli-post-check-item-${providerId}-${item.domain}`}
                >
                  <div className="min-w-0 flex-1">
                    <div className="t-3xs font-medium text-foreground">{item.label}</div>
                    {item.detail ? (
                      <div className="t-3xs text-status-failed/90 break-words">{item.detail}</div>
                    ) : null}
                  </div>
                  {item.state === "ok" ? (
                    <Badge tone="done">정상</Badge>
                  ) : item.state === "unverified" ? (
                    <Badge tone="idle">미확인</Badge>
                  ) : (
                    <Button
                      size="xs"
                      variant="outline"
                      disabled={isFetching}
                      data-testid={`provider-cli-post-check-recheck-${providerId}-${item.domain}`}
                      onClick={() => handleRecheckDomain(item.domain)}
                    >
                      <RefreshCw
                        className={cn(
                          "size-3",
                          recheckingDomain === item.domain && isFetching && "animate-spin",
                        )}
                      />
                      상태 새로고침
                    </Button>
                  )}
                </div>
              ))}
            </div>
            {hasLoginPostCheckFailure ? (
              <p
                className="t-3xs ink3 mt-[var(--s2u)]"
                data-testid={`provider-cli-login-isolated-note-${providerId}`}
              >
                로그인 확인 실패 때문에 앱 전체나 다른 계정을 로그아웃하지 않습니다.
              </p>
            ) : null}
          </div>
        ) : null}

        {data?.afReinstallNeeded ? (
          <div
            className="rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--needs)_40%,transparent)] bg-[color-mix(in_oklch,var(--needs)_8%,transparent)] p-[var(--s2u)]"
            data-testid={`provider-cli-reinstall-notice-${providerId}`}
          >
            <div className="t-2xs flex items-center gap-[var(--s1_5u)] font-medium text-foreground">
              <TriangleAlert className="size-3.5 shrink-0 text-[var(--needs)]" aria-hidden="true" />
              <span>이 프로바이더를 쓰는 af 프로젝트는 재설치가 필요합니다</span>
            </div>
            {data.afReinstallRoots === null ? (
              <div className="mt-[var(--s1_5u)]">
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
              <ul className="mt-[var(--s1_5u)] space-y-[var(--s1u)]">
                {data.afReinstallRoots.map((root, idx) => {
                  const busy = reinstallingRoot === root && reinstallMutation.isPending;
                  return (
                    <li
                      key={root}
                      className="flex flex-wrap items-center justify-between gap-[var(--s2u)]"
                      data-testid={`provider-cli-reinstall-root-${providerId}-${idx}`}
                    >
                      <code className="t-3xs inline-block max-w-full overflow-x-auto whitespace-nowrap align-bottom font-mono text-muted-foreground scroll-thin">
                        {root}
                      </code>
                      <Button
                        size="xs"
                        variant="outline"
                        disabled={!hostAvailable || viewOnly || reinstallMutation.isPending}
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
                className="t-3xs mt-[var(--s1u)] text-status-failed/90"
                data-testid={`provider-cli-reinstall-error-${providerId}`}
              >
                {formatCliUpdateError(reinstallMutation.error)}
              </div>
            ) : null}
          </div>
        ) : null}
      </div>

      <div className="flex shrink-0 items-center gap-[var(--s2u)] max-sm:basis-full max-sm:flex-wrap max-sm:pl-[calc(var(--s6u)+var(--s3u))]">
        <Button
          size="xs"
          variant="ghost"
          disabled={!hostAvailable || !serverLookupSupported || isFetching || isUpdating}
          aria-label={`${displayName} 상태 새로고침`}
          data-testid={`provider-cli-refresh-btn-${providerId}`}
          onClick={() => void refetch()}
        >
          <RefreshCw className={cn("size-3.5", isFetching && "animate-spin")} aria-hidden="true" />
        </Button>
        {checkStatus === "update_available" && latestVersion ? (
          <Button
            size="xs"
            variant="ghost"
            data-testid={`provider-cli-later-btn-${providerId}`}
            onClick={handleToggleDefer}
          >
            {isDeferredForVersion ? "알림 다시 켜기" : "나중에"}
          </Button>
        ) : null}
        {!isUnsupportedMethod ? (
          <Button
            size="xs"
            variant="outline"
            disabled={!hostAvailable || viewOnly || !serverLookupSupported || isUpdating}
            data-testid={`provider-cli-update-btn-${providerId}`}
            onClick={handleManualUpdate}
          >
            {isUpdating ? (
              <Loader2 className="size-3.5 animate-spin" aria-hidden="true" />
            ) : (
              <ArrowUpCircle className="size-3.5" aria-hidden="true" />
            )}
            CLI 업데이트
          </Button>
        ) : null}
      </div>

      <Dialog open={confirmInstallOpen} onOpenChange={setConfirmInstallOpen}>
        <DialogContent data-testid={`provider-cli-confirm-install-dialog-${providerId}`}>
          <DialogHeader>
            <DialogTitle>{displayName} CLI 업데이트 확인</DialogTitle>
            <DialogDescription>
              {latestVersion
                ? `현재 버전에서 ${latestVersion} 버전으로 업데이트를 진행합니다.`
                : "공식 설치 경로를 통해 수동 업데이트를 진행합니다."}
            </DialogDescription>
          </DialogHeader>
          <div className="space-y-[var(--s2u)] text-[length:var(--t-ui)] text-muted-foreground">
            <p>같은 CLI 실행 파일을 쓰는 모든 계정에 동시에 영향을 미칩니다.</p>
            {data?.executablePath ? (
              <code className="block max-w-full overflow-x-auto whitespace-nowrap font-mono text-[length:var(--t-3xs)] scroll-thin">
                {data.executablePath}
              </code>
            ) : null}
          </div>
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              data-testid={`provider-cli-confirm-install-cancel-${providerId}`}
              onClick={() => setConfirmInstallOpen(false)}
            >
              취소
            </Button>
            <Button
              type="button"
              disabled={!hostAvailable || viewOnly || !serverLookupSupported || isUpdating}
              data-testid={`provider-cli-confirm-install-confirm-${providerId}`}
              onClick={handleConfirmManualUpdate}
            >
              업데이트 실행
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog open={consentOpen} onOpenChange={setConsentOpen}>
        <DialogContent data-testid={`provider-cli-auto-consent-dialog-${providerId}`}>
          <DialogHeader>
            <DialogTitle>{displayName} 자동 업데이트 켜기</DialogTitle>
            <DialogDescription>{AUTO_UPDATE_CONSENT_SUMMARY}</DialogDescription>
          </DialogHeader>
          <div className="space-y-[var(--s2u)] text-[length:var(--t-ui)] text-muted-foreground">
            <p>{AUTO_UPDATE_CONSENT_RETRY_NOTE}</p>
            <p>같은 설치 경로를 사용하는 모든 계정에 하나의 설정으로 적용됩니다.</p>
          </div>
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              data-testid={`provider-cli-auto-consent-cancel-${providerId}`}
              onClick={() => setConsentOpen(false)}
            >
              취소
            </Button>
            <Button
              type="button"
              disabled={
                !hostAvailable || viewOnly || isUnsupportedMethod || autoUpdateMutation.isPending
              }
              data-testid={`provider-cli-auto-consent-confirm-${providerId}`}
              onClick={handleConfirmAutoEnable}
            >
              켜기
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}

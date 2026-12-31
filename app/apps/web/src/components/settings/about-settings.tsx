import { bundledNoticesText as bundledNoticesRaw } from "virtual:web-third-party-notices";
import { CODEDEN_VERSION, classifyRemoteDevice } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import {
  ArrowLeft,
  ChevronRight,
  FileText,
  Lock,
  RefreshCw,
  Search,
  ShieldAlert,
  ShieldCheck,
  Smartphone,
  Sparkles,
  X,
} from "lucide-react";
import {
  useCallback,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { isImeComposingEvent } from "@/components/af/af-task-navigation";
import { useNow } from "@/components/factory-view/hooks";
import { NaraItem, NaraList, NaraMark, type NaraMarkState, NaraNote } from "@/components/nara";
import {
  Badge,
  BrandLogo,
  Button,
  type DsStatusTone,
  EmptyView,
} from "@/components/ui/design-system";
import { isMockMode, serverOrigin, useClient } from "@/lib/api";
import { messageTimestamp } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useLiveConnectionLost } from "@/lib/live-connection";
import { useOptionalSnapshotData } from "@/lib/queries";
import {
  captureConnectionResponseGuard,
  getSnapshotHost,
  getSnapshotReceivedAt,
  isConnectionResponseGuardCurrent,
  subscribeSnapshotHost,
} from "@/lib/snapshot-inbox";
import { useUpdates } from "@/lib/updates";
import { evaluateWebUpdate, useBrowserOnline, useUpdateNoticeStore } from "@/lib/web-update-policy";
import { useConnectionStore } from "@/stores/connection";
import {
  type AboutConnectionRequestInput,
  type AboutEnvironmentInfo,
  type AboutItemTone,
  buildVisibleConnectionRequests,
  consumeAboutReturnFocus,
  filterNoticeEntries,
  filterNoticeRawLines,
  NOTICE_PUBLIC_PATH,
  rememberAboutReturnFocus,
  resolveAboutVersions,
  resolveServerActivePairings,
  resolveWebNoticeStatus,
  type WebNoticeFetchOutcome,
  type WebNoticeResolutionState,
} from "./about-model";
import { SettingsSection } from "./settings-ui";
import { UpdateModeSummaryRow } from "./update-mode";
import { useOwnerSettingsAccess } from "./use-owner-settings-access";

export type AboutSubview = "about" | "notices" | "pairing";

export interface AboutSettingsProps {
  readonly webBundleVersion?: string;
  readonly initialView?: AboutSubview;
  readonly noticeSupport?: "supported" | "unsupported";
  readonly bundledNoticesText?: string | null;
  readonly loadDeployedNotice?: (signal?: AbortSignal) => Promise<WebNoticeFetchOutcome>;
  readonly extraConnectionRequests?: readonly AboutConnectionRequestInput[];
  readonly readOnlyOverride?: boolean;
}

const NOTICE_PAGE_SIZE = 50;

function markStateForTone(state: AboutItemTone): NaraMarkState {
  switch (state) {
    case "ok":
      return "checked";
    case "warn":
      return "warning";
    case "bad":
      return "failed";
    default:
      return "empty";
  }
}

function badgeToneForState(state: AboutItemTone): DsStatusTone {
  switch (state) {
    case "ok":
      return "done";
    case "warn":
      return "needs";
    case "bad":
      return "failed";
    default:
      return "idle";
  }
}

function noticeBadgeTone(state: WebNoticeResolutionState): DsStatusTone {
  switch (state) {
    case "ok":
      return "done";
    case "unsupported":
      return "needs";
    default:
      return "failed";
  }
}

function isExpectedResponseOrigin(responseUrl: string, expectedUrl: string): boolean {
  if (!responseUrl) return true;
  try {
    const base = typeof window !== "undefined" ? window.location.href : expectedUrl;
    return new URL(responseUrl, base).origin === new URL(expectedUrl, base).origin;
  } catch {
    return false;
  }
}

function captureAboutScope() {
  return {
    guard: captureConnectionResponseGuard(),
    connectionPeriod: useConnectionStore.getState().connectionPeriod,
    origin: serverOrigin,
  };
}

function assertAboutScopeCurrent(scope: ReturnType<typeof captureAboutScope>): void {
  const current = useConnectionStore.getState();
  if (
    !isConnectionResponseGuardCurrent(scope.guard) ||
    current.connectionPeriod !== scope.connectionPeriod ||
    serverOrigin !== scope.origin
  ) {
    throw new Error("Connection scope changed during request");
  }
}

async function fetchAboutEnvironment(signal?: AbortSignal): Promise<AboutEnvironmentInfo> {
  const targetUrl = `${serverOrigin}/.well-known/afdesk/environment`;
  const res = await fetch(targetUrl, {
    credentials: "include",
    cache: "no-store",
    redirect: "error",
    signal,
  });
  if (!res.ok) {
    throw new Error(`HTTP ${res.status}`);
  }
  if (!isExpectedResponseOrigin(res.url, targetUrl)) {
    throw new Error("Unexpected response origin");
  }
  const raw = (await res.json()) as Record<string, unknown>;
  return {
    serverVersion:
      typeof raw.serverVersion === "string"
        ? raw.serverVersion
        : typeof raw.version === "string"
          ? raw.version
          : null,
    afVersion: typeof raw.afVersion === "string" ? raw.afVersion : null,
    instanceId: typeof raw.instanceId === "string" ? raw.instanceId : null,
    checkedAt: new Date().toISOString(),
  };
}

async function fetchDeployedNotice(signal?: AbortSignal): Promise<WebNoticeFetchOutcome> {
  const targetUrl = `${serverOrigin}${NOTICE_PUBLIC_PATH}`;
  try {
    const res = await fetch(targetUrl, {
      credentials: "include",
      cache: "no-store",
      redirect: "error",
      signal,
    });
    if (res.status === 404) {
      return { kind: "missing", reason: "HTTP 404" };
    }
    if (!res.ok) {
      return { kind: "error", reason: `HTTP ${res.status}` };
    }
    if (!isExpectedResponseOrigin(res.url, targetUrl)) {
      return { kind: "error", reason: "unexpected origin" };
    }
    const contentType = (res.headers.get("content-type") ?? "").toLowerCase();
    if (contentType.includes("text/html")) {
      return { kind: "missing", reason: "HTML fallback" };
    }
    const text = await res.text();
    if (!text.trim()) {
      return { kind: "missing", reason: "empty" };
    }
    return {
      kind: "ok",
      text,
      versionHeader: res.headers.get("x-nara-notice-version"),
    };
  } catch (error) {
    return {
      kind: "error",
      reason: error instanceof Error ? error.message : String(error),
    };
  }
}

export function AboutSettings({
  webBundleVersion = CODEDEN_VERSION,
  initialView = "about",
  noticeSupport = "supported",
  bundledNoticesText = bundledNoticesRaw,
  loadDeployedNotice,
  extraConnectionRequests,
  readOnlyOverride,
}: AboutSettingsProps = {}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { lang, t } = useI18n();
  const isKo = lang === "ko";
  const online = useBrowserOnline();
  const connectionLost = useLiveConnectionLost();
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const rawHostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const connectionPeriod = useConnectionStore((s) => s.connectionPeriod);
  const hostKey = rawHostInstanceId ?? "local";
  const hostOnline = online && !connectionLost && !hostOriginExpired;

  const ownerAccess = useOwnerSettingsAccess();
  const snapshotServerVersion = useOptionalSnapshotData((s) => s.serverVersion, null);
  const settingsUpdateMode = useOptionalSnapshotData((s) => s.settings.updates.mode, "notify");
  const registeredProviders = useOptionalSnapshotData((s) => s.providers, undefined) ?? [];
  const runnerProviders = useOptionalSnapshotData((s) => s.runner.providers, []);
  const subscribeSnapshot = useCallback(
    (listener: () => void) => subscribeSnapshotHost(queryClient, listener),
    [queryClient],
  );
  const snapshotHost = useSyncExternalStore(
    subscribeSnapshot,
    () => getSnapshotHost(queryClient),
    () => undefined,
  );
  const snapshotCheckedAt = useSyncExternalStore(
    subscribeSnapshot,
    () => getSnapshotReceivedAt(queryClient),
    () => null,
  );
  const snapshotHostReplaced =
    hostOnline && snapshotHost !== undefined && snapshotHost !== null && snapshotHost !== hostKey;

  const updatesQuery = useUpdates();
  const activeUpdateHostKey = useUpdateNoticeStore((s) => s.activeHostKey);
  const deferredVersion = useUpdateNoticeStore((s) => s.deferredVersion);
  const lastSuccess = useUpdateNoticeStore((s) => s.lastSuccess);
  const checkFailure = useUpdateNoticeStore((s) => s.checkFailure);

  const environmentQuery = useQuery({
    queryKey: ["about", "environment", hostKey, connectionPeriod],
    queryFn: async ({ signal }) => {
      const scope = captureAboutScope();
      const requestHostKey = scope.guard.hostInstanceId ?? "local";
      const data = await fetchAboutEnvironment(signal);
      assertAboutScopeCurrent(scope);
      return { hostKey: requestHostKey, data };
    },
    enabled: client.kind === "http" && hostOnline,
    staleTime: 60_000,
    retry: false,
  });

  const setupQuery = useQuery({
    queryKey: ["about", "setup", hostKey, connectionPeriod],
    queryFn: async () => {
      const scope = captureAboutScope();
      const requestHostKey = scope.guard.hostInstanceId ?? "local";
      const data = await client.getSetupStatus();
      assertAboutScopeCurrent(scope);
      return { hostKey: requestHostKey, data };
    },
    enabled: hostOnline,
    staleTime: 60_000,
    retry: false,
  });

  const networkQuery = useQuery({
    queryKey: ["about", "network", hostKey, connectionPeriod],
    queryFn: async () => {
      const scope = captureAboutScope();
      const requestHostKey = scope.guard.hostInstanceId ?? "local";
      const data = await client.network.status();
      assertAboutScopeCurrent(scope);
      return { hostKey: requestHostKey, data };
    },
    enabled: hostOnline,
    staleTime: 30_000,
    retry: false,
  });

  const networkData = networkQuery.data?.hostKey === hostKey ? networkQuery.data.data : undefined;
  const remoteSession = networkData?.remote ?? false;
  const networkUnverified = hostOnline && (networkQuery.isError || !networkData);
  const readOnly =
    readOnlyOverride ?? (viewOnly || remoteSession || ownerAccess !== "owner" || networkUnverified);

  const [view, setView] = useState<AboutSubview>(initialView);
  const tailscaleQuery = useQuery({
    queryKey: ["about", "tailscale", hostKey, connectionPeriod],
    queryFn: async () => {
      const scope = captureAboutScope();
      const requestHostKey = scope.guard.hostInstanceId ?? "local";
      const data = await client.network.tailscale.status();
      assertAboutScopeCurrent(scope);
      return { hostKey: requestHostKey, data };
    },
    enabled: hostOnline && !readOnly && !snapshotHostReplaced,
    staleTime: 30_000,
    refetchInterval: view === "pairing" ? 5_000 : false,
    retry: false,
  });

  const [returnFocusId, setReturnFocusId] = useState<string | null>(null);
  const [noticeQuery, setNoticeQuery] = useState("");
  const [noticeMode, setNoticeMode] = useState<"list" | "raw">("list");
  const [visibleNoticeCount, setVisibleNoticeCount] = useState(NOTICE_PAGE_SIZE);
  const [dismissedByHost, setDismissedByHost] = useState<Record<string, readonly string[]>>({});
  const [actionStatus, setActionStatus] = useState("");

  const rootRef = useRef<HTMLDivElement | null>(null);
  const subviewHeadingRef = useRef<HTMLHeadingElement>(null);
  const viewRef = useRef<AboutSubview>(view);
  viewRef.current = view;

  const noticeLoader = loadDeployedNotice ?? (client.kind === "http" ? fetchDeployedNotice : null);
  const shouldFetchNotice =
    noticeSupport === "supported" &&
    hostOnline &&
    noticeLoader !== null &&
    (view === "notices" || loadDeployedNotice !== undefined);

  const deployedNoticeQuery = useQuery({
    queryKey: ["about", "deployed-notice", hostKey, connectionPeriod, Boolean(loadDeployedNotice)],
    queryFn: async ({ signal }) => {
      if (!noticeLoader) return null;
      const scope = captureAboutScope();
      const data = await noticeLoader(signal);
      assertAboutScopeCurrent(scope);
      return data;
    },
    enabled: shouldFetchNotice,
    staleTime: 60_000,
    retry: false,
  });

  const isSameUpdateHost = activeUpdateHostKey === hostKey;
  const environmentResult =
    environmentQuery.data?.hostKey === hostKey ? environmentQuery.data : null;
  const setupResult = setupQuery.data?.hostKey === hostKey ? setupQuery.data : null;
  const tailscaleData =
    tailscaleQuery.data?.hostKey === hostKey ? tailscaleQuery.data.data : undefined;
  const updateErrorMessage =
    updatesQuery.error instanceof Error
      ? updatesQuery.error.message
      : updatesQuery.error
        ? String(updatesQuery.error)
        : null;

  const versions = useMemo(
    () =>
      resolveAboutVersions({
        isKo,
        webBundleVersion,
        activeHostId: hostKey,
        snapshotHostId: snapshotHost,
        snapshotServerVersion,
        snapshotCheckedAt,
        online,
        connectionLost,
        hostOriginExpired,
        readOnly,
        updateStatus: isSameUpdateHost ? updatesQuery.data : undefined,
        updateHostId: isSameUpdateHost && updatesQuery.data ? hostKey : null,
        environmentInfo: environmentResult?.data ?? null,
        environmentHostId: environmentResult?.hostKey ?? null,
        environmentError: environmentQuery.isError
          ? environmentQuery.error instanceof Error
            ? environmentQuery.error.message
            : String(environmentQuery.error)
          : null,
        setupStatus: setupResult?.data,
        setupHostId: setupResult?.hostKey ?? null,
        setupError: setupQuery.isError
          ? setupQuery.error instanceof Error
            ? setupQuery.error.message
            : String(setupQuery.error)
          : null,
        registeredProviders,
        runnerProviders,
      }),
    [
      connectionLost,
      environmentQuery.error,
      environmentQuery.isError,
      environmentResult,
      hostKey,
      hostOriginExpired,
      isKo,
      isSameUpdateHost,
      online,
      readOnly,
      registeredProviders,
      runnerProviders,
      setupQuery.error,
      setupQuery.isError,
      setupResult,
      snapshotCheckedAt,
      snapshotHost,
      snapshotServerVersion,
      updatesQuery.data,
      webBundleVersion,
    ],
  );

  const updateAllowed = hostOnline && !versions.hostReplaced && isSameUpdateHost;

  const updateEvaluation = useMemo(
    () =>
      evaluateWebUpdate({
        webBundleVersion,
        snapshotServerVersion: versions.serverVersion,
        status: updateAllowed ? updatesQuery.data : undefined,
        lastSuccess: updateAllowed ? lastSuccess : null,
        checkError: updateAllowed ? updateErrorMessage : null,
        checkFailure: updateAllowed ? checkFailure : null,
        isChecking: hostOnline && updatesQuery.fetchStatus === "fetching",
        online: hostOnline,
        deferredVersion: updateAllowed ? deferredVersion : null,
        noticesEnabled: settingsUpdateMode !== "off",
      }),
    [
      checkFailure,
      deferredVersion,
      hostOnline,
      lastSuccess,
      settingsUpdateMode,
      updateAllowed,
      updateErrorMessage,
      updatesQuery.data,
      updatesQuery.fetchStatus,
      versions.serverVersion,
      webBundleVersion,
    ],
  );

  const updateNotConfigured =
    updateAllowed &&
    updatesQuery.data?.checkConfigured === false &&
    updateEvaluation.phase !== "checking" &&
    updateEvaluation.phase !== "offline" &&
    !updateErrorMessage &&
    !checkFailure;

  const updateSummaryText = updateNotConfigured
    ? t("settings.updateCheck.notConfigured")
    : updateEvaluation.phase === "disabled"
      ? t("settings.updateCheck.checksOff")
      : updateEvaluation.phase === "checking"
        ? t("settings.updates.titleChecking")
        : updateEvaluation.phase === "offline"
          ? `${t("settings.updates.titleOffline")} · ${t("settings.updates.copyOffline")}`
          : updateEvaluation.phase === "error"
            ? updateEvaluation.errorMessage
              ? t("settings.updateCheck.checkError", { error: updateEvaluation.errorMessage })
              : t("settings.updates.titleError")
            : updateEvaluation.phase === "available" && updateEvaluation.targetVersion
              ? t("settings.updateCheck.available", { version: updateEvaluation.targetVersion })
              : updateEvaluation.phase === "current"
                ? t("settings.updateCheck.latest")
                : t("settings.updateCheck.notChecked");

  const fetchedNoticeOutcome = useMemo<WebNoticeFetchOutcome | null>(() => {
    if (deployedNoticeQuery.data) return deployedNoticeQuery.data;
    if (deployedNoticeQuery.isError) {
      return {
        kind: "error",
        reason:
          deployedNoticeQuery.error instanceof Error
            ? deployedNoticeQuery.error.message
            : String(deployedNoticeQuery.error),
      };
    }
    return null;
  }, [deployedNoticeQuery.data, deployedNoticeQuery.error, deployedNoticeQuery.isError]);

  const noticeResolution = useMemo(
    () =>
      resolveWebNoticeStatus({
        isKo,
        supported: noticeSupport === "supported",
        online: hostOnline,
        fetched: fetchedNoticeOutcome,
        bundledText: bundledNoticesText,
        webBundleVersion,
        serverVersion: versions.serverVersion,
      }),
    [
      bundledNoticesText,
      fetchedNoticeOutcome,
      hostOnline,
      isKo,
      noticeSupport,
      versions.serverVersion,
      webBundleVersion,
    ],
  );

  const filteredNotices = useMemo(() => {
    const entries = noticeResolution.parsed?.entries ?? [];
    return filterNoticeEntries(entries, noticeQuery);
  }, [noticeQuery, noticeResolution.parsed?.entries]);

  const filteredRawText = useMemo(() => {
    if (!noticeResolution.parsed) return "";
    return filterNoticeRawLines(noticeResolution.parsed.raw, noticeQuery);
  }, [noticeQuery, noticeResolution.parsed]);

  const nowMs = useNow(view === "pairing" ? 1000 : 60_000);
  const dismissedSet = useMemo(
    () => new Set(dismissedByHost[hostKey] ?? []),
    [dismissedByHost, hostKey],
  );

  const currentActivePairing =
    hostOnline && !versions.hostReplaced ? (tailscaleData?.activePairing ?? null) : null;
  const currentActivePairings =
    hostOnline && !versions.hostReplaced ? tailscaleData?.activePairings : undefined;
  const serverActivePairings = useMemo(
    () =>
      resolveServerActivePairings({
        activePairing: currentActivePairing,
        activePairings: currentActivePairings,
      }),
    [currentActivePairing, currentActivePairings],
  );

  const visibleRequests = useMemo(() => {
    return buildVisibleConnectionRequests({
      activePairing: currentActivePairing,
      activePairings: currentActivePairings,
      extraRequests: hostOnline && !versions.hostReplaced ? extraConnectionRequests : undefined,
      dismissedIds: dismissedSet,
      nowMs,
      isKo,
    });
  }, [
    currentActivePairing,
    currentActivePairings,
    dismissedSet,
    extraConnectionRequests,
    hostOnline,
    isKo,
    nowMs,
    versions.hostReplaced,
  ]);

  const activePairingDismissedOpen =
    hostOnline &&
    !readOnly &&
    !versions.hostReplaced &&
    tailscaleData?.state === "pairing_open" &&
    serverActivePairings.length > 0 &&
    serverActivePairings.some((active) => dismissedSet.has(active.pairId)) &&
    visibleRequests.length === 0;
  const pairingOpenWithoutDetails =
    hostOnline &&
    !readOnly &&
    !versions.hostReplaced &&
    tailscaleData?.state === "pairing_open" &&
    serverActivePairings.length === 0 &&
    visibleRequests.length === 0;
  const pairingStatusUnverified =
    visibleRequests.length === 0 &&
    !activePairingDismissedOpen &&
    !pairingOpenWithoutDetails &&
    (!hostOnline || versions.hostReplaced || readOnly || tailscaleQuery.isError || !tailscaleData);

  const pairedMobileCount = useMemo(() => {
    if (!hostOnline || versions.hostReplaced || !networkData) return null;
    return networkData.devices.filter((d) => classifyRemoteDevice(d) === "mobile").length;
  }, [hostOnline, networkData, versions.hostReplaced]);

  const openSubview = useCallback((next: AboutSubview, openerId: string) => {
    setReturnFocusId(openerId);
    setView(next);
    if (next === "notices") {
      setVisibleNoticeCount(NOTICE_PAGE_SIZE);
    }
  }, []);

  const backToAbout = useCallback((statusMessage?: string) => {
    setView("about");
    if (statusMessage) setActionStatus(statusMessage);
  }, []);

  useLayoutEffect(() => {
    if (view !== "about") {
      subviewHeadingRef.current?.focus({ preventScroll: true });
      return;
    }
    const pendingExternalFocus = consumeAboutReturnFocus();
    const targetId = pendingExternalFocus ?? returnFocusId;
    if (!targetId) return;
    const node = rootRef.current?.querySelector<HTMLElement>(`#${CSS.escape(targetId)}`);
    if (node) {
      node.focus({ preventScroll: true });
      setReturnFocusId(null);
    }
  }, [view, returnFocusId]);

  const bindRootRef = useCallback(
    (node: HTMLDivElement | null) => {
      rootRef.current = node;
      if (!node) return;
      const onKeyDown = (event: KeyboardEvent) => {
        if (
          viewRef.current === "about" ||
          event.key !== "Escape" ||
          event.defaultPrevented ||
          isImeComposingEvent(event)
        ) {
          return;
        }
        event.preventDefault();
        event.stopPropagation();
        backToAbout();
      };
      window.addEventListener("keydown", onKeyDown, true);
      return () => {
        window.removeEventListener("keydown", onKeyDown, true);
      };
    },
    [backToAbout],
  );

  const handleDismissRequest = (requestId: string, deviceLabel: string) => {
    if (readOnly || versions.offline || versions.hostReplaced) return;
    setDismissedByHost((prev) => {
      const current = prev[hostKey] ?? [];
      if (current.includes(requestId)) return prev;
      return { ...prev, [hostKey]: [...current, requestId] };
    });
    void queryClient.invalidateQueries({
      queryKey: ["about", "tailscale", hostKey, connectionPeriod],
    });
    setActionStatus(
      isKo
        ? `${deviceLabel} 표시를 화면에서 닫았어요. 서버 취소는 지원되지 않으며 닫기·거절·만료는 승인 처리가 아니에요(실제 승인 0건).`
        : `Dismissed ${deviceLabel} locally. Server-side cancel is unavailable; dismissing, rejecting, or expiring never approves a device.`,
    );
  };

  if (view === "notices") {
    const parsed = noticeResolution.parsed;
    const totalEntries = parsed?.entries.length ?? 0;
    const shownEntries = filteredNotices.slice(0, visibleNoticeCount);
    const hasMoreEntries = filteredNotices.length > shownEntries.length;

    return (
      <div ref={bindRootRef} className="space-y-[var(--s5u)]" data-testid="about-notices-section">
        <div className="flex flex-wrap items-center gap-[var(--s2_5u)]">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            data-testid="about-subview-back"
            onClick={() => backToAbout()}
          >
            <ArrowLeft className="size-4" aria-hidden="true" />
            {isKo ? "정보로 돌아가기" : "Back to About"}
          </Button>
          <h2
            ref={subviewHeadingRef}
            tabIndex={-1}
            className="min-w-0 flex-1 text-[length:var(--t-title)] font-semibold text-fg outline-none"
          >
            {isKo ? "오픈소스 고지" : "Open-source notices"}
          </h2>
          <Badge
            tone={noticeBadgeTone(noticeResolution.state)}
            data-testid="about-notice-state-badge"
          >
            {noticeResolution.badgeLabel}
          </Badge>
        </div>

        {noticeResolution.state === "missing" ? (
          <>
            <NaraNote
              tone="failed"
              testId="about-notice-status-banner"
              title={isKo ? "고지 파일을 찾을 수 없어요" : "Notice file not found"}
              reason={noticeResolution.summary}
            />
            <EmptyView
              surface="card"
              data-testid="about-notice-missing-empty"
              iconName="blocked"
              title={isKo ? "파일 없음" : "File missing"}
              description={noticeResolution.pathLabel}
            />
          </>
        ) : noticeResolution.state === "error" ? (
          <>
            <NaraNote
              tone="failed"
              testId="about-notice-status-banner"
              title={isKo ? "고지 파일을 확인하지 못했어요" : "Could not verify notices"}
              reason={noticeResolution.summary}
            />
            <EmptyView
              surface="card"
              data-testid="about-notice-error-empty"
              iconName="blocked"
              title={isKo ? "확인 실패" : "Check failed"}
              description={noticeResolution.pathLabel}
            />
          </>
        ) : noticeResolution.state === "unsupported" ? (
          <>
            <NaraNote
              tone="info"
              testId="about-notice-status-banner"
              title={
                isKo
                  ? "이 환경은 수록 고지 열기를 지원하지 않아요"
                  : "Bundled notices are unsupported here"
              }
              reason={noticeResolution.summary}
            />
            <EmptyView
              surface="card"
              data-testid="about-notice-unsupported-empty"
              iconName="idle"
              title={isKo ? "미지원 환경" : "Unsupported environment"}
              description={noticeResolution.pathLabel}
            />
          </>
        ) : (
          <>
            {noticeResolution.state === "mismatch" ? (
              <NaraNote
                tone="failed"
                testId="about-notice-status-banner"
                title={isKo ? "고지 파일 버전이 현재 빌드와 달라요" : "Notice version mismatch"}
                reason={noticeResolution.summary}
              />
            ) : !noticeResolution.serverMatchVerified ? (
              <NaraNote
                tone={versions.offline ? "offline" : "info"}
                testId="about-notice-status-banner"
                title={
                  versions.offline
                    ? isKo
                      ? "오프라인 웹 빌드 수록 고지"
                      : "Offline web build notices"
                    : isKo
                      ? "현재 웹 빌드 수록 고지"
                      : "Current web build notices"
                }
                reason={noticeResolution.summary}
              />
            ) : null}

            <SettingsSection
              title={isKo ? "수록 고지 읽기 전용 · 오프라인 찾기" : "Read-only bundled notices"}
              description={noticeResolution.pathLabel}
            >
              <div className="space-y-[var(--s3u)] p-[var(--s4u)]">
                {parsed && parsed.upstreamNotices.length > 0 && (
                  <div
                    className="flex flex-wrap gap-[var(--s2u)]"
                    data-testid="about-notice-upstreams"
                  >
                    {parsed.upstreamNotices.map((block) => (
                      <Badge key={block.title} tone="idle">
                        {block.title} · {block.summary}
                      </Badge>
                    ))}
                  </div>
                )}

                <div className="flex flex-wrap items-center gap-[var(--s2u)]">
                  <label className="set-search min-w-0 flex-1">
                    <Search className="size-4 shrink-0" aria-hidden="true" />
                    <input
                      type="search"
                      value={noticeQuery}
                      onChange={(e) => {
                        setNoticeQuery(e.target.value);
                        setVisibleNoticeCount(NOTICE_PAGE_SIZE);
                      }}
                      placeholder={
                        isKo
                          ? "패키지명·버전·라이선스 찾기 (오프라인)"
                          : "Search package, version, or license (offline)"
                      }
                      aria-label={isKo ? "오픈소스 고지 찾기" : "Search open-source notices"}
                      data-testid="about-notice-search"
                    />
                  </label>
                  {noticeQuery && (
                    <Button
                      type="button"
                      size="sm"
                      variant="outline"
                      data-testid="about-notice-clear"
                      onClick={() => {
                        setNoticeQuery("");
                        setVisibleNoticeCount(NOTICE_PAGE_SIZE);
                      }}
                    >
                      <X className="size-3.5" aria-hidden="true" />
                      {isKo ? "지우기" : "Clear"}
                    </Button>
                  )}
                  <fieldset
                    className="seg border-0 p-0"
                    aria-label={isKo ? "고지 보기 방식" : "Notice view mode"}
                  >
                    <Button
                      type="button"
                      variant="unstyled"
                      size="unstyled"
                      aria-pressed={noticeMode === "list"}
                      data-testid="about-notice-mode-list"
                      onClick={() => setNoticeMode("list")}
                      className="nara-focus-inset ds-press hover:bg-[var(--hov)] hover:text-[var(--fg)]"
                    >
                      {isKo ? "목록" : "List"}
                    </Button>
                    <Button
                      type="button"
                      variant="unstyled"
                      size="unstyled"
                      aria-pressed={noticeMode === "raw"}
                      data-testid="about-notice-mode-raw"
                      onClick={() => setNoticeMode("raw")}
                      className="nara-focus-inset ds-press hover:bg-[var(--hov)] hover:text-[var(--fg)]"
                    >
                      {isKo ? "원문" : "Raw text"}
                    </Button>
                  </fieldset>
                </div>

                <p
                  className="text-[length:var(--t-2xs)] text-[var(--fg3)]"
                  data-testid="about-notice-count"
                >
                  {isKo
                    ? `${filteredNotices.length} / ${totalEntries}건 (JS/Node ${parsed?.jsCount ?? 0} · Rust ${parsed?.rustCount ?? 0})`
                    : `${filteredNotices.length} / ${totalEntries} packages (JS/Node ${parsed?.jsCount ?? 0} · Rust ${parsed?.rustCount ?? 0})`}
                </p>

                {noticeMode === "raw" ? (
                  <pre
                    data-testid="about-notices-raw"
                    className="max-h-96 overflow-auto rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s3u)] font-mono text-[length:var(--t-2xs)] whitespace-pre-wrap text-[var(--fg2)] scroll-thin"
                  >
                    {filteredRawText || (isKo ? "일치하는 줄이 없어요." : "No matching lines.")}
                  </pre>
                ) : shownEntries.length > 0 ? (
                  <div className="space-y-[var(--s3u)]">
                    <NaraList data-testid="about-notice-list">
                      {shownEntries.map((entry) => (
                        <NaraItem
                          key={entry.id}
                          icon={FileText}
                          title={`${entry.name}@${entry.version}`}
                          sub={entry.source ? `${entry.group} · ${entry.source}` : entry.group}
                          action={<Badge tone="idle">{entry.license}</Badge>}
                        />
                      ))}
                    </NaraList>
                    {hasMoreEntries && (
                      <Button
                        type="button"
                        size="sm"
                        variant="outline"
                        data-testid="about-notice-load-more"
                        onClick={() => setVisibleNoticeCount((count) => count + NOTICE_PAGE_SIZE)}
                      >
                        {isKo
                          ? `더 보기 (${filteredNotices.length - shownEntries.length}건 남음)`
                          : `Show more (${filteredNotices.length - shownEntries.length} remaining)`}
                      </Button>
                    )}
                  </div>
                ) : (
                  <EmptyView
                    surface="card"
                    data-testid="about-notice-search-empty"
                    iconName="idle"
                    title={isKo ? "검색 결과 없음" : "No matches"}
                    description={
                      isKo
                        ? `“${noticeQuery}”와 맞는 패키지가 없어요.`
                        : `No packages match "${noticeQuery}".`
                    }
                  />
                )}

                <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                  {isKo
                    ? "고지를 열어도 진단 복사·외부 전송·통계 설정 변경은 일어나지 않아요."
                    : "Opening notices never copies diagnostics, sends data externally, or changes telemetry settings."}
                </p>
              </div>
            </SettingsSection>
          </>
        )}

        <div className="flex flex-wrap items-center gap-[var(--s2u)]">
          <Button type="button" size="sm" variant="outline" onClick={() => backToAbout()}>
            {isKo ? "정보로 돌아가기" : "Back to About"}
          </Button>
          <Button asChild size="sm" variant="outline">
            <Link to="/settings/$section" params={{ section: "privacy" }}>
              {isKo ? "개인정보와 기기 권한" : "Privacy & permissions"}
            </Link>
          </Button>
          <Button asChild size="sm" variant="outline">
            <Link to="/incidents">{isKo ? "안전·진단" : "Safety & diagnostics"}</Link>
          </Button>
        </div>
      </div>
    );
  }

  if (view === "pairing") {
    return (
      <div ref={bindRootRef} className="space-y-[var(--s5u)]" data-testid="about-pairing-section">
        <div className="flex flex-wrap items-center gap-[var(--s2_5u)]">
          <Button
            type="button"
            variant="ghost"
            size="sm"
            data-testid="about-subview-back"
            onClick={() => backToAbout()}
          >
            <ArrowLeft className="size-4" aria-hidden="true" />
            {isKo ? "정보로 돌아가기" : "Back to About"}
          </Button>
          <h2
            ref={subviewHeadingRef}
            tabIndex={-1}
            className="min-w-0 flex-1 text-[length:var(--t-title)] font-semibold text-fg outline-none"
          >
            {isKo ? "휴대폰 연결" : "Phone pairing"}
          </h2>
          {readOnly && <Badge tone="needs">{isKo ? "읽기 전용" : "Read-only"}</Badge>}
        </div>

        <NaraNote
          tone={versions.offline ? "offline" : "info"}
          testId="about-pairing-notice"
          title={
            versions.offline
              ? isKo
                ? "오프라인 상태에서는 연결 요청을 확인할 수 없어요"
                : "Connection requests unavailable offline"
              : readOnly
                ? isKo
                  ? "읽기 전용 기기입니다"
                  : "Read-only session"
                : isKo
                  ? "연결 요청 확인 전용"
                  : "Connection request inspection"
          }
          reason={
            versions.offline
              ? isKo
                ? "연결이 복구된 뒤 기기·업데이트 화면에서 확인하세요."
                : "Reconnect to inspect pairing requests."
              : readOnly
                ? isKo
                  ? "읽기 전용 사용자는 새 연결 권한을 얻거나 기기를 승인할 수 없어요."
                  : "Read-only sessions cannot grant pairing access or approve devices."
                : isKo
                  ? "이 화면을 열거나 요청을 닫아도 기기 승인 처리가 일어나지 않아요. 한 요청을 닫아도 다른 요청은 유지돼요."
                  : "Opening or dismissing a request never approves a device. Dismissing one request leaves other requests intact."
          }
        />

        <SettingsSection
          title={
            activePairingDismissedOpen
              ? isKo
                ? "대기 중인 연결 요청 (화면에서 닫음 · 열린 코드 있음)"
                : "Pending connection requests (dismissed · open code)"
              : pairingOpenWithoutDetails
                ? isKo
                  ? "대기 중인 연결 요청 (열린 요청 있음)"
                  : "Pending connection requests (open request)"
                : pairingStatusUnverified
                  ? isKo
                    ? "대기 중인 연결 요청 (확인 불가)"
                    : "Pending connection requests (unverified)"
                  : isKo
                    ? `대기 중인 연결 요청 (${visibleRequests.length})`
                    : `Pending connection requests (${visibleRequests.length})`
          }
          description={
            isKo
              ? "확인 가능한 기기·범위·만료·취소를 표시합니다. 새 QR 발급과 기기 관리는 기존 기기 · 업데이트 화면에서 진행합니다."
              : "Shows device, scope, expiry, and dismissal without approving. Manage pairing QR codes in Device & updates."
          }
        >
          {visibleRequests.length === 0 ? (
            <div className="p-[var(--s4u)]">
              {activePairingDismissedOpen ? (
                <EmptyView
                  surface="card"
                  data-testid="about-pairing-dismissed-open"
                  iconName="blocked"
                  title={
                    isKo
                      ? "화면에서 닫음 · 서버에 열린 코드 있음"
                      : "Dismissed locally · Open code on server"
                  }
                  description={
                    isKo
                      ? "표시하던 페어링 코드를 화면에서 닫았어요. 서버에는 열린 코드가 아직 남아 있을 수 있으며, 닫기는 취소나 승인이 아니에요(실제 승인 0건)."
                      : "The displayed pairing code was dismissed locally. Open codes may still remain on the server; dismissing never cancels or approves a device (approvals: 0)."
                  }
                />
              ) : pairingOpenWithoutDetails ? (
                <EmptyView
                  surface="card"
                  data-testid="about-pairing-open-unverified"
                  iconName="blocked"
                  title={
                    isKo ? "열린 요청 있음 · 상세 확인 불가" : "Open request · Details unavailable"
                  }
                  description={
                    isKo
                      ? "서버가 열린 페어링 상태를 알렸지만 기기·범위·만료 상세가 없어요. 기기 · 업데이트 화면에서 확인하세요."
                      : "The server reported an open pairing state without pairId, scope, or expiry details. Check Device & updates."
                  }
                />
              ) : pairingStatusUnverified ? (
                <EmptyView
                  surface="card"
                  data-testid="about-pairing-unverified"
                  iconName="idle"
                  title={isKo ? "요청 상태 확인 불가" : "Request status unavailable"}
                  description={
                    !hostOnline
                      ? isKo
                        ? "오프라인 상태에서는 연결 요청을 확인할 수 없어요. 요청 없음으로 단정하지 않아요."
                        : "Cannot verify connection requests while offline. Absence is not assumed."
                      : versions.hostReplaced
                        ? isKo
                          ? "서버가 교체되어 새 연결의 요청 상태를 확인하고 있어요."
                          : "Server changed; waiting to verify requests for the new connection."
                        : readOnly
                          ? isKo
                            ? "읽기 전용 또는 권한 미확인 상태에서는 서버의 열린 요청을 조회하지 않아요."
                            : "Open requests are not queried while read-only or access is unverified."
                          : tailscaleQuery.isError
                            ? isKo
                              ? "연결 요청 상태를 읽지 못했어요. 요청 없음으로 단정하지 않아요."
                              : "Could not read connection request status."
                            : isKo
                              ? "연결 요청 상태를 확인하는 중이에요."
                              : "Checking connection request status."
                  }
                />
              ) : (
                <EmptyView
                  surface="card"
                  data-testid="about-pairing-empty"
                  iconName="idle"
                  title={isKo ? "대기 중인 요청 없음" : "No pending requests"}
                  description={
                    isKo
                      ? "현재 표시할 대기 중인 연결 요청이 없어요. 실제 승인 0건입니다."
                      : "There are no pending connection requests to display. Approvals triggered: 0."
                  }
                />
              )}
            </div>
          ) : (
            <div className="p-[var(--s3u)]" data-testid="about-pairing-requests">
              <NaraList>
                {visibleRequests.map((req) => (
                  <NaraItem
                    key={req.id}
                    data-testid={`about-pairing-request-${req.id}`}
                    icon={Smartphone}
                    title={req.device}
                    sub={
                      req.isExpired
                        ? isKo
                          ? `${req.scopeLabel} · 만료됨 (만료는 승인이 아니에요)`
                          : `${req.scopeLabel} · Expired (expiration is not approval)`
                        : isKo
                          ? `${req.scopeLabel} · 만료: ${messageTimestamp(req.expiresAt, lang) || req.expiresAt}${req.isCodeOnly ? " · 서버 취소 불가(화면 닫기만 가능)" : ""}`
                          : `${req.scopeLabel} · Expires: ${messageTimestamp(req.expiresAt, lang) || req.expiresAt}${req.isCodeOnly ? " · Server cancel unavailable (local dismiss only)" : ""}`
                    }
                    tone={req.isExpired ? "warning" : undefined}
                    action={
                      <div className="flex flex-wrap items-center gap-[var(--s2u)]">
                        {req.isExpired && <Badge tone="needs">{isKo ? "만료됨" : "Expired"}</Badge>}
                        <Button
                          type="button"
                          size="sm"
                          variant="outline"
                          disabled={readOnly || versions.offline || versions.hostReplaced}
                          data-testid={`about-dismiss-request-${req.id}`}
                          onClick={() => handleDismissRequest(req.id, req.device)}
                        >
                          {isKo ? "닫기" : "Dismiss"}
                        </Button>
                      </div>
                    }
                  />
                ))}
              </NaraList>
            </div>
          )}
        </SettingsSection>

        <SettingsSection
          title={isKo ? "기존 기기 연결 화면" : "Existing device pairing"}
          description={
            pairedMobileCount !== null
              ? isKo
                ? `현재 페어링된 모바일 기기 ${pairedMobileCount}대`
                : `Paired mobile devices: ${pairedMobileCount}`
              : isKo
                ? "기기 연결 상태는 기기 · 업데이트 화면에서 확인할 수 있어요."
                : "Inspect device pairing in Device & updates."
          }
        >
          <div className="flex flex-wrap items-center justify-between gap-[var(--s3u)] p-[var(--s4u)]">
            <span className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
              {readOnly
                ? isKo
                  ? "읽기 전용 권한으로 이동합니다. 새 기기 승인이나 QR 발급은 잠겨 있어요."
                  : "Opens in read-only mode. Pairing issuance and approvals stay locked."
                : isKo
                  ? "Tailscale 모바일 페어링과 연결된 기기 관리는 기존 기기 · 업데이트 경로를 재사용해요."
                  : "Reuses the existing Device & updates path for Tailscale pairing and devices."}
            </span>
            <Button asChild size="sm" variant="outline" data-testid="about-pairing-open-settings">
              <Link to="/settings/$section" params={{ section: "updates" }}>
                {isKo ? "기기 · 업데이트 열기" : "Open Device & updates"}
                <ChevronRight className="size-3.5" aria-hidden="true" />
              </Link>
            </Button>
          </div>
        </SettingsSection>

        {actionStatus && (
          <p
            role="status"
            aria-live="polite"
            data-testid="about-pairing-status"
            className="text-[length:var(--t-2xs)] text-[var(--fg3)]"
          >
            {actionStatus}
          </p>
        )}
      </div>
    );
  }

  return (
    <div ref={bindRootRef} className="space-y-[var(--s6u)]" data-testid="settings-about-panel">
      {versions.banner && (
        <NaraNote
          tone={versions.offline ? "offline" : versions.banner.kind === "bad" ? "failed" : "info"}
          testId="about-status-banner"
          title={versions.banner.title}
          reason={versions.banner.sub}
        />
      )}

      <SettingsSection title={t("settings.about.title")} testId="about-hero">
        <div className="@container">
          <div className="flex flex-col items-start gap-[var(--s3u)] p-[var(--s5u)] @[30rem]:flex-row @[30rem]:items-center @[30rem]:gap-[var(--s4u)]">
            <BrandLogo size={44} label="Nara" />
            <div className="min-w-0 flex-1 space-y-[var(--s1_5u)]">
              <div className="flex flex-wrap items-center gap-[var(--s2u)]">
                <strong className="text-[length:var(--t-title)] font-semibold text-[var(--fg)]">
                  Nara
                </strong>
                <span
                  data-testid="about-primary-version"
                  className="font-mono text-[length:var(--t-ui)] text-[var(--fg2)]"
                >
                  {versions.primaryVersionLabel}
                </span>
                <Badge tone="running">{isKo ? "웹 · 서버 우선" : "Web · Server first"}</Badge>
                {readOnly && <Badge tone="needs">{isKo ? "읽기 전용" : "Read-only"}</Badge>}
              </div>
              <p className="text-[length:var(--t-ui)] text-[var(--fg3)]">
                {t("settings.about.tagline")}
              </p>
              <div
                data-testid="about-secondary-version"
                className="flex flex-wrap items-center gap-[var(--s2u)] text-[length:var(--t-2xs)] text-[var(--fg3)]"
              >
                <span className="font-mono">{versions.secondaryVersionLabel}</span>
                <span aria-hidden="true">·</span>
                <span>
                  {isKo
                    ? "열기만으로 자동 설치·업데이트·기기 승인이 실행되지 않아요"
                    : "Opening this screen never installs, updates, or approves devices"}
                </span>
              </div>
              <div
                data-testid="update-check"
                data-phase={updateNotConfigured ? "not-configured" : updateEvaluation.phase}
                className="pt-[var(--s1u)] text-[length:var(--t-2xs)] text-[var(--fg3)]"
              >
                <span data-testid="update-check-status-text">{updateSummaryText}</span>
              </div>
              {isMockMode && (
                <p className="text-[length:var(--t-2xs)] text-status-waiting">
                  {t("settings.about.mockBanner")}
                </p>
              )}
            </div>
          </div>
        </div>
        <UpdateModeSummaryRow />
      </SettingsSection>

      <SettingsSection
        testId="about-versions-section"
        title={isKo ? "앱 · 서버 · 명령줄 도구 버전" : "App · Server · CLI versions"}
        description={
          isKo
            ? "확인하지 못한 항목이나 오프라인 상태는 최신으로 표시하지 않아요. 서버 교체 시 이전 결과는 버려요."
            : "Unverified or offline entries are never marked up to date. Results from a replaced server are discarded."
        }
      >
        <div className="p-[var(--s3u)]">
          <NaraList data-testid="about-versions-list">
            {versions.items.map((item) => {
              const checkedLabel = item.checkedAt
                ? isKo
                  ? `확인: ${messageTimestamp(item.checkedAt, lang) || item.checkedAt}`
                  : `Checked: ${messageTimestamp(item.checkedAt, lang) || item.checkedAt}`
                : null;
              return (
                <NaraItem
                  key={item.id}
                  data-testid={`about-version-row-${item.id}`}
                  data-version-state={item.state}
                  lead={<NaraMark state={markStateForTone(item.state)} />}
                  title={`${item.label} · ${item.version}`}
                  sub={checkedLabel ? `${item.detail} · ${checkedLabel}` : item.detail}
                  tone={
                    item.state === "bad" ? "failed" : item.state === "warn" ? "warning" : undefined
                  }
                  action={
                    <Badge
                      tone={badgeToneForState(item.state)}
                      data-testid={`about-version-badge-${item.id}`}
                    >
                      {item.badge}
                    </Badge>
                  }
                />
              );
            })}
          </NaraList>
        </div>
      </SettingsSection>

      <SettingsSection
        testId="about-links-section"
        title={isKo ? "이동" : "Navigation"}
        description={
          isKo
            ? "권한에 맞는 기존 설정과 연결 화면으로 이동합니다."
            : "Navigate to existing settings and connection screens matching your access level."
        }
      >
        <div className="p-[var(--s3u)]">
          <NaraList>
            <NaraItem
              icon={RefreshCw}
              title={isKo ? "업데이트" : "Updates"}
              sub={
                isKo
                  ? "업데이트 확인 방식(끄기·알림 받기·버전 확인)은 업데이트 화면 한 곳에서만 바꿀 수 있어요."
                  : "Update check settings are managed in one place under Device & updates."
              }
              action={
                <Button
                  asChild
                  size="sm"
                  variant="outline"
                  id="about-go-updates"
                  data-testid="about-go-updates"
                >
                  <Link to="/settings/$section" params={{ section: "updates" }}>
                    {isKo ? "열기" : "Open"}
                    <ChevronRight className="size-3.5" aria-hidden="true" />
                  </Link>
                </Button>
              }
            />
            <NaraItem
              icon={Smartphone}
              title={isKo ? "휴대폰 연결" : "Phone pairing"}
              sub={
                readOnly
                  ? isKo
                    ? "읽기 전용이라 연결 상태와 목록만 확인할 수 있어요."
                    : "Read-only access: inspect connection status without granting access."
                  : isKo
                    ? "기기 요청·범위·만료·취소를 확인해요. 열기만으로 승인되지 않아요."
                    : "Inspect device requests, scope, expiry, and dismissal without approving."
              }
              action={
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  id="about-go-pairing"
                  data-testid="about-go-pairing"
                  onClick={() => openSubview("pairing", "about-go-pairing")}
                >
                  {isKo ? "열기" : "Open"}
                  <ChevronRight className="size-3.5" aria-hidden="true" />
                </Button>
              }
            />
            <NaraItem
              icon={Sparkles}
              title={isKo ? "초기 설정" : "First-run setup"}
              sub={
                isKo
                  ? "닫아도 기존 저장값과 초점을 유지해요."
                  : "Closing first-run setup preserves your saved settings and restores focus."
              }
              action={
                <Button
                  asChild
                  size="sm"
                  variant="outline"
                  id="about-go-setup"
                  data-testid="about-go-setup"
                >
                  <Link to="/setup" onClick={() => rememberAboutReturnFocus("about-go-setup")}>
                    {isKo ? "열기" : "Open"}
                    <ChevronRight className="size-3.5" aria-hidden="true" />
                  </Link>
                </Button>
              }
            />
          </NaraList>
        </div>
      </SettingsSection>

      <SettingsSection
        testId="about-help-section"
        title={
          isKo ? "오픈소스 고지 · 개인정보 · 진단" : "Open-source notices · Privacy · Diagnostics"
        }
        description={
          isKo
            ? "읽기 전용 안내와 기존 개인정보·안전·진단 경로를 연결합니다."
            : "Read-only notices linked to existing privacy and safety diagnostics paths."
        }
      >
        <div className="p-[var(--s3u)]">
          <NaraList>
            <NaraItem
              icon={FileText}
              title={
                isKo
                  ? "오픈소스 고지 (THIRD_PARTY_NOTICES.txt)"
                  : "Open-source notices (THIRD_PARTY_NOTICES.txt)"
              }
              sub={noticeResolution.summary}
              tone={
                noticeResolution.state === "missing" ||
                noticeResolution.state === "mismatch" ||
                noticeResolution.state === "error"
                  ? "failed"
                  : noticeResolution.state === "unsupported"
                    ? "warning"
                    : undefined
              }
              action={
                <div className="flex flex-wrap items-center gap-[var(--s2u)]">
                  <Badge
                    tone={noticeBadgeTone(noticeResolution.state)}
                    data-testid="about-notices-summary-badge"
                  >
                    {noticeResolution.badgeLabel}
                  </Badge>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    id="about-open-notices"
                    data-testid="about-open-notices"
                    onClick={() => openSubview("notices", "about-open-notices")}
                  >
                    {isKo ? "열기" : "Open"}
                    <ChevronRight className="size-3.5" aria-hidden="true" />
                  </Button>
                </div>
              }
            />
            <NaraItem
              icon={ShieldCheck}
              title={isKo ? "개인정보와 기기 권한" : "Privacy & device permissions"}
              sub={
                isKo
                  ? "사용 통계 전송 안 함 · 진단 미리보기 · 브라우저/OS 권한 상태 확인"
                  : "No usage telemetry · Diagnostics preview · Browser/OS permission status"
              }
              action={
                <Button
                  asChild
                  size="sm"
                  variant="outline"
                  id="about-go-privacy"
                  data-testid="about-go-privacy"
                >
                  <Link to="/settings/$section" params={{ section: "privacy" }}>
                    {isKo ? "열기" : "Open"}
                    <ChevronRight className="size-3.5" aria-hidden="true" />
                  </Link>
                </Button>
              }
            />
            <NaraItem
              icon={ShieldAlert}
              title={isKo ? "안전·진단" : "Safety & diagnostics"}
              sub={
                isKo
                  ? "연결·실행 장애 기록 및 문제 해결 화면으로 이동해요."
                  : "Open incident records and troubleshooting diagnostics."
              }
              action={
                <Button
                  asChild
                  size="sm"
                  variant="outline"
                  id="about-go-safety"
                  data-testid="about-go-safety"
                >
                  <Link to="/incidents">
                    {isKo ? "열기" : "Open"}
                    <ChevronRight className="size-3.5" aria-hidden="true" />
                  </Link>
                </Button>
              }
            />
            <NaraItem
              icon={Lock}
              title={isKo ? "개인정보 처리방침 주소" : "Privacy policy URL"}
              sub={
                isKo
                  ? "미확인 사유: 저장소에 공개 정책 주소가 없어요. 기존 보안 문서는 app/SECURITY.md를 확인하세요. 담당 범위: 저장소 문서·배포 설정 확인 필요."
                  : "Unverified: no public policy URL is configured in this repository. See existing app/SECURITY.md for security reporting. Owner scope: repository docs and deployment configuration."
              }
              tone="warning"
              action={
                <Badge tone="needs" data-testid="about-privacy-policy-status">
                  {isKo ? "미확인" : "Unverified"}
                </Badge>
              }
            />
          </NaraList>
        </div>
      </SettingsSection>

      {actionStatus && (
        <p
          role="status"
          aria-live="polite"
          data-testid="about-action-status"
          className="text-[length:var(--t-2xs)] text-[var(--fg3)]"
        >
          {actionStatus}
        </p>
      )}
    </div>
  );
}

import {
  isAgentEnvelope,
  type ProviderFailoverPayload,
  type RateLimitsResponse,
  type RateLimitWindow,
  type Snapshot,
  type UiLanguage,
  type UsageCostStatus,
  type UsageTotals,
} from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { Link, useParams, useRouterState } from "@tanstack/react-router";
import {
  Activity,
  AlertTriangle,
  ArrowUpDown,
  ChevronDown,
  Ellipsis,
  Monitor,
  Search,
  Shield,
  ShieldCheck,
  Square,
} from "lucide-react";
import {
  createContext,
  type ReactNode,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { AfGlobalHoldButton } from "@/components/af/af-hold-banner";
import { Hotkey } from "@/components/common/bits";
import { useNow } from "@/components/factory-view/hooks";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { usageKeys, useRateLimits, useUsageReport } from "@/components/usage/api";
import {
  currentLimit,
  localTzOffsetMinutes,
  money,
  quotaPeriod,
  remainingLimit,
  resolveProviderDisplayName,
} from "@/components/usage/format";
import { useClient } from "@/lib/api";
import { statusTone, until } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useClientDisconnected } from "@/lib/offline-guard";
import { useOptionalSnapshotData, useProject, useSession, useSnapshotData } from "@/lib/queries";
import { onLiveEvent } from "@/lib/realtime";
import { runnerStatusText } from "@/lib/runner-status";
import { isWorkSession } from "@/lib/session-filter";
import { shellMetrics } from "@/lib/shell-metrics";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";
import { useUiStore } from "@/stores/ui";
import { useBotsStatus } from "./bots-status";
import { ProjectTitleMenu } from "./project-title-menu";
import { resolveShellRouteTitle, useShellRoute } from "./shell-routes";
import { useConfirmCount } from "./sidebar/sidebar-bots";

const REMAINING_WARN_THRESHOLD = 20;

const UnifiedHeaderRegisterContext = createContext<((delta: 1 | -1) => void) | null>(null);

export function UnifiedHeaderProvider({
  onCountChange,
  children,
}: {
  onCountChange: (delta: 1 | -1) => void;
  children: ReactNode;
}) {
  return (
    <UnifiedHeaderRegisterContext.Provider value={onCountChange}>
      {children}
    </UnifiedHeaderRegisterContext.Provider>
  );
}

export function useRegisterUnifiedThreadHeader() {
  return useContext(UnifiedHeaderRegisterContext);
}

export function useDisplayedSocket() {
  const socket = useConnectionStore((s) => s.socket);
  return useClientDisconnected() ? "closed" : socket;
}

function selectRunningAgentCount(snapshot: Snapshot): number {
  return snapshot.sessions.filter(
    (s) => !s.archivedAt && isWorkSession(s) && statusTone[s.status] === "running",
  ).length;
}

function selectLimitedScopeGrade(snapshot: Snapshot): string | null {
  return (
    snapshot.af?.projects
      ?.map((p) => (p as { scope?: { grade?: string } }).scope?.grade)
      .find((g): g is string => g === "C" || g === "D") ?? null
  );
}

export function useWorkspaceBarState(enableLiveEstopStatus?: boolean) {
  const socket = useDisplayedSocket();
  const runner = useConnectionStore((s) => s.runner);
  const botsStatus = useBotsStatus(enableLiveEstopStatus, 15_000);
  const estopActive = botsStatus.data?.estop ?? false;
  const confirmCount = useConfirmCount();
  const runningCount = useSnapshotData(selectRunningAgentCount, 0);
  const afHold = useSnapshotData((s) => s.af?.hold ?? null, null);
  const limitedGrade = useSnapshotData(selectLimitedScopeGrade, null);
  return {
    socket,
    runner,
    estopActive,
    confirmCount,
    runningCount,
    afHold,
    limitedGrade,
  };
}

export function AmbientTopBar({ enableLiveEstopStatus }: { enableLiveEstopStatus?: boolean }) {
  const params = useParams({ strict: false }) as { sessionId?: string; projectId?: string };
  const routeSession = useSession(params.sessionId);
  const project = useProject(params.projectId ?? routeSession?.projectId);
  const shellRoute = useShellRoute(routeSession);
  const { t } = useI18n();
  const openPalette = useUiStore((s) => s.setPaletteOpen);
  const openStopAll = useUiStore((s) => s.setStopAllOpen);
  const [connectionOpen, setConnectionOpen] = useState(false);
  const [actionsOpen, setActionsOpen] = useState(false);

  const routeTitle = resolveShellRouteTitle(shellRoute, t);
  const showRouteTitle = !project || Boolean(routeSession);
  const { socket, runner, estopActive, confirmCount, runningCount, afHold, limitedGrade } =
    useWorkspaceBarState(enableLiveEstopStatus);

  const openEstopDialog = () => {
    setActionsOpen(false);
    openStopAll(true);
  };

  return (
    <div
      data-testid="ambient-bar"
      style={{ height: shellMetrics.headerHeight }}
      data-estop={estopActive ? "active" : "idle"}
      className={cn(
        "hidden shrink-0 items-center gap-[var(--s2u)] border-b pr-[var(--s5u)] pl-[var(--s4u)] text-[length:var(--t-body)] md:flex",
        estopActive
          ? "border-[var(--halt-line)] bg-[var(--halt-bg)]"
          : "border-[var(--line)] bg-[var(--paper)]",
      )}
    >
      <div className="flex min-w-0 flex-1 items-center gap-[var(--s3u)] overflow-hidden">
        {project ? <ProjectTitleMenu project={project} /> : null}
        {showRouteTitle ? (
          <span
            data-testid="ambient-route-title"
            className={cn(
              "min-w-0 truncate text-[length:var(--t-title)] tracking-[-0.02em]",
              project ? "font-medium text-[var(--fg2)]" : "font-bold text-[var(--fg)]",
            )}
            title={routeTitle}
          >
            {routeTitle}
          </span>
        ) : null}
        {estopActive ? (
          <span
            data-testid="ambient-estop-latched"
            className="inline-flex shrink-0 items-center gap-[var(--s1_5u)] rounded-[var(--r-pill)] border border-[var(--halt-line)] bg-[var(--halt-bg)] px-[var(--s2_5u)] py-[var(--s0_5u)] text-[length:var(--t-2xs)] font-semibold text-[var(--halt-ink)]"
          >
            <AlertTriangle className="size-3.5 shrink-0" />
            <span>{t("ambient.estopLatched")}</span>
          </span>
        ) : (
          <Popover open={connectionOpen} onOpenChange={setConnectionOpen}>
            <PopoverTrigger asChild>
              <button
                type="button"
                data-testid="ambient-connection-menu"
                aria-label={t("ambient.connectionMenu")}
                className="inline-flex h-[var(--sz-control-md)] pointer-coarse:h-[var(--sz-control-lg)] shrink-0 items-center gap-[var(--s1_5u)] rounded-[var(--r-md)] px-[var(--s2u)] text-[length:var(--t-ui)] font-medium text-[var(--fg3)] tabular-nums transition-colors hover:bg-[var(--s2)] hover:text-[var(--fg)]"
              >
                <span
                  className="size-[calc(var(--s2u)-var(--shell-stroke))] rounded-[var(--r-pill)]"
                  style={{
                    background:
                      socket === "closed"
                        ? "var(--failed)"
                        : socket === "connecting"
                          ? "var(--needs)"
                          : runningCount > 0
                            ? "var(--running)"
                            : "var(--done)",
                  }}
                />
                <span>
                  {socket === "closed"
                    ? t("ambient.offline")
                    : socket === "connecting"
                      ? t("ambient.connecting")
                      : runningCount > 0
                        ? t("ambient.workingCount", { count: runningCount })
                        : t("ambient.ready")}
                </span>
                <ChevronDown className="size-3.5 opacity-70" />
              </button>
            </PopoverTrigger>
            <PopoverContent
              align="start"
              data-testid="ambient-connection-popover"
              className="w-72 space-y-[var(--s3u)] p-[var(--s3_5u)] text-[length:var(--t-2xs)]"
            >
              <div className="flex items-center justify-between gap-[var(--s2u)]">
                <div className="flex items-center gap-[var(--s2u)] font-semibold text-foreground">
                  <Monitor className="size-4 text-muted-foreground" />
                  <span>{t("ambient.connectionMenu")}</span>
                </div>
                <span className="rounded-[var(--r-pill)] bg-[var(--wash)] px-[var(--s2u)] py-[var(--s0_5u)] text-[length:var(--t-3xs)] font-medium text-[var(--on-wash)]">
                  {runnerStatusText(socket, runner).label}
                </span>
              </div>
              <p className="text-muted-foreground">{t("ambient.connectionDesc")}</p>
              <TodayUsageLink
                enabled
                data-testid="connection-today"
                onSelect={() => setConnectionOpen(false)}
              />
              <div className="flex flex-col gap-[var(--s1u)] pt-[var(--s0_5u)]">
                <Link
                  to="/settings/$section"
                  params={{ section: "network" }}
                  onClick={() => setConnectionOpen(false)}
                  className="rounded-[var(--r-md)] px-[var(--s2_5u)] py-[var(--s2u)] text-left text-[length:var(--t-ui)] font-medium text-foreground transition-colors hover:bg-[var(--s2)]"
                >
                  {t("ambient.deviceSettings")}
                </Link>
                <Link
                  to="/channels"
                  onClick={() => setConnectionOpen(false)}
                  className="rounded-[var(--r-md)] px-[var(--s2_5u)] py-[var(--s2u)] text-left text-[length:var(--t-ui)] font-medium text-foreground transition-colors hover:bg-[var(--s2)]"
                >
                  {t("ambient.channelSettings")}
                </Link>
              </div>
            </PopoverContent>
          </Popover>
        )}

        {confirmCount > 0 && (
          <Link
            to="/inbox"
            data-testid="ambient-needs-you"
            className="ds-press inline-flex shrink-0 items-center gap-[var(--s1_5u)] rounded-[var(--r-pill)] border border-[var(--warn-line)] bg-[var(--warn-bg)] px-[var(--s2_5u)] py-[var(--s0_5u)] text-[length:var(--t-2xs)] font-semibold text-[var(--warn)] tabular-nums"
          >
            <ShieldCheck className="size-3 shrink-0" />
            <span>{t("ambient.needsYou", { count: confirmCount })}</span>
          </Link>
        )}

        {afHold && (
          <span
            data-testid="ambient-hold-chip"
            className="inline-flex shrink-0 items-center gap-[var(--s1u)] rounded-[var(--r-pill)] border border-[var(--warn-line)] bg-[var(--warn-bg)] px-[var(--s2_5u)] py-[var(--s0_5u)] font-mono text-[length:var(--t-2xs)] font-medium text-[var(--warn)]"
          >
            {t("ambient.hold", { mode: afHold.mode })}
          </span>
        )}

        {limitedGrade && (
          <span
            data-testid="ambient-scope-grade"
            title="이 환경에서는 취소 뒤에 남는 프로세스가 없다는 것을 보증하지 않습니다. 취소는 접수되고, 새 실행은 막히고, 알려진 프로세스는 끝냅니다."
            className="hidden shrink-0 items-center gap-[var(--s1u)] rounded-[var(--r-pill)] border border-[var(--line)] bg-[var(--s2)] px-[var(--s2_5u)] py-[var(--s0_5u)] font-mono text-[length:var(--t-2xs)] text-[var(--fg3)] lg:inline-flex"
          >
            <Shield className="size-3 shrink-0" />
            <span>{t("ambient.grade", { grade: limitedGrade })}</span>
          </span>
        )}
      </div>

      <div className="flex shrink-0 items-center gap-2">
        <button
          type="button"
          data-testid="ambient-palette-trigger"
          onClick={(event) => openPalette(true, event.currentTarget)}
          className="ds-press inline-flex h-[var(--sz-control-md)] pointer-coarse:h-[var(--sz-control-lg)] items-center gap-[var(--s1_5u)] rounded-[var(--r-md)] border border-[var(--line)] bg-transparent px-[var(--s2_5u)] text-[length:var(--t-2xs)] font-medium text-[var(--fg3)] transition-colors hover:bg-[var(--s2)] hover:text-[var(--fg)]"
        >
          <Search className="size-3.5 text-[var(--fg3)]" />
          <span>{t("nav.search")}</span>
          <Hotkey keys={formatCombo(shortcut("palette").combo)} />
        </button>

        <Popover open={actionsOpen} onOpenChange={setActionsOpen}>
          <PopoverTrigger asChild>
            <Button
              type="button"
              data-testid="ambient-actions"
              data-opens-stop-all=""
              aria-label={t("ambient.actions")}
              className="size-[var(--sz-control-md)] pointer-coarse:size-[var(--sz-control-lg)]"
              variant="ghost"
              size="icon"
            >
              <Ellipsis />
            </Button>
          </PopoverTrigger>
          <PopoverContent align="end" className="w-fit">
            <Button
              type="button"
              variant="ghost"
              data-testid="ambient-estop-btn"
              onClick={openEstopDialog}
              className="text-[var(--halt-ink)] pointer-coarse:min-h-11"
            >
              <Square className="size-3 fill-current" />
              {estopActive ? t("ambient.releaseEstop") : t("ambient.estop")}
            </Button>
          </PopoverContent>
        </Popover>
      </div>
    </div>
  );
}

interface QuotaSummary {
  accountKey: string;
  accountId: string | null;
  provider: string;
  label: string;
  remainingPercent: number | null;
  usedPercent: number | null;
  status: RateLimitWindow["status"];
  windowLabel: string;
  resetsAt: string | null;
}

function summarizeProviderQuotas(
  data: RateLimitsResponse | undefined,
  lang: UiLanguage,
  now: number,
  providers?: readonly { readonly id: string; readonly displayName?: string }[],
): QuotaSummary[] {
  const windows = data?.windows ?? [];
  if (data?.summary) {
    return data.summary.entries.flatMap((entry): QuotaSummary[] => {
      const hasPaired =
        entry.limitingWindowId !== undefined ||
        entry.limitingRemainingPercent !== undefined ||
        entry.limitingResetsAt !== undefined;
      const effectiveRemaining = hasPaired
        ? (entry.limitingRemainingPercent ?? null)
        : entry.remainingPercent;
      const effectiveWindowId = hasPaired ? (entry.limitingWindowId ?? null) : entry.windowId;
      const effectiveResetsAt = hasPaired ? (entry.limitingResetsAt ?? null) : entry.resetsAt;
      if (
        entry.state !== "available" ||
        effectiveRemaining === null ||
        (entry.validity !== undefined && entry.validity !== null && entry.validity !== "fresh") ||
        (effectiveResetsAt !== null && !(Date.parse(effectiveResetsAt) > now))
      )
        return [];
      const roundedRemaining = Math.max(0, Math.min(100, Math.round(effectiveRemaining)));
      const w = windows.find(
        (w) =>
          w.provider === entry.provider &&
          w.accountId === entry.accountId &&
          w.windowId === effectiveWindowId,
      );
      return [
        {
          accountKey: entry.accountId,
          accountId: entry.accountId,
          provider: entry.provider,
          label: entry.accountLabel ?? entry.displayName,
          remainingPercent: roundedRemaining,
          usedPercent: 100 - roundedRemaining,
          status: w?.status ?? "ok",
          windowLabel: w ? quotaPeriod(w, lang) : (effectiveWindowId ?? ""),
          resetsAt: effectiveResetsAt,
        },
      ];
    });
  }
  const byAccount = new Map<string, RateLimitWindow>();
  const rankWindow = (w: RateLimitWindow): number => {
    const rem = remainingLimit(w);
    if (rem !== null) return rem;
    if (w.status === "limited" || w.status === "restricted") return -1;
    return Infinity;
  };
  for (const w of windows) {
    if (!currentLimit(w, now)) continue;
    const key = w.accountId ?? `default:${w.provider}`;
    const prev = byAccount.get(key);
    if (!prev) {
      byAccount.set(key, w);
      continue;
    }
    if (rankWindow(w) < rankWindow(prev)) {
      byAccount.set(key, w);
    }
  }
  const providerCounts = new Map<string, number>();
  for (const w of byAccount.values()) {
    providerCounts.set(w.provider, (providerCounts.get(w.provider) ?? 0) + 1);
  }
  return Array.from(byAccount.entries()).map(([accountKey, w]) => {
    const remainingPercent = remainingLimit(w);
    const usedPercent = remainingPercent === null ? null : 100 - remainingPercent;
    const providerName = resolveProviderDisplayName(w.provider, providers);
    const hasMultiple = (providerCounts.get(w.provider) ?? 0) > 1;
    const label =
      w.accountLabel && hasMultiple
        ? `${providerName} · ${w.accountLabel}`
        : (w.accountLabel ?? providerName);
    return {
      accountKey,
      accountId: w.accountId ?? null,
      provider: w.provider,
      label,
      remainingPercent,
      usedPercent,
      status: w.status,
      windowLabel: quotaPeriod(w, lang),
      resetsAt: w.resetsAt,
    };
  });
}

function localIsoDate(now = new Date()): string {
  const y = now.getFullYear();
  const m = String(now.getMonth() + 1).padStart(2, "0");
  const d = String(now.getDate()).padStart(2, "0");
  return `${y}-${m}-${d}`;
}

export function resolveTodayCostStatus(totals: UsageTotals): UsageCostStatus {
  if (totals.costStatus) return totals.costStatus;
  if (totals.usageStatus === "no_data" || totals.turns <= 0) return "no_data";
  if (totals.unpricedTurns >= totals.turns) return "unknown";
  if (totals.unpricedTurns > 0) return "partial";
  if (totals.estimatedCostUsd > 0) return "estimated";
  return "reported";
}

export function formatTodayUsageCost(
  totals: UsageTotals,
  t: (
    key: "ambient.todayNoData" | "ambient.todayCostUnknown" | "ambient.todayCostPartial",
    vars?: Record<string, string | number>,
  ) => string,
): { readonly costText: string; readonly costStatus: UsageCostStatus } {
  const costStatus = resolveTodayCostStatus(totals);
  if (costStatus === "no_data") {
    return { costText: t("ambient.todayNoData"), costStatus };
  }
  if (costStatus === "unknown") {
    return { costText: t("ambient.todayCostUnknown"), costStatus };
  }
  const amount = totals.resolvedCostUsd ?? totals.costUsd;
  if (costStatus === "partial") {
    const formatted =
      totals.estimatedCostUsd > 0 ? `≈ ${money(amount, false)}` : money(amount, false);
    return {
      costText: t("ambient.todayCostPartial", { cost: formatted }),
      costStatus,
    };
  }
  if (costStatus === "estimated") {
    return { costText: `≈ ${money(amount, false)}`, costStatus };
  }
  return { costText: money(amount, false), costStatus };
}

export function msUntilNextLocalMidnight(now: Date = new Date()): number {
  const nextMidnight = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1, 0, 0, 0, 0);
  return Math.max(50, nextMidnight.getTime() - now.getTime() + 50);
}

export function TodayUsageLink({
  enabled,
  date,
  "data-testid": testId,
  onSelect,
}: {
  enabled: boolean;
  date?: { day: string; tzOffsetMinutes: number };
  "data-testid": string;
  onSelect?: () => void;
}) {
  const { t } = useI18n();
  const now = new Date();
  const todayWindow = date ?? {
    day: localIsoDate(now),
    tzOffsetMinutes: localTzOffsetMinutes(now),
  };
  const todayUsage = useUsageReport(
    enabled
      ? {
          from: todayWindow.day,
          to: todayWindow.day,
          tzOffsetMinutes: todayWindow.tzOffsetMinutes,
        }
      : null,
  );
  const todayState = !enabled
    ? "idle"
    : todayUsage.isError
      ? "error"
      : todayUsage.data
        ? "ready"
        : "loading";
  const todayFormatted =
    todayState === "ready" && todayUsage.data
      ? formatTodayUsageCost(todayUsage.data.totals, t)
      : null;
  const todayLabel =
    todayFormatted && todayUsage.data
      ? t("ambient.todayCompact", {
          count: todayUsage.data.totals.turns,
          cost: todayFormatted.costText,
        })
      : t("ambient.todayUnavailable");

  return (
    <Link
      to="/reports"
      data-testid={testId}
      onClick={onSelect}
      data-state={todayState}
      data-cost-status={todayFormatted?.costStatus}
      title={todayState === "error" ? t("ambient.todayError") : undefined}
      className="sb text-fg4 transition-colors hover:text-fg2"
    >
      <span className="tabular-nums">{todayLabel}</span>
    </Link>
  );
}

export function AmbientStatusFooter({
  enableLiveQuota,
  sessionActive = false,
}: {
  enableLiveQuota?: boolean;
  sessionActive?: boolean;
} = {}) {
  const socket = useDisplayedSocket();
  const client = useClient();
  const { t, lang } = useI18n();
  const nowMs = useNow();
  const queryClient = useQueryClient();
  const isReportsRoute = useRouterState({
    select: (s) =>
      s.location.pathname === "/reports" || s.location.pathname.startsWith("/reports/"),
  });
  const isReportsRouteRef = useRef(isReportsRoute);
  isReportsRouteRef.current = isReportsRoute;
  const [showUsed, setShowUsed] = useState(false);
  const [lastFailover, setLastFailover] = useState<ProviderFailoverPayload | null>(null);
  const [todayWindow, setTodayWindow] = useState(() => {
    const now = new Date();
    return { day: localIsoDate(now), tzOffsetMinutes: localTzOffsetMinutes(now) };
  });

  useEffect(() => {
    let cancelled = false;
    let midnightTimer: ReturnType<typeof setTimeout> | null = null;
    let usageInvalidateTimer: ReturnType<typeof setTimeout> | null = null;
    let currentToday = {
      day: localIsoDate(new Date()),
      tzOffsetMinutes: localTzOffsetMinutes(new Date()),
    };

    const clearMidnightTimer = () => {
      if (midnightTimer !== null) {
        clearTimeout(midnightTimer);
        midnightTimer = null;
      }
    };

    const clearUsageInvalidateTimer = () => {
      if (usageInvalidateTimer !== null) {
        clearTimeout(usageInvalidateTimer);
        usageInvalidateTimer = null;
      }
    };

    const updateTodayWindow = () => {
      const now = new Date();
      const next = { day: localIsoDate(now), tzOffsetMinutes: localTzOffsetMinutes(now) };
      currentToday = next;
      setTodayWindow((prev) =>
        prev.day === next.day && prev.tzOffsetMinutes === next.tzOffsetMinutes ? prev : next,
      );
    };

    const scheduleTodayUsageInvalidate = () => {
      clearUsageInvalidateTimer();
      usageInvalidateTimer = setTimeout(() => {
        usageInvalidateTimer = null;
        if (cancelled) return;
        if (isReportsRouteRef.current) {
          void queryClient.invalidateQueries({
            queryKey: ["usage", "report"],
            refetchType: "active",
          });
          return;
        }
        void queryClient.invalidateQueries({
          queryKey: usageKeys.report({
            from: currentToday.day,
            to: currentToday.day,
            tzOffsetMinutes: currentToday.tzOffsetMinutes,
          }),
          exact: true,
        });
      }, 250);
    };

    const scheduleNextMidnight = () => {
      clearMidnightTimer();
      if (cancelled) return;
      midnightTimer = setTimeout(() => {
        midnightTimer = null;
        if (cancelled) return;
        updateTodayWindow();
        scheduleNextMidnight();
      }, msUntilNextLocalMidnight());
    };

    const syncToday = () => {
      updateTodayWindow();
      scheduleNextMidnight();
    };

    scheduleNextMidnight();

    const offLive = onLiveEvent((env) => {
      if (isAgentEnvelope(env)) {
        if (
          env.payload.type === "turn.completed" ||
          env.payload.type === "turn.failed" ||
          env.payload.type === "usage.updated"
        ) {
          syncToday();
          scheduleTodayUsageInvalidate();
        }
        return;
      }
      if (env.type === "provider.failover") {
        setLastFailover(env.payload);
      }
    });
    const onVisible = () => {
      if (document.visibilityState === "visible") syncToday();
    };
    window.addEventListener("focus", syncToday);
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      cancelled = true;
      clearMidnightTimer();
      clearUsageInvalidateTimer();
      offLive();
      window.removeEventListener("focus", syncToday);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [queryClient]);

  const shouldFetchQuota =
    enableLiveQuota ?? (import.meta.env.MODE !== "test" || client.kind === "mock");

  const rateLimits = useRateLimits(shouldFetchQuota);
  const providers = useOptionalSnapshotData((s) => s.providers, undefined);

  const quotas = useMemo(
    () =>
      rateLimits.isError ? [] : summarizeProviderQuotas(rateLimits.data, lang, nowMs, providers),
    [rateLimits.data, rateLimits.isError, lang, nowMs, providers],
  );

  const openInboxCount = useConfirmCount();
  const activeAgentSessions = useSnapshotData(selectRunningAgentCount, 0);
  const activeAfRuns = useSnapshotData(
    (s) =>
      s.af?.runs?.filter((r) => r.card_state === "WORKING" || r.card_state === "QUEUED").length ??
      0,
    0,
  );
  const activeRuns = Math.max(activeAgentSessions, activeAfRuns);

  const limitedGrade = useSnapshotData(
    (s) => selectLimitedScopeGrade(s) ?? s.af?.scope?.grade ?? null,
    null,
  );
  const hasAfHold = useSnapshotData((s) => Boolean(s.af?.hold), false);

  const dotColor = socket === "connecting" ? "var(--needs)" : "var(--failed)";
  const connectionLabel = socket === "connecting" ? t("ambient.connecting") : t("ambient.offline");

  const hasActionableStatus =
    socket !== "open" ||
    Boolean(limitedGrade) ||
    quotas.length > 0 ||
    Boolean(lastFailover?.to) ||
    openInboxCount > 0 ||
    activeRuns > 0 ||
    hasAfHold;

  const visible = sessionActive || hasActionableStatus;
  return (
    <footer
      data-testid="ambient-footer"
      data-idle={hasActionableStatus ? undefined : "true"}
      className={cn("statusbar hidden shrink-0 tabular-nums", visible && "md:flex")}
      hidden={!visible}
    >
      {socket !== "open" && (
        <span className="sb" data-testid="statusbar-connection">
          <span className="dot" style={{ background: dotColor }} />
          <span>{connectionLabel}</span>
        </span>
      )}

      {limitedGrade && (
        <span className="sb" data-testid="statusbar-grade" title={t("ambient.gradeTitle")}>
          <Shield className="size-3 text-fg3" />
          <span>{t("ambient.grade", { grade: limitedGrade })}</span>
        </span>
      )}

      {quotas.length > 0 && (
        <>
          <button
            type="button"
            data-testid="statusbar-quota-mode"
            onClick={() => setShowUsed((prev) => !prev)}
            title={showUsed ? t("ambient.quotaUsedTitle") : t("ambient.quotaRemainingTitle")}
            className="sb cursor-pointer border-0 bg-transparent p-0 text-fg4 transition-colors hover:text-fg2"
          >
            <span>{showUsed ? t("ambient.used") : t("ambient.remaining")}</span>
            <ArrowUpDown className="size-2.5" />
          </button>

          {(() => {
            const seenProviders = new Set<string>();
            return quotas.map((quota) => {
              const firstForProvider = !seenProviders.has(quota.provider);
              seenProviders.add(quota.provider);
              const isOut =
                quota.status === "limited" ||
                quota.status === "restricted" ||
                quota.remainingPercent === 0;
              const isWarn =
                !isOut &&
                (quota.status === "warning" ||
                  (quota.remainingPercent !== null &&
                    quota.remainingPercent <= REMAINING_WARN_THRESHOLD));
              const displayPct = showUsed ? quota.usedPercent : quota.remainingPercent;
              const resetNote = quota.resetsAt
                ? t("ambient.resets", { time: until(quota.resetsAt, lang) })
                : "";
              const titleText =
                quota.remainingPercent !== null
                  ? t("ambient.quotaRemainingTip", {
                      label: quota.label,
                      window: quota.windowLabel,
                      pct: quota.remainingPercent,
                      resetNote,
                    })
                  : t("ambient.quotaStatusTip", {
                      label: quota.label,
                      window: quota.windowLabel,
                      status: quota.status,
                      resetNote,
                    });

              return (
                <Popover key={quota.accountKey}>
                  <PopoverTrigger asChild>
                    <button
                      type="button"
                      data-testid={
                        firstForProvider
                          ? `statusbar-quota-${quota.provider}`
                          : `statusbar-quota-account-${quota.accountKey}`
                      }
                      data-account-quota={quota.accountKey}
                      data-warn={isWarn ? "" : undefined}
                      data-out={isOut ? "" : undefined}
                      title={titleText}
                      className="q cursor-pointer border-0 bg-transparent p-0 transition-opacity hover:opacity-90"
                    >
                      <span className="nm">
                        {quota.label} · {quota.windowLabel}
                      </span>
                      {displayPct !== null ? (
                        <>
                          <span className="bar">
                            <i style={{ inlineSize: `${displayPct}%` }} />
                          </span>
                          <span className="tabular-nums">{displayPct}%</span>
                        </>
                      ) : (
                        <span>{isOut ? "0%" : "—"}</span>
                      )}
                    </button>
                  </PopoverTrigger>
                  <PopoverContent align="start" className="w-72 p-3 text-xs">
                    <div className="space-y-2">
                      <div className="font-semibold text-foreground">{quota.label}</div>
                      <p className="text-muted-foreground">{titleText}</p>
                      <div className="flex items-center justify-between pt-1">
                        <Link to="/reports" className="text-primary hover:underline">
                          사용량 리포트
                        </Link>
                        <Link to="/settings" className="text-primary hover:underline">
                          계정 · 전환 설정
                        </Link>
                      </div>
                    </div>
                  </PopoverContent>
                </Popover>
              );
            });
          })()}

          {lastFailover?.to && (
            <Link
              to="/settings"
              data-testid="statusbar-failover-pill"
              className="sb text-status-waiting hover:opacity-90"
              title={`${lastFailover.from.accountLabel ?? lastFailover.from.provider} → ${lastFailover.to.accountLabel ?? lastFailover.to.provider}`}
            >
              <span>
                전환됨: {lastFailover.from.accountLabel ?? lastFailover.from.provider} →{" "}
                {lastFailover.to.accountLabel ?? lastFailover.to.provider}
              </span>
            </Link>
          )}
        </>
      )}

      <span className="flex-1" />

      <TodayUsageLink enabled={shouldFetchQuota} date={todayWindow} data-testid="statusbar-today" />

      <Link
        to="/inbox"
        data-testid="statusbar-needs-you"
        className={cn(
          "sb transition-opacity hover:opacity-90",
          openInboxCount === 0 && "text-fg4 hover:text-fg2",
        )}
        style={openInboxCount > 0 ? { color: "var(--needs)" } : undefined}
      >
        {openInboxCount > 0 && <ShieldCheck className="size-3 shrink-0" />}
        <span className="tabular-nums">
          {t("ambient.confirmCompact", { count: openInboxCount })}
        </span>
      </Link>

      <span
        data-testid="statusbar-working-count"
        className={cn("sb tabular-nums", activeRuns > 0 ? "text-fg2" : "text-fg4")}
      >
        {activeRuns > 0 && <Activity className="size-3 shrink-0" />}
        <span>{t("ambient.workingCompact", { count: activeRuns })}</span>
      </span>

      <AfGlobalHoldButton variant="statusbar" activeRuns={activeRuns} limitedGrade={limitedGrade} />
    </footer>
  );
}

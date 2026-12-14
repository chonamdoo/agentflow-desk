import type { ProviderFailoverPayload, RateLimitWindow } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useRouterState } from "@tanstack/react-router";
import {
  Activity,
  AlertCircle,
  AlertTriangle,
  ArrowUpDown,
  Lock,
  Search,
  Shield,
  Square,
} from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { toast } from "sonner";
import { AfGlobalHoldButton } from "@/components/af/af-hold-banner";
import { type BotsStatusPayload, postToggleEstop } from "@/components/bots/bots-api";
import { Hotkey } from "@/components/common/bits";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { usageKeys, useUsageApi } from "@/components/usage/api";
import { PROVIDER_NAMES } from "@/components/usage/format";
import { isMockMode, serverOrigin, useClient } from "@/lib/api";
import { statusTone, until } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSnapshot } from "@/lib/queries";
import { onLiveEvent } from "@/lib/realtime";
import { formatCombo, shortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";
import { useUiStore } from "@/stores/ui";

const BOTS_STATUS_KEY = ["shell", "bots-status"] as const;
const REMAINING_WARN_THRESHOLD = 20;

async function fetchShellBotsStatus(): Promise<BotsStatusPayload | null> {
  try {
    const res = await fetch(`${serverOrigin}/api/bots/status`, { credentials: "include" });
    if (!res.ok) return null;
    return (await res.json()) as BotsStatusPayload;
  } catch {
    return null;
  }
}

export function AmbientTopBar({
  enableLiveEstopStatus = !isMockMode && import.meta.env.MODE !== "test",
}: {
  enableLiveEstopStatus?: boolean;
}) {
  const { data: snapshot } = useSnapshot();
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const openPalette = useUiStore((s) => s.setPaletteOpen);
  const [estopDialogOpen, setEstopDialogOpen] = useState(false);
  const [releaseConfirmed, setReleaseConfirmed] = useState(false);
  const [estopBusy, setEstopBusy] = useState(false);
  const [localEstopOverride, setLocalEstopOverride] = useState<boolean | null>(null);

  const botsStatus = useQuery({
    queryKey: BOTS_STATUS_KEY,
    queryFn: fetchShellBotsStatus,
    enabled: enableLiveEstopStatus,
    staleTime: 15_000,
    retry: false,
  });

  const estopActive = localEstopOverride ?? botsStatus.data?.estop ?? false;
  const openInbox = snapshot?.inbox.filter((i) => i.status === "open") ?? [];
  const runningCount =
    snapshot?.sessions.filter(
      (s) => !s.archivedAt && s.role === "agent" && statusTone[s.status] === "running",
    ).length ?? 0;
  const afHold = snapshot?.af?.hold ?? null;
  const scopeGrades =
    snapshot?.af?.projects
      ?.map((p) => (p as { scope?: { grade?: string } }).scope?.grade)
      .filter((g): g is string => Boolean(g)) ?? [];
  const limitedGrade = scopeGrades.find((g) => g === "C" || g === "D") ?? null;

  const openEstopDialog = () => {
    setReleaseConfirmed(false);
    setEstopDialogOpen(true);
  };

  const handleToggleEstop = async (nextActive: boolean) => {
    setEstopBusy(true);
    try {
      const result = await postToggleEstop(
        nextActive,
        nextActive ? "shell_ambient_estop_engage" : "shell_ambient_estop_release",
      );
      if (!result.ok) {
        toast.error(nextActive ? t("ambient.estopEngageError") : t("ambient.estopReleaseError"), {
          description: result.error,
        });
        return;
      }
      setLocalEstopOverride(result.estop);
      void queryClient.invalidateQueries({ queryKey: BOTS_STATUS_KEY });
      setEstopDialogOpen(false);
      setReleaseConfirmed(false);
      toast[result.estop ? "warning" : "success"](
        result.estop ? t("ambient.estopEngagedToast") : t("ambient.estopReleasedToast"),
      );
    } finally {
      setEstopBusy(false);
    }
  };

  return (
    <>
      <div
        data-testid="ambient-bar"
        data-estop={estopActive ? "active" : "idle"}
        className={cn(
          "hidden shrink-0 items-center gap-2.5 border-b px-4 text-xs sm:flex sm:h-10",
          estopActive
            ? "border-[color-mix(in_oklch,var(--failed,var(--status-failed))_44%,transparent)] bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_10%,var(--s1,var(--card)))]"
            : "border-[var(--line,var(--border))] bg-[var(--s1,var(--card))]",
        )}
      >
        <div className="flex min-w-0 flex-1 items-center gap-2 overflow-hidden">
          {estopActive ? (
            <span
              data-testid="ambient-estop-latched"
              className="inline-flex items-center gap-1.5 rounded-full bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_14%,transparent)] px-2.5 py-0.5 text-2xs font-semibold text-[var(--failed,var(--status-failed))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--failed,var(--status-failed))_36%,transparent)]"
            >
              <AlertTriangle className="size-3 shrink-0" />
              <span>{t("ambient.estopLatched")}</span>
            </span>
          ) : (
            <span className="inline-flex items-center gap-1.5 text-2xs text-muted-foreground tabular-nums">
              <span
                className="size-1.5 rounded-full"
                style={{
                  background:
                    runningCount > 0
                      ? "var(--running, var(--status-running))"
                      : "var(--done, var(--status-done))",
                }}
              />
              <span>
                {runningCount > 0
                  ? t("ambient.workingCount", { count: runningCount })
                  : t("ambient.ready")}
              </span>
            </span>
          )}

          {openInbox.length > 0 && (
            <Link
              to="/inbox"
              data-testid="ambient-needs-you"
              className="ds-press inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-2xs font-semibold tabular-nums"
              style={{
                color: "var(--needs, var(--status-waiting))",
                background:
                  "color-mix(in oklch, var(--needs, var(--status-waiting)) 15%, transparent)",
                boxShadow:
                  "inset 0 0 0 1px color-mix(in oklch, var(--needs, var(--status-waiting)) 30%, transparent)",
              }}
            >
              <AlertCircle className="size-3 shrink-0" />
              <span>{t("ambient.needsYou", { count: openInbox.length })}</span>
            </Link>
          )}

          {afHold && (
            <span
              data-testid="ambient-hold-chip"
              className="inline-flex items-center gap-1 rounded-full px-2 py-0.5 font-mono text-3xs font-medium"
              style={{
                color: "var(--needs, var(--status-waiting))",
                background:
                  "color-mix(in oklch, var(--needs, var(--status-waiting)) 12%, transparent)",
                boxShadow:
                  "inset 0 0 0 1px color-mix(in oklch, var(--needs, var(--status-waiting)) 28%, transparent)",
              }}
            >
              {t("ambient.hold", { mode: afHold.mode })}
            </span>
          )}

          {limitedGrade && (
            <span
              data-testid="ambient-scope-grade"
              title="이 환경에서는 취소 뒤에 남는 프로세스가 없다는 것을 보증하지 않습니다. 취소는 접수되고, 새 실행은 막히고, 알려진 프로세스는 끝냅니다."
              className="hidden items-center gap-1 rounded-full px-2 py-0.5 font-mono text-3xs lg:inline-flex"
              style={{
                color: "var(--refusal, var(--muted-foreground))",
                background:
                  "color-mix(in oklch, var(--refusal, var(--muted-foreground)) 12%, transparent)",
                boxShadow:
                  "inset 0 0 0 1px color-mix(in oklch, var(--refusal, var(--muted-foreground)) 26%, transparent)",
              }}
            >
              <Shield className="size-3 shrink-0" />
              <span>{t("ambient.grade", { grade: limitedGrade })}</span>
            </span>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-1.5">
          <button
            type="button"
            data-testid="ambient-palette-trigger"
            onClick={(event) => openPalette(true, event.currentTarget)}
            className="ds-press inline-flex h-7 items-center gap-1.5 rounded-md bg-[var(--s2,var(--secondary))] px-2.5 text-2xs font-medium text-foreground shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line-2,var(--border)),var(--lift-1)] hover:bg-[var(--s3,var(--accent))] hover:shadow-[inset_0_1px_0_var(--hl-2,oklch(1_0_0/10%)),inset_0_0_0_1px_var(--line-2,var(--border)),var(--lift-2)]"
          >
            <Search className="size-3 text-muted-foreground" />
            <Hotkey keys={formatCombo(shortcut("palette").combo)} />
          </button>

          <button
            type="button"
            data-testid="ambient-estop-btn"
            onClick={openEstopDialog}
            disabled={estopBusy}
            className={cn(
              "ds-press inline-flex h-7 items-center gap-1.5 rounded-md px-2.5 text-2xs font-semibold",
              estopActive
                ? "bg-[var(--failed,var(--status-failed))] text-white shadow-[var(--lift-1)] hover:opacity-90"
                : "bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_15%,transparent)] text-[var(--failed,var(--status-failed))] shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--failed,var(--status-failed))_30%,transparent)] hover:bg-[color-mix(in_oklch,var(--failed,var(--status-failed))_22%,transparent)]",
            )}
          >
            <Square className="size-2.5 fill-current" />
            <span>{estopActive ? t("ambient.releaseEstop") : t("ambient.estop")}</span>
          </button>
        </div>
      </div>

      <Dialog open={estopDialogOpen} onOpenChange={setEstopDialogOpen}>
        <DialogContent data-testid="ambient-estop-dialog" className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2 text-[var(--failed,var(--status-failed))]">
              <AlertTriangle className="size-4 shrink-0" />
              {estopActive ? t("ambient.estopActiveTitle") : t("ambient.estopEngageTitle")}
            </DialogTitle>
            <DialogDescription>
              {estopActive ? t("ambient.estopActiveDesc") : t("ambient.estopEngageDesc")}
            </DialogDescription>
          </DialogHeader>

          <div className="rounded-lg border border-border bg-[var(--sunk,var(--muted))] p-3 text-xs text-muted-foreground">
            <div className="font-medium text-foreground">{t("ambient.safetyBoundary")}</div>
            <p className="mt-1 leading-relaxed">
              {t("ambient.safetyBoundaryBeforeAf")} {t("ambient.safetyBoundaryMid")}{" "}
              {t("ambient.safetyBoundaryAfter")}
            </p>
          </div>

          {estopActive ? (
            <div className="space-y-2.5">
              <Button
                type="button"
                variant={releaseConfirmed ? "secondary" : "outline"}
                className="w-full justify-start"
                data-testid="ambient-estop-step1"
                onClick={() => setReleaseConfirmed((v) => !v)}
              >
                {releaseConfirmed ? t("ambient.estopStep1Confirmed") : t("ambient.estopStep1")}
              </Button>
              <Button
                type="button"
                variant="destructive"
                className="w-full"
                data-testid="ambient-estop-step2"
                disabled={!releaseConfirmed || estopBusy}
                onClick={() => void handleToggleEstop(false)}
              >
                <Lock className="size-3.5" />
                {t("ambient.estopStep2")}
              </Button>
            </div>
          ) : (
            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                disabled={estopBusy}
                onClick={() => setEstopDialogOpen(false)}
              >
                {t("ambient.cancel")}
              </Button>
              <Button
                type="button"
                variant="destructive"
                data-testid="ambient-estop-confirm"
                disabled={estopBusy}
                onClick={() => void handleToggleEstop(true)}
              >
                <Square className="size-3 fill-current" />
                {t("ambient.engageEstop")}
              </Button>
            </DialogFooter>
          )}
        </DialogContent>
      </Dialog>
    </>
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

function summarizeProviderQuotas(windows: readonly RateLimitWindow[]): QuotaSummary[] {
  const byAccount = new Map<string, RateLimitWindow>();
  for (const w of windows) {
    if (w.stale) continue;
    const key = w.accountId ?? `default:${w.provider}`;
    const prev = byAccount.get(key);
    if (!prev) {
      byAccount.set(key, w);
      continue;
    }
    const prevUsed = prev.usedPercent ?? (prev.status === "limited" ? 100 : -1);
    const nextUsed = w.usedPercent ?? (w.status === "limited" ? 100 : -1);
    if (nextUsed > prevUsed) {
      byAccount.set(key, w);
    }
  }
  const providerCounts = new Map<string, number>();
  for (const w of byAccount.values()) {
    providerCounts.set(w.provider, (providerCounts.get(w.provider) ?? 0) + 1);
  }
  return Array.from(byAccount.entries()).map(([accountKey, w]) => {
    const usedPercent =
      w.usedPercent !== null
        ? Math.max(0, Math.min(100, Math.round(w.usedPercent)))
        : w.status === "limited"
          ? 100
          : null;
    const remainingPercent = usedPercent !== null ? Math.max(0, 100 - usedPercent) : null;
    const providerName = PROVIDER_NAMES[w.provider] ?? w.provider;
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
      windowLabel: w.label,
      resetsAt: w.resetsAt,
    };
  });
}

function footerHintKey(pathname: string) {
  if (pathname === "/") return "ambient.hintHome" as const;
  if (pathname.startsWith("/search")) return "ambient.hintSearch" as const;
  if (pathname.endsWith("/new")) return "ambient.hintNew" as const;
  return "ambient.hintDefault" as const;
}

export function AmbientStatusFooter({ enableLiveQuota }: { enableLiveQuota?: boolean } = {}) {
  const pathname = useRouterState({ select: (s) => s.location.pathname });
  const socket = useConnectionStore((s) => s.socket);
  const client = useClient();
  const usageApi = useUsageApi();
  const { data: snapshot } = useSnapshot();
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const [showUsed, setShowUsed] = useState(false);
  const [lastFailover, setLastFailover] = useState<ProviderFailoverPayload | null>(null);

  useEffect(() => {
    return onLiveEvent((env) => {
      if (env.type !== "provider.failover") return;
      setLastFailover(env.payload);
      void queryClient.invalidateQueries({ queryKey: usageKeys.limits });
    });
  }, [queryClient]);

  const shouldFetchQuota =
    enableLiveQuota ?? (import.meta.env.MODE !== "test" || client.kind === "mock");

  const rateLimits = useQuery({
    queryKey: usageKeys.limits,
    queryFn: () => usageApi.limits(),
    enabled: shouldFetchQuota,
    staleTime: 60_000,
    retry: false,
  });

  const quotas = useMemo(
    () => summarizeProviderQuotas(rateLimits.data?.windows ?? []),
    [rateLimits.data?.windows],
  );

  const openInboxCount = snapshot?.inbox.filter((i) => i.status === "open").length ?? 0;
  const activeAgentSessions =
    snapshot?.sessions.filter(
      (s) => !s.archivedAt && s.role === "agent" && statusTone[s.status] === "running",
    ).length ?? 0;
  const activeAfRuns =
    snapshot?.af?.runs?.filter((r) => r.card_state === "WORKING" || r.card_state === "QUEUED")
      .length ?? 0;
  const activeRuns = Math.max(activeAgentSessions, activeAfRuns);

  const scopeGrades =
    snapshot?.af?.projects
      ?.map((p) => (p as { scope?: { grade?: string } }).scope?.grade)
      .filter((g): g is string => Boolean(g)) ?? [];
  const limitedGrade =
    scopeGrades.find((g) => g === "C" || g === "D") ?? snapshot?.af?.scope?.grade ?? null;

  const dotColor =
    socket === "open" ? "var(--done)" : socket === "connecting" ? "var(--needs)" : "var(--failed)";
  const connectionLabel =
    socket === "open"
      ? t("ambient.ready")
      : socket === "connecting"
        ? t("ambient.connecting")
        : t("ambient.offline");

  return (
    <footer
      data-testid="ambient-footer"
      className="statusbar hidden h-[30px] shrink-0 font-mono sm:flex"
    >
      <span className="sb" data-testid="statusbar-connection">
        <span className="dot" style={{ background: dotColor }} />
        <span>{connectionLabel}</span>
      </span>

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
              const isOut = quota.status === "limited" || quota.remainingPercent === 0;
              const isWarn =
                !isOut &&
                (quota.status === "warning" ||
                  (quota.remainingPercent !== null &&
                    quota.remainingPercent <= REMAINING_WARN_THRESHOLD));
              const displayPct = showUsed ? quota.usedPercent : quota.remainingPercent;
              const resetNote = quota.resetsAt
                ? t("ambient.resets", { time: until(quota.resetsAt) })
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
                      <span className="nm">{quota.label}</span>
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

      <span className="hidden min-w-0 flex-1 truncate text-center text-fg4/80 xl:inline">
        {t(footerHintKey(pathname))}
      </span>
      <span className="flex-1 xl:hidden" />

      {openInboxCount > 0 && (
        <Link
          to="/inbox"
          data-testid="statusbar-needs-you"
          className="sb transition-opacity hover:opacity-90"
          style={{ color: "var(--needs)" }}
        >
          <AlertCircle className="size-3 shrink-0" />
          <span className="tabular-nums">
            {t("ambient.needsYouCompact", { count: openInboxCount })}
          </span>
        </Link>
      )}

      <span
        data-testid="statusbar-working-count"
        className={cn("sb tabular-nums", activeRuns > 0 ? "text-fg2" : "text-fg4")}
      >
        <Activity className="size-3 shrink-0" />
        <span>{t("ambient.workingCompact", { count: activeRuns })}</span>
      </span>

      <AfGlobalHoldButton variant="statusbar" activeRuns={activeRuns} limitedGrade={limitedGrade} />
    </footer>
  );
}

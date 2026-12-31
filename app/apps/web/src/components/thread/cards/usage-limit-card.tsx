import {
  type ItemOf,
  isActiveSession,
  type ProviderAccountWithStatus,
  type Session,
} from "@codeden/contracts";
import { useIsMutating, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { Hourglass, RotateCcw } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import {
  isAccountUnconfirmed,
  switchAccount,
  useAccountRecovery,
} from "@/components/composer/session-account";
import { Button } from "@/components/ui/button";
import { quotaWindowPeriod } from "@/components/usage/format";
import { isAccountUsable } from "@/lib/account-rotation";
import { useClient } from "@/lib/api";
import {
  accountQuotaSummary,
  effectiveAccountDisplayName,
  normalizeAccountFailoverProvider,
  providerUsageLimitsKey,
  useProviderAccountsList,
} from "@/lib/api/provider-accounts-api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { createOfflineApiError, isClientDisconnected } from "@/lib/offline-guard";
import {
  useEnabledProviders,
  useProjectArchived,
  useSession,
  useSnapshotData,
} from "@/lib/queries";
import {
  limitNotificationReasonKey,
  limitOutlook,
  limitResetLabel,
  limitResumeReasonKey,
  limitStreak,
  mayCallBot,
} from "@/lib/usage-limit";
import { useConnectionStore } from "@/stores/connection";
import { useSessionLimitsStore } from "@/stores/session-limits";
import { useTranscriptsStore } from "@/stores/transcripts";
import { UsageLimitReservation } from "./usage-limit-reservation";

const MAX_RESUMED_STREAK = 3;

function poolKey(provider: string, accountId: string): string {
  return `${normalizeAccountFailoverProvider(provider)}\0${accountId}`;
}

function isHostBackedAccount(
  normProvider: string,
  accountId: string,
  entry: ProviderAccountWithStatus | undefined,
): boolean {
  return (
    accountId === `default:${normProvider}` ||
    accountId === `host:${normProvider}` ||
    entry?.account.profileIsolation === "host_default" ||
    entry?.status.isolationStatus === "host_shared"
  );
}

function accountIdentityKey(entry: ProviderAccountWithStatus | undefined): string | null {
  const subject = entry?.status.identitySubject?.trim();
  if (!subject) return null;
  return `${subject}\0${(entry?.status.identityOrg ?? "").trim()}`;
}

function isLoginExpired(status: ProviderAccountWithStatus["status"], nowMs: number): boolean {
  if (!status.loginExpiresAt) return false;
  const parsed = Date.parse(status.loginExpiresAt);
  return Number.isFinite(parsed) && parsed <= nowMs;
}

function switchTargets(
  accounts: readonly ProviderAccountWithStatus[],
  session: Session,
  limitedId: string,
  sharedPoolByAccount: ReadonlyMap<string, string>,
) {
  const nowMs = Date.now();
  const sessionProvider = normalizeAccountFailoverProvider(session.provider);
  const limitedEntry = accounts.find(
    (entry) =>
      normalizeAccountFailoverProvider(entry.account.providerKind) === sessionProvider &&
      entry.account.id === limitedId,
  );
  const limitedPoolId = sharedPoolByAccount.get(poolKey(sessionProvider, limitedId)) ?? null;
  const limitedIsHost = isHostBackedAccount(sessionProvider, limitedId, limitedEntry);
  const limitedIdentity = accountIdentityKey(limitedEntry);

  return accounts.filter((entry) => {
    const { account, status } = entry;
    if (normalizeAccountFailoverProvider(account.providerKind) !== sessionProvider) return false;
    if (account.authMode !== "subscription_cli") return false;
    if (account.id === limitedId || account.id === session.accountId) return false;
    if (status.verificationState !== "verified" || (status.identitySource ?? "none") === "none") {
      return false;
    }
    if (isLoginExpired(status, nowMs)) return false;
    if (!isAccountUsable(entry, nowMs)) return false;
    if (status.isolationStatus === "unsupported") return false;
    if (
      account.profileIsolation === "isolated_dir" &&
      status.isolationStatus !== "isolated_verified"
    ) {
      return false;
    }
    const candidatePoolId = sharedPoolByAccount.get(poolKey(sessionProvider, account.id)) ?? null;
    if (limitedPoolId !== null && candidatePoolId === limitedPoolId) return false;
    if (limitedIsHost && isHostBackedAccount(sessionProvider, account.id, entry)) return false;
    const candidateIdentity = accountIdentityKey(entry);
    if (limitedIdentity !== null && candidateIdentity === limitedIdentity) return false;
    return true;
  });
}

export function UsageLimitCard({
  item,
  sessionId,
  latestTurnId,
  retry,
}: {
  item: ItemOf<"error">;
  sessionId: string;
  latestTurnId: string | null | undefined;
  retry: { pending: boolean; run: () => void };
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const { t, lang } = useI18n();
  const session = useSession(sessionId);
  const archived = useProjectArchived(session?.projectId);
  const offline = useConnectionStore((s) => s.disconnected);
  const autoRetry = useSnapshotData((s) => s.settings.sessions.autoRetry, false);
  const live = useSessionLimitsStore((s) => {
    const limit = s.byId[sessionId];
    return latestTurnId && limit?.turnId === latestTurnId ? limit : undefined;
  });
  const capabilities = useCapabilities();
  const rawLimitResumeMode = useSnapshotData(
    (s) => s.settings?.sessions?.limitResumeMode,
    undefined,
  );
  const splitSupported =
    isCapabilityAvailable(capabilities, "sessions.limit_resume_policy") &&
    isCapabilityAvailable(capabilities, "sessions.limit_reset_notify") &&
    (rawLimitResumeMode === "manual" ||
      rawLimitResumeMode === "notify" ||
      rawLimitResumeMode === "auto_resume");
  const transcriptResume = useTranscriptsStore((s) => s.byId[sessionId]?.limitResume);
  const limitResume = transcriptResume !== undefined ? transcriptResume : session?.limitResume;
  const matchedResume =
    limitResume && latestTurnId && limitResume.failedTurnId === latestTurnId ? limitResume : null;
  const transcriptNotification = useTranscriptsStore((s) => s.byId[sessionId]?.limitNotification);
  const limitNotification =
    transcriptNotification !== undefined ? transcriptNotification : session?.limitNotification;
  const matchedNotification =
    splitSupported &&
    limitNotification &&
    latestTurnId &&
    limitNotification.failedTurnId === latestTurnId
      ? limitNotification
      : null;
  const calledBot = useTranscriptsStore((s) => mayCallBot(s.byId[sessionId], latestTurnId));
  const ownLimitKnown =
    matchedResume?.state === "scheduled" ||
    matchedNotification?.state === "scheduled" ||
    matchedNotification?.state === "notified" ||
    (matchedResume?.state === "not_scheduled" &&
      matchedResume.reason !== "policy_denied" &&
      matchedResume.reason !== "reset_unknown");
  const own = Boolean(live) || ownLimitKnown || !calledBot;
  const switchedTurn = useSessionLimitsStore((s) => s.switchedTurn[sessionId]);
  const switching = useIsMutating({ mutationKey: ["session-account", sessionId] }) > 0;
  const unconfirmed = useAccountRecovery(sessionId).data === true;
  const streak = useTranscriptsStore((s) => limitStreak(s.byId[sessionId]));
  const providers = useEnabledProviders(session?.provider);
  const active = Boolean(latestTurnId && session && !archived && !session.archivedAt);
  const accounts = useProviderAccountsList({ enabled: active }).data?.accounts ?? [];
  const hasUsageLimitsApi = typeof client.providerAccounts?.getUsageLimits === "function";
  const usageLimitsQuery = useQuery({
    queryKey: providerUsageLimitsKey,
    queryFn: () => client.providerAccounts.getUsageLimits(),
    enabled: active && hasUsageLimitsApi,
    staleTime: (q) => (q.state.data?.summary?.refreshAfterSeconds ?? 60) * 1000,
    retry: false,
  });
  const usageLimitsReady = !hasUsageLimitsApi || usageLimitsQuery.isSuccess;
  const sharedPoolByAccount = new Map<string, string>();
  for (const entry of usageLimitsQuery.data?.summary?.entries ?? []) {
    const trimmedPoolId = entry.sharedPoolId?.trim();
    if (trimmedPoolId) {
      sharedPoolByAccount.set(poolKey(entry.provider, entry.accountId), trimmedPoolId);
    }
  }
  const [picked, setPicked] = useState<string | null>(null);

  const opensNew = isCapabilityAvailable(capabilities, "providers.multi_account_login");

  const start = useMutation({
    scope: { id: `session-options-${sessionId}` },
    mutationKey: ["session-account", sessionId],
    networkMode: "always",
    retry: false,
    mutationFn: (accountId: string) => {
      if (isClientDisconnected()) return Promise.reject(createOfflineApiError(lang));
      return switchAccount(client, queryClient, sessionId, accountId);
    },
    onSuccess: (updated) => {
      if (updated.id === sessionId) {
        toast.success(t("limit.switched"));
        return;
      }
      toast.success(t("limit.started"), { description: t("limit.startedHint") });
      void navigate({ to: "/sessions/$sessionId", params: { sessionId: updated.id } });
    },
    onError: (e) =>
      toast.error(
        t(
          isAccountUnconfirmed(queryClient, sessionId)
            ? "limit.unconfirmed"
            : opensNew
              ? "limit.startError"
              : "limit.switchError",
        ),
        { description: e.message },
      ),
  });

  const provider = session?.provider ?? "";
  const normProvider = normalizeAccountFailoverProvider(provider);
  const providerName = providers.find((p) => p.id === provider)?.displayName ?? provider;
  const siblings = accounts.filter(
    (entry) => normalizeAccountFailoverProvider(entry.account.providerKind) === normProvider,
  );
  const nameOf = (entry: ProviderAccountWithStatus) =>
    `${providerName} · ${effectiveAccountDisplayName(entry, siblings)}`;
  const chosenId = session?.accountId ?? null;
  const moved = live?.sessionAccountId !== undefined && chosenId !== live.sessionAccountId;
  const marked = Boolean(latestTurnId) && switchedTurn === latestTurnId;
  const defaultAccountKey = `default:${normProvider || provider}`;
  const currentId = chosenId ?? defaultAccountKey;
  const limitedId = live ? (live.accountId ?? defaultAccountKey) : currentId;
  const switched = (moved || marked) && !(live && currentId === limitedId);
  const known =
    active && own && (live || !switched)
      ? siblings.find((entry) => entry.account.id === limitedId)
      : undefined;
  const quota = known ? accountQuotaSummary(known) : null;
  const limited = live || quota?.isLimited ? known : undefined;
  const windowId = quota?.isLimited ? quota.limitingWindowId : null;
  const current = siblings.find((entry) => entry.account.id === currentId);
  const account = limited ? nameOf(limited) : providerName;
  const title =
    !active || !own
      ? t("limit.plainTitle")
      : windowId && windowId !== "account"
        ? t("limit.windowTitle", { account, window: quotaWindowPeriod(windowId, lang) })
        : t("limit.title", { account });

  const isAccountChanged =
    matchedResume?.state === "not_scheduled" &&
    (matchedResume.reason === "account_changed" ||
      (matchedResume.reason === "notify_only" &&
        matchedNotification?.state === "not_scheduled" &&
        matchedNotification.reason === "account_changed"));
  const resetsAt = isAccountChanged
    ? null
    : item.error.resetsAt !== undefined
      ? item.error.resetsAt
      : limitResume !== undefined
        ? (live?.resetsAt ?? null)
        : live
          ? live.resetsAt
          : quota?.isLimited
            ? quota.limitingResetsAt
            : null;
  const outlook = limitOutlook({
    resetsAt,
    scheduled:
      limitResume !== undefined
        ? matchedResume?.state === "scheduled"
          ? true
          : null
        : live
          ? live.resumes && streak <= MAX_RESUMED_STREAK
          : null,
    autoRetry: limitResume !== undefined ? true : autoRetry,
  });
  const targets =
    active &&
    own &&
    session &&
    !switched &&
    !unconfirmed &&
    usageLimitsReady &&
    (!opensNew || session.role === "agent")
      ? switchTargets(accounts, session, limitedId, sharedPoolByAccount)
      : [];
  const target = targets.find((entry) => entry.account.id === picked) ?? targets[0];
  const busy = Boolean(session && isActiveSession(session)) || switching || retry.pending;
  const outlookText = () => {
    if (unconfirmed) return t("limit.unconfirmed");
    if (!own) return t("limit.outlook.other");
    if (switched)
      return t(
        limitResume === undefined && outlook === "resumes"
          ? "limit.switchedResumes"
          : "limit.switchedOutlook",
        {
          account: current ? nameOf(current) : providerName,
        },
      );
    if (matchedResume?.state === "scheduled") {
      return t("limit.resume.scheduled", {
        when: limitResetLabel(matchedResume.resumeAt, lang),
      });
    }
    if (matchedNotification?.state === "scheduled") {
      return t("limit.notification.scheduled", {
        when: limitResetLabel(matchedNotification.notifyAt, lang),
      });
    }
    if (matchedNotification?.state === "notified") {
      return t("limit.notification.notified", {
        when: limitResetLabel(matchedNotification.notifiedAt, lang),
      });
    }
    if (matchedResume?.state === "not_scheduled") {
      const reasonText =
        matchedResume.reason === "notify_only" && matchedNotification?.state === "not_scheduled"
          ? t(limitNotificationReasonKey(matchedNotification.reason))
          : t(limitResumeReasonKey(matchedResume.reason));
      const resetMs = resetsAt ? Date.parse(resetsAt) : Number.NaN;
      if (
        matchedResume.reason !== "reset_unknown" &&
        resetsAt &&
        !Number.isNaN(resetMs) &&
        resetMs > Date.now()
      ) {
        const usableAt = t("limit.resume.usableAt", { when: limitResetLabel(resetsAt, lang) });
        return `${usableAt} ${reasonText}`;
      }
      return reasonText;
    }
    return t(`limit.outlook.${outlook}`, {
      when: resetsAt ? limitResetLabel(resetsAt, lang) : "",
    });
  };

  const hasDistinctResetAndResume = (() => {
    if (matchedResume?.state !== "scheduled" || !resetsAt) return false;
    const resetMs = Date.parse(resetsAt);
    const resumeMs = Date.parse(matchedResume.resumeAt);
    return Number.isFinite(resetMs) && Number.isFinite(resumeMs) && resetMs !== resumeMs;
  })();

  return (
    <div
      role="status"
      data-part="note"
      data-tone="failed"
      className="auth-recovery"
      data-testid="usage-limit-card"
    >
      <span>
        <Hourglass aria-hidden="true" className="size-4.5" />
      </span>
      <div className="min-w-0 flex-1">
        <strong>{title}</strong>
        {active && <p data-testid="usage-limit-outlook">{outlookText()}</p>}
        {active &&
          hasDistinctResetAndResume &&
          resetsAt &&
          matchedResume?.state === "scheduled" && (
            <p
              data-testid="usage-limit-time-comparison"
              className="text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums"
            >
              {lang === "ko"
                ? `한도 초기화 ${limitResetLabel(resetsAt, lang)} · 자동 이어 하기 예약 ${limitResetLabel(matchedResume.resumeAt, lang)}`
                : `Limit resets ${limitResetLabel(resetsAt, lang)} · Auto-continue scheduled ${limitResetLabel(matchedResume.resumeAt, lang)}`}
            </p>
          )}
        {active && latestTurnId && own && !unconfirmed && !switched && (
          <UsageLimitReservation
            key={JSON.stringify([sessionId, latestTurnId])}
            sessionId={sessionId}
            latestTurnId={latestTurnId}
            splitSupported={splitSupported}
            matchedResume={matchedResume}
            matchedNotification={matchedNotification}
            resetsAt={resetsAt}
            accountLabel={limited ? nameOf(limited) : null}
            isRunning={Boolean(session && isActiveSession(session))}
            offline={offline}
          />
        )}
        {target && (
          <>
            <p>{t(opensNew ? "limit.otherAccount" : "limit.otherAccountHere")}</p>
            <fieldset
              aria-label={t(opensNew ? "limit.pick" : "limit.pickHere")}
              className="mb-[var(--s3u)] grid gap-[var(--s2u)] sm:grid-cols-2"
            >
              {targets.map((entry) => {
                const summary = accountQuotaSummary(entry);
                const left = summary.remainingPercent;
                const period =
                  summary.limitingWindowId && summary.limitingWindowId !== "account"
                    ? `${quotaWindowPeriod(summary.limitingWindowId, lang)} `
                    : "";
                return (
                  <button
                    key={entry.account.id}
                    type="button"
                    aria-pressed={entry === target}
                    disabled={busy}
                    onClick={() => setPicked(entry.account.id)}
                    className="nara-focus-inset grid min-h-11 min-w-0 gap-[var(--s1u)] rounded-[var(--r-md)] bg-[var(--s2)] px-[var(--s3u)] py-[var(--s2u)] text-left text-sm text-[var(--fg2)] outline-none hover:bg-[var(--hov)] hover:text-[var(--fg)] aria-pressed:bg-[var(--sel)] aria-pressed:text-[var(--fg)]"
                  >
                    <b className="truncate font-medium">{nameOf(entry)}</b>
                    <span className="text-2xs text-muted-foreground">
                      {left === null
                        ? t("limit.noQuota")
                        : period + t("subscriptions.remaining", { pct: left })}
                    </span>
                  </button>
                );
              })}
            </fieldset>
          </>
        )}
        <details>
          <summary>{t("authRetry.details")}</summary>
          <div className="break-words whitespace-pre-wrap">{item.error.message}</div>
          {item.error.detail && item.error.detail !== item.error.message && (
            <div className="break-words whitespace-pre-wrap">{item.error.detail}</div>
          )}
        </details>
        {active && (
          <div className="flex flex-wrap gap-2">
            {target && (
              <Button
                className="pointer-coarse:min-h-11"
                disabled={offline || busy}
                onClick={() => start.mutate(target.account.id)}
              >
                {t(opensNew ? "limit.start" : "limit.switch")}
              </Button>
            )}
            {own &&
              !unconfirmed &&
              (switched ||
                (matchedResume?.state !== "scheduled" &&
                  matchedNotification?.state !== "scheduled" &&
                  (outlook === "unknown" ||
                    outlook === "passed" ||
                    (matchedResume?.state === "not_scheduled" &&
                      matchedResume.reason === "cancelled") ||
                    matchedNotification?.state === "notified" ||
                    (matchedNotification?.state === "not_scheduled" &&
                      matchedNotification.reason === "cancelled")))) && (
                <Button
                  variant="outline"
                  className="pointer-coarse:min-h-11"
                  disabled={offline || busy}
                  onClick={retry.run}
                >
                  <RotateCcw /> {t("limit.retry")}
                </Button>
              )}
            <Button asChild variant="outline" className="pointer-coarse:min-h-11">
              <Link to="/settings/$section" params={{ section: "general" }}>
                {t("limit.settings")}
              </Link>
            </Button>
          </div>
        )}
      </div>
    </div>
  );
}

import { CODEDEN_VERSION, type UpdateStatus } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertTriangle,
  Check,
  ChevronRight,
  Download,
  ExternalLink,
  Info,
  WifiOff,
} from "lucide-react";
import { useCallback, useRef, useState } from "react";
import { useSettings } from "@/components/settings/settings-ui";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useLiveConnectionLost } from "@/lib/live-connection";
import { useOptionalSnapshotData } from "@/lib/queries";
import { clearDismissedUpdate, updatesKey, useUpdates } from "@/lib/updates";
import { cn } from "@/lib/utils";
import {
  createUpdateCheckCoordinator,
  evaluateWebUpdate,
  extractReleaseNoteBullets,
  fetchWebReleaseNotes,
  isStrictSemver,
  useBrowserOnline,
  useUpdateNoticeStore,
} from "@/lib/web-update-policy";
import { useConnectionStore } from "@/stores/connection";
import { WebRefreshGuideDialog } from "./web-refresh-guide-dialog";

export function WebUpdateCard({
  webBundleVersion = CODEDEN_VERSION,
  onDefer,
}: {
  webBundleVersion?: string;
  onDefer?: (version: string) => void;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const { data: status, fetchStatus, error: queryError } = useUpdates();
  const isQueryFetching = fetchStatus === "fetching";
  const snapshotServerVersion = useOptionalSnapshotData((s) => s.serverVersion, null);
  const settingsMode = useOptionalSnapshotData((s) => s.settings.updates.mode, "notify");
  const online = useBrowserOnline();
  const connectionLost = useLiveConnectionLost();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const hostKey = useConnectionStore((s) => s.hostInstanceId ?? "local");
  const hostOnline = online && !connectionLost;
  const deferredByItem = useUpdateNoticeStore((s) => s.deferredByItem);
  const activeHostKey = useUpdateNoticeStore((s) => s.activeHostKey);
  const deferredVersion = useUpdateNoticeStore((s) => s.deferredVersion);
  const lastSuccess = useUpdateNoticeStore((s) => s.lastSuccess);
  const checkFailure = useUpdateNoticeStore((s) => s.checkFailure);
  const deferVersion = useUpdateNoticeStore((s) => s.deferVersion);
  const clearDeferral = useUpdateNoticeStore((s) => s.clearDeferral);
  const isSameHost = activeHostKey === null || activeHostKey === hostKey;
  const effectiveDeferred = isSameHost
    ? (deferredByItem[`${hostKey}|app`] ?? deferredByItem.app ?? deferredVersion)
    : null;
  const effectiveLastSuccess = isSameHost ? lastSuccess : null;
  const effectiveCheckFailure = isSameHost ? checkFailure : null;
  const recordSuccess = useUpdateNoticeStore((s) => s.recordSuccess);
  const recordFailure = useUpdateNoticeStore((s) => s.recordFailure);
  const clearFailure = useUpdateNoticeStore((s) => s.clearFailure);

  const coordinatorRef = useRef(createUpdateCheckCoordinator());
  const statusBodyRef = useRef<HTMLDivElement>(null);
  const [isChecking, setIsChecking] = useState(false);
  const [notesOpen, setNotesOpen] = useState(false);
  const [guideOpen, setGuideOpen] = useState(false);

  const cardMountRef = useCallback((_node: HTMLElement | null) => {
    const coordinator = coordinatorRef.current;
    return () => {
      coordinator.invalidate();
    };
  }, []);

  const queryErrorMessage =
    queryError instanceof Error ? queryError.message : queryError ? String(queryError) : null;

  const evaluation = evaluateWebUpdate({
    webBundleVersion,
    snapshotServerVersion,
    status,
    lastSuccess: effectiveLastSuccess,
    checkError: queryErrorMessage,
    checkFailure: effectiveCheckFailure,
    isChecking: isChecking || isQueryFetching,
    online: hostOnline,
    deferredVersion: effectiveDeferred,
    noticesEnabled: settingsMode !== "off",
  });

  const targetVersion = evaluation.targetVersion;
  const notesQuery = useQuery({
    queryKey: ["web-update-notes", targetVersion ?? ""],
    queryFn: () => fetchWebReleaseNotes(client.updates, targetVersion as string),
    enabled: notesOpen && targetVersion !== null,
    staleTime: Number.POSITIVE_INFINITY,
    retry: false,
  });

  const focusStatusBody = () => {
    requestAnimationFrame(() => {
      statusBodyRef.current?.focus({ preventScroll: true });
    });
  };

  const handleCheckUpdates = async () => {
    if (!hostOnline || viewOnly || isDisabled || isQueryFetching) return;
    const token = coordinatorRef.current.start();
    if (token === null) return;
    const requestHostKey = hostKey;
    setIsChecking(true);
    clearFailure();
    focusStatusBody();
    try {
      await queryClient.cancelQueries({ queryKey: updatesKey });
      const next: UpdateStatus = await client.getUpdates({ refresh: true });
      if (!coordinatorRef.current.finish(token)) return;
      if ((useConnectionStore.getState().hostInstanceId ?? "local") !== requestHostKey) {
        setIsChecking(false);
        return;
      }
      queryClient.setQueryData(updatesKey, next);
      if (!next.error && next.latest !== null && isStrictSemver(next.latest)) {
        recordSuccess({
          latest: next.latest,
          checkedAt: next.checkedAt,
          serverVersion: next.current,
        });
      }
      setIsChecking(false);
    } catch (error) {
      if (!coordinatorRef.current.finish(token)) return;
      if ((useConnectionStore.getState().hostInstanceId ?? "local") !== requestHostKey) {
        setIsChecking(false);
        return;
      }
      recordFailure(
        error instanceof Error ? error.message : String(error),
        status?.checkedAt ?? null,
      );
      setIsChecking(false);
    }
  };

  const handleToggleDefer = () => {
    if (!targetVersion) return;
    if (evaluation.isDeferred) {
      clearDeferral();
      clearDismissedUpdate();
      focusStatusBody();
      return;
    }
    deferVersion(targetVersion);
    onDefer?.(targetVersion);
    focusStatusBody();
  };

  const notConfigured =
    status?.checkConfigured === false &&
    evaluation.phase !== "checking" &&
    evaluation.phase !== "offline" &&
    !queryErrorMessage &&
    !effectiveCheckFailure;
  const phase = notConfigured ? "not-configured" : evaluation.phase;
  const isAvailable = phase === "available";
  const isCurrent = phase === "current";
  const isUnverified = phase === "unverified";
  const isOffline = phase === "offline";
  const isError = phase === "error";
  const isDisabled = phase === "disabled";
  const isBusy = phase === "checking";
  const isNeutralMark = isError || isOffline || isUnverified || isDisabled || notConfigured;

  const title = notConfigured
    ? t("settings.updateCheck.notConfigured")
    : isBusy
      ? t("settings.updates.titleChecking")
      : isOffline
        ? t("settings.updates.titleOffline")
        : isError
          ? t("settings.updates.titleError")
          : isUnverified
            ? t("settings.updates.titleUnverified")
            : isDisabled
              ? t("settings.updates.titleDisabled")
              : isCurrent
                ? t("settings.updates.titleCurrent")
                : t("settings.updates.titleAvailable");

  const copy = notConfigured
    ? null
    : isBusy
      ? t("settings.updates.copyChecking")
      : isOffline
        ? t("settings.updates.copyOffline")
        : isError
          ? t("settings.updates.copyError")
          : isUnverified
            ? t("settings.updates.copyUnverified")
            : isDisabled
              ? t("settings.updates.copyDisabled")
              : isCurrent
                ? t("settings.updates.copyCurrent")
                : t("settings.updates.copyAvailable");

  const sourceBadge =
    status?.source === "source"
      ? t("settings.updates.sourceSource")
      : evaluation.sourceKind === "official-feed"
        ? t("settings.updates.sourceOfficial")
        : t("settings.updates.sourceWebBundle");

  const bullets = extractReleaseNoteBullets(notesQuery.data?.body, notesQuery.data?.notes);

  return (
    <>
      <section
        ref={cardMountRef}
        aria-label={t("settings.updates.cardAria")}
        data-testid="web-update-card"
        data-phase={phase}
        data-upstream-dep={evaluation.upstreamDependency}
        className="my-[var(--s5u)] flex flex-col gap-[var(--s4u)] rounded-[var(--r-xl)] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] p-[var(--s6u)] text-[length:var(--t-body)] leading-[var(--lh-body)] text-[var(--fg,var(--foreground))] [word-break:keep-all]"
      >
        <div className="flex items-center justify-between gap-[var(--s2_5u)] font-semibold">
          <span>{t("settings.updates.productWeb")}</span>
          <span
            data-testid="web-update-source-badge"
            className="text-[length:var(--t-2xs)] font-medium text-[var(--fg3,var(--muted-foreground))]"
          >
            {sourceBadge}
          </span>
        </div>

        <div
          ref={statusBodyRef}
          role="status"
          aria-live="polite"
          tabIndex={-1}
          className="flex items-center gap-[var(--s3_5u)] outline-none"
        >
          <span
            data-testid="web-update-mark"
            className={cn(
              "flex size-[var(--s8u)] shrink-0 items-center justify-center rounded-[var(--r-lg)]",
              isNeutralMark
                ? "bg-[var(--s2,var(--muted))] text-[var(--fg,var(--foreground))]"
                : "bg-[var(--tile-bg)] text-[var(--tile-fg)]",
            )}
          >
            {isCurrent ? (
              <Check className="size-[var(--sz-icon-lg)]" strokeWidth={1.8} aria-hidden="true" />
            ) : isOffline ? (
              <WifiOff className="size-[var(--sz-icon-lg)]" strokeWidth={1.8} aria-hidden="true" />
            ) : isError ? (
              <AlertTriangle
                className="size-[var(--sz-icon-lg)]"
                strokeWidth={1.8}
                aria-hidden="true"
              />
            ) : isUnverified || isDisabled || notConfigured ? (
              <Info className="size-[var(--sz-icon-lg)]" strokeWidth={1.8} aria-hidden="true" />
            ) : (
              <Download className="size-[var(--sz-icon-lg)]" strokeWidth={1.8} aria-hidden="true" />
            )}
          </span>
          <div className="min-w-0">
            <strong
              data-testid="web-update-title"
              className="block text-[length:var(--t-h2)] leading-[var(--lh-h2)] font-bold tracking-[-0.035em]"
            >
              {title}
            </strong>
            <div
              data-testid="web-update-version"
              className="mt-[var(--s1u)] flex flex-wrap items-center gap-[var(--s2_5u)] text-[var(--fg3,var(--muted-foreground))] tabular-nums"
            >
              <span>
                {t("settings.updates.currentPrefix", { version: evaluation.webBundleVersion })}
              </span>
              {isAvailable && targetVersion && (
                <>
                  <span aria-hidden="true">→</span>
                  <b className="font-semibold text-[var(--tile-fg)]">{targetVersion}</b>
                </>
              )}
              {evaluation.versionMismatch && evaluation.serverVersion && (
                <span
                  data-testid="web-update-server-version"
                  className="text-[length:var(--t-2xs)] text-[var(--fg3,var(--muted-foreground))]"
                >
                  · {t("settings.updates.serverSeparate", { version: evaluation.serverVersion })}
                </span>
              )}
            </div>
          </div>
        </div>

        {!notConfigured && (
          <div data-testid="web-update-copy" className="text-[var(--fg3,var(--muted-foreground))]">
            {copy}
            {(isError || isOffline) && evaluation.errorMessage && (
              <div
                data-testid="web-update-error-detail"
                className="mt-[var(--s1u)] text-[length:var(--t-2xs)] text-[var(--fg3,var(--muted-foreground))]"
              >
                {evaluation.errorMessage}
              </div>
            )}
            {(isError || isOffline || isUnverified) && evaluation.lastKnownLatest && (
              <div
                data-testid="web-update-last-success"
                className="mt-[var(--s1u)] text-[length:var(--t-2xs)] text-[var(--fg3,var(--muted-foreground))] tabular-nums"
              >
                {t("settings.updates.lastSuccessHint", { version: evaluation.lastKnownLatest })}
              </div>
            )}
          </div>
        )}

        {isAvailable && targetVersion && (
          <details
            open={notesOpen}
            onToggle={(e) => setNotesOpen(e.currentTarget.open)}
            data-testid="web-update-notes-details"
          >
            <summary className="nara-focus-inset flex min-h-[var(--sz-control-lg)] cursor-pointer list-none items-center justify-between gap-[var(--s2_5u)] border-y border-[var(--line-2,var(--border))] pr-[var(--s3u)] font-semibold [&::-webkit-details-marker]:hidden">
              <span>{t("settings.updates.notesSummary")}</span>
              <ChevronRight
                className={cn(
                  "size-[var(--sz-icon-lg)] shrink-0 transition-transform",
                  notesOpen && "rotate-90",
                )}
                strokeWidth={1.8}
                aria-hidden="true"
              />
            </summary>
            {notesQuery.isPending ? (
              <div className="mt-[var(--s3u)] text-[var(--fg3,var(--muted-foreground))]">
                {t("settings.updates.notesLoading")}
              </div>
            ) : bullets.length > 0 ? (
              <ul
                data-testid="web-update-notes-list"
                className="mt-[var(--s3u)] list-disc pl-[var(--s5u)] text-[var(--fg3,var(--muted-foreground))]"
              >
                {bullets.map((line) => (
                  <li key={line} className="mb-[var(--s2u)] pl-[var(--s1u)] wrap-anywhere">
                    {line}
                  </li>
                ))}
              </ul>
            ) : (
              <div className="mt-[var(--s3u)] flex flex-wrap items-center gap-[var(--s2u)] text-[var(--fg3,var(--muted-foreground))]">
                <span>{t("settings.updates.notesEmpty")}</span>
                {notesQuery.data?.url && (
                  <a
                    href={notesQuery.data.url}
                    target="_blank"
                    rel="noreferrer"
                    className="nara-focus-inset inline-flex items-center gap-[var(--s1u)] rounded-[var(--r-sm)] font-medium text-[var(--tile-fg)] underline-offset-2 hover:underline"
                  >
                    <ExternalLink className="size-3.5" aria-hidden="true" />
                    {t("settings.updates.notesLink")}
                  </a>
                )}
              </div>
            )}
          </details>
        )}

        <div className="flex flex-wrap items-center gap-[var(--s2_5u)] empty:hidden">
          {notConfigured ? null : isAvailable && targetVersion ? (
            <>
              <Button
                type="button"
                variant="action"
                size="lg"
                data-testid="web-update-guide-btn"
                onClick={() => setGuideOpen(true)}
                className="min-h-[var(--sz-control-lg)] gap-[var(--s2_5u)] rounded-[var(--r-lg)] px-[var(--s4u)] text-[length:var(--t-body)] font-semibold"
              >
                {t("settings.updates.refreshGuideBtn")}
              </Button>
              <Button
                type="button"
                variant="secondary"
                size="lg"
                data-testid="web-update-later-btn"
                onClick={handleToggleDefer}
                className="min-h-[var(--sz-control-lg)] gap-[var(--s2_5u)] rounded-[var(--r-lg)] px-[var(--s4u)] text-[length:var(--t-body)] font-semibold"
              >
                {evaluation.isDeferred
                  ? t("settings.updates.cancelDeferBtn")
                  : t("settings.updates.laterBtn")}
              </Button>
            </>
          ) : isBusy ? (
            <span
              data-testid="web-update-checking"
              className="text-[var(--fg3,var(--muted-foreground))]"
            >
              {t("settings.updates.checkingLabel")}
            </span>
          ) : (
            <Button
              type="button"
              variant="action"
              size="lg"
              data-testid="web-update-check-btn"
              disabled={!hostOnline || isDisabled || viewOnly}
              onClick={() => void handleCheckUpdates()}
              className="min-h-[var(--sz-control-lg)] gap-[var(--s2_5u)] rounded-[var(--r-lg)] px-[var(--s4u)] text-[length:var(--t-body)] font-semibold"
            >
              {isError || isOffline
                ? t("settings.updates.retryBtn")
                : t("settings.updates.checkBtn")}
            </Button>
          )}
        </div>

        {evaluation.isDeferred && isAvailable && (
          <div
            data-testid="web-update-deferred-note"
            className="text-[var(--fg3,var(--muted-foreground))]"
          >
            {t("settings.updates.deferredCopy")}
          </div>
        )}
      </section>

      {targetVersion && (
        <WebRefreshGuideDialog
          version={targetVersion}
          open={guideOpen}
          onOpenChange={setGuideOpen}
        />
      )}
    </>
  );
}

export function WebUpdateSection() {
  const { settings, updateAsync, isPending: savingSettings } = useSettings();
  const queryClient = useQueryClient();
  const online = useBrowserOnline();
  const connectionLost = useLiveConnectionLost();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const hostOnline = online && !connectionLost;
  const { t } = useI18n();
  const noticesOn = settings.updates.mode !== "off";

  const handleNoticeToggle = (checked: boolean) => {
    void updateAsync({ updates: { mode: checked ? "notify" : "off" } })
      .then(() => queryClient.invalidateQueries({ queryKey: updatesKey }))
      .catch(() => {});
  };

  return (
    <div data-testid="web-update-section" className="pb-[var(--s5u)]">
      <h4 className="mt-[var(--s2u)] text-[length:var(--t-ui)] leading-[var(--lh-ui)] font-semibold text-[var(--tile-fg)]">
        {t("settings.updates.sectionHeading")}
      </h4>
      <WebUpdateCard />
      <div className="flex min-h-[var(--s9u)] items-center justify-between gap-[var(--s4u)] border-b border-[var(--line-2,var(--border))] py-[var(--s4u)]">
        <div className="min-w-0 flex-1">
          <b className="block text-[length:var(--t-title)] font-semibold text-[var(--fg,var(--foreground))]">
            {t("settings.updates.noticeToggleLabel")}
          </b>
          <small className="mt-[var(--s1u)] block text-[length:var(--t-ui)] leading-[var(--lh-ui)] text-[var(--fg3,var(--muted-foreground))]">
            {t("settings.updates.noticeToggleHelp")}
          </small>
        </div>
        <Switch
          aria-label={t("settings.updates.noticeToggleLabel")}
          data-testid="web-update-notice-toggle"
          checked={noticesOn}
          disabled={savingSettings || viewOnly || !hostOnline}
          onCheckedChange={handleNoticeToggle}
        />
      </div>
    </div>
  );
}

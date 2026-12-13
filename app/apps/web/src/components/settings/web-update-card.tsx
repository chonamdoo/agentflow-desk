import { CODEDEN_VERSION, type UpdateStatus } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, Check, ChevronRight, Download, ExternalLink } from "lucide-react";
import { useCallback, useRef, useState } from "react";
import { useSettings } from "@/components/settings/settings-ui";
import { Switch } from "@/components/ui/switch";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData } from "@/lib/queries";
import { clearDismissedUpdate, updatesKey, useUpdates } from "@/lib/updates";
import { cn } from "@/lib/utils";
import {
  createUpdateCheckCoordinator,
  evaluateWebUpdate,
  extractReleaseNoteBullets,
  fetchWebReleaseNotes,
  useBrowserOnline,
  useUpdateNoticeStore,
} from "@/lib/web-update-policy";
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
  const { data: status, isPending, error: queryError } = useUpdates();
  const snapshotServerVersion = useOptionalSnapshotData((s) => s.serverVersion, null);
  const settingsMode = useOptionalSnapshotData((s) => s.settings.updates.mode, "notify");
  const online = useBrowserOnline();
  const deferredVersion = useUpdateNoticeStore((s) => s.deferredVersion);
  const lastSuccess = useUpdateNoticeStore((s) => s.lastSuccess);
  const checkFailure = useUpdateNoticeStore((s) => s.checkFailure);
  const deferVersion = useUpdateNoticeStore((s) => s.deferVersion);
  const clearDeferral = useUpdateNoticeStore((s) => s.clearDeferral);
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
    lastSuccess,
    checkError: queryErrorMessage,
    checkFailure,
    isChecking: isChecking || isPending,
    online,
    deferredVersion,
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
    if (isPending) return;
    const token = coordinatorRef.current.start();
    if (token === null) return;
    setIsChecking(true);
    clearFailure();
    focusStatusBody();
    try {
      await queryClient.cancelQueries({ queryKey: updatesKey });
      const next: UpdateStatus = await client.getUpdates({ refresh: true });
      if (!coordinatorRef.current.finish(token)) return;
      queryClient.setQueryData(updatesKey, next);
      if (!next.error && next.latest !== null) {
        recordSuccess({
          latest: next.latest,
          checkedAt: next.checkedAt,
          serverVersion: next.current,
        });
      }
      setIsChecking(false);
    } catch (error) {
      if (!coordinatorRef.current.finish(token)) return;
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

  const isAvailable = evaluation.phase === "available";
  const isCurrent = evaluation.phase === "current";
  const isError = evaluation.phase === "error";
  const isDisabled = evaluation.phase === "disabled";
  const isBusy = evaluation.phase === "checking";

  const title = isBusy
    ? t("settings.updates.titleChecking")
    : isError
      ? t("settings.updates.titleError")
      : isDisabled
        ? t("settings.updates.titleDisabled")
        : isCurrent
          ? t("settings.updates.titleCurrent")
          : t("settings.updates.titleAvailable");

  const copy = isBusy
    ? t("settings.updates.copyChecking")
    : isError
      ? t("settings.updates.copyError")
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
        data-phase={evaluation.phase}
        data-upstream-dep={evaluation.upstreamDependency}
        className="my-[var(--s5u)] flex flex-col gap-[var(--s4u)] rounded-[20px] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] p-[23px] text-[14px] leading-[1.55] text-[var(--fg,var(--foreground))] [word-break:keep-all]"
      >
        <div className="flex items-center justify-between gap-[10px] font-semibold">
          <span>{t("settings.updates.productWeb")}</span>
          <span
            data-testid="web-update-source-badge"
            className="text-[12px] font-medium text-[var(--fg3,var(--muted-foreground))]"
          >
            {sourceBadge}
          </span>
        </div>

        <div
          ref={statusBodyRef}
          role="status"
          aria-live="polite"
          tabIndex={-1}
          className="flex items-center gap-[14px] outline-none"
        >
          <span
            data-testid="web-update-mark"
            className={cn(
              "flex size-[46px] shrink-0 items-center justify-center rounded-[15px]",
              isError || isDisabled
                ? "bg-[var(--s2,var(--muted))] text-[var(--fg,var(--foreground))]"
                : "bg-[color-mix(in_oklch,var(--sealed)_15%,transparent)] text-[var(--sealed)]",
            )}
          >
            {isCurrent ? (
              <Check className="size-[20px]" strokeWidth={1.8} aria-hidden="true" />
            ) : isError || isDisabled ? (
              <AlertTriangle className="size-[20px]" strokeWidth={1.8} aria-hidden="true" />
            ) : (
              <Download className="size-[20px]" strokeWidth={1.8} aria-hidden="true" />
            )}
          </span>
          <div className="min-w-0">
            <strong
              data-testid="web-update-title"
              className="block text-[20px] leading-[1.4] font-bold tracking-[-0.035em]"
            >
              {title}
            </strong>
            <div
              data-testid="web-update-version"
              className="mt-[var(--s1u)] flex flex-wrap items-center gap-[10px] text-[var(--fg3,var(--muted-foreground))] tabular-nums"
            >
              <span>
                {t("settings.updates.currentPrefix", { version: evaluation.webBundleVersion })}
              </span>
              {isAvailable && targetVersion && (
                <>
                  <span aria-hidden="true">→</span>
                  <b className="font-semibold text-[var(--sealed)]">{targetVersion}</b>
                </>
              )}
              {evaluation.versionMismatch && evaluation.serverVersion && (
                <span
                  data-testid="web-update-server-version"
                  className="text-[12px] text-[var(--fg3,var(--muted-foreground))]"
                >
                  · {t("settings.updates.serverSeparate", { version: evaluation.serverVersion })}
                </span>
              )}
            </div>
          </div>
        </div>

        <div data-testid="web-update-copy" className="text-[var(--fg3,var(--muted-foreground))]">
          {copy}
          {isError && evaluation.errorMessage && (
            <div
              data-testid="web-update-error-detail"
              className="mt-[var(--s1u)] text-[12px] text-[var(--fg3,var(--muted-foreground))]"
            >
              {evaluation.errorMessage}
            </div>
          )}
          {isError && evaluation.lastKnownLatest && (
            <div
              data-testid="web-update-last-success"
              className="mt-[var(--s1u)] text-[12px] text-[var(--fg3,var(--muted-foreground))] tabular-nums"
            >
              {t("settings.updates.lastSuccessHint", { version: evaluation.lastKnownLatest })}
            </div>
          )}
        </div>

        {isAvailable && targetVersion && (
          <details
            open={notesOpen}
            onToggle={(e) => setNotesOpen(e.currentTarget.open)}
            data-testid="web-update-notes-details"
          >
            <summary className="flex min-h-[46px] cursor-pointer list-none items-center justify-between gap-[10px] border-y border-[var(--line-2,var(--border))] pr-[6px] font-semibold focus-visible:outline-solid focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--sealed,var(--ring))] [&::-webkit-details-marker]:hidden">
              <span>{t("settings.updates.notesSummary")}</span>
              <ChevronRight
                className={cn(
                  "size-[20px] shrink-0 transition-transform",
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
                className="mt-[var(--s3u)] list-disc pl-[21px] text-[var(--fg3,var(--muted-foreground))]"
              >
                {bullets.map((line) => (
                  <li key={line} className="mb-[var(--s2u)] pl-[3px]">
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
                    className="inline-flex items-center gap-[var(--s1u)] font-medium text-[var(--sealed)] underline-offset-2 hover:underline"
                  >
                    <ExternalLink className="size-3.5" aria-hidden="true" />
                    {t("settings.updates.notesLink")}
                  </a>
                )}
              </div>
            )}
          </details>
        )}

        <div className="flex flex-wrap items-center gap-[10px]">
          {isAvailable && targetVersion ? (
            <>
              <button
                type="button"
                data-testid="web-update-guide-btn"
                onClick={() => setGuideOpen(true)}
                className="inline-flex min-h-[44px] items-center justify-center gap-[10px] rounded-[var(--r-lg)] bg-[var(--sealed)] px-[var(--s4u)] text-[14px] font-semibold text-[var(--action-ink,var(--primary-foreground))] transition-[filter] hover:brightness-[1.08] focus-visible:outline-solid focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--sealed,var(--ring))]"
              >
                {t("settings.updates.refreshGuideBtn")}
              </button>
              <button
                type="button"
                data-testid="web-update-later-btn"
                onClick={handleToggleDefer}
                className="inline-flex min-h-[44px] items-center justify-center gap-[10px] rounded-[var(--r-lg)] bg-[var(--s2,var(--muted))] px-[var(--s4u)] text-[14px] font-semibold text-[var(--fg,var(--foreground))] transition-[filter] hover:brightness-[1.08] focus-visible:outline-solid focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--sealed,var(--ring))]"
              >
                {evaluation.isDeferred
                  ? t("settings.updates.cancelDeferBtn")
                  : t("settings.updates.laterBtn")}
              </button>
            </>
          ) : isBusy ? (
            <span
              data-testid="web-update-checking"
              className="text-[var(--fg3,var(--muted-foreground))]"
            >
              {t("settings.updates.checkingLabel")}
            </span>
          ) : (
            <button
              type="button"
              data-testid="web-update-check-btn"
              disabled={isDisabled}
              onClick={() => void handleCheckUpdates()}
              className="inline-flex min-h-[44px] items-center justify-center gap-[10px] rounded-[var(--r-lg)] bg-[var(--sealed)] px-[var(--s4u)] text-[14px] font-semibold text-[var(--action-ink,var(--primary-foreground))] transition-[filter] hover:brightness-[1.08] focus-visible:outline-solid focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--sealed,var(--ring))] disabled:cursor-default disabled:opacity-50"
            >
              {isError ? t("settings.updates.retryBtn") : t("settings.updates.checkBtn")}
            </button>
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
  const { t } = useI18n();
  const noticesOn = settings.updates.mode !== "off";

  const handleNoticeToggle = (checked: boolean) => {
    void updateAsync({ updates: { mode: checked ? "notify" : "off" } })
      .then(() => queryClient.invalidateQueries({ queryKey: updatesKey }))
      .catch(() => {});
  };

  return (
    <div data-testid="web-update-section" className="pb-[var(--s5u)]">
      <h4 className="mt-[var(--s2u)] text-[13px] leading-[1.5] font-semibold text-[var(--sealed)]">
        {t("settings.updates.sectionHeading")}
      </h4>
      <WebUpdateCard />
      <div className="flex min-h-[72px] items-center justify-between gap-[15px] border-b border-[var(--line-2,var(--border))] py-[17px]">
        <div className="min-w-0 flex-1">
          <b className="block text-[15px] font-semibold text-[var(--fg,var(--foreground))]">
            {t("settings.updates.noticeToggleLabel")}
          </b>
          <small className="mt-[var(--s1u)] block text-[13px] leading-[1.5] text-[var(--fg3,var(--muted-foreground))]">
            {t("settings.updates.noticeToggleHelp")}
          </small>
        </div>
        <Switch
          aria-label={t("settings.updates.noticeToggleLabel")}
          data-testid="web-update-notice-toggle"
          checked={noticesOn}
          disabled={savingSettings}
          onCheckedChange={handleNoticeToggle}
        />
      </div>
    </div>
  );
}

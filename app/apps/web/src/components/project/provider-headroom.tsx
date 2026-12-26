import type {
  HeadroomReason,
  NewTaskHeadroom,
  NewTaskHeadroomSelection,
  ProviderHeadroomCandidate,
  ProviderInfo,
  UiLanguage,
} from "@codeden/contracts";
import { Gauge, Loader2 } from "lucide-react";
import { type Ref, useCallback, useImperativeHandle, useRef, useState } from "react";
import { useUsageApi } from "@/components/usage/api";
import { PROVIDER_NAMES, quotaWindowPeriod } from "@/components/usage/format";
import { ApiRequestError } from "@/lib/api";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { buildHeadroomSelection, normalizeHeadroomProvider } from "@/lib/new-session";
import { useOptionalSnapshotData } from "@/lib/queries";

const REASON_KEYS: Record<HeadroomReason, MessageKey> = {
  provider_disabled: "newSession.headroom.reason.provider_disabled",
  not_subscription_cli: "newSession.headroom.reason.not_subscription_cli",
  not_tracked: "newSession.headroom.reason.not_tracked",
  account_selection_required: "newSession.headroom.reason.account_selection_required",
  account_unavailable: "newSession.headroom.reason.account_unavailable",
  identity_unverified: "newSession.headroom.reason.identity_unverified",
  login_required: "newSession.headroom.reason.login_required",
  auth_generation_mismatch: "newSession.headroom.reason.auth_generation_mismatch",
  unverified_observation_source: "newSession.headroom.reason.unverified_observation_source",
  usage_unavailable: "newSession.headroom.reason.usage_unavailable",
  usage_stale: "newSession.headroom.reason.usage_stale",
  usage_expired: "newSession.headroom.reason.usage_expired",
  missing_reset_time: "newSession.headroom.reason.missing_reset_time",
  missing_measured_at: "newSession.headroom.reason.missing_measured_at",
  exhausted: "newSession.headroom.reason.exhausted",
  model_scope_unknown: "newSession.headroom.reason.model_scope_unknown",
  manual_only: "newSession.headroom.reason.manual_only",
};

function formatPercentValue(value: number): string {
  const rounded = Math.round(value * 10) / 10;
  return Number.isInteger(rounded) ? String(rounded) : rounded.toFixed(1);
}

function formatResetTimestamp(iso: string, lang: UiLanguage): string {
  const parsed = Date.parse(iso);
  if (!Number.isFinite(parsed)) return iso;
  const date = new Date(parsed);
  const now = new Date();
  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate();
  const locale = lang === "ko" ? "ko-KR" : "en-US";
  if (sameDay) {
    return date.toLocaleTimeString(locale, { hour: "numeric", minute: "2-digit" });
  }
  return date.toLocaleString(locale, {
    month: "short",
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
  });
}

function formatMeasuredTimestamp(
  iso: string,
  lang: UiLanguage,
  t: (key: MessageKey, params?: Record<string, string | number>) => string,
): string {
  const parsed = Date.parse(iso);
  if (!Number.isFinite(parsed)) return iso;
  const diffSec = Math.max(0, Math.round((Date.now() - parsed) / 1000));
  if (diffSec < 60) {
    return t("newSession.headroom.secondsAgo", { count: diffSec });
  }
  const diffMin = Math.round(diffSec / 60);
  if (diffMin < 60) {
    return t("newSession.headroom.minutesAgo", { count: diffMin });
  }
  const locale = lang === "ko" ? "ko-KR" : "en-US";
  return new Date(parsed).toLocaleTimeString(locale, { hour: "numeric", minute: "2-digit" });
}

function providerDisplayName(providerId: string, providers: readonly ProviderInfo[]): string {
  const normalized = normalizeHeadroomProvider(providerId, providers);
  const matched = providers.find((p) => normalizeHeadroomProvider(p.id, providers) === normalized);
  if (matched) return matched.displayName;
  return PROVIDER_NAMES[normalized] ?? PROVIDER_NAMES[providerId] ?? providerId;
}

export interface ProviderHeadroomHandle {
  readonly recheck: () => void;
}

export interface ProviderHeadroomProps {
  readonly ref?: Ref<ProviderHeadroomHandle>;
  readonly projectId: string;
  readonly providers: readonly ProviderInfo[];
  readonly currentAccountId: string | null;
  readonly appliedSelection: NewTaskHeadroomSelection | null;
  readonly hasWorkKey?: boolean;
  readonly disabled?: boolean;
  readonly onApply: (selection: NewTaskHeadroomSelection) => void;
  readonly onClearSelection: () => void;
  readonly onKeepCurrent: () => void;
}

interface HeadroomPanelState {
  readonly projectId: string;
  readonly open: boolean;
  readonly loading: boolean;
  readonly error: string | null;
  readonly headroom: NewTaskHeadroom | null;
}

export function ProviderHeadroom({
  ref,
  projectId,
  providers,
  currentAccountId,
  appliedSelection,
  hasWorkKey = false,
  disabled = false,
  onApply,
  onClearSelection,
  onKeepCurrent,
}: ProviderHeadroomProps) {
  const usageApi = useUsageApi();
  const { lang, t } = useI18n();
  const providerDescriptors = useOptionalSnapshotData((s) => s.providers, undefined);
  const aliasDescriptors = providerDescriptors ?? providers;
  const [state, setState] = useState<HeadroomPanelState>({
    projectId,
    open: false,
    loading: false,
    error: null,
    headroom: null,
  });
  const requestSeqRef = useRef(0);
  const mountedRef = useRef(false);

  const sectionRef = useCallback((node: HTMLElement | null) => {
    mountedRef.current = node !== null;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const activeState: HeadroomPanelState =
    state.projectId === projectId
      ? state
      : { projectId, open: false, loading: false, error: null, headroom: null };

  const compare = useCallback(async () => {
    onClearSelection();
    const seq = ++requestSeqRef.current;
    const requestedProjectId = projectId;
    setState({
      projectId: requestedProjectId,
      open: true,
      loading: true,
      error: null,
      headroom: null,
    });
    try {
      const response = await usageApi.fetchNewTaskHeadroom(requestedProjectId);
      if (!mountedRef.current || requestSeqRef.current !== seq) {
        return;
      }
      if (!response.headroom) {
        setState({
          projectId: requestedProjectId,
          open: true,
          loading: false,
          error: t("newSession.headroom.unsupportedServer"),
          headroom: null,
        });
        return;
      }
      setState({
        projectId: requestedProjectId,
        open: true,
        loading: false,
        error: null,
        headroom: response.headroom,
      });
    } catch (err) {
      if (!mountedRef.current || requestSeqRef.current !== seq) {
        return;
      }
      setState({
        projectId: requestedProjectId,
        open: true,
        loading: false,
        error: err instanceof ApiRequestError ? err.message : t("newSession.headroom.fetchError"),
        headroom: null,
      });
    }
  }, [onClearSelection, projectId, t, usageApi]);

  useImperativeHandle(
    ref,
    () => ({
      recheck: () => {
        void compare();
      },
    }),
    [compare],
  );

  const selectionCandidate = activeState.headroom
    ? buildHeadroomSelection(activeState.headroom, aliasDescriptors)
    : null;
  const isApplied =
    appliedSelection !== null &&
    selectionCandidate !== null &&
    normalizeHeadroomProvider(appliedSelection.provider, aliasDescriptors) ===
      normalizeHeadroomProvider(selectionCandidate.provider, aliasDescriptors) &&
    appliedSelection.evaluatedAt === selectionCandidate.evaluatedAt;

  const showAccountClearWarning =
    selectionCandidate !== null && !isApplied && Boolean(currentAccountId);

  const handleKeepCurrent = () => {
    setState((prev) =>
      prev.projectId === projectId ? { ...prev, open: false } : { ...activeState, open: false },
    );
    onKeepCurrent();
  };

  const handleClearApplied = () => {
    onClearSelection();
  };

  const handleApply = () => {
    if (!selectionCandidate || hasWorkKey) return;
    onApply(selectionCandidate);
  };

  const renderCandidate = (candidate: ProviderHeadroomCandidate) => {
    const isRecommended =
      activeState.headroom?.state === "recommended" &&
      activeState.headroom.recommendedProvider !== null &&
      normalizeHeadroomProvider(candidate.provider, aliasDescriptors) ===
        normalizeHeadroomProvider(activeState.headroom.recommendedProvider, aliasDescriptors);
    const displayName = providerDisplayName(candidate.provider, providers);
    const hasMetrics =
      candidate.limitingRemainingPercent !== null && candidate.limitingWindowId !== null;
    const windowName = candidate.limitingWindowId
      ? quotaWindowPeriod(candidate.limitingWindowId, lang)
      : null;

    return (
      <li
        key={candidate.provider}
        data-testid={`headroom-candidate-${candidate.provider}`}
        data-eligibility={candidate.eligibility}
        className={
          isRecommended
            ? "flex flex-col gap-1 rounded-lg border border-[var(--line-2)] bg-[var(--s2)] p-3 text-left"
            : "flex flex-col gap-1 rounded-lg border border-[var(--line)] bg-[var(--s1)] p-3 text-left"
        }
      >
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="min-w-0 break-words text-sm font-medium text-[var(--fg)]">
            {displayName}
          </span>
          <div className="flex flex-wrap items-center gap-1.5">
            {isRecommended && (
              <span
                data-testid="headroom-recommended-badge"
                className="chip t-3xs font-medium text-[var(--fg)]"
              >
                {t("newSession.headroom.recommendedBadge")}
              </span>
            )}
            {isRecommended && isApplied && (
              <span
                data-testid="headroom-applied-badge"
                className="chip t-3xs font-medium text-[var(--ok)]"
              >
                {t("newSession.headroom.appliedBadge")}
              </span>
            )}
          </div>
        </div>
        {hasMetrics && candidate.limitingRemainingPercent !== null && windowName && (
          <div className="flex flex-col gap-0.5 text-xs text-[var(--fg2)]">
            <p className="font-medium text-[var(--fg)]">
              {t("newSession.headroom.remaining", {
                percent: formatPercentValue(candidate.limitingRemainingPercent),
              })}
            </p>
            <p className="break-words">
              {t("newSession.headroom.windowLimit", { window: windowName })}
              {candidate.limitingResetsAt
                ? ` · ${t("newSession.headroom.resetsAt", {
                    time: formatResetTimestamp(candidate.limitingResetsAt, lang),
                  })}`
                : ""}
            </p>
            {candidate.limitingUsedPercentAt && (
              <p className="text-[var(--fg3)]">
                {t("newSession.headroom.measuredAt", {
                  time: formatMeasuredTimestamp(candidate.limitingUsedPercentAt, lang, t),
                })}
              </p>
            )}
          </div>
        )}
        {candidate.eligibility !== "eligible" && candidate.reason && (
          <p
            data-testid={`headroom-reason-${candidate.provider}`}
            className="break-words text-xs text-[var(--fg2)]"
          >
            {t(REASON_KEYS[candidate.reason])}
          </p>
        )}
      </li>
    );
  };

  return (
    <section
      ref={sectionRef}
      data-testid="provider-headroom"
      className="mt-[var(--s3u)] flex w-full max-w-[560px] flex-col items-center gap-2"
    >
      <div className="flex w-full flex-wrap items-center justify-center gap-2">
        <button
          type="button"
          data-testid="compare-headroom-btn"
          disabled={disabled || activeState.loading}
          onClick={() => void compare()}
          className="chip inline-flex min-h-9 max-w-full items-center gap-1.5 px-3 py-1.5 text-xs font-medium text-[var(--fg)]"
        >
          {activeState.loading ? (
            <Loader2 className="size-3.5 shrink-0 animate-spin" />
          ) : (
            <Gauge className="size-3.5 shrink-0" />
          )}
          <span className="truncate">
            {activeState.loading
              ? t("newSession.headroom.comparing")
              : activeState.open && activeState.headroom
                ? t("newSession.headroom.recheck")
                : t("newSession.headroom.compare")}
          </span>
        </button>
      </div>

      {activeState.open && (
        <div
          data-testid="provider-headroom-panel"
          data-headroom-state={
            activeState.headroom?.state ?? (activeState.error ? "error" : "loading")
          }
          className="card w-full min-w-0 p-3 text-left sm:p-4"
        >
          <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
            <h3 className="text-sm font-medium text-[var(--fg)]">
              {t("newSession.headroom.title")}
            </h3>
          </div>

          {activeState.loading && (
            <p className="text-xs text-[var(--fg2)]">{t("newSession.headroom.comparing")}</p>
          )}

          {!activeState.loading && activeState.error && (
            <div data-testid="headroom-error" className="flex flex-col gap-2 text-xs">
              <p className="font-medium text-[var(--needs)]">
                {t("newSession.headroom.fetchError")}
              </p>
              <p className="break-words text-[var(--fg2)]">{activeState.error}</p>
            </div>
          )}

          {!activeState.loading && activeState.headroom && (
            <div className="flex flex-col gap-3">
              {activeState.headroom.state === "insufficient_data" && (
                <div data-testid="headroom-state-message" className="flex flex-col gap-1 text-xs">
                  <p className="font-medium text-[var(--fg)]">
                    {t("newSession.headroom.insufficientTitle")}
                  </p>
                  <p className="break-words text-[var(--fg2)]">
                    {t("newSession.headroom.insufficientBody")}
                  </p>
                </div>
              )}

              {activeState.headroom.state === "tie" && (
                <div data-testid="headroom-state-message" className="flex flex-col gap-1 text-xs">
                  <p className="font-medium text-[var(--fg)]">
                    {t("newSession.headroom.tieTitle")}
                  </p>
                  <p className="break-words text-[var(--fg2)]">
                    {t("newSession.headroom.tieBody")}
                  </p>
                </div>
              )}

              {activeState.headroom.state === "unavailable" && (
                <div data-testid="headroom-state-message" className="flex flex-col gap-1 text-xs">
                  <p className="font-medium text-[var(--fg)]">
                    {t("newSession.headroom.unavailableTitle")}
                  </p>
                  <p className="break-words text-[var(--fg2)]">
                    {t("newSession.headroom.unavailableBody")}
                  </p>
                </div>
              )}

              {activeState.headroom.candidates.length > 0 && (
                <ul data-testid="headroom-candidates" className="flex flex-col gap-2">
                  {activeState.headroom.candidates.map(renderCandidate)}
                </ul>
              )}

              {showAccountClearWarning && (
                <p
                  role="alert"
                  data-testid="headroom-account-clear-warning"
                  className="rounded-md border border-[var(--line-2)] bg-[var(--s2)] px-3 py-2 text-xs text-[var(--needs)]"
                >
                  {t("newSession.headroom.accountClearWarning")}
                </p>
              )}

              {activeState.headroom.state === "recommended" && selectionCandidate && hasWorkKey && (
                <p
                  role="status"
                  data-testid="headroom-work-key-blocked"
                  className="rounded-md border border-[var(--line-2)] bg-[var(--s2)] px-3 py-2 text-xs text-[var(--fg2)]"
                >
                  {t("newSession.headroom.workKeyBlocked")}
                </p>
              )}

              {activeState.headroom.state === "recommended" && selectionCandidate && (
                <div
                  data-testid="headroom-actions"
                  className="flex flex-wrap items-center justify-end gap-2 pt-1"
                >
                  {isApplied ? (
                    <button
                      type="button"
                      data-testid="headroom-clear-btn"
                      disabled={disabled}
                      onClick={handleClearApplied}
                      className="chip min-h-9 max-w-full px-3 py-1.5 text-xs font-medium text-[var(--fg2)]"
                    >
                      {t("newSession.headroom.clearApplied")}
                    </button>
                  ) : (
                    <button
                      type="button"
                      data-testid="headroom-keep-btn"
                      disabled={disabled}
                      onClick={handleKeepCurrent}
                      className="chip min-h-9 max-w-full px-3 py-1.5 text-xs font-medium text-[var(--fg2)]"
                    >
                      {t("newSession.headroom.keepCurrent")}
                    </button>
                  )}
                  <button
                    type="button"
                    data-testid="headroom-apply-btn"
                    disabled={disabled || isApplied || hasWorkKey}
                    onClick={handleApply}
                    className="chip min-h-9 max-w-full bg-[var(--fg)] px-3 py-1.5 text-xs font-medium text-[var(--bg)] disabled:opacity-50"
                  >
                    {isApplied
                      ? t("newSession.headroom.appliedBadge")
                      : t("newSession.headroom.applyRecommended")}
                  </button>
                </div>
              )}
            </div>
          )}
        </div>
      )}
    </section>
  );
}

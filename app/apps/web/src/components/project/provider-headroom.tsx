import type {
  HeadroomReason,
  NewTaskHeadroom,
  NewTaskHeadroomSelection,
  ProviderHeadroomCandidate,
  ProviderInfo,
  UiLanguage,
} from "@codeden/contracts";
import { Gauge, Loader2 } from "lucide-react";
import { type RefObject, useCallback, useRef, useState } from "react";
import { useUsageApi } from "@/components/usage/api";
import { PROVIDER_NAMES, quotaWindowPeriod } from "@/components/usage/format";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { buildHeadroomSelection, normalizeHeadroomProvider } from "@/lib/new-session";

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

function formatMeasuredTimestamp(iso: string, lang: UiLanguage): string {
  const parsed = Date.parse(iso);
  if (!Number.isFinite(parsed)) return iso;
  const diffSec = Math.max(0, Math.round((Date.now() - parsed) / 1000));
  if (diffSec < 60) {
    return lang === "ko" ? `${diffSec}초 전` : `${diffSec}s ago`;
  }
  const diffMin = Math.round(diffSec / 60);
  if (diffMin < 60) {
    return lang === "ko" ? `${diffMin}분 전` : `${diffMin}m ago`;
  }
  const locale = lang === "ko" ? "ko-KR" : "en-US";
  return new Date(parsed).toLocaleTimeString(locale, { hour: "numeric", minute: "2-digit" });
}

function providerDisplayName(providerId: string, providers: readonly ProviderInfo[]): string {
  const normalized = normalizeHeadroomProvider(providerId);
  const matched = providers.find((p) => normalizeHeadroomProvider(p.id) === normalized);
  if (matched) return matched.displayName;
  return PROVIDER_NAMES[normalized] ?? PROVIDER_NAMES[providerId] ?? providerId;
}

export interface ProviderHeadroomProps {
  readonly projectId: string;
  readonly providers: readonly ProviderInfo[];
  readonly currentProviderId: string | null;
  readonly currentAccountId: string | null;
  readonly appliedSelection: NewTaskHeadroomSelection | null;
  readonly disabled?: boolean;
  readonly recheckRef?: RefObject<(() => void) | null>;
  readonly onApply: (selection: NewTaskHeadroomSelection) => void;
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
  projectId,
  providers,
  currentProviderId,
  currentAccountId,
  appliedSelection,
  disabled = false,
  recheckRef,
  onApply,
  onKeepCurrent,
}: ProviderHeadroomProps) {
  const usageApi = useUsageApi();
  const { lang, t } = useI18n();
  const [state, setState] = useState<HeadroomPanelState>({
    projectId,
    open: false,
    loading: false,
    error: null,
    headroom: null,
  });
  const requestSeqRef = useRef(0);
  const activeProjectRef = useRef(projectId);
  activeProjectRef.current = projectId;

  const activeState: HeadroomPanelState =
    state.projectId === projectId
      ? state
      : { projectId, open: false, loading: false, error: null, headroom: null };

  const compare = useCallback(async () => {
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
      if (requestSeqRef.current !== seq || activeProjectRef.current !== requestedProjectId) {
        return;
      }
      setState({
        projectId: requestedProjectId,
        open: true,
        loading: false,
        error: null,
        headroom: response.headroom ?? {
          state: "unavailable",
          evaluatedAt: new Date().toISOString(),
          recommendedProvider: null,
          candidates: [],
        },
      });
    } catch (err) {
      if (requestSeqRef.current !== seq || activeProjectRef.current !== requestedProjectId) {
        return;
      }
      setState({
        projectId: requestedProjectId,
        open: true,
        loading: false,
        error: err instanceof Error ? err.message : t("newSession.headroom.fetchError"),
        headroom: null,
      });
    }
  }, [projectId, t, usageApi]);

  if (recheckRef) {
    recheckRef.current = () => {
      void compare();
    };
  }

  const selectionCandidate = activeState.headroom
    ? buildHeadroomSelection(activeState.headroom)
    : null;
  const isApplied =
    appliedSelection !== null &&
    selectionCandidate !== null &&
    normalizeHeadroomProvider(appliedSelection.provider) ===
      normalizeHeadroomProvider(selectionCandidate.provider) &&
    appliedSelection.evaluatedAt === selectionCandidate.evaluatedAt;

  const recommendedDifferentProvider =
    selectionCandidate !== null &&
    currentProviderId !== null &&
    normalizeHeadroomProvider(selectionCandidate.provider) !==
      normalizeHeadroomProvider(currentProviderId);
  const showAccountClearWarning =
    selectionCandidate !== null &&
    !isApplied &&
    Boolean(currentAccountId) &&
    recommendedDifferentProvider;

  const handleKeepCurrent = () => {
    setState((prev) =>
      prev.projectId === projectId ? { ...prev, open: false } : { ...activeState, open: false },
    );
    onKeepCurrent();
  };

  const handleApply = () => {
    if (!selectionCandidate) return;
    onApply(selectionCandidate);
  };

  const renderCandidate = (candidate: ProviderHeadroomCandidate) => {
    const isRecommended =
      activeState.headroom?.state === "recommended" &&
      activeState.headroom.recommendedProvider !== null &&
      normalizeHeadroomProvider(candidate.provider) ===
        normalizeHeadroomProvider(activeState.headroom.recommendedProvider);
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
                  time: formatMeasuredTimestamp(candidate.limitingUsedPercentAt, lang),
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

              {activeState.headroom.state === "recommended" && selectionCandidate && (
                <div
                  data-testid="headroom-actions"
                  className="flex flex-wrap items-center justify-end gap-2 pt-1"
                >
                  <button
                    type="button"
                    data-testid="headroom-keep-btn"
                    disabled={disabled}
                    onClick={handleKeepCurrent}
                    className="chip min-h-9 max-w-full px-3 py-1.5 text-xs font-medium text-[var(--fg2)]"
                  >
                    {t("newSession.headroom.keepCurrent")}
                  </button>
                  <button
                    type="button"
                    data-testid="headroom-apply-btn"
                    disabled={disabled || isApplied}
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

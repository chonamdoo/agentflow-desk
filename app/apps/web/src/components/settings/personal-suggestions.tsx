import type { PersonalAssistContext } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { isPersonalAccessLost } from "@/lib/api/personal-draft-style";
import {
  evaluatePersonalSuggestionForOwner,
  fetchPersonalPreferencesForOwner,
  isSuggestionClosedOrMissingError,
  isSuggestionDeviceConflict,
  isSuggestionExpiredError,
  markPersonalSuggestionShownForOwner,
  optInPersonalSuggestionsForOwner,
  type PersonalPreferences,
  type PersonalSuggestion,
  type PersonalSuggestionFeedbackAction,
  personalSuggestionKeys,
  submitPersonalSuggestionFeedbackForOwner,
} from "@/lib/api/personal-suggestions";
import { useI18n } from "@/lib/i18n";
import {
  onPersonalAssistAccessLost,
  onPersonalAssistDiscard,
} from "@/lib/personal-assist-authority";
import { SettingRow } from "./settings-ui";

type SuggestionNotice = "expired" | "feedbackFailed" | "optInFailed" | null;

export interface PersonalSuggestionController {
  readonly preferences: PersonalPreferences | undefined;
  readonly isLoadingPreferences: boolean;
  readonly isPreferencesError: boolean;
  readonly retryPreferences: () => void;
  readonly activeSuggestion: PersonalSuggestion | null;
  readonly notice: SuggestionNotice;
  readonly isOptInPending: boolean;
  readonly isFeedbackPending: boolean;
  readonly optIn: () => void;
  readonly evaluateDraft: (requestId: string) => void;
  readonly markShownOnce: (suggestion: PersonalSuggestion) => void;
  readonly submitFeedback: (action: PersonalSuggestionFeedbackAction) => void;
  readonly attachDiscardGuard: (node: HTMLDivElement | null) => (() => void) | undefined;
}

export function usePersonalSuggestionController({
  owner,
  scope,
  onAccessLost,
}: {
  owner: PersonalAssistContext;
  scope: string;
  onAccessLost: () => void;
}): PersonalSuggestionController {
  const queryClient = useQueryClient();
  const [activeSuggestion, setActiveSuggestion] = useState<PersonalSuggestion | null>(null);
  const [notice, setNotice] = useState<SuggestionNotice>(null);
  const shownIdsRef = useRef<Set<string>>(new Set());
  const inFlightRef = useRef<Set<AbortController>>(new Set());
  const epochRef = useRef(0);

  const queryKey = personalSuggestionKeys.preferences(scope, owner.accountId);

  const discardAll = useCallback(() => {
    epochRef.current += 1;
    for (const controller of inFlightRef.current) {
      controller.abort();
    }
    inFlightRef.current.clear();
    shownIdsRef.current.clear();
    setActiveSuggestion(null);
    setNotice(null);
    queryClient.removeQueries({ queryKey: personalSuggestionKeys.all });
  }, [queryClient]);

  const attachDiscardGuard = useCallback(
    (node: HTMLDivElement | null) => {
      if (!node) return undefined;
      const unsubDiscard = onPersonalAssistDiscard(discardAll);
      const unsubAccessLost = onPersonalAssistAccessLost(discardAll);
      return () => {
        unsubDiscard();
        unsubAccessLost();
        discardAll();
      };
    },
    [discardAll],
  );

  const trackController = useCallback(() => {
    const controller = new AbortController();
    inFlightRef.current.add(controller);
    return {
      controller,
      release: () => {
        inFlightRef.current.delete(controller);
      },
    };
  }, []);

  const preferencesQuery = useQuery({
    queryKey,
    queryFn: async ({ signal }) => {
      try {
        return await fetchPersonalPreferencesForOwner(owner, signal);
      } catch (error) {
        if (!signal.aborted && isPersonalAccessLost(error)) {
          discardAll();
          onAccessLost();
        }
        throw error;
      }
    },
    retry: false,
    gcTime: 0,
  });

  const optInMutation = useMutation({
    mutationFn: async () => {
      const epoch = epochRef.current;
      const { controller, release } = trackController();
      try {
        const next = await optInPersonalSuggestionsForOwner(owner, controller.signal);
        return { epoch, next };
      } finally {
        release();
      }
    },
    onSuccess: ({ epoch, next }) => {
      if (epoch !== epochRef.current) return;
      queryClient.setQueryData(queryKey, next);
      setNotice(null);
    },
    onError: (error) => {
      if (isPersonalAccessLost(error)) {
        discardAll();
        onAccessLost();
      } else {
        setNotice("optInFailed");
      }
    },
  });

  const evaluateMutation = useMutation({
    mutationFn: async (requestId: string) => {
      const epoch = epochRef.current;
      const { controller, release } = trackController();
      try {
        const result = await evaluatePersonalSuggestionForOwner(
          owner,
          requestId,
          controller.signal,
        );
        return { epoch, result };
      } finally {
        release();
      }
    },
    onSuccess: ({ epoch, result }) => {
      if (epoch !== epochRef.current) return;
      if (result.decision !== "show") {
        setActiveSuggestion(null);
        return;
      }
      if (result.suggestion.leaseExpiresAtMs <= Date.now()) {
        setActiveSuggestion(null);
        setNotice("expired");
        return;
      }
      setNotice(null);
      setActiveSuggestion(result.suggestion);
    },
    onError: (error) => {
      if (isPersonalAccessLost(error)) {
        discardAll();
        onAccessLost();
      }
    },
  });

  const shownMutation = useMutation({
    mutationFn: async (suggestionId: string) => {
      const epoch = epochRef.current;
      const { controller, release } = trackController();
      try {
        const suggestion = await markPersonalSuggestionShownForOwner(
          owner,
          suggestionId,
          controller.signal,
        );
        return { epoch, suggestion };
      } finally {
        release();
      }
    },
    onSuccess: ({ epoch, suggestion }) => {
      if (epoch !== epochRef.current) return;
      setActiveSuggestion((current) =>
        current && current.suggestionId === suggestion.suggestionId ? suggestion : current,
      );
    },
    onError: (error, suggestionId) => {
      if (isPersonalAccessLost(error)) {
        discardAll();
        onAccessLost();
        return;
      }
      if (isSuggestionExpiredError(error)) {
        setActiveSuggestion(null);
        setNotice("expired");
        return;
      }
      if (isSuggestionDeviceConflict(error) || isSuggestionClosedOrMissingError(error)) {
        setActiveSuggestion((current) => (current?.suggestionId === suggestionId ? null : current));
      }
    },
  });

  const feedbackMutation = useMutation({
    mutationFn: async ({
      suggestionId,
      action,
    }: {
      suggestionId: string;
      action: PersonalSuggestionFeedbackAction;
    }) => {
      const epoch = epochRef.current;
      const { controller, release } = trackController();
      try {
        const preferences = await submitPersonalSuggestionFeedbackForOwner(
          owner,
          suggestionId,
          action,
          controller.signal,
        );
        return { epoch, preferences };
      } finally {
        release();
      }
    },
    onSuccess: ({ epoch, preferences }) => {
      if (epoch !== epochRef.current) return;
      queryClient.setQueryData(queryKey, preferences);
      setActiveSuggestion(null);
      setNotice(null);
    },
    onError: (error) => {
      if (isPersonalAccessLost(error)) {
        discardAll();
        onAccessLost();
        return;
      }
      if (isSuggestionExpiredError(error)) {
        setActiveSuggestion(null);
        setNotice("expired");
        return;
      }
      if (isSuggestionDeviceConflict(error) || isSuggestionClosedOrMissingError(error)) {
        setActiveSuggestion(null);
        return;
      }
      setNotice("feedbackFailed");
    },
  });

  const { mutate: mutateShown } = shownMutation;
  const { mutate: mutateEvaluate } = evaluateMutation;
  const { mutate: mutateFeedback, isPending: isFeedbackPending } = feedbackMutation;

  const markShownOnce = useCallback(
    (suggestion: PersonalSuggestion) => {
      if (suggestion.leaseExpiresAtMs <= Date.now()) {
        setActiveSuggestion(null);
        setNotice("expired");
        return;
      }
      if (shownIdsRef.current.has(suggestion.suggestionId)) return;
      shownIdsRef.current.add(suggestion.suggestionId);
      mutateShown(suggestion.suggestionId);
    },
    [mutateShown],
  );

  const evaluateDraft = useCallback(
    (requestId: string) => {
      mutateEvaluate(requestId);
    },
    [mutateEvaluate],
  );

  const submitFeedback = useCallback(
    (action: PersonalSuggestionFeedbackAction) => {
      if (!activeSuggestion || isFeedbackPending) return;
      if (activeSuggestion.leaseExpiresAtMs <= Date.now()) {
        setActiveSuggestion(null);
        setNotice("expired");
        return;
      }
      mutateFeedback({ suggestionId: activeSuggestion.suggestionId, action });
    },
    [activeSuggestion, isFeedbackPending, mutateFeedback],
  );

  return {
    preferences: preferencesQuery.data,
    isLoadingPreferences: preferencesQuery.isLoading,
    isPreferencesError: preferencesQuery.isError,
    retryPreferences: () => {
      void preferencesQuery.refetch();
    },
    activeSuggestion,
    notice,
    isOptInPending: optInMutation.isPending,
    isFeedbackPending: feedbackMutation.isPending,
    optIn: () => optInMutation.mutate(),
    evaluateDraft,
    markShownOnce,
    submitFeedback,
    attachDiscardGuard,
  };
}

export function PersonalSuggestionsSection({
  controller,
  shown,
}: {
  controller: PersonalSuggestionController;
  shown: boolean;
}) {
  const { t, lang } = useI18n();
  const {
    preferences,
    isPreferencesError,
    retryPreferences,
    activeSuggestion,
    notice,
    isOptInPending,
    isFeedbackPending,
    optIn,
    markShownOnce,
    submitFeedback,
    attachDiscardGuard,
  } = controller;

  const attachSuggestionCard = useCallback(
    (node: HTMLDivElement | null) => {
      if (!node || !shown || !activeSuggestion) return;
      markShownOnce(activeSuggestion);
    },
    [activeSuggestion, markShownOnce, shown],
  );

  const snoozedUntil =
    preferences?.snoozedUntilMs != null && preferences.snoozedUntilMs > Date.now()
      ? new Date(preferences.snoozedUntilMs).toLocaleDateString(lang === "ko" ? "ko-KR" : "en-US")
      : null;

  return (
    <div ref={attachDiscardGuard} hidden={!shown} data-testid="personal-suggestions-section">
      <SettingRow
        label={shown ? t("settings.personalSuggestions.title") : ""}
        help={shown ? t("settings.personalSuggestions.help") : undefined}
        stacked
      >
        <div className="space-y-[var(--s3u)]">
          {isPreferencesError ? (
            <div className="flex flex-wrap items-center gap-[var(--s2u)]">
              <p role="alert" className="t-2xs text-[var(--failed)]">
                {t("settings.personalSuggestions.loadFailed")}
              </p>
              <Button type="button" size="sm" variant="outline" onClick={retryPreferences}>
                {t("settings.personalSuggestions.retry")}
              </Button>
            </div>
          ) : preferences?.optedOut ? (
            <div className="flex flex-wrap items-center gap-[var(--s2u)]">
              <span className="t-2xs ink3" data-testid="personal-suggestions-status">
                {t("settings.personalSuggestions.optedOut")}
              </span>
              <Button
                type="button"
                size="sm"
                variant="outline"
                disabled={isOptInPending}
                onClick={optIn}
                data-testid="personal-suggestions-opt-in"
              >
                {t("settings.personalSuggestions.optIn")}
              </Button>
            </div>
          ) : snoozedUntil ? (
            <p className="t-2xs ink3" data-testid="personal-suggestions-status">
              {t("settings.personalSuggestions.cooldown", { until: snoozedUntil })}
            </p>
          ) : preferences ? (
            <p className="t-2xs ink3" data-testid="personal-suggestions-status">
              {t("settings.personalSuggestions.enabled")}
            </p>
          ) : null}

          {shown && activeSuggestion && (
            <div
              ref={attachSuggestionCard}
              data-testid="personal-suggestion-card"
              data-suggestion-id={activeSuggestion.suggestionId}
              className="space-y-[var(--s2u)] rounded-[var(--r-lg)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s3u)]"
            >
              <p className="t-ui text-fg">
                {t("settings.personalSuggestions.prompt", {
                  count: activeSuggestion.completedCount,
                  days: activeSuggestion.windowDays,
                })}
              </p>
              <div className="flex flex-wrap items-center gap-[var(--s2u)]">
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={isFeedbackPending}
                  onClick={() => submitFeedback("dismiss")}
                  data-testid="personal-suggestion-dismiss"
                >
                  {t("settings.personalSuggestions.dismiss")}
                </Button>
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  disabled={isFeedbackPending}
                  onClick={() => submitFeedback("opt_out")}
                  data-testid="personal-suggestion-opt-out"
                >
                  {t("settings.personalSuggestions.optOut")}
                </Button>
              </div>
            </div>
          )}

          {notice && (
            <p
              role="alert"
              className="t-2xs text-[var(--failed)]"
              data-testid="personal-suggestions-notice"
            >
              {t(`settings.personalSuggestions.${notice}`)}
            </p>
          )}
        </div>
      </SettingRow>
    </div>
  );
}

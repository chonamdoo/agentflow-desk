import {
  MAX_SELF_IMPROVEMENT_LESSON_CHARS,
  SelfImprovementClass,
  SelfImprovementDecision,
  type SelfImprovementProposal,
  type SelfImprovementSkipReason,
} from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Copy, RefreshCw } from "lucide-react";
import { useCallback, useId, useRef, useState } from "react";
import { toast } from "sonner";
import { SettingRow, SettingsSection } from "@/components/settings/settings-ui";
import {
  Badge,
  Button,
  Chip,
  Input,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Textarea,
} from "@/components/ui/design-system";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { useClient } from "@/lib/api";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { describeRequestError } from "@/lib/request-error";
import { useConnectionStore } from "@/stores/connection";

const stateKey = (hostInstanceId: string, projectId: string) =>
  ["self-improvement", hostInstanceId, projectId] as const;

const scopeToken = (hostInstanceId: string, projectId: string) => `${hostInstanceId}\0${projectId}`;

const ERRORS = {
  self_improvement_disabled: "improve.err.disabled",
  review_lessons_capture_disabled: "improve.err.captureDisabled",
  invalid_lesson: "improve.err.invalidLesson",
  project_archived: "improve.err.projectArchived",
  class_b_disabled: "improve.err.classBDisabled",
  self_approval_forbidden: "improve.err.ownProposal",
  author_unknown_review_blocked: "improve.err.unknownAuthor",
  unverified_system_author_blocked: "improve.err.unknownAuthor",
  model_observed_missing: "improve.err.noModel",
  device_class_confirmation_mismatch: "improve.err.classMismatch",
  class_a_or_unknown_must_route_to_defect: "improve.err.mustBeDefect",
  proposal_dismissed: "improve.err.dismissed",
  promotion_gated_by_m7_g7: "improve.err.promotion",
  tools_lock_missing: "improve.err.noTools",
  tools_lock_invalid: "improve.err.noTools",
  af_not_executable: "improve.err.noTools",
} as const satisfies Record<string, MessageKey>;

const DECISION: Readonly<Record<SelfImprovementDecision, MessageKey>> = {
  approve_draft: "improve.decision.approve_draft",
  request_more_evidence: "improve.decision.request_more_evidence",
  route_to_defect: "improve.decision.route_to_defect",
  reject: "improve.decision.reject",
};

const SKIP_REASONS: Readonly<Record<SelfImprovementSkipReason, MessageKey>> = {
  general_project: "improve.skipped.general_project",
  mixed_scope_unenforceable: "improve.skipped.mixed_scope_unenforceable",
  git_unavailable: "improve.skipped.git_unavailable",
  outside_code_scope: "improve.skipped.outside_code_scope",
};

function isKnownSkipReason(code: string | undefined): code is SelfImprovementSkipReason {
  return code !== undefined && Object.hasOwn(SKIP_REASONS, code);
}

function Failure({ error }: { error: unknown }) {
  const { t } = useI18n();
  if (!error) return null;
  return (
    <p role="alert" className="text-xs break-words text-failed">
      {describeRequestError(error, t, ERRORS)}
    </p>
  );
}

function ProposalRow({
  hostInstanceId,
  projectId,
  proposal,
}: {
  hostInstanceId: string;
  projectId: string;
  proposal: SelfImprovementProposal;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const id = useId();
  const [reviewing, setReviewing] = useState(false);
  const [decision, setDecision] = useState<SelfImprovementDecision | "">("");
  const [confirmedClass, setConfirmedClass] = useState<SelfImprovementClass | "">("");
  const [reason, setReason] = useState("");
  const reload = () =>
    queryClient.invalidateQueries({ queryKey: stateKey(hostInstanceId, projectId) });
  const review = useMutation({
    networkMode: "always",
    mutationFn: (input: {
      decision: SelfImprovementDecision;
      confirmedDeviceClass: SelfImprovementClass;
    }) =>
      client.selfImprovement.review(projectId, proposal.id, {
        ...input,
        ...(reason.trim() ? { reason: reason.trim() } : {}),
      }),
    onSuccess: async () => {
      setReviewing(false);
      await reload();
    },
  });
  const dismiss = useMutation({
    networkMode: "always",
    mutationFn: () => client.selfImprovement.dismiss(projectId, proposal.id),
    onSuccess: reload,
  });
  const copyDraft = useMutation({
    networkMode: "always",
    mutationFn: async () => {
      const draft = await client.selfImprovement.exportDraft(projectId, proposal.id);
      await navigator.clipboard.writeText(draft.markdown);
      return draft.targetPath;
    },
    onSuccess: (path) => toast.success(t("improve.copied", { path })),
  });
  const dismissed = proposal.status === "dismissed";
  const recorded = SelfImprovementDecision.safeParse(proposal.payload.lastReview?.decision);
  const deviceClass = SelfImprovementClass.safeParse(proposal.deviceClass);
  const pending = review.isPending || dismiss.isPending || copyDraft.isPending;

  return (
    <li className="space-y-[var(--s2u)] p-[var(--s4u)]" data-testid={`improve-${proposal.id}`}>
      <div className="flex flex-wrap items-center gap-[var(--s1_5u)]">
        <Badge tone={dismissed ? "idle" : proposal.reviewStatus === "reviewed" ? "done" : "needs"}>
          {t(
            dismissed
              ? "improve.status.dismissed"
              : proposal.reviewStatus === "reviewed"
                ? "improve.status.reviewed"
                : "improve.status.waiting",
          )}
        </Badge>
        {recorded.success && <Chip>{t(DECISION[recorded.data])}</Chip>}
      </div>
      <p className="text-xs break-words text-fg3">{proposal.cue}</p>
      <p className="text-sm break-words text-fg">{proposal.lesson}</p>
      <details className="text-xs text-fg2">
        <summary className="cursor-pointer">{t("improve.evidence")}</summary>
        <ul className="mt-[var(--s1u)] list-disc space-y-[var(--s1u)] pl-[var(--s4u)] break-words">
          {proposal.evidence.map((item) => (
            <li key={item}>{item}</li>
          ))}
          <li>{t("improve.removeWhen", { when: proposal.removeWhen || "—" })}</li>
          <li>{t("improve.model", { model: proposal.modelObserved ?? "—" })}</li>
          <li>
            {t("improve.class", {
              name: t(`improve.class.${deviceClass.success ? deviceClass.data : "unknown"}`),
            })}
          </li>
        </ul>
      </details>

      {reviewing && (
        <form
          className="well grid gap-[var(--s3u)] p-[var(--s3u)] sm:grid-cols-2"
          onSubmit={(event) => {
            event.preventDefault();
            if (decision && confirmedClass) {
              review.mutate({ decision, confirmedDeviceClass: confirmedClass });
            }
          }}
        >
          <div className="min-w-0 space-y-[var(--s1_5u)]">
            <Label htmlFor={`${id}-class`}>{t("improve.confirmClass")}</Label>
            <Select
              value={confirmedClass}
              onValueChange={(value) => setConfirmedClass(SelfImprovementClass.parse(value))}
            >
              <SelectTrigger id={`${id}-class`} className="w-full">
                <SelectValue placeholder={t("improve.choose")} />
              </SelectTrigger>
              <SelectContent>
                {SelfImprovementClass.options.map((option) => (
                  <SelectItem key={option} value={option}>
                    {t(`improve.class.${option}`)}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <div className="min-w-0 space-y-[var(--s1_5u)]">
            <Label htmlFor={`${id}-decision`}>{t("improve.decision")}</Label>
            <Select
              value={decision}
              onValueChange={(value) => setDecision(SelfImprovementDecision.parse(value))}
            >
              <SelectTrigger id={`${id}-decision`} className="w-full">
                <SelectValue placeholder={t("improve.choose")} />
              </SelectTrigger>
              <SelectContent>
                {SelfImprovementDecision.options.map((option) => (
                  <SelectItem key={option} value={option}>
                    {t(DECISION[option])}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <div className="space-y-[var(--s1_5u)] sm:col-span-2">
            <Label htmlFor={`${id}-reason`}>{t("improve.reason")}</Label>
            <Input
              id={`${id}-reason`}
              value={reason}
              onChange={(event) => setReason(event.target.value)}
            />
          </div>
          <div className="flex flex-wrap gap-[var(--s2u)] sm:col-span-2">
            <Button size="sm" type="submit" disabled={!decision || !confirmedClass || pending}>
              {t(review.isPending ? "improve.saving" : "improve.save")}
            </Button>
            <Button
              size="sm"
              type="button"
              variant="outline"
              disabled={pending}
              onClick={() => {
                review.reset();
                setReviewing(false);
              }}
            >
              {t("improve.cancel")}
            </Button>
          </div>
        </form>
      )}
      <Failure error={review.error ?? dismiss.error ?? copyDraft.error} />
      {!dismissed && !reviewing && (
        <div className="flex flex-wrap gap-[var(--s2u)]">
          <Button
            size="sm"
            variant="outline"
            disabled={pending}
            onClick={() => {
              dismiss.reset();
              copyDraft.reset();
              setReviewing(true);
            }}
          >
            {t("improve.review")}
          </Button>
          <Button size="sm" variant="ghost" disabled={pending} onClick={() => copyDraft.mutate()}>
            <Copy className="mr-1.5 size-3.5" />
            {t("improve.copy")}
          </Button>
          <Button size="sm" variant="ghost" disabled={pending} onClick={() => dismiss.mutate()}>
            {t("improve.dismiss")}
          </Button>
        </div>
      )}
    </li>
  );
}

export function SelfImprovementSection({
  projectId,
  readOnly = false,
  archived = false,
}: {
  projectId: string;
  readOnly?: boolean;
  archived?: boolean;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId ?? "");
  const { t, lang } = useI18n();
  const lessonInputId = useId();
  const [addingLesson, setAddingLesson] = useState(false);
  const [lessonDraft, setLessonDraft] = useState("");
  const [lessonNotice, setLessonNotice] = useState<string | null>(null);
  const currentScope = scopeToken(hostInstanceId, projectId);
  const activeScopeRef = useRef<string | null>(currentScope);
  const sectionMountRef = useCallback(
    (node: HTMLDivElement | null) => {
      if (!node) return;
      activeScopeRef.current = currentScope;
      return () => {
        if (activeScopeRef.current === currentScope) {
          activeScopeRef.current = null;
        }
      };
    },
    [currentScope],
  );
  const reload = (targetHostInstanceId = hostInstanceId, targetProjectId = projectId) =>
    queryClient.invalidateQueries({
      queryKey: stateKey(targetHostInstanceId, targetProjectId),
    });
  const state = useQuery({
    networkMode: "always",
    refetchOnReconnect: "always",
    queryKey: stateKey(hostInstanceId, projectId),
    queryFn: () => client.selfImprovement.get(projectId),
    retry: false,
  });
  const configure = useMutation({
    networkMode: "always",
    mutationFn: (selfImprovement: { enabled?: boolean; captureReviewLessons?: boolean }) =>
      client.updateSettings({ selfImprovement }),
    onSettled: () =>
      queryClient.invalidateQueries({ queryKey: ["self-improvement", hostInstanceId] }),
  });
  const refresh = useMutation({
    networkMode: "always",
    mutationFn: (vars: { targetHostInstanceId: string; targetProjectId: string }) =>
      client.selfImprovement.refresh(vars.targetProjectId),
    onSettled: (_data, _err, vars) => reload(vars.targetHostInstanceId, vars.targetProjectId),
  });
  const addLesson = useMutation({
    networkMode: "always",
    mutationFn: (vars: { targetHostInstanceId: string; targetProjectId: string; text: string }) =>
      client.selfImprovement.addLesson(vars.targetProjectId, {
        text: vars.text,
        sourceRef: "manual",
      }),
    onSuccess: async (result, vars) => {
      const targetScope = scopeToken(vars.targetHostInstanceId, vars.targetProjectId);
      const currentLiveHost = useConnectionStore.getState().hostInstanceId ?? "";
      if (activeScopeRef.current !== targetScope || currentLiveHost !== vars.targetHostInstanceId) {
        await reload(vars.targetHostInstanceId, vars.targetProjectId);
        return;
      }
      if (result.forgotten === true && result.relearned === false) {
        setLessonNotice(t("improve.lesson.forgottenSkip"));
        return;
      }
      setLessonDraft("");
      setAddingLesson(false);
      setLessonNotice(null);
      toast.success(t("improve.lesson.saved"));
      await reload(vars.targetHostInstanceId, vars.targetProjectId);
    },
  });
  const forget = useMutation({
    networkMode: "always",
    mutationFn: (vars: {
      targetHostInstanceId: string;
      targetProjectId: string;
      lessonId: string;
    }) => client.selfImprovement.forgetLesson(vars.targetProjectId, vars.lessonId),
    onSettled: (_data, _err, vars) => reload(vars.targetHostInstanceId, vars.targetProjectId),
  });
  const data = state.data;
  const enabled = data?.settings.enabled === true;
  const captureEnabled = data?.settings.captureReviewLessons === true;
  const lessonBlockReason: MessageKey | null = archived
    ? "improve.lesson.blocked.archived"
    : readOnly
      ? "improve.lesson.blocked.readOnly"
      : data && !enabled
        ? "improve.lesson.blocked.disabled"
        : data && !captureEnabled
          ? "improve.lesson.blocked.captureDisabled"
          : null;
  const refreshSkipped = refresh.data?.status === "skipped";
  const stateSkipped = data?.status === "skipped";
  const isSkipped = refreshSkipped || stateSkipped;
  const skippedReasonCode = refreshSkipped
    ? (refresh.data?.reasonCode ?? null)
    : stateSkipped
      ? (data?.reasonCode ?? null)
      : null;
  const skippedMessage = isSkipped
    ? isKnownSkipReason(skippedReasonCode ?? undefined)
      ? t(SKIP_REASONS[skippedReasonCode as SelfImprovementSkipReason])
      : (refreshSkipped
          ? (refresh.data?.notice ?? refresh.data?.message)
          : (data?.notice ?? data?.message)
        )?.trim() || t("improve.skipped.generic")
    : null;
  const trimmedLesson = lessonDraft.trim();
  const lessonCharCount = Array.from(trimmedLesson).length;
  const lessonTooLong = lessonCharCount > MAX_SELF_IMPROVEMENT_LESSON_CHARS;
  const canSaveLesson =
    lessonBlockReason === null && !addLesson.isPending && lessonCharCount > 0 && !lessonTooLong;

  return (
    <SettingsSection
      title={t("improve.title")}
      description={t("improve.description")}
      testId="self-improvement"
    >
      <div ref={sectionMountRef} className="contents">
        {state.isPending ? (
          <p role="status" className="p-[var(--s4u)] text-xs text-fg3">
            {t("improve.loading")}
          </p>
        ) : (
          !data && (
            <div className="space-y-[var(--s2u)] p-[var(--s4u)]">
              <Failure error={state.error} />
              <Button size="sm" variant="outline" onClick={() => void state.refetch()}>
                {t("request.retry")}
              </Button>
            </div>
          )
        )}
        {data && (
          <>
            <SettingRow label={t("improve.enable")} help={t("improve.enableHelp")}>
              <Switch
                aria-label={t("improve.enable")}
                checked={enabled}
                disabled={configure.isPending}
                onCheckedChange={(next) => configure.mutate({ enabled: next })}
              />
            </SettingRow>
            {enabled && (
              <SettingRow label={t("improve.capture")} help={t("improve.captureHelp")}>
                <Switch
                  aria-label={t("improve.capture")}
                  checked={data.settings.captureReviewLessons}
                  disabled={configure.isPending}
                  onCheckedChange={(next) => configure.mutate({ captureReviewLessons: next })}
                />
              </SettingRow>
            )}
            {(configure.error ?? refresh.error ?? forget.error) && (
              <div className="p-[var(--s4u)]">
                <Failure error={configure.error ?? refresh.error ?? forget.error} />
              </div>
            )}
            {isSkipped && skippedMessage && (
              <p
                role="status"
                data-testid="self-improvement-skipped"
                data-reason-code={skippedReasonCode ?? undefined}
                className="px-[var(--s4u)] py-[var(--s3u)] text-xs text-fg2"
              >
                {skippedMessage}
              </p>
            )}
            {enabled && (
              <>
                <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)] p-[var(--s4u)]">
                  <h3 className="text-xs font-semibold text-fg">
                    {t("improve.proposals", { count: data.proposals.length })}
                  </h3>
                  <Button
                    size="sm"
                    variant="outline"
                    data-testid="self-improvement-refresh"
                    disabled={refresh.isPending}
                    onClick={() =>
                      refresh.mutate({
                        targetHostInstanceId: hostInstanceId,
                        targetProjectId: projectId,
                      })
                    }
                  >
                    <RefreshCw className="mr-1.5 size-3.5" />
                    {t(refresh.isPending ? "improve.refreshing" : "improve.refresh")}
                  </Button>
                </div>
                {data.proposals.length === 0 ? (
                  <p className="p-[var(--s4u)] text-xs text-fg3">{t("improve.noProposals")}</p>
                ) : (
                  <ul className="divide-y divide-[var(--line-subtle)]">
                    {data.proposals.map((proposal) => (
                      <ProposalRow
                        key={proposal.id}
                        hostInstanceId={hostInstanceId}
                        projectId={projectId}
                        proposal={proposal}
                      />
                    ))}
                  </ul>
                )}
                <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)] p-[var(--s4u)]">
                  <h3 className="text-xs font-semibold text-fg">
                    {t("improve.lessons", { count: data.lessons.length })}
                  </h3>
                  <Button
                    size="sm"
                    variant="outline"
                    data-testid="self-improvement-lesson-add-toggle"
                    disabled={lessonBlockReason !== null || addLesson.isPending}
                    onClick={() => {
                      addLesson.reset();
                      setLessonNotice(null);
                      setAddingLesson((prev) => !prev);
                    }}
                  >
                    {t("improve.lesson.addOpen")}
                  </Button>
                </div>
                {lessonBlockReason !== null && (
                  <p
                    role="status"
                    data-testid="self-improvement-lesson-blocked"
                    className="px-[var(--s4u)] pb-[var(--s3u)] text-xs text-fg2"
                  >
                    {t(lessonBlockReason)}
                  </p>
                )}
                {addingLesson && (
                  <form
                    data-testid="self-improvement-lesson-form"
                    className="well mx-[var(--s4u)] mb-[var(--s3u)] space-y-[var(--s3u)] p-[var(--s3u)]"
                    onSubmit={(event) => {
                      event.preventDefault();
                      if (!canSaveLesson) return;
                      setLessonNotice(null);
                      addLesson.mutate({
                        targetHostInstanceId: hostInstanceId,
                        targetProjectId: projectId,
                        text: trimmedLesson,
                      });
                    }}
                  >
                    <div className="space-y-[var(--s1_5u)]">
                      <div className="flex items-center justify-between gap-[var(--s2u)]">
                        <Label htmlFor={lessonInputId}>{t("improve.lesson.inputLabel")}</Label>
                        <span
                          data-testid="self-improvement-lesson-count"
                          className={`t-2xs tabular-nums ${lessonTooLong ? "text-failed" : "text-fg3"}`}
                        >
                          {`${lessonCharCount}/${MAX_SELF_IMPROVEMENT_LESSON_CHARS}`}
                        </span>
                      </div>
                      <Textarea
                        id={lessonInputId}
                        data-testid="self-improvement-lesson-input"
                        placeholder={t("improve.lesson.placeholder")}
                        value={lessonDraft}
                        disabled={addLesson.isPending || lessonBlockReason !== null}
                        onChange={(event) => {
                          setLessonDraft(event.target.value);
                          if (lessonNotice) setLessonNotice(null);
                        }}
                      />
                    </div>
                    {lessonTooLong && (
                      <p
                        role="alert"
                        data-testid="self-improvement-lesson-limit-error"
                        className="text-xs text-failed"
                      >
                        {t("improve.lesson.tooLong")}
                      </p>
                    )}
                    <Failure error={addLesson.error} />
                    {lessonNotice && (
                      <p
                        role="status"
                        data-testid="self-improvement-lesson-forgotten"
                        className="text-xs text-fg2"
                      >
                        {lessonNotice}
                      </p>
                    )}
                    <div className="flex flex-wrap gap-[var(--s2u)]">
                      <Button
                        size="sm"
                        type="submit"
                        data-testid="self-improvement-lesson-save"
                        disabled={!canSaveLesson}
                      >
                        {t(addLesson.isPending ? "improve.lesson.saving" : "improve.lesson.submit")}
                      </Button>
                      <Button
                        size="sm"
                        type="button"
                        variant="outline"
                        disabled={addLesson.isPending}
                        onClick={() => {
                          addLesson.reset();
                          setLessonDraft("");
                          setLessonNotice(null);
                          setAddingLesson(false);
                        }}
                      >
                        {t("improve.lesson.cancel")}
                      </Button>
                    </div>
                  </form>
                )}
                {data.lessons.length === 0 ? (
                  <p className="p-[var(--s4u)] text-xs text-fg3">{t("improve.noLessons")}</p>
                ) : (
                  <ul className="divide-y divide-[var(--line-subtle)]">
                    {data.lessons.map((lesson) => (
                      <li
                        key={lesson.id}
                        className="flex flex-wrap items-start justify-between gap-[var(--s2u)] p-[var(--s4u)]"
                      >
                        <div className="min-w-0 flex-1">
                          <div className="flex flex-wrap items-center gap-[var(--s1_5u)]">
                            <p className="text-sm break-words text-fg">{lesson.text}</p>
                            {lesson.sourceRef === "manual" && (
                              <Chip>{t("improve.lesson.manualSource")}</Chip>
                            )}
                          </div>
                          <p className="t-2xs mt-[var(--s1u)] text-fg3">
                            {t(
                              lesson.occurrenceCountLowerBound
                                ? "improve.seenAtLeast"
                                : "improve.seen",
                              {
                                count: lesson.occurrenceCount,
                                time: new Date(lesson.lastSeenAt).toLocaleString(lang),
                              },
                            )}
                          </p>
                        </div>
                        <Button
                          size="sm"
                          variant="ghost"
                          disabled={forget.isPending || readOnly || archived}
                          aria-label={t("improve.forgetNamed", { text: lesson.text })}
                          onClick={() =>
                            forget.mutate({
                              targetHostInstanceId: hostInstanceId,
                              targetProjectId: projectId,
                              lessonId: lesson.id,
                            })
                          }
                        >
                          {t("improve.forget")}
                        </Button>
                      </li>
                    ))}
                  </ul>
                )}
              </>
            )}
            {!enabled && lessonBlockReason !== null && (
              <p
                role="status"
                data-testid="self-improvement-lesson-blocked"
                className="px-[var(--s4u)] pb-[var(--s3u)] text-xs text-fg2"
              >
                {t(lessonBlockReason)}
              </p>
            )}
          </>
        )}
      </div>
    </SettingsSection>
  );
}

import {
  SelfImprovementClass,
  SelfImprovementDecision,
  type SelfImprovementProposal,
  type SelfImprovementSkipReason,
} from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Copy, RefreshCw } from "lucide-react";
import { useId, useState } from "react";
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
} from "@/components/ui/design-system";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { useClient } from "@/lib/api";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { describeRequestError } from "@/lib/request-error";

const stateKey = (projectId: string) => ["self-improvement", projectId] as const;

const ERRORS = {
  self_improvement_disabled: "improve.err.disabled",
  self_approval_forbidden: "improve.err.ownProposal",
  author_unknown_review_blocked: "improve.err.unknownAuthor",
  unverified_system_author_blocked: "improve.err.unknownAuthor",
  model_observed_missing: "improve.err.noModel",
  device_class_confirmation_mismatch: "improve.err.classMismatch",
  class_a_or_unknown_must_route_to_defect: "improve.err.mustBeDefect",
  proposal_dismissed: "improve.err.dismissed",
  promotion_gated_by_m7_g7: "improve.err.promotion",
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
  projectId,
  proposal,
}: {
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
  const reload = () => queryClient.invalidateQueries({ queryKey: stateKey(projectId) });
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

export function SelfImprovementSection({ projectId }: { projectId: string }) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t, lang } = useI18n();
  const reload = () => queryClient.invalidateQueries({ queryKey: stateKey(projectId) });
  const state = useQuery({
    networkMode: "always",
    refetchOnReconnect: "always",
    queryKey: stateKey(projectId),
    queryFn: () => client.selfImprovement.get(projectId),
    retry: false,
  });
  const configure = useMutation({
    networkMode: "always",
    mutationFn: (selfImprovement: { enabled?: boolean; captureReviewLessons?: boolean }) =>
      client.updateSettings({ selfImprovement }),
    onSettled: () => queryClient.invalidateQueries({ queryKey: ["self-improvement"] }),
  });
  const refresh = useMutation({
    networkMode: "always",
    mutationFn: () => client.selfImprovement.refresh(projectId),
    onSettled: reload,
  });
  const forget = useMutation({
    networkMode: "always",
    mutationFn: (lessonId: string) => client.selfImprovement.forgetLesson(projectId, lessonId),
    onSettled: reload,
  });
  const data = state.data;
  const enabled = data?.settings.enabled === true;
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
      : (refreshSkipped ? refresh.data?.message : data?.message)?.trim() ||
        t("improve.skipped.generic")
    : null;

  return (
    <SettingsSection
      title={t("improve.title")}
      description={t("improve.description")}
      testId="self-improvement"
    >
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
                  onClick={() => refresh.mutate()}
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
                    <ProposalRow key={proposal.id} projectId={projectId} proposal={proposal} />
                  ))}
                </ul>
              )}
              <h3 className="p-[var(--s4u)] text-xs font-semibold text-fg">
                {t("improve.lessons", { count: data.lessons.length })}
              </h3>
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
                        <p className="text-sm break-words text-fg">{lesson.text}</p>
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
                        disabled={forget.isPending}
                        aria-label={t("improve.forgetNamed", { text: lesson.text })}
                        onClick={() => forget.mutate(lesson.id)}
                      >
                        {t("improve.forget")}
                      </Button>
                    </li>
                  ))}
                </ul>
              )}
            </>
          )}
        </>
      )}
    </SettingsSection>
  );
}

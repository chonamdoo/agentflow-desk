import type { CompletionCheckFailure, CompletionCheckItem } from "@codeden/contracts";
import { Badge, type DsStatusTone } from "@/components/ui/badge";
import { Card } from "@/components/ui/card";
import { money, tokens, totalTokens } from "@/components/usage/format";
import { useLiveSessionUsage } from "@/components/usage/session-cost";
import { type MessageKey, useI18n } from "@/lib/i18n";

const IN_PROGRESS: Record<string, MessageKey> = {
  check_pending: "completionChecks.card.pending",
  check_running: "completionChecks.card.running",
  retry_queued: "completionChecks.card.retryQueued",
  retry_running: "completionChecks.card.retryRunning",
};

const REASONS: Record<string, MessageKey | null> = {
  limit_reached: "completionChecks.reason.limitReached",
  no_progress: "completionChecks.reason.noProgress",
  retry_unavailable: "completionChecks.reason.retryUnavailable",
  stopped: null,
  interrupted: "completionChecks.reason.interrupted",
  approval_required: "completionChecks.reason.approvalRequired",
  remote_host: "completionChecks.reason.remoteHost",
  check_error: "completionChecks.reason.checkError",
};

const STOPPED_BY: Record<string, MessageKey> = {
  user_message: "completionChecks.stopped.userMessage",
  cancel: "completionChecks.stopped.cancel",
  estop: "completionChecks.stopped.estop",
  project_paused: "completionChecks.stopped.projectPaused",
  provider_disabled: "completionChecks.stopped.providerDisabled",
  usage_limit: "completionChecks.stopped.usageLimit",
  policy_denied: "completionChecks.stopped.policyDenied",
  approval_changed: "completionChecks.stopped.approvalChanged",
  feature_disabled: "completionChecks.stopped.featureDisabled",
};

const RETRY_DETAILS: Record<string, MessageKey> = {
  unattended_write_unavailable: "completionChecks.reason.permission",
  auto_retry_off: "completionChecks.reason.autoRetryOff",
};

interface CheckView {
  title: MessageKey;
  chip: MessageKey;
  tone: DsStatusTone;
  note?: MessageKey;
  count?: number;
  failures?: MessageKey;
}

const NOT_RUN: CheckView = {
  title: "completionChecks.card.notRun",
  chip: "completionChecks.chip.notRun",
  tone: "idle",
};

function lookup<T>(table: Record<string, T>, key: string | null): T | undefined {
  return key !== null && Object.hasOwn(table, key) ? table[key] : undefined;
}

function reasonNote(item: CompletionCheckItem): MessageKey | undefined {
  if (item.reason === "stopped") return lookup(STOPPED_BY, item.stoppedBy);
  if (item.reason === "retry_unavailable") {
    const detail = lookup(RETRY_DETAILS, item.stopDetail);
    if (detail) return detail;
  }
  return lookup(REASONS, item.reason) ?? undefined;
}

function viewOf(item: CompletionCheckItem): CheckView {
  if (item.reason !== null && !Object.hasOwn(REASONS, item.reason)) return NOT_RUN;
  if (item.stoppedBy !== null && !Object.hasOwn(STOPPED_BY, item.stoppedBy)) return NOT_RUN;
  const progress = lookup(IN_PROGRESS, item.state);
  if (progress && item.status === null) {
    return {
      title: progress,
      chip: "completionChecks.chip.running",
      tone: "running",
      failures: "completionChecks.failures.previous",
      ...(item.stopDetail === "check_group_unverified"
        ? { note: "completionChecks.note.groupUnverified" as const }
        : {}),
    };
  }
  if (item.state !== "reported") return NOT_RUN;
  const note = reasonNote(item);
  if (item.status === "passed") {
    return {
      title: "completionChecks.card.passed",
      chip: "completionChecks.chip.passed",
      tone: "done",
      ...(item.returnedCount > 0
        ? { note: "completionChecks.note.afterFixes" as const, count: item.returnedCount }
        : {}),
    };
  }
  if (item.status === "failed") {
    return {
      title: "completionChecks.card.failed",
      chip: "completionChecks.chip.failed",
      tone: item.reason === "retry_unavailable" ? "idle" : "failed",
      failures: "completionChecks.failures.last",
      count: item.maxReturns,
      ...(note ? { note } : {}),
    };
  }
  return item.status === "not_run" ? { ...NOT_RUN, ...(note ? { note } : {}) } : NOT_RUN;
}

function FailureRow({ failure }: { failure: CompletionCheckFailure }) {
  const { t } = useI18n();
  const result = failure.timedOut
    ? t("completionChecks.failures.timedOut")
    : failure.exitCode === null
      ? t("completionChecks.failures.exitUnknown")
      : t("completionChecks.failures.exit", { n: failure.exitCode });
  return (
    <li className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5">
      <code className="min-w-0 break-all whitespace-pre-wrap font-mono text-fg">
        {failure.command}
      </code>
      <span className="shrink-0 text-muted-foreground">{result}</span>
    </li>
  );
}

function UsageRow({ sessionId, updatedAt }: { sessionId: string; updatedAt: string }) {
  const { t } = useI18n();
  const { data } = useLiveSessionUsage(sessionId, updatedAt);
  const usage = data?.completionChecks;
  if (!usage) return null;
  const totals = usage.usageStatus === "unknown" ? null : usage.totals;
  const unpriced =
    totals?.costStatus === "unknown" ||
    (totals !== null && totals.turns > 0 && totals.unpricedTurns === totals.turns);
  return (
    <div
      className="flex flex-wrap items-baseline justify-between gap-x-3"
      data-testid="check-usage"
    >
      <dt className="text-muted-foreground">{t("completionChecks.usage.label")}</dt>
      <dd className="text-right tabular-nums text-fg">
        {totals ? (
          <>
            {t("completionChecks.usage.tokens", { n: tokens(totalTokens(totals)) })}
            {" · "}
            {unpriced
              ? t("completionChecks.usage.costUnknown")
              : money(totals.costUsd, totals.estimatedCostUsd > 0)}
          </>
        ) : (
          t("completionChecks.usage.unknown")
        )}
        {usage.usageStatus === "partial" && (
          <span className="block text-muted-foreground">
            {t("completionChecks.usage.partial", { n: usage.unknownTurns })}
          </span>
        )}
        {!totals && (
          <span className="block text-muted-foreground">
            {t("completionChecks.usage.unknownNote")}
          </span>
        )}
      </dd>
    </div>
  );
}

export function CompletionCheckCard({
  item,
  sessionId,
  latest,
}: {
  item: CompletionCheckItem;
  sessionId: string;
  latest: boolean;
}) {
  const { t } = useI18n();
  const view = viewOf(item);
  const rows = item.failures.map((failure) => ({
    key: `${failure.index}:${failure.command}`,
    failure,
  }));
  return (
    <Card className="space-y-2 px-3.5 py-3 text-2xs" data-testid="completion-check-card">
      <div className="flex items-start gap-2">
        <span className="min-w-0 flex-1 text-xs font-medium text-fg">{t(view.title)}</span>
        <Badge tone={view.tone}>{t(view.chip)}</Badge>
      </div>
      {view.note && <p className="text-muted-foreground">{t(view.note, { n: view.count ?? 0 })}</p>}
      {view.failures && rows.length > 0 && (
        <div className="space-y-1">
          <p className="text-muted-foreground">{t(view.failures)}</p>
          <ul className="space-y-1">
            {rows.map(({ key, failure }) => (
              <FailureRow key={key} failure={failure} />
            ))}
          </ul>
        </div>
      )}
      <dl className="space-y-1 border-t border-border pt-2">
        <div className="flex flex-wrap items-baseline justify-between gap-x-3">
          <dt className="text-muted-foreground">{t("completionChecks.card.returns")}</dt>
          <dd className="tabular-nums text-fg">
            {t("completionChecks.card.returnsValue", {
              n: item.returnedCount,
              max: item.maxReturns,
            })}
          </dd>
        </div>
        {latest && <UsageRow sessionId={sessionId} updatedAt={item.updatedAt} />}
      </dl>
    </Card>
  );
}

export function CheckReturnLine({ attempt }: { attempt: number | null }) {
  const { t } = useI18n();
  return (
    <div
      className="flex items-center gap-3 py-1 text-3xs text-muted-foreground"
      data-testid="check-return-line"
    >
      <div className="h-px flex-1 bg-border/70" />
      <span className="text-center">
        {attempt === null
          ? t("completionChecks.returned")
          : t("completionChecks.returnedNth", { n: attempt })}
      </span>
      <div className="h-px flex-1 bg-border/70" />
    </div>
  );
}

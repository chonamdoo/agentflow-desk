import type {
  Automation,
  AutomationEventName,
  AutomationRun,
  AutomationRunStatus,
  AutomationTrigger,
  OverlapPolicy,
  UiLanguage,
} from "@codeden/contracts";
import type { DsStatusTone } from "@/components/ui/badge";
import { describeCron } from "@/lib/cron";
import type { MessageKey } from "@/lib/i18n";
import { useLocaleStore } from "@/stores/locale";

/** Plain names of the events an automation can react to (§10), read after "When". */
export const EVENT_LABEL: Record<AutomationEventName, string> = {
  "session.finished": "A session finishes its work",
  "session.failed": "A session fails",
  "session.needs_input": "A session is waiting on you",
  "session.pr_feedback": "A session's pull request needs a fix",
  "pr.opened": "A pull request is opened",
  "pr.merged": "A pull request is merged",
  "pr.checks_failed": "A pull request's checks fail",
  "pr.review_requested": "A review is requested on a pull request",
  "issue.opened": "An issue is opened",
  "issue.labeled": "An issue is labelled",
  "issue.commented": "Someone comments on an issue",
};

/** A `{{placeholder}}` the prompt can use, with what it becomes. */
export interface Placeholder {
  token: string;
  label: string;
}

const ALWAYS: Placeholder[] = [
  { token: "{{project.name}}", label: "Project name" },
  { token: "{{date}}", label: "Today's date" },
  { token: "{{time}}", label: "Time of the run" },
];
const ISSUE: Placeholder[] = [
  { token: "{{issue.number}}", label: "Issue number" },
  { token: "{{issue.title}}", label: "Issue title" },
  { token: "{{issue.url}}", label: "Issue link" },
  { token: "{{issue.author}}", label: "Issue author" },
  { token: "{{issue.labels}}", label: "Issue labels" },
  { token: "{{issue.body}}", label: "Issue text" },
];
const COMMENT: Placeholder[] = [
  { token: "{{comment.author}}", label: "Comment author" },
  { token: "{{comment.body}}", label: "Comment text" },
  { token: "{{comment.url}}", label: "Comment link" },
];
const PR: Placeholder[] = [
  { token: "{{pr.number}}", label: "PR number" },
  { token: "{{pr.title}}", label: "PR title" },
  { token: "{{pr.url}}", label: "PR link" },
  { token: "{{pr.branch}}", label: "PR branch" },
  { token: "{{pr.base}}", label: "PR base branch" },
  { token: "{{pr.failedChecks}}", label: "Failed checks" },
  { token: "{{pr.reviewers}}", label: "Requested reviewers" },
];
const SESSION: Placeholder[] = [
  { token: "{{session.id}}", label: "Session id" },
  { token: "{{session.purpose}}", label: "Session purpose" },
  { token: "{{session.workKey}}", label: "Session work key" },
  { token: "{{session.summary}}", label: "Session summary" },
  { token: "{{session.outcome}}", label: "Session outcome" },
];

const PR_FEEDBACK: Placeholder[] = [
  { token: "{{category}}", label: "What needs a fix" },
  { token: "{{url}}", label: "PR link" },
  { token: "{{prNumber}}", label: "PR number" },
  { token: "{{headSha}}", label: "Checked commit" },
  { token: "{{sessionId}}", label: "Session id" },
];

const PR_FEEDBACK_KO: Placeholder[] = [
  { token: "{{category}}", label: "수정이 필요한 항목" },
  { token: "{{url}}", label: "PR 링크" },
  { token: "{{prNumber}}", label: "PR 번호" },
  { token: "{{headSha}}", label: "검사한 커밋" },
  { token: "{{sessionId}}", label: "세션 ID" },
];

export function describeEventOption(
  event: AutomationEventName,
  lang: UiLanguage = useLocaleStore.getState().language,
): string {
  if (lang === "ko" && event === "session.pr_feedback") {
    return "세션의 PR에 수정이 필요할 때";
  }
  const label = EVENT_LABEL[event];
  return `When ${label.charAt(0).toLowerCase()}${label.slice(1)}`;
}

/** Placeholders a trigger fills: always the project and date, plus the event's fields. */
export function placeholdersFor(
  t: AutomationTrigger,
  lang: UiLanguage = useLocaleStore.getState().language,
): { group: string; items: Placeholder[] }[] {
  const groups = [{ group: "Always", items: ALWAYS }];
  if (t.type !== "event") return groups;
  if (t.event.startsWith("issue.")) groups.push({ group: "Issue", items: ISSUE });
  if (t.event === "issue.commented") groups.push({ group: "Comment", items: COMMENT });
  if (t.event.startsWith("pr.")) groups.push({ group: "Pull request", items: PR });
  if (t.event === "session.pr_feedback")
    groups.push(
      lang === "ko"
        ? { group: "PR 피드백", items: PR_FEEDBACK_KO }
        : { group: "Pull request feedback", items: PR_FEEDBACK },
    );
  else if (t.event.startsWith("session.")) groups.push({ group: "Session", items: SESSION });
  return groups;
}

/** "Every Monday at 03:00", "When a pull request is opened", "Only when you run it". */
export function describeTrigger(
  t: AutomationTrigger,
  lang: UiLanguage = useLocaleStore.getState().language,
): string {
  if (t.type === "manual") return "Only when you run it";
  if (t.type === "event") {
    if (lang === "ko" && t.event === "session.pr_feedback") {
      return "세션의 PR에 수정이 필요할 때";
    }
    return `When ${EVENT_LABEL[t.event].toLowerCase()}`;
  }
  return describeCron(t.expression);
}

export const ACTION_LABEL: Record<Automation["action"]["type"], string> = {
  start_session: "Start an agent session",
  message_pm: "Message the PM",
  triage: "Triage the issue",
};

export const OVERLAP_LABEL: Record<OverlapPolicy, string> = {
  "skip-if-running": "Skip if running",
  queue: "Queue behind",
  "run-anyway": "Run anyway",
};

export const OVERLAP_HELP: Record<OverlapPolicy, string> = {
  "skip-if-running": "A trigger while matching work runs is recorded as skipped and the PM told.",
  queue: "The new run waits and starts when the running work finishes.",
  "run-anyway": "Starts alongside the running work.",
};

export const SOURCE_LABEL: Record<Automation["source"], string> = {
  builtin: "Built in",
  global_file: "From file",
  project_file: "From file",
  database: "AgentFlow",
};

export const TRIGGER_TYPE_LABEL: Record<AutomationTrigger["type"], string> = {
  cron: "Schedule",
  event: "Event",
  manual: "Manual",
};

export const RUN_STATUS: Record<AutomationRunStatus, { label: MessageKey; tone: DsStatusTone }> = {
  queued: { label: "status.run.queued", tone: "idle" },
  running: { label: "status.run.running", tone: "running" },
  completed: { label: "status.run.completed", tone: "done" },
  failed: { label: "status.run.failed", tone: "failed" },
  skipped: { label: "status.run.skipped", tone: "refusal" },
  cancelled: { label: "status.run.cancelled", tone: "idle" },
};

export const SKIP_REASON: Record<NonNullable<AutomationRun["skipReason"]>, MessageKey> = {
  overlap: "status.skip.overlap",
  concurrency: "status.skip.concurrency",
  quiet_hours: "status.skip.quiet_hours",
  daily_cap: "status.skip.daily_cap",
  disabled: "status.skip.disabled",
  skipped_by_pm: "status.skip.skipped_by_pm",
  conflict_skip: "status.skip.conflict_skip",
  factory_intake: "status.skip.factory_intake",
};

export const TRIGGERED_BY: Record<AutomationRun["triggeredBy"], string> = {
  cron: "Schedule",
  event: "Event",
  manual: "Manual",
  catch_up: "Catch-up",
};

/** Session-run actions with provider settings (the others run in the PM's chat). */
export function isSessionAction(
  a: Automation["action"],
): a is Extract<Automation["action"], { type: "start_session" }> {
  return a.type === "start_session";
}

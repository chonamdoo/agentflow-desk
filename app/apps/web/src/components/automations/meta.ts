import type {
  Automation,
  AutomationEventName,
  AutomationRun,
  AutomationRunStatus,
  AutomationTrigger,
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

const EVENT_WHEN_KO: Record<AutomationEventName, string> = {
  "session.finished": "세션이 작업을 마쳤을 때",
  "session.failed": "세션이 실패했을 때",
  "session.needs_input": "세션이 내 답을 기다릴 때",
  "session.pr_feedback": "세션의 PR에 수정이 필요할 때",
  "pr.opened": "PR이 열렸을 때",
  "pr.merged": "PR이 병합됐을 때",
  "pr.checks_failed": "PR 검사가 실패했을 때",
  "pr.review_requested": "PR 리뷰를 요청받았을 때",
  "issue.opened": "이슈가 열렸을 때",
  "issue.labeled": "이슈에 라벨이 붙었을 때",
  "issue.commented": "이슈에 댓글이 달렸을 때",
};

/** A `{{placeholder}}` the prompt can use, with what it becomes. */
export interface Placeholder {
  token: string;
  label: string;
}

type PlaceholderText = Placeholder & { ko: string };

const ALWAYS: PlaceholderText[] = [
  { token: "{{project.name}}", label: "Project name", ko: "프로젝트 이름" },
  { token: "{{date}}", label: "Today's date", ko: "오늘 날짜" },
  { token: "{{time}}", label: "Time of the run", ko: "실행 시각" },
];
const ISSUE: PlaceholderText[] = [
  { token: "{{issue.number}}", label: "Issue number", ko: "이슈 번호" },
  { token: "{{issue.title}}", label: "Issue title", ko: "이슈 제목" },
  { token: "{{issue.url}}", label: "Issue link", ko: "이슈 링크" },
  { token: "{{issue.author}}", label: "Issue author", ko: "이슈 작성자" },
  { token: "{{issue.labels}}", label: "Issue labels", ko: "이슈 라벨" },
  { token: "{{issue.body}}", label: "Issue text", ko: "이슈 본문" },
];
const COMMENT: PlaceholderText[] = [
  { token: "{{comment.author}}", label: "Comment author", ko: "댓글 작성자" },
  { token: "{{comment.body}}", label: "Comment text", ko: "댓글 본문" },
  { token: "{{comment.url}}", label: "Comment link", ko: "댓글 링크" },
];
const PR: PlaceholderText[] = [
  { token: "{{pr.number}}", label: "PR number", ko: "PR 번호" },
  { token: "{{pr.title}}", label: "PR title", ko: "PR 제목" },
  { token: "{{pr.url}}", label: "PR link", ko: "PR 링크" },
  { token: "{{pr.branch}}", label: "PR branch", ko: "PR 브랜치" },
  { token: "{{pr.base}}", label: "PR base branch", ko: "PR 대상 브랜치" },
  { token: "{{pr.failedChecks}}", label: "Failed checks", ko: "실패한 검사" },
  { token: "{{pr.reviewers}}", label: "Requested reviewers", ko: "요청받은 리뷰어" },
];
const SESSION: PlaceholderText[] = [
  { token: "{{session.id}}", label: "Session id", ko: "세션 ID" },
  { token: "{{session.purpose}}", label: "Session purpose", ko: "세션 목적" },
  { token: "{{session.workKey}}", label: "Session work key", ko: "세션 작업 키" },
  { token: "{{session.summary}}", label: "Session summary", ko: "세션 요약" },
  { token: "{{session.outcome}}", label: "Session outcome", ko: "세션 결과" },
];

const PR_FEEDBACK: PlaceholderText[] = [
  { token: "{{category}}", label: "What needs a fix", ko: "수정이 필요한 항목" },
  { token: "{{url}}", label: "PR link", ko: "PR 링크" },
  { token: "{{prNumber}}", label: "PR number", ko: "PR 번호" },
  { token: "{{headSha}}", label: "Checked commit", ko: "검사한 커밋" },
  { token: "{{sessionId}}", label: "Session id", ko: "세션 ID" },
];

export function describeEventOption(
  event: AutomationEventName,
  lang: UiLanguage = useLocaleStore.getState().language,
): string {
  if (lang === "ko") return EVENT_WHEN_KO[event];
  const label = EVENT_LABEL[event];
  return `When ${label.charAt(0).toLowerCase()}${label.slice(1)}`;
}

/** Placeholders a trigger fills: always the project and date, plus the event's fields. */
export function placeholdersFor(
  t: AutomationTrigger,
  lang: UiLanguage = useLocaleStore.getState().language,
): { group: string; items: Placeholder[] }[] {
  const ko = lang === "ko";
  const group = (en: string, korean: string, items: PlaceholderText[]) => ({
    group: ko ? korean : en,
    items: items.map((p) => ({ token: p.token, label: ko ? p.ko : p.label })),
  });
  const groups = [group("Always", "항상", ALWAYS)];
  if (t.type !== "event") return groups;
  if (t.event.startsWith("issue.")) groups.push(group("Issue", "이슈", ISSUE));
  if (t.event === "issue.commented") groups.push(group("Comment", "댓글", COMMENT));
  if (t.event.startsWith("pr.")) groups.push(group("Pull request", "PR", PR));
  if (t.event === "session.pr_feedback") {
    groups.push(group("Pull request feedback", "PR 피드백", PR_FEEDBACK));
  } else if (t.event.startsWith("session.")) groups.push(group("Session", "세션", SESSION));
  return groups;
}

/** "Every Monday at 03:00", "When a pull request is opened", "Only when you run it". */
export function describeTrigger(
  t: AutomationTrigger,
  lang: UiLanguage = useLocaleStore.getState().language,
): string {
  if (t.type === "manual") return lang === "ko" ? "직접 실행할 때만" : "Only when you run it";
  if (t.type === "event") {
    if (lang === "ko") return EVENT_WHEN_KO[t.event];
    return `When ${EVENT_LABEL[t.event].toLowerCase()}`;
  }
  return describeCron(t.expression, lang);
}

export const SOURCE_LABEL: Record<Automation["source"], string> = {
  builtin: "Built in",
  global_file: "From file",
  project_file: "From file",
  database: "Nara",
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

export function formatStarterSetToast(
  automations: ReadonlyArray<{ readonly id: string; readonly enabled: boolean }>,
  existingIds: ReadonlySet<string>,
  existingKnown: boolean,
  isKo: boolean,
): string {
  if (!existingKnown) {
    return isKo ? "기본 묶음을 적용했어요" : "Starter set applied";
  }
  if (automations.length === 0) {
    return isKo
      ? "이 프로젝트에 적용할 기본 묶음 항목이 없어요"
      : "No starter automations apply to this project";
  }
  const addedOffCount = automations.filter(
    (item) => !existingIds.has(item.id) && !item.enabled,
  ).length;
  const keptOnCount = automations.filter((item) => item.enabled).length;
  if (addedOffCount > 0 && keptOnCount > 0) {
    return isKo
      ? `기본 묶음 ${addedOffCount}개를 꺼진 상태로 추가했어요 (이미 켜 둔 ${keptOnCount}개는 유지)`
      : `Added ${addedOffCount} starter automations turned off (${keptOnCount} already on kept on)`;
  }
  if (addedOffCount > 0) {
    return isKo
      ? `기본 묶음 ${addedOffCount}개를 꺼진 상태로 추가했어요`
      : `Starter set added off: ${addedOffCount} automations`;
  }
  if (keptOnCount > 0) {
    return isKo
      ? `기본 묶음이 이미 모두 들어 있어요 (켜 둔 ${keptOnCount}개 유지)`
      : `Starter set already added (${keptOnCount} on kept on)`;
  }
  return isKo
    ? `기본 묶음 ${automations.length}개가 이미 꺼진 상태로 들어 있어요`
    : `Starter set already added (${automations.length} off)`;
}

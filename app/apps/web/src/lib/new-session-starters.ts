import {
  type GithubIssuesResponse,
  type InboxItem,
  inboxWaitsOnYou,
  type Project,
  type Session,
  type UiLanguage,
} from "@codeden/contracts";
import type { Draft } from "@/stores/composer";

export const STARTER_ISSUE_SYNC_MAX_AGE_MS = 15 * 60 * 1000;
export const STARTER_ISSUE_FUTURE_SKEW_MS = 5 * 60 * 1000;
export const MAX_ISSUE_STARTERS = 3;
export const MAX_ISSUE_TITLE_CHARS = 96;

export type StarterExampleId = "run_project" | "plan_change";

export interface StarterExample {
  readonly id: StarterExampleId;
  readonly title: string;
  readonly summary: string;
  readonly prompt: string;
}

export type IssueStarterReason = "needs_confirmation" | "confirmed_failure" | "open_linked";

export interface LinkedSessionSummary {
  readonly sessionId: string;
  readonly label: string;
  readonly status: Session["status"];
  readonly updatedAt: string;
}

export interface LinkedIssueStarter {
  readonly key: string;
  readonly repoFullName: string;
  readonly number: number;
  readonly title: string;
  readonly reason: IssueStarterReason;
  readonly lastCheckedAt: string;
  readonly latestSessionUpdatedAt: string;
  readonly sessions: readonly LinkedSessionSummary[];
}

export type IssueStartersStatus =
  | "ready"
  | "none"
  | "offline"
  | "disconnected"
  | "unverified"
  | "error"
  | "not_applicable";

export interface LinkedIssueSelectionInput {
  readonly project: Project;
  readonly sessions: readonly Session[];
  readonly inbox: readonly InboxItem[];
  readonly githubResponse: GithubIssuesResponse | undefined;
  readonly githubError: boolean;
  readonly offline: boolean;
  readonly nowMs: number;
  readonly maxSyncAgeMs?: number;
}

export interface LinkedIssueSelectionResult {
  readonly status: IssueStartersStatus;
  readonly items: readonly LinkedIssueStarter[];
  readonly hasExplicitLinkedSessions: boolean;
}

export interface SeededIssueRef {
  readonly projectId: string;
  readonly number: number;
  readonly repoFullName: string;
}

export interface StarterCopy {
  readonly heading: string;
  readonly subheading: string;
  readonly continueSectionTitle: string;
  readonly examplesSectionTitle: string;
  readonly guideCardTitle: string;
  readonly guideCardSummary: string;
  readonly guideTitle: string;
  readonly guideSteps: readonly string[];
  readonly guideAtHint: string;
  readonly guideSlashHint: string;
  readonly guideSlashUnavailable: string;
  readonly guideClose: string;
  readonly examples: readonly StarterExample[];
  readonly issueCardActionLabel: string;
  readonly issueReasonLabels: Record<IssueStarterReason, string>;
  readonly issueDetailTitle: string;
  readonly issueDetailReadonlyHint: string;
  readonly issueDetailLinkedSessions: string;
  readonly issueDetailOpenSession: string;
  readonly issueDetailDraftQuestion: string;
  readonly issueDetailChecking: string;
  readonly issueDetailClosedError: string;
  readonly issueDetailVerifyFailed: string;
  readonly issueDraftPrompt: (issueNumber: number) => string;
  readonly issueSendBlockedClosed: (issueNumber: number) => string;
  readonly issueSendBlockedUnverified: (issueNumber: number) => string;
  readonly statusOffline: string;
  readonly statusDisconnected: string;
  readonly statusUnverified: string;
  readonly statusError: string;
  readonly hideStarters: string;
  readonly showStarters: string;
  readonly showMoreCards: (remaining: number) => string;
  readonly showLessCards: string;
  readonly collapsedHint: string;
  readonly undoReplace: string;
  readonly undoAppliedNotice: string;
  readonly overwriteTitle: string;
  readonly overwriteDescriptionText: string;
  readonly overwriteDescriptionAttachments: string;
  readonly overwriteKeep: string;
  readonly overwriteAppend: string;
  readonly overwriteReplace: string;
  readonly blockedNotice: string;
  readonly lastCheckedPrefix: string;
  readonly actionKindDraft: string;
  readonly actionKindGuide: string;
  readonly actionKindReadonly: string;
  readonly dismissAlert: string;
  readonly sessionFallbackTitle: string;
}

const KO_COPY: StarterCopy = {
  heading: "무엇을 도와드릴까요?",
  subheading: "카드를 고르면 초안이 채워져요. 내용을 바꾸고 직접 보내세요.",
  continueSectionTitle: "이어서 확인하기",
  examplesSectionTitle: "사용법과 예시",
  guideCardTitle: "사용법 보기",
  guideCardSummary: "입력, 예시 선택, 수정, 보내기 순서를 바로 확인해요.",
  guideTitle: "새 작업 사용법",
  guideSteps: [
    "1. 입력: 할 일을 입력창에 직접 쓰거나 아래 예시 카드를 고르세요.",
    "2. 예시 선택: 카드를 눌러도 바로 전송되지 않고 초안만 채워져요.",
    "3. 수정: 채워진 초안을 원하는 대로 고치고 필요하면 파일을 첨부하세요.",
    "4. 보내기: 준비가 끝나면 보내기 버튼이나 Enter로 작업을 시작해요.",
  ],
  guideAtHint: "@를 입력하면 이 프로젝트 파일을 바로 참조할 수 있어요.",
  guideSlashHint: "/를 입력하면 현재 프로바이더의 명령어와 스킬을 고를 수 있어요.",
  guideSlashUnavailable: "프로바이더를 선택하면 / 명령어와 스킬 안내를 함께 쓸 수 있어요.",
  guideClose: "사용법 닫기",
  examples: [
    {
      id: "run_project",
      title: "이 프로젝트는 어떻게 실행해요?",
      summary: "실행 방법과 준비 사항을 먼저 정리하도록 초안을 채워요.",
      prompt:
        "프로젝트 실행 방법과 필요한 준비를 찾아서 순서대로 알려줘. 아직 실행하거나 파일을 바꾸지는 마.",
    },
    {
      id: "plan_change",
      title: "첫 변경을 계획하고 싶어요",
      summary: "수정할 위치와 확인할 테스트부터 제안받도록 초안을 채워요.",
      prompt: "수정할 위치와 확인할 테스트를 먼저 제안해 줘. 작업을 시작하기 전에 내 확인을 받아.",
    },
  ],
  issueCardActionLabel: "이슈 보기",
  issueReasonLabels: {
    needs_confirmation: "확인 필요 · 지난 작업과 연결됨",
    confirmed_failure: "작업 실패 확인 · 지난 작업과 연결됨",
    open_linked: "지난 작업과 연결됨",
  },
  issueDetailTitle: "연결된 이슈 상세",
  issueDetailReadonlyHint:
    "이슈 본문, 댓글, 이전 대화 원문은 자동으로 불러오지 않아요. 이전 대화로 이동하거나 검증된 번호로 질문 초안만 채울 수 있어요.",
  issueDetailLinkedSessions: "연결된 이전 대화",
  issueDetailOpenSession: "이전 대화로 이동",
  issueDetailDraftQuestion: "이슈 질문 작성",
  issueDetailChecking: "이슈 상태를 확인하고 있어요...",
  issueDetailClosedError:
    "이 이슈는 이미 닫혔거나 더 이상 열려 있지 않아요. 다른 항목을 선택해 주세요.",
  issueDetailVerifyFailed:
    "지금은 이슈 상태를 확인할 수 없어요. 연결을 확인한 뒤 다시 시도해 주세요.",
  issueDraftPrompt: (issueNumber) =>
    `이 프로젝트의 #${issueNumber}를 확인하고 재현 방법과 아직 모르는 점을 정리해 줘. 변경은 하지 마.`,
  issueSendBlockedClosed: (issueNumber) =>
    `연결된 #${issueNumber} 이슈가 닫혔거나 상태가 바뀌어 전송을 멈췄어요. 초안을 확인하고 직접 수정해 보내거나 다른 예시를 고르세요.`,
  issueSendBlockedUnverified: (issueNumber) =>
    `연결된 #${issueNumber} 이슈의 최신 상태를 확인하지 못해 전송을 멈췄어요. 초안을 확인한 뒤 다시 시도해 주세요.`,
  statusOffline: "오프라인 상태예요. 이전 이슈 확인은 건너뛰고 사용법과 예시만 보여줘요.",
  statusDisconnected:
    "GitHub 연결이 꺼져 있어 이전 이슈를 확인할 수 없어요. 사용법과 예시는 그대로 쓸 수 있어요.",
  statusUnverified:
    "서버에서 검증된 최신 이슈 동기화 정보가 없어 이전 이슈를 표시하지 않아요. 사용법과 예시는 그대로 쓸 수 있어요.",
  statusError: "이슈 상태를 불러오지 못했어요. 사용법과 예시는 그대로 쓸 수 있어요.",
  hideStarters: "제안 숨기기",
  showStarters: "사용법·예시 보기",
  showMoreCards: (remaining) => `예시 ${remaining}개 더 보기`,
  showLessCards: "간단히 보기",
  collapsedHint: "초안을 작성하거나 전송을 준비하는 동안 제안을 접어 두었어요.",
  undoReplace: "이전 초안 되돌리기",
  undoAppliedNotice: "예시 초안을 적용했어요. 기존 첨부는 그대로 유지됩니다.",
  overwriteTitle: "작성 중인 초안을 어떻게 할까요?",
  overwriteDescriptionText:
    "입력창에 이미 작성 중인 글이 있어요. 기존 글과 첨부 파일을 지키면서 예시를 적용하는 방법을 골라 주세요.",
  overwriteDescriptionAttachments:
    "입력창에 첨부 파일이 있어요. 첨부 파일을 그대로 유지하면서 예시 문장을 채울까요?",
  overwriteKeep: "기존 입력 유지",
  overwriteAppend: "기존 글 뒤에 추가",
  overwriteReplace: "초안 바꾸기 (첨부 유지)",
  blockedNotice:
    "현재 정책이나 정지 상태 때문에 새 작업을 시작할 수 없어요. 사용법은 계속 읽을 수 있어요.",
  lastCheckedPrefix: "직전 확인",
  actionKindDraft: "초안 채우기",
  actionKindGuide: "도움말",
  actionKindReadonly: "읽기 전용",
  dismissAlert: "안내 닫기",
  sessionFallbackTitle: "이전 작업",
};

const EN_COPY: StarterCopy = {
  heading: "How can I help?",
  subheading: "Picking a card fills the draft. Edit it and send when ready.",
  continueSectionTitle: "Continue where you left off",
  examplesSectionTitle: "Guide & examples",
  guideCardTitle: "See how it works",
  guideCardSummary: "Review the type, pick, edit, and send flow in place.",
  guideTitle: "How new sessions work",
  guideSteps: [
    "1. Type: write your request directly or pick an example card below.",
    "2. Pick: choosing a card only fills the draft and never sends automatically.",
    "3. Edit: adjust the wording and attach files if needed.",
    "4. Send: use the send button or press Enter when you are ready to start.",
  ],
  guideAtHint: "Type @ to reference files in this project.",
  guideSlashHint: "Type / to browse commands and skills for the active provider.",
  guideSlashUnavailable: "Select an available provider to use / commands and skills.",
  guideClose: "Close guide",
  examples: [
    {
      id: "run_project",
      title: "How do I run this project?",
      summary: "Fill a draft asking for run steps and prerequisites without making changes.",
      prompt:
        "Find how to run this project and the prerequisites, and list them in order. Do not run commands or edit files yet.",
    },
    {
      id: "plan_change",
      title: "Help me plan my first change",
      summary: "Fill a draft asking for files to edit and tests to check before starting.",
      prompt:
        "Suggest the files to change and the tests to check first. Ask for my confirmation before starting work.",
    },
  ],
  issueCardActionLabel: "View issue",
  issueReasonLabels: {
    needs_confirmation: "Needs confirmation · linked to past work",
    confirmed_failure: "Failure reported · linked to past work",
    open_linked: "Linked to past work",
  },
  issueDetailTitle: "Linked issue detail",
  issueDetailReadonlyHint:
    "Issue bodies, comments, and past chat transcripts are not loaded automatically. Open the linked session or fill a draft using only the verified issue number.",
  issueDetailLinkedSessions: "Linked previous sessions",
  issueDetailOpenSession: "Open previous session",
  issueDetailDraftQuestion: "Draft issue question",
  issueDetailChecking: "Checking issue status...",
  issueDetailClosedError:
    "This issue is already closed or no longer open. Pick another item instead.",
  issueDetailVerifyFailed:
    "Could not verify the issue status right now. Check your connection and try again.",
  issueDraftPrompt: (issueNumber) =>
    `Check #${issueNumber} in this project and summarize how to reproduce it and what is still unknown. Do not make changes.`,
  issueSendBlockedClosed: (issueNumber) =>
    `Linked issue #${issueNumber} is closed or changed, so sending was paused. Review or edit your draft before sending.`,
  issueSendBlockedUnverified: (issueNumber) =>
    `Could not verify the current status of linked issue #${issueNumber}, so sending was paused. Review your draft and try again.`,
  statusOffline: "You are offline. Linked issue checks are skipped; guide and examples stay ready.",
  statusDisconnected:
    "GitHub is disconnected, so linked issues cannot be verified. Guide and examples stay ready.",
  statusUnverified:
    "No fresh server-verified issue sync is available yet. Guide and examples stay ready.",
  statusError: "Could not load issue status. Guide and examples stay ready.",
  hideStarters: "Hide starters",
  showStarters: "Show guide & examples",
  showMoreCards: (remaining) => `Show ${remaining} more`,
  showLessCards: "Show fewer",
  collapsedHint: "Starters stay collapsed while you write or prepare a send.",
  undoReplace: "Restore previous draft",
  undoAppliedNotice: "Starter applied. Existing attachments were kept.",
  overwriteTitle: "Keep or update your current draft?",
  overwriteDescriptionText:
    "The input already contains text. Choose how to apply the starter without losing your draft or attachments.",
  overwriteDescriptionAttachments:
    "Your draft already has attachments. Keep them attached and fill the starter text?",
  overwriteKeep: "Keep existing draft",
  overwriteAppend: "Append to draft",
  overwriteReplace: "Replace text (keep attachments)",
  blockedNotice:
    "Starting a new session is currently blocked by policy or hold state. You can still read the guide.",
  lastCheckedPrefix: "Last checked",
  actionKindDraft: "Fill draft",
  actionKindGuide: "Guide",
  actionKindReadonly: "Read-only",
  dismissAlert: "Dismiss notice",
  sessionFallbackTitle: "Previous session",
};

export function getStarterCopy(lang: UiLanguage): StarterCopy {
  return lang === "ko" ? KO_COPY : EN_COPY;
}

export function sanitizePlainIssueTitle(raw: string): string {
  let cleaned = "";
  for (let i = 0; i < raw.length; i += 1) {
    const code = raw.charCodeAt(i);
    if (code < 32 || code === 127) {
      cleaned += " ";
    } else {
      cleaned += raw[i];
    }
  }
  const normalized = cleaned.replace(/\s+/g, " ").trim();
  if (normalized.length <= MAX_ISSUE_TITLE_CHARS) return normalized;
  return `${normalized.slice(0, MAX_ISSUE_TITLE_CHARS - 1).trimEnd()}…`;
}

export function matchesProjectRepoIssueUrl(
  url: string,
  owner: string,
  repo: string,
  issueNumber: number,
): boolean {
  if (!Number.isInteger(issueNumber) || issueNumber <= 0) return false;
  try {
    const parsed = new URL(url);
    if (parsed.protocol !== "https:") return false;
    if (parsed.hostname.toLowerCase() !== "github.com") return false;
    const segments = parsed.pathname.split("/").filter(Boolean);
    if (segments.length !== 4) return false;
    return (
      segments[0]?.toLowerCase() === owner.toLowerCase() &&
      segments[1]?.toLowerCase() === repo.toLowerCase() &&
      segments[2] === "issues" &&
      segments[3] === String(issueNumber)
    );
  } catch {
    return false;
  }
}

export function collectExplicitLinkedSessions(
  project: Project | undefined,
  sessions: readonly Session[],
): Session[] {
  if (project?.kind !== "github" || project.archivedAt || project.remoteWarning) {
    return [];
  }
  const { owner, repo } = project.github;
  return sessions.filter(
    (session) =>
      session.projectId === project.id &&
      !session.archivedAt &&
      session.issue !== null &&
      matchesProjectRepoIssueUrl(session.issue.url, owner, repo, session.issue.number),
  );
}

const REASON_RANK: Record<IssueStarterReason, number> = {
  needs_confirmation: 0,
  confirmed_failure: 1,
  open_linked: 2,
};

function parseTimestampMs(value: string | null | undefined): number {
  if (!value) return Number.NaN;
  return Date.parse(value);
}

function sessionDisplayLabel(session: Session): string {
  const raw = session.title?.trim() || session.purpose.trim();
  return sanitizePlainIssueTitle(raw);
}

export function selectLinkedIssueStarters(
  input: LinkedIssueSelectionInput,
): LinkedIssueSelectionResult {
  const { project, sessions, inbox, githubResponse, githubError, offline, nowMs } = input;
  const maxSyncAgeMs = input.maxSyncAgeMs ?? STARTER_ISSUE_SYNC_MAX_AGE_MS;

  if (project.kind !== "github" || project.archivedAt || project.remoteWarning) {
    return { status: "not_applicable", items: [], hasExplicitLinkedSessions: false };
  }

  const linkedSessions = collectExplicitLinkedSessions(project, sessions);
  if (linkedSessions.length === 0) {
    return { status: "none", items: [], hasExplicitLinkedSessions: false };
  }

  if (offline) {
    return { status: "offline", items: [], hasExplicitLinkedSessions: true };
  }
  if (githubError) {
    return { status: "error", items: [], hasExplicitLinkedSessions: true };
  }
  if (!githubResponse) {
    return { status: "unverified", items: [], hasExplicitLinkedSessions: true };
  }
  if (!githubResponse.connection.connected) {
    return { status: "disconnected", items: [], hasExplicitLinkedSessions: true };
  }

  const sync = githubResponse.sync;
  const lastSyncMs = parseTimestampMs(sync?.lastSyncAt);
  if (
    !sync ||
    sync.projectId !== project.id ||
    sync.lastError !== null ||
    !sync.lastSyncAt ||
    !Number.isFinite(lastSyncMs) ||
    nowMs - lastSyncMs > maxSyncAgeMs ||
    lastSyncMs - nowMs > STARTER_ISSUE_FUTURE_SKEW_MS
  ) {
    return { status: "unverified", items: [], hasExplicitLinkedSessions: true };
  }

  const { owner, repo } = project.github;
  const repoFullName = `${owner}/${repo}`;
  const repoKeyPrefix = repoFullName.toLowerCase();
  const openIssuesByKey = new Map<string, { number: number; title: string }>();

  for (const issue of githubResponse.issues) {
    if (issue.projectId !== project.id) continue;
    if (issue.state !== "open" || issue.closedAt !== null) continue;
    if (!matchesProjectRepoIssueUrl(issue.url, owner, repo, issue.number)) continue;
    const key = `${repoKeyPrefix}#${issue.number}`;
    openIssuesByKey.set(key, {
      number: issue.number,
      title: sanitizePlainIssueTitle(issue.title),
    });
  }

  const sessionsByIssueKey = new Map<string, Session[]>();
  for (const session of linkedSessions) {
    if (!session.issue) continue;
    const key = `${repoKeyPrefix}#${session.issue.number}`;
    if (!openIssuesByKey.has(key)) continue;
    const list = sessionsByIssueKey.get(key) ?? [];
    list.push(session);
    sessionsByIssueKey.set(key, list);
  }

  const projectOpenInbox = inbox.filter(
    (item) => item.status === "open" && item.projectId === project.id && item.sessionId !== null,
  );

  const candidates: LinkedIssueStarter[] = [];
  for (const [key, groupSessions] of sessionsByIssueKey.entries()) {
    const issueMeta = openIssuesByKey.get(key);
    if (!issueMeta) continue;
    const sortedSessions = [...groupSessions].sort(
      (a, b) => parseTimestampMs(b.updatedAt) - parseTimestampMs(a.updatedAt),
    );
    const sessionIds = new Set(sortedSessions.map((s) => s.id));
    const relatedInbox = projectOpenInbox.filter(
      (item) => item.sessionId !== null && sessionIds.has(item.sessionId),
    );

    const needsConfirmation =
      sortedSessions.some((s) => s.status === "waiting") ||
      relatedInbox.some((item) => inboxWaitsOnYou(item));
    const confirmedFailure =
      sortedSessions.some((s) => s.status === "failed") ||
      relatedInbox.some((item) => item.kind === "run_failed");

    const reason: IssueStarterReason = needsConfirmation
      ? "needs_confirmation"
      : confirmedFailure
        ? "confirmed_failure"
        : "open_linked";

    const latestSessionUpdatedAt = sortedSessions[0]?.updatedAt ?? sync.lastSyncAt;
    candidates.push({
      key,
      repoFullName,
      number: issueMeta.number,
      title: issueMeta.title,
      reason,
      lastCheckedAt: sync.lastSyncAt,
      latestSessionUpdatedAt,
      sessions: sortedSessions.map((s) => ({
        sessionId: s.id,
        label: sessionDisplayLabel(s),
        status: s.status,
        updatedAt: s.updatedAt,
      })),
    });
  }

  candidates.sort(
    (a, b) =>
      REASON_RANK[a.reason] - REASON_RANK[b.reason] ||
      parseTimestampMs(b.latestSessionUpdatedAt) - parseTimestampMs(a.latestSessionUpdatedAt) ||
      b.number - a.number,
  );

  const items = candidates.slice(0, MAX_ISSUE_STARTERS);
  return {
    status: items.length > 0 ? "ready" : "none",
    items,
    hasExplicitLinkedSessions: true,
  };
}

export function hasExistingDraftContent(draft: Draft): boolean {
  return draft.text.length > 0 || draft.attachments.length > 0;
}

export function shouldAutoCollapseStarters(params: {
  readonly draft: Draft;
  readonly isComposing: boolean;
  readonly hasConflict: boolean;
  readonly sending: boolean;
}): boolean {
  return (
    hasExistingDraftContent(params.draft) ||
    params.isComposing ||
    params.hasConflict ||
    params.sending
  );
}

export function isSameStarterPrompt(currentText: string, prompt: string): boolean {
  return currentText.trim() === prompt.trim();
}

export function applyStarterDraftText(
  currentText: string,
  prompt: string,
  mode: "fill" | "append" | "replace",
): string {
  if (mode === "append") {
    const trimmed = currentText.trimEnd();
    return trimmed.length === 0 ? prompt : `${trimmed}\n\n${prompt}`;
  }
  return prompt;
}

export function formatShortCheckedTime(timestamp: string, lang: UiLanguage): string {
  const ms = Date.parse(timestamp);
  if (!Number.isFinite(ms)) return "";
  try {
    return new Intl.DateTimeFormat(lang === "ko" ? "ko-KR" : "en-US", {
      month: "short",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
    }).format(new Date(ms));
  } catch {
    return timestamp;
  }
}

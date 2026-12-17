import type {
  GitHubIssueRef,
  InboxItem,
  Project,
  Session,
  StarterIssueReasonKind,
  StarterIssueRevalidationResponse,
  StarterIssueRevalidationStatus,
  StarterIssuesStatus,
  Turn,
  UiLanguage,
} from "@codeden/contracts";
import type { MaterialDraftRef } from "@/lib/project-materials";
import type { Draft } from "@/stores/composer";
import type { StarterIssueDraftRef } from "@/stores/new-session";

export type StarterExampleId = "run_project" | "plan_change";

export interface StarterExample {
  readonly id: StarterExampleId;
  readonly title: string;
  readonly summary: string;
  readonly prompt: string;
}

export type StarterBlockKind =
  | "policy_blocked"
  | "auth_locked"
  | "stopped_or_paused"
  | "no_provider";

export type StarterIssueNoticeKind =
  | "none"
  | "offline"
  | "unsupported"
  | "loading"
  | "never_synced"
  | "stale"
  | "sync_failed"
  | "unlinked"
  | "empty"
  | "error";

export type StarterIssueSendBlockReason =
  | StarterIssueRevalidationStatus
  | "offline"
  | "unsupported"
  | "permission_denied"
  | "request_failed";

export function starterIssueFailure(
  expected: Pick<StarterIssueDraftRef, "repo" | "number">,
  result: StarterIssueRevalidationResponse,
): StarterIssueSendBlockReason | null {
  if (result.status !== "ok") return result.status;
  if (!result.valid || !result.item) return "request_failed";
  const repo = expected.repo.toLowerCase();
  if (result.repo?.toLowerCase() !== repo || result.item.repo.toLowerCase() !== repo) {
    return "repo_mismatch";
  }
  if (result.number !== expected.number || result.item.number !== expected.number) {
    return "request_failed";
  }
  return result.item.state.toLowerCase() === "open" ? null : "closed";
}

export interface StarterUndoSnapshot {
  readonly projectId: string;
  readonly previousText: string;
  readonly appliedText: string;
  readonly appliedAttachmentIds: readonly string[];
  readonly previousStarterIssue?: StarterIssueDraftRef | null;
  readonly appliedStarterIssue: StarterIssueDraftRef | null;
  readonly generation: number;
}

export interface StarterBlockInput {
  readonly policyMessage: string | null;
  readonly authLocked: boolean;
  readonly killSwitch: boolean;
  readonly archived: boolean;
  readonly hostHeld: boolean;
  readonly hasProvider: boolean;
}

export interface StarterIssueNoticeInput {
  readonly project: Project;
  readonly materialAllowsIssues?: boolean;
  readonly offline: boolean;
  readonly blockKind: StarterBlockKind | null;
  readonly capabilityAvailable: boolean;
  readonly loading: boolean;
  readonly queryError: boolean;
  readonly queryUnsupported?: boolean;
  readonly responseStatus: StarterIssuesStatus | null;
  readonly itemCount: number;
}

export interface StarterCopy {
  readonly heading: string;
  readonly subheading: string;
  readonly issuesSectionTitle: string;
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
  readonly issueReasonLabels: Record<StarterIssueReasonKind, string>;
  readonly issueActionView: string;
  readonly issueActionDraft: string;
  readonly issueDetailTitle: string;
  readonly issueDetailClose: string;
  readonly issueDetailOpenSession: string;
  readonly issueDetailNoSession: string;
  readonly issueDetailRepoLabel: string;
  readonly issueDetailLastCheckedLabel: string;
  readonly issueDetailLinkedSessions: (count: number) => string;
  readonly issueDraftBanner: (issueNumber: number) => string;
  readonly issueDraftUnlink: string;
  readonly issueSendBlockedTitle: string;
  readonly issueSendBlockedRetry: string;
  readonly issueSendBlockedNotices: Record<StarterIssueSendBlockReason, string>;
  readonly issueStatusNotices: Record<Exclude<StarterIssueNoticeKind, "none">, string>;
  readonly blockNotices: Record<StarterBlockKind, string>;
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
  readonly actionKindDraft: string;
  readonly actionKindGuide: string;
  readonly actionKindReadOnly: string;
  readonly previousFailureBadge: string;
  readonly previousFailureAction: string;
  readonly dismissFailure: string;
  readonly loginFailure: string;
}

const KO_COPY: StarterCopy = {
  heading: "무엇을 도와드릴까요?",
  subheading: "카드를 고르면 초안이 채워져요. 보내기 전에 내용을 고칠 수 있어요.",
  issuesSectionTitle: "이어서 확인하기",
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
      title: "지금 상태와 실행 방법 확인하기",
      summary: "먼저 확인해야 할 실행 방법과 준비 사항을 정리하도록 초안을 채워요.",
      prompt:
        "이 프로젝트의 현재 상태와 실행 방법, 필요한 준비를 찾아 순서대로 알려줘. 아직 실행하거나 파일을 바꾸지는 마.",
    },
    {
      id: "plan_change",
      title: "다음에 할 일과 변경 계획 정리하기",
      summary: "수정할 위치와 확인할 검증부터 제안받도록 초안을 채워요.",
      prompt:
        "다음에 할 일과 수정할 위치, 확인할 검증을 먼저 제안해 줘. 작업을 시작하기 전에 내 확인을 받아.",
    },
  ],
  issueReasonLabels: {
    needs_confirmation: "확인 요청 있음",
    failed_work: "이전 작업 실패",
    linked_open: "지난 작업과 연결됨",
  },
  issueActionView: "이슈 보기",
  issueActionDraft: "이슈 질문 작성",
  issueDetailTitle: "연결된 이슈 상세 (읽기 전용)",
  issueDetailClose: "상세 닫기",
  issueDetailOpenSession: "이전 대화로 이동",
  issueDetailNoSession: "이동할 이전 대화가 없어요.",
  issueDetailRepoLabel: "저장소",
  issueDetailLastCheckedLabel: "직전 확인",
  issueDetailLinkedSessions: (count) => `연결된 대화 ${count}건`,
  issueDraftBanner: (issueNumber) =>
    `#${issueNumber} 이슈 질문 초안입니다. 보내기 직전에 연결·열림·권한 상태를 다시 확인해요.`,
  issueDraftUnlink: "이슈 연결 해제",
  issueSendBlockedTitle: "이슈 재검증을 통과하지 못해 자동 전송을 막았어요",
  issueSendBlockedRetry: "다시 확인",
  issueSendBlockedNotices: {
    ok: "이슈 확인을 마쳤어요.",
    closed:
      "선택한 이슈가 이미 닫혔어요. 작성한 초안과 첨부는 유지했으니 내용을 수정하거나 이슈 연결을 해제해 주세요.",
    repo_mismatch:
      "현재 프로젝트 저장소와 선택한 이슈의 저장소가 일치하지 않아요. 다른 저장소 이슈는 전송할 수 없어요.",
    stale:
      "GitHub 동기화 정보가 만료되었어요. 동기화를 다시 실행한 뒤 보내거나 이슈 연결을 해제해 주세요.",
    not_linked: "이 이슈는 이전 작업과의 연결 근거가 확인되지 않아 자동 전송을 막았어요.",
    not_found: "선택한 이슈를 현재 동기화 목록에서 찾을 수 없어요. 초안은 유지했어요.",
    sync_failed: "최근 GitHub 동기화에 실패해 이슈 상태를 확인할 수 없어요. 초안은 유지했어요.",
    never_synced:
      "이 프로젝트의 GitHub 이슈가 아직 동기화되지 않았어요. 동기화 후 다시 시도하거나 이슈 연결을 해제해 주세요.",
    unlinked: "이 프로젝트는 GitHub 저장소와 연결되어 있지 않아 이슈 재검증을 진행할 수 없어요.",
    offline:
      "오프라인 상태여서 보내기 직전 이슈 상태를 재확인할 수 없어요. 연결 복구 후 다시 보내거나 이슈 연결을 해제해 주세요.",
    unsupported:
      "연결된 서버가 이슈 최소 조회 계약을 지원하지 않아 이슈 질문 전송을 멈췄어요. 초안은 유지했어요.",
    permission_denied:
      "권한이 없거나 호스트 정책으로 새 대화를 시작할 수 없어요. 초안과 첨부는 그대로 보존했어요.",
    request_failed: "이슈 재검증 요청에 실패해 자동 전송을 멈췄어요. 초안과 첨부는 보존했어요.",
  },
  issueStatusNotices: {
    offline:
      "오프라인 상태여서 서버 연결을 확인할 수 없어요. 로컬 초안 편집과 사용법 읽기는 계속할 수 있어요.",
    unsupported:
      "현재 서버는 이전 작업 연결 이슈 추천을 지원하지 않아요. 사용법과 예시로 바로 시작할 수 있어요.",
    loading: "이전 작업에 연결된 열린 이슈를 확인하고 있어요.",
    never_synced:
      "아직 GitHub 이슈를 동기화하지 않아 연결 이슈를 불러오지 않았어요. 사용법과 예시로 바로 시작할 수 있어요.",
    stale:
      "GitHub 이슈 동기화 시각이 오래되어 추천을 잠시 숨겼어요. 사용법과 예시로 바로 시작할 수 있어요.",
    sync_failed:
      "최근 GitHub 동기화에 실패해 연결 이슈를 표시하지 않았어요. 사용법과 예시로 바로 시작할 수 있어요.",
    unlinked: "연결된 GitHub 저장소가 없어 일반 예시로 시작할 수 있어요.",
    empty: "이전 작업에 연결된 열린 이슈가 없어요. 아래 사용법과 예시로 새 대화를 시작해 보세요.",
    error: "연결된 열린 이슈를 불러오지 못했어요. 사용법과 예시는 그대로 이용할 수 있어요.",
  },
  blockNotices: {
    auth_locked:
      "접근 권한이 잠겨 있거나 인증이 만료되어 예시 적용과 새 작업 시작을 멈췄어요. 다시 로그인한 뒤 이용해 주세요.",
    stopped_or_paused:
      "프로젝트 또는 호스트가 중지·일시 정지 상태여서 예시 적용과 새 작업 시작이 잠겨 있어요. 사용법은 계속 읽을 수 있어요.",
    policy_blocked:
      "권한 또는 실행 정책 때문에 현재 설정으로 새 작업을 시작할 수 없어요. 아래 안내에서 허용된 설정을 확인하고, 사용법은 계속 읽을 수 있어요.",
    no_provider:
      "사용 가능한 프로바이더가 없어 예시 초안 채우기가 비활성화됐어요. 프로바이더를 활성화한 뒤 다시 시도해 주세요.",
  },
  hideStarters: "제안 숨기기",
  showStarters: "사용법·예시 보기",
  showMoreCards: (remaining) => `예시 ${remaining}개 더 보기`,
  showLessCards: "간단히 보기",
  collapsedHint: "초안을 작성하거나 전송을 준비하는 동안 제안을 접어 두었어요.",
  undoReplace: "되돌리기",
  undoAppliedNotice: "예시 초안을 적용했어요. 기존 첨부는 그대로 유지됩니다.",
  overwriteTitle: "작성 중인 초안을 어떻게 할까요?",
  overwriteDescriptionText:
    "입력창에 이미 작성 중인 글이 있어요. 기존 글과 첨부 파일을 지키면서 예시를 적용하는 방법을 골라 주세요.",
  overwriteDescriptionAttachments:
    "입력창에 첨부 파일이 있어요. 첨부 파일을 그대로 유지하면서 예시 문장을 채울까요?",
  overwriteKeep: "취소",
  overwriteAppend: "이어 붙이기",
  overwriteReplace: "덮어쓰기",
  actionKindDraft: "초안 채우기",
  actionKindGuide: "도움말",
  actionKindReadOnly: "읽기 전용",
  previousFailureBadge: "이전 작업 실패",
  previousFailureAction: "이전 대화 열기",
  dismissFailure: "이 추천 숨기기",
  loginFailure: "로그인이 만료돼 작업이 멈췄어요",
};

const EN_COPY: StarterCopy = {
  heading: "How can I help?",
  subheading: "Pick a card to fill the draft. You can edit your message before sending.",
  issuesSectionTitle: "Continue from linked issues",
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
      title: "Check status and how to run",
      summary: "Fill a draft asking for run steps and prerequisites without making changes.",
      prompt:
        "Find this project's current status, how to run it, and prerequisites, and list them in order. Do not run commands or edit files yet.",
    },
    {
      id: "plan_change",
      title: "Organize next steps and plan",
      summary: "Fill a draft asking for files to edit and checks to verify before starting.",
      prompt:
        "Suggest the next steps, files to change, and checks to verify first. Ask for my confirmation before starting work.",
    },
  ],
  issueReasonLabels: {
    needs_confirmation: "Needs confirmation",
    failed_work: "Previous work failed",
    linked_open: "Linked to prior work",
  },
  issueActionView: "View issue",
  issueActionDraft: "Draft issue question",
  issueDetailTitle: "Linked issue details (read-only)",
  issueDetailClose: "Close details",
  issueDetailOpenSession: "Open previous conversation",
  issueDetailNoSession: "No previous conversation linked.",
  issueDetailRepoLabel: "Repository",
  issueDetailLastCheckedLabel: "Last checked",
  issueDetailLinkedSessions: (count) =>
    count === 1 ? "1 linked session" : `${count} linked sessions`,
  issueDraftBanner: (issueNumber) =>
    `Issue #${issueNumber} question draft. Connection, open state, and permissions are rechecked before sending.`,
  issueDraftUnlink: "Unlink issue",
  issueSendBlockedTitle: "Automatic send blocked by pre-send issue check",
  issueSendBlockedRetry: "Check again",
  issueSendBlockedNotices: {
    ok: "Issue check passed.",
    closed:
      "This issue is now closed. Your draft and attachments were preserved; edit the draft or unlink the issue.",
    repo_mismatch:
      "The selected issue belongs to a different repository and cannot be sent from this project.",
    stale:
      "GitHub sync data is stale. Sync the project before sending, or unlink the issue from this draft.",
    not_linked:
      "This issue is no longer linked to prior work in this project, so automatic send was blocked.",
    not_found: "This issue could not be found in the synced cache. Your draft was preserved.",
    sync_failed:
      "The latest GitHub sync failed, so issue status could not be verified. Your draft was preserved.",
    never_synced:
      "GitHub issues have not been synced for this project yet. Sync first or unlink the issue.",
    unlinked: "This project is not linked to a GitHub repository.",
    offline:
      "You are offline, so pre-send issue verification cannot run. Reconnect or unlink the issue.",
    unsupported:
      "This server does not support starter-issue revalidation. Automatic send was blocked and your draft was kept.",
    permission_denied:
      "Permissions or host policy blocked starting a new conversation. Your draft and attachments were preserved.",
    request_failed:
      "Issue revalidation failed, so automatic send was paused. Your draft and attachments were preserved.",
  },
  issueStatusNotices: {
    offline:
      "You are offline, so server status cannot be checked. Local draft editing and the guide stay available.",
    unsupported:
      "This server does not support linked open issue recommendations. Guide and examples stay ready.",
    loading: "Checking open issues linked to previous work.",
    never_synced:
      "GitHub issues have not been synced yet. You can start with the guide or examples below.",
    stale:
      "GitHub issue sync data is stale, so issue suggestions are hidden. Guide and examples remain available.",
    sync_failed:
      "The latest GitHub sync failed, so linked issues are hidden. Guide and examples remain available.",
    unlinked: "No GitHub repository is linked. General examples stay ready.",
    empty:
      "No open issues are linked to previous work yet. Start with the guide or examples below.",
    error: "Could not load linked open issues. Guide and examples remain available.",
  },
  blockNotices: {
    auth_locked:
      "Access is locked or authorization expired, so starter actions and sending are paused. Sign in again to continue.",
    stopped_or_paused:
      "The project or host is paused or stopped, so starter actions and new sessions are locked. You can still read the guide.",
    policy_blocked:
      "Permission or execution policy blocks starting a session with these settings. Check allowed options below; you can still read the guide.",
    no_provider:
      "No enabled provider is available, so starter draft actions are disabled. Enable a provider to continue.",
  },
  hideStarters: "Hide starters",
  showStarters: "Show guide & examples",
  showMoreCards: (remaining) => `Show ${remaining} more`,
  showLessCards: "Show fewer",
  collapsedHint: "Starters stay collapsed while you write or prepare a send.",
  undoReplace: "Undo",
  undoAppliedNotice: "Starter applied. Existing attachments were kept.",
  overwriteTitle: "Keep or update your current draft?",
  overwriteDescriptionText:
    "The input already contains text. Choose how to apply the starter without losing your draft or attachments.",
  overwriteDescriptionAttachments:
    "Your draft already has attachments. Keep them attached and fill the starter text?",
  overwriteKeep: "Cancel",
  overwriteAppend: "Append",
  overwriteReplace: "Overwrite",
  actionKindDraft: "Fill draft",
  actionKindGuide: "Guide",
  actionKindReadOnly: "Read-only",
  previousFailureBadge: "Previous task failed",
  previousFailureAction: "Open previous conversation",
  dismissFailure: "Hide this suggestion",
  loginFailure: "Work paused because your sign-in expired.",
};

export interface ProjectFailedSessionGuard {
  readonly draftsLocked: boolean;
  readonly hostHeld: boolean;
  readonly draftAccessAllowed: boolean;
  readonly blockKind: StarterBlockKind | null;
}

export function selectLatestProjectAgentSession(
  sessions: readonly Session[],
  project: Pick<Project, "id" | "archivedAt" | "killSwitch">,
  guard: ProjectFailedSessionGuard,
): Session | null {
  if (
    guard.draftsLocked ||
    guard.hostHeld ||
    !guard.draftAccessAllowed ||
    project.archivedAt !== null ||
    project.killSwitch ||
    guard.blockKind === "auth_locked" ||
    guard.blockKind === "policy_blocked" ||
    guard.blockKind === "stopped_or_paused"
  ) {
    return null;
  }
  let latest: Session | null = null;
  let latestTime = Number.NEGATIVE_INFINITY;
  for (const session of sessions) {
    if (
      session.projectId !== project.id ||
      session.archivedAt !== null ||
      session.role !== "agent"
    ) {
      continue;
    }
    const parsed = Date.parse(session.updatedAt);
    const updated = Number.isNaN(parsed) ? Number.NEGATIVE_INFINITY : parsed;
    if (
      latest === null ||
      updated > latestTime ||
      (updated === latestTime && session.id > latest.id)
    ) {
      latest = session;
      latestTime = updated;
    }
  }
  return latest;
}

export function isSessionDirectlyFailed(
  session: Session,
  inbox: readonly InboxItem[] = [],
): boolean {
  if (session.status === "failed" || session.startError != null) {
    return true;
  }
  return inbox.some(
    (item) =>
      item.status === "open" &&
      item.sessionId === session.id &&
      item.projectId === session.projectId &&
      (item.kind === "run_failed" ||
        item.kind === "attach_failed" ||
        item.kind === "attach_stalled"),
  );
}

export function latestFailedStarterTurn(
  turns: readonly Turn[],
  rootThreadId?: string | null,
): Turn | undefined {
  const scoped =
    rootThreadId && rootThreadId.length > 0
      ? turns.filter((turn) => turn.threadId === rootThreadId)
      : turns;
  if (scoped.length === 0) return undefined;
  let latest = scoped[0];
  for (let i = 1; i < scoped.length; i += 1) {
    const candidate = scoped[i];
    if (!candidate || !latest) continue;
    const latestRow = latest.rowId ?? -1;
    const candidateRow = candidate.rowId ?? -1;
    if (candidateRow !== latestRow) {
      if (candidateRow > latestRow) latest = candidate;
      continue;
    }
    const latestTs = Date.parse(latest.startedAt);
    const candidateTs = Date.parse(candidate.startedAt);
    if (!Number.isNaN(candidateTs) && (Number.isNaN(latestTs) || candidateTs >= latestTs)) {
      latest = candidate;
    }
  }
  return latest?.status === "failed" ? latest : undefined;
}

export function selectProjectFailedSession(
  sessions: readonly Session[],
  project: Pick<Project, "id" | "archivedAt" | "killSwitch">,
  guard: ProjectFailedSessionGuard,
  inbox: readonly InboxItem[] = [],
): Session | null {
  const latest = selectLatestProjectAgentSession(sessions, project, guard);
  if (!latest) return null;
  return isSessionDirectlyFailed(latest, inbox) ? latest : null;
}

export function getStarterCopy(lang: UiLanguage): StarterCopy {
  return lang === "ko" ? KO_COPY : EN_COPY;
}

export function buildStarterIssueDraftPrompt(lang: UiLanguage, issueNumber: number): string {
  const safeNumber = Math.max(1, Math.trunc(issueNumber));
  if (lang === "ko") {
    return `이 프로젝트의 #${safeNumber}를 확인하고 재현 방법과 아직 모르는 점을 정리해 줘. 변경은 하지 마.`;
  }
  return `Check #${safeNumber} in this project and summarize how to reproduce it and what is still unknown. Do not make changes yet.`;
}

function starterIssueUrl(repo: string, issueNumber: number): string {
  const trimmed = repo
    .trim()
    .replace(/^https?:\/\//, "")
    .replace(/^\/+|\/+$/g, "");
  const parts = trimmed.split("/").filter(Boolean);
  const safeNumber = Math.max(1, Math.trunc(issueNumber));
  if (parts.length >= 3 && parts[0]?.includes(".")) {
    return `https://${parts[0]}/${parts[1]}/${parts[2]}/issues/${safeNumber}`;
  }
  if (parts.length >= 2) {
    return `https://github.com/${parts[0]}/${parts[1]}/issues/${safeNumber}`;
  }
  return `https://github.com/issues/${safeNumber}`;
}

export function toGitHubIssueRef(ref: StarterIssueDraftRef): GitHubIssueRef {
  return {
    number: ref.number,
    url: starterIssueUrl(ref.repo, ref.number),
    title: ref.title,
  };
}

export function resolveStarterBlockKind(input: StarterBlockInput): StarterBlockKind | null {
  if (input.authLocked) return "auth_locked";
  if (input.killSwitch || input.archived || input.hostHeld) return "stopped_or_paused";
  if (input.policyMessage !== null) return "policy_blocked";
  if (!input.hasProvider) return "no_provider";
  return null;
}

export function isStarterIssuesAllowedForMaterial(
  selectedMaterial: Pick<MaterialDraftRef, "kind"> | null | undefined,
): boolean {
  return !selectedMaterial || selectedMaterial.kind === "code";
}

export function resolveStarterIssueNoticeKind(
  input: StarterIssueNoticeInput,
): StarterIssueNoticeKind {
  if (input.materialAllowsIssues === false) return "none";
  if (input.offline) return "offline";
  if (input.blockKind !== null) return "none";
  if (input.project.kind !== "github") return "none";
  if (!input.capabilityAvailable) return "unsupported";
  if (input.loading) return "loading";
  if (input.queryUnsupported) return "unsupported";
  if (input.queryError) return "error";
  if (input.responseStatus === null) return "none";
  if (input.responseStatus === "ok") {
    return input.itemCount > 0 ? "none" : "empty";
  }
  return input.responseStatus;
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

export function applySuggestionDraftText(
  currentText: string,
  prompt: string,
  mode: "fill" | "append" | "replace",
): string {
  if (mode === "append") {
    return currentText.length === 0 ? prompt : `${currentText}\n${prompt}`;
  }
  return prompt;
}

export function applyStarterDraftText(
  currentText: string,
  prompt: string,
  mode: "fill" | "append" | "replace",
): string {
  return applySuggestionDraftText(currentText, prompt, mode);
}

export function attachmentIdsOf(draft: Draft): string[] {
  return draft.attachments.map((item) => item.id);
}

export function sameAttachmentIds(
  attachments: Draft["attachments"],
  expectedIds: readonly string[],
): boolean {
  if (attachments.length !== expectedIds.length) return false;
  for (let i = 0; i < attachments.length; i += 1) {
    if (attachments[i]?.id !== expectedIds[i]) return false;
  }
  return true;
}

export function canApplyUndoDraft(params: {
  readonly undo: StarterUndoSnapshot | null;
  readonly liveDraft: Draft;
  readonly liveStarterIssue: StarterIssueDraftRef | null;
  readonly isComposing: boolean;
  readonly projectId: string;
  readonly currentGeneration: number;
}): boolean {
  const { undo, liveDraft, isComposing, projectId, currentGeneration } = params;
  if (!undo) return false;
  if (isComposing) return false;
  if (undo.projectId !== projectId) return false;
  if (undo.generation !== currentGeneration) return false;
  if (undo.appliedStarterIssue !== params.liveStarterIssue) return false;
  if (liveDraft.text !== undo.appliedText) return false;
  return sameAttachmentIds(liveDraft.attachments, undo.appliedAttachmentIds);
}

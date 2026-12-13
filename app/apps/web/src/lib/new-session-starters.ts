import type { Project, UiLanguage } from "@codeden/contracts";
import type { Draft } from "@/stores/composer";

export type StarterExampleId = "project_structure" | "recent_changes" | "release_checks";

export interface StarterExample {
  readonly id: StarterExampleId;
  readonly title: string;
  readonly prompt: string;
}

export type StarterBlockKind =
  | "policy_blocked"
  | "auth_locked"
  | "stopped_or_paused"
  | "no_provider";

export type StarterIssueNoticeKind = "none" | "sc1_pending" | "offline";

export interface StarterUndoSnapshot {
  readonly projectId: string;
  readonly previousText: string;
  readonly appliedText: string;
  readonly appliedAttachmentIds: readonly string[];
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

export interface StarterCopy {
  readonly heading: string;
  readonly subheading: string;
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
  readonly statusSc1Pending: string;
  readonly statusOffline: string;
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
  readonly previousFailure: string;
}

const KO_COPY: StarterCopy = {
  heading: "무엇을 맡길까요?",
  subheading: "예시를 누르면 입력창에서 내용을 수정할 수 있어요.",
  examplesSectionTitle: "새 요청 예시",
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
      id: "project_structure",
      title: "프로젝트 구조를 처음 보는 사람에게 설명해 줘",
      prompt: "폴더별 역할과 처음 읽을 파일 세 개를 순서대로 알려 줘.",
    },
    {
      id: "recent_changes",
      title: "최근 변경에서 확인할 부분을 짚어 줘",
      prompt: "최근 변경을 살펴보고, 문제가 생길 수 있는 부분을 파일별로 정리해 줘.",
    },
    {
      id: "release_checks",
      title: "배포 전 꼭 확인할 테스트와 예상 결과를 알려 줘",
      prompt: "배포 전에 꼭 해 볼 테스트를 중요도 순으로 정리해 줘. 각각의 예상 결과도 알려 줘.",
    },
  ],
  statusSc1Pending:
    "이전 작업의 열린 이슈 추천은 서버 최소 조회 기능이 승인·연결된 뒤 제공됩니다. 지금은 사용법과 예시만 바로 쓸 수 있어요.",
  statusOffline:
    "오프라인 상태여서 서버 연결을 확인할 수 없어요. 로컬 초안 편집과 사용법 읽기는 계속할 수 있어요.",
  blockNotices: {
    auth_locked:
      "접근 권한이 잠겨 있거나 인증이 만료되어 예시 적용과 새 작업 시작을 멈췄어요. 다시 로그인한 뒤 이용해 주세요.",
    stopped_or_paused:
      "프로젝트 또는 호스트가 중지·일시 정지 상태여서 예시 적용과 새 작업 시작이 잠겨 있어요. 사용법은 계속 읽을 수 있어요.",
    policy_blocked:
      "권한 또는 실행 정책 때문에 현재 설정으로 새 작업을 시작할 수 없어요. 아래 안내에서 허용된 설정을 확인하고, 사용법은 계속 읽을 수 있어요.",
    no_provider:
      "사용할 수 있는 프로바이더가 없어 예시 초안 적용이 잠겨 있어요. 프로바이더를 활성화한 뒤 다시 시도해 주세요.",
  },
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
  previousFailure: "이전 작업 실패 · 대화 열기",
};

const EN_COPY: StarterCopy = {
  heading: "How can I help?",
  subheading: "Choose an example to edit it in the message box before sending.",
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
      id: "project_structure",
      title: "Explain this project’s structure to a newcomer",
      prompt: "Explain what each folder does and list the first three files I should read, in order.",
    },
    {
      id: "recent_changes",
      title: "Point out what to review in recent changes",
      prompt: "Review the recent changes and list potential problems by file.",
    },
    {
      id: "release_checks",
      title: "List essential pre-release tests and the expected results",
      prompt: "List the essential pre-release tests in priority order and give the expected result of each.",
    },
  ],
  statusSc1Pending:
    "Linked open issue recommendations will appear once the server minimal query contract is approved and connected. Guide and examples stay ready.",
  statusOffline:
    "You are offline, so server status cannot be checked. Local draft editing and the guide stay available.",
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
  previousFailure: "Previous task failed · Open conversation",
};

export function getStarterCopy(lang: UiLanguage): StarterCopy {
  return lang === "ko" ? KO_COPY : EN_COPY;
}

export function resolveStarterBlockKind(input: StarterBlockInput): StarterBlockKind | null {
  if (input.authLocked) return "auth_locked";
  if (input.killSwitch || input.archived || input.hostHeld) return "stopped_or_paused";
  if (input.policyMessage !== null) return "policy_blocked";
  if (!input.hasProvider) return "no_provider";
  return null;
}

export function resolveStarterIssueNoticeKind(
  project: Project,
  offline: boolean,
  blockKind: StarterBlockKind | null,
): StarterIssueNoticeKind {
  if (offline) return "offline";
  if (blockKind !== null) return "none";
  if (project.kind === "github") return "sc1_pending";
  return "none";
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
  readonly isComposing: boolean;
  readonly projectId: string;
  readonly currentGeneration: number;
}): boolean {
  const { undo, liveDraft, isComposing, projectId, currentGeneration } = params;
  if (!undo) return false;
  if (isComposing) return false;
  if (undo.projectId !== projectId) return false;
  if (undo.generation !== currentGeneration) return false;
  if (liveDraft.text !== undo.appliedText) return false;
  return sameAttachmentIds(liveDraft.attachments, undo.appliedAttachmentIds);
}

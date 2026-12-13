import type { Project, UiLanguage } from "@codeden/contracts";
import type { Draft } from "@/stores/composer";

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
  readonly actionKindDraft: string;
  readonly actionKindGuide: string;
}

const KO_COPY: StarterCopy = {
  heading: "무엇을 도와드릴까요?",
  subheading: "카드를 고르면 초안이 채워져요. 내용을 바꾸고 직접 보내세요.",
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
  actionKindDraft: "초안 채우기",
  actionKindGuide: "도움말",
};

const EN_COPY: StarterCopy = {
  heading: "How can I help?",
  subheading: "Picking a card fills the draft. Edit it and send when ready.",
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
  actionKindDraft: "Fill draft",
  actionKindGuide: "Guide",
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

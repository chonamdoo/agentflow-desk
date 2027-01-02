import {
  BOT_BROWSER_INTERACT_CAPABILITY,
  BOT_BROWSER_READ_CAPABILITY,
  type BotPinnedSkillWithdrawn,
  type BotRealtimeEvent,
  type BotResultChecklistResponse,
  isBotEnvelope,
  MAX_ATTACHMENTS_PER_MESSAGE,
  type MaterialRef,
  type PatchBotResultChecklistItemRequest,
  type Project,
  type RoomReplyProgress,
  type StopReason,
  type VerifiedScopeReceipt,
  type WorkBoardSnapshot,
  type WorkBoardStreamMessage,
} from "@codeden/contracts";
import { QueryClient, QueryClientContext, useQueries, useQuery } from "@tanstack/react-query";
import { useRouter } from "@tanstack/react-router";
import { ChevronDown, MoreHorizontal, Square, X } from "lucide-react";
import {
  type ClipboardEvent,
  type DragEvent,
  type FormEvent,
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
  type RefObject,
  useCallback,
  useContext,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { flushSync } from "react-dom";
import { toast } from "sonner";
import { ComposerBox, ComposerVoiceButton } from "@/components/composer/composer-box";
import {
  applyDictationToDoc,
  type ComposerDocHistory,
  type ComposerDocument,
  type ComposerSegment,
  createDocHistory,
  insertFilesAtBoundary,
  isNumberableImage,
  pushDocHistory,
  rebuildSegmentsWithChips,
  redoDocHistory,
  removeAttachmentAtomic,
  replaceRangeAtomic,
  resolveDocument,
  serializeSegments,
  triggerSliceAtCaret,
  undoDocHistory,
} from "@/components/composer/composer-document";
import { ComposerSubmitButton, ComposerToolsMenu } from "@/components/composer/composer-frame";
import { ComposerContextToolsButton } from "@/components/composer/context-window";
import { DictationToolbar } from "@/components/composer/dictation-strip";
import { ComposerInlineEditor, setDomSelection } from "@/components/composer/inline-chip-editor";
import { useDictation } from "@/components/composer/use-dictation";
import {
  DictationTargetNotice,
  useDictationTargetNotice,
} from "@/components/composer/voice-button";
import { MaterialDraftBanner } from "@/components/project-materials-panel";
import { StarterOverwriteDialog } from "@/components/starter-overwrite-dialog";
import { Markdown } from "@/components/thread/markdown";
import { WorkingCard, WorkingRoom, type WorkingRoomItem } from "@/components/thread/working-card";
import {
  ActionSheetDialog,
  applyAtMention,
  BotCallCardList,
  type BotMentionCandidate,
  BotMentionPopup,
  Button,
  DecisionRecommendationBadge,
  DecisionRoomCardEvidence,
  EmptyView,
  extractAtMentionQuery,
  filterMentionCandidates,
  isBotCallToolEvent,
  MentionHighlightedText,
  parseBotCallToolEvents,
  parseRoomOwnerCardDecision,
  RowSkeleton,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/design-system";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import {
  ANTI_LOOP_CONDITIONS,
  BOT_COMPUTER_STATES,
  type BotComputerState,
  ROOM_STATES,
  type RoomState,
} from "@/components/ui/fsm";
import { GenUiSurface, normalizeServerGenUiBlock } from "@/components/ui/genui";
import { ScrollToEndPill } from "@/components/ui/scroll-to-end-pill";
import { TurnJumpRail } from "@/components/ui/turn-jump-rail";
import { type CodeDenClient, useOptionalClient } from "@/lib/api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useCommitRoomCardMutation } from "@/lib/decision-queries";
import { useI18n } from "@/lib/i18n";
import { applySuggestionDraftText, getStarterCopy } from "@/lib/new-session-starters";
import {
  isClientDisconnected,
  offlineActionErrorMessage,
  useClientDisconnected,
} from "@/lib/offline-guard";
import {
  type BlockedMaterialSend,
  classifyMaterialApiError,
  formatChecklistErrorMessage,
  getProjectMaterialsCopy,
  type MaterialDraftRef,
  toWireMaterialRef,
} from "@/lib/project-materials";
import { useOptionalSnapshotData } from "@/lib/queries";
import { onBotEvent, onLiveEvent } from "@/lib/realtime";
import { jumpToEnd, observeScrollEnd } from "@/lib/scroll-to-end";
import {
  buildTurnRailLabels,
  extractBotTurnItems,
  extractRoomTurnItems,
  type TurnRailItem,
} from "@/lib/transcript/turn-rail";
import { useRoomProgressMap } from "@/lib/turn-progress";
import { cn } from "@/lib/utils";
import { isViewOnlyReason, VIEW_ONLY_CHANGE_REASON, VIEW_ONLY_SEND_REASON } from "@/lib/view-only";
import { useBotConversationSendStore, useBotSendPending } from "@/stores/bot-conversation-send";
import {
  useBotConversationStopLocked,
  useBotConversationStopStore,
} from "@/stores/bot-conversation-stop";
import { type BotDraftHandle, useBotDraftStore } from "@/stores/bot-drafts";
import { type ComposerAttachment, newSessionDraftKey, useComposerStore } from "@/stores/composer";
import {
  getComposerDraftAuthEpoch,
  useComposerDraftAuthEpoch,
} from "@/stores/composer-draft-storage";
import {
  BOT_SELECTED_PROJECT_STORAGE_KEY,
  draftsLocked,
  useConnectionStore,
} from "@/stores/connection";
import { useNewSessionStore } from "@/stores/new-session";
import { useUiStore } from "@/stores/ui";
import { type BotPinnedSkillsState, fetchBotPinnedSkills } from "../agents/skill-sync-api";
import { BotConnectorBindings } from "../channels/bot-connector-bindings";
import { fetchBotChannelBindings } from "../channels/channels-api";
import { unifiedConnectorsQuery } from "../channels/unified-connectors";
import {
  filesToAttachments,
  MAX_ATTACHMENT_MB,
  MAX_TOTAL_ATTACHMENT_MB,
  toInputAttachments,
} from "../composer/attachments";
import {
  orderSuggestions,
  type Suggestion,
  SuggestionMenu,
  suggestionOptionId,
  suggestionStatus,
} from "../composer/suggestion-menu";
import { applyTrigger, detectTrigger, rankCommands } from "../composer/trigger";
import type { BotAnswerView } from "./bot-answer";
import { BotAvatarEditor } from "./bot-avatar-editor";
import {
  applyWorkBoardSnapshot,
  applyWorkBoardStreamMessage,
  createEmptyWorkBoardProjection,
} from "./bot-board-projection.hot";
import {
  applyBotBrowserScreenshot,
  applyBotBrowserStep,
  applyBotBrowserWall,
  type BotBrowserActivityState,
  BotBrowserCard,
  type BotBrowserPendingApproval,
  createEmptyBotBrowserState,
} from "./bot-browser-card";
import type { BotBrowserWallError } from "./bot-browser-wall-card";
import { BotC10PersonaPanel } from "./bot-c10-persona-panel";
import { type BotCardItem, BotCardView, type CardTicketDispatch } from "./bot-cards";
import {
  BotAvatar,
  BotCharacter,
  deriveBotCharacterState,
  resolveBotAvatarSeed,
} from "./bot-character";
import { useBotChatProgress } from "./bot-chat-progress";
import {
  compareBotChatMessages,
  formatBotChatTimestamp,
  isBotChatRowTerminal,
  resolveBotChatPhaseMeta,
  resolveBotChatSpeaker,
} from "./bot-chat-state";
import { BotDashboardPanel } from "./bot-dashboard-panel";
import { BotDelegateAf, RoomDelegateAf } from "./bot-delegate-af";
import {
  AF_BTN_ACTION,
  AF_BTN_DANGER,
  AF_BTN_SECONDARY,
  AF_SURFACE_WELL,
  StatusGlyph,
  type StatusGlyphKind,
  TONE_VARS,
  ToneBadge,
  type ToneKey,
  tonePillStyle,
  toneSurfaceStyle,
} from "./bot-design-tokens";
import { BotForgottenMemory } from "./bot-forgotten-memory";
import { BotHelpersPanel } from "./bot-helpers-panel";
import { BotKnowledgeFolders } from "./bot-knowledge-folders";
import { BotMemoryPanel } from "./bot-memory-panel";
import { BotMessageMenu, type BotMessageMenuTarget, messageMenuPlace } from "./bot-message-menu";
import { BotMessageSearch, type BotMessageSearchHandle } from "./bot-message-search";
import { BotModelPicker } from "./bot-model-picker";
import { BotDecisionCards, type FindBotMessage } from "./bot-original-message";
import { resolveBotDisplayName, resolveLocalizedPackCopy } from "./bot-pack-copy";
import { useBotStateConfirmations } from "./bot-pause-dialog";
import { BotPermissionQuickEnable } from "./bot-permission-quick-enable";
import { BotPinnedSkillsSection } from "./bot-pinned-skills-section";
import { BotRoutingPanel } from "./bot-routing-panel";
import { sanitizeBotSummaryDisplay } from "./bot-summary-format";
import type { RoutineScheduleMode, WorkflowDefinitionRecordWeb } from "./bot-templates-api";
import { fetchWorkBoardSnapshot } from "./bot-templates-api";
import {
  type BotEffectiveWriteScopeView,
  describeWriteScope,
  WRITE_SCOPE_ROW_LABEL,
} from "./bot-write-scope";
import {
  type BotChatMessageRow,
  type BotGenUiBlockRow,
  type BotModelSelection,
  type BotResultChecklistResult,
  type BotRoomChange,
  type BotRoomMessageRow,
  type BotRunSummaryRow,
  type BotSubagentConfigStatus,
  type BotUpload,
  type BotWriteMode,
  type CommitRoomCardPayload,
  type CommitRoomCardResult,
  checkRoomDelivery,
  commitRoomCard,
  createImprovementReport,
  fetchBotResultChecklist,
  type GetImprovementReportResponse,
  getImprovementReport,
  type ImprovementReport,
  type ImprovementReportSource,
  type PostBotRoomMessagePayload,
  type PostBotRoomMessageResult,
  type PostStopBotRoomResult,
  patchBot,
  patchBotResultChecklistItem,
  postBotRoomMessage,
  postResolveBotBrowserWall,
  type RoomActionKind,
  type RoomActionProposalOption,
  type RoomReplyTarget,
  refuteImprovementCandidate,
  selectImprovementCandidate,
} from "./bots-api";
import { DiagnosticsDrawer } from "./diagnostics-drawer";
import { ReviewAlphaCard } from "./review-alpha-card";
import { RoomExecutionHoldNotice } from "./room-execution-hold";
import { roomRequestId } from "./room-outbox";
import type { PendingRoomRetry, RoomDeliveryLookupOutcome } from "./room-outbox-coordinator";
import { RoomReplyEvidence, RoomReplySummary } from "./room-reply-progress";
import { EndRoomButton, RoomSettings } from "./room-settings";
import { RoutineEditor } from "./routine-editor";
import { StopReasonBanner } from "./stop-reason-banner";
import { useRoomOutbox } from "./use-room-outbox";
import { WorkflowBuilder } from "./workflow-builder";

export type BotInspectorTab = "overview" | "permissions" | "history";

const fallbackChecklistQueryClient = new QueryClient({
  defaultOptions: { queries: { retry: false } },
});

type ChecklistFailure = Extract<BotResultChecklistResult, { readonly ok: false }>;

interface ChecklistToggle {
  readonly stateKey: string;
  readonly itemId: string;
  readonly checked: boolean;
  readonly failure: ChecklistFailure | null;
}

interface ChecklistServerState {
  readonly checklist: BotResultChecklistResponse | null;
  readonly failure: ChecklistFailure | null;
}

const BOT_ONBOARDING_DISMISSED_STORAGE_KEY = "afdesk.bot-onboarding-dismissed";
const BOT_PROJECT_NONE_VALUE = "__none__";
const EMPTY_BOT_PROJECTS: readonly Project[] = [];

function readSelectedBotProjectIds(): Readonly<Record<string, string>> {
  try {
    const raw = globalThis.sessionStorage?.getItem(BOT_SELECTED_PROJECT_STORAGE_KEY);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    const out: Record<string, string> = {};
    for (const [key, value] of Object.entries(parsed)) {
      if (key.length > 0 && typeof value === "string") {
        out[key] = value;
      }
    }
    return out;
  } catch {
    return {};
  }
}

function writeSelectedBotProjectIds(map: Readonly<Record<string, string>>): void {
  try {
    globalThis.sessionStorage?.setItem(BOT_SELECTED_PROJECT_STORAGE_KEY, JSON.stringify(map));
  } catch {
    return;
  }
}

function readDismissedOnboardingBotIds(): Readonly<Record<string, true>> {
  try {
    const raw = globalThis.sessionStorage?.getItem(BOT_ONBOARDING_DISMISSED_STORAGE_KEY);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return {};
    const out: Record<string, true> = {};
    for (const item of parsed) {
      if (typeof item === "string" && item.length > 0) {
        out[item] = true;
      }
    }
    return out;
  } catch {
    return {};
  }
}

function writeDismissedOnboardingBotIds(map: Readonly<Record<string, true>>): void {
  try {
    globalThis.sessionStorage?.setItem(
      BOT_ONBOARDING_DISMISSED_STORAGE_KEY,
      JSON.stringify(Object.keys(map)),
    );
  } catch {
    return;
  }
}

const BOT_CAPABILITIES_CHANGED_MESSAGE =
  "다른 화면에서 이 봇의 권한이 바뀌어 저장하지 않았어요. 최신 값을 다시 불러와요. 확인한 뒤 다시 눌러 주세요.";

let nextChecklistScope = 0;

const botResultChecklistKey = (scope: number, botId: string, blockId: string) =>
  ["bot-result-checklist", scope, botId, blockId] as const;

const isUncertainFailure = ({ statusCode }: ChecklistFailure) =>
  statusCode === undefined || statusCode >= 500;

function withoutConfirmedToggles(
  toggles: readonly ChecklistToggle[],
  stateKey: string,
  checklist: BotResultChecklistResponse | null | undefined,
): readonly ChecklistToggle[] {
  const checkedByItem = new Map(checklist?.items.map((item) => [item.itemId, item.checked]));
  const remaining = toggles.filter(
    (toggle) =>
      toggle.stateKey !== stateKey ||
      !toggle.failure ||
      !isUncertainFailure(toggle.failure) ||
      checkedByItem.get(toggle.itemId) !== toggle.checked,
  );
  return remaining.length === toggles.length ? toggles : remaining;
}

function mergeSavedChecklist(
  current: BotResultChecklistResponse | null | undefined,
  saved: BotResultChecklistResponse,
  savedItemId: string,
): BotResultChecklistResponse {
  if (!current) return saved;
  const itemsById = new Map(current.items.map((item) => [item.itemId, item]));
  for (const item of saved.items) {
    const known = itemsById.get(item.itemId);
    if (
      !known ||
      item.itemId === savedItemId ||
      Date.parse(item.updatedAt) > Date.parse(known.updatedAt)
    ) {
      itemsById.set(item.itemId, item);
    }
  }
  return { ...saved, items: [...itemsById.values()] };
}

export interface LiveComputerFrame {
  readonly seq?: number;
  readonly botId: string;
  readonly timestamp: number;
  readonly url?: string | null;
  readonly mimeType?: string;
  readonly previewUrl?: string | null;
  readonly width?: number;
  readonly height?: number;
  readonly redacted?: boolean;
  readonly arbiterOwner?: string | null;
}

export interface GuaranteeGradeBadgeInfo {
  readonly grade: string;
  readonly containment: string;
  readonly labelKo: string;
}

export interface FirstChatProposalItem {
  readonly templateId: string;
  readonly routineId: string;
  readonly title: string;
  readonly promptMd: string;
  readonly cron: string;
  readonly scheduleMode: "daily" | "weekly" | "interval" | "off" | "first_chat";
  readonly timeOfDay: string;
  readonly daysOfWeek: readonly string[];
  readonly summaryKo: string;
  readonly accepted: boolean;
}

export interface BotRosterItem {
  avatarSeed?: string | null;
  botId: string;
  name: string;
  role: string;
  originTemplateId?: string | null;
  projectId?: string | null;
  isPrimary: boolean;
  roomEligible?: boolean;
  status: "idle" | "thinking" | "browsing" | "waiting" | "delegating" | "paused";
  autonomyLevel: 0 | 1 | 2 | 3;
  writeMode?: BotWriteMode;
  effectiveWriteScope?: BotEffectiveWriteScopeView;
  subagentConfigStatus?: BotSubagentConfigStatus;
  soulSha256: string;
  answer?: BotAnswerView;
  modelLabel: string;
  harnessLabel: string;
  instructionsMd?: string | null;
  guaranteeGrade?: GuaranteeGradeBadgeInfo | null;
  activeStopReason?: StopReason | null;
  reviewReceipt?: VerifiedScopeReceipt | null;
  firstChatProposal?: FirstChatProposalItem | null;
  currentRunId?: string | null;
  ephemeralSessions: Array<{ sessionId: string; title: string }>;
  computerState: "idle" | "bot_control" | "wall_wait" | "human_control";
  memoryNotes: Array<{
    noteId: string;
    title: string;
    provenance: "owner" | "verified" | "bot_proposed" | "external";
    status: "active" | "pending" | "quarantined" | "expired" | "unknown";
    expiresAt?: string;
  }>;
  guards: Array<{ actionClass: string; mode: string }>;
  capabilities: Array<{ capability: string; granted: boolean; scopeJson?: string }>;
  routines: Array<{
    routineId: string;
    name: string;
    triggerKind: string;
    paused: boolean;
    promptMd?: string;
    scheduleMode?: RoutineScheduleMode;
    timezone?: string;
    timeOfDay?: string;
    daysOfWeek?: readonly string[];
    dayOfMonth?: number;
    intervalMinutes?: number;
    intervalHours?: number;
    missedPolicy?: "skip" | "run_once_on_wake" | "catch_up";
    maxCatchUp?: number;
    overlapPolicy?: "skip" | "queue" | "run_anyway";
    quietHours?: {
      readonly start: string;
      readonly end: string;
      readonly timezone?: string;
    } | null;
    critical?: boolean;
    workflowId?: string | null;
    nextRunAtMs?: number | null;
    cron?: string | null;
  }>;
  deliverables: Array<{
    artifactId: string;
    filename: string;
    receiptStatus: "sealed" | "pending_signoff" | "failed";
  }>;
  vaultCredentialRefs: Array<{ refId: string; label: string; scopeHost: string }>;
  usageSummary: {
    tokens24h: number | null;
    costUsd24h: number | null;
    detectorAlert?: string | null;
  };
  skills?: ReadonlyArray<{
    skillId: string;
    name: string;
    description?: string;
    argumentHint?: string;
  }>;
}

export type BotRoomChainStatus =
  | "idle"
  | "running"
  | "completed"
  | "halted"
  | "archived"
  | "halted_loop";

export type RoomOwnerCardKind = "ask_owner" | "halted_loop" | "halted_budget" | "action_proposal";

export type RoomOwnerCardStatus = "pending" | "committed" | "dismissed" | "expired";

export interface RoomOwnerCard {
  readonly cardId: string;
  readonly kind: RoomOwnerCardKind | string;
  readonly roomId: string;
  readonly chainId: string;
  readonly reason: string;
  readonly botId?: string | null;
  readonly prompt?: string | null;
  readonly status?: RoomOwnerCardStatus | string | null;
  readonly optionsJson?: string | null;
  readonly evidenceJson?: string | Record<string, unknown> | null;
  readonly expiresAt?: number | null;
  readonly committedAction?: string | null;
  readonly committedRef?: string | null;
  readonly createdAt: number;
  readonly seqOrder: number;
}

export interface BotRoomSummary {
  roomId: string;
  roomSendScope?: string;
  name: string;
  memberCount: number;
  members?: readonly string[];
  coordinatorBotId?: string;
  turnOwner?: string;
  activeChainStatus: BotRoomChainStatus;
  turnSeq?: number;
  haltReason?: string;
  pipelineMaxHops?: number;
  taint?: 0 | 1;
  state?: string;
  activeChainTokensUsed?: number;
  activeChainTokenBudget?: number;
  chainTokenBudget?: number;
  ownerCards?: readonly RoomOwnerCard[];
  ownerCardsParseError?: string | null;
  messages?: readonly BotRoomMessageRow[];
  replyProgress?: RoomReplyProgress;
  workspacePath?: string | null;
  workspaceLabel?: string | null;
}

export interface WorkspaceLinkItem {
  id: string;
  name: string;
  kind: "studio" | "af_project";
  categoryLabel: string;
  updatedAt: string;
}

export interface BotWorkspaceProps {
  bots: BotRosterItem[];
  rooms: BotRoomSummary[];
  needsYouCards: BotCardItem[];
  studios: WorkspaceLinkItem[];
  afProjects: WorkspaceLinkItem[];
  onDispatchTicket: (ticket: CardTicketDispatch) => void;
  readonly settlingApprovalIds?: readonly string[];
  onTakeControl?: (botId: string) => void;
  onHandBackControl?: (botId: string) => void;
  onAutonomyChange?: (botId: string, level: 0 | 1 | 2 | 3) => void;
  onWriteModeChange?: (botId: string, writeMode: BotWriteMode) => void;
  onSubscribeComputerFrames?: (botId: string) => () => void;
  selectedBotId?: string;
  onSelectBot?: (botId: string) => void;
  selectedRoomId?: string | null;
  onSelectRoom?: (roomId: string | null) => void;
  liveComputerFrame?: LiveComputerFrame | null;
  liveComputerConnected?: boolean;
  onToggleBotState?: (botId: string, nextState: "active" | "paused") => void;
  readonly onStopBotConversation?: (botId: string, conversationId: string) => Promise<boolean>;
  onDeleteBot?: (botId: string) => void;
  readonly focusBotTrigger?: number;
  readonly initialOpenSettings?: boolean;
  readonly onInitialSettingsConsumed?: () => void;
  readonly botRuns?: readonly BotRunSummaryRow[];
  readonly botMessages?: readonly BotChatMessageRow[];
  readonly hasOlderMessages?: boolean;
  readonly loadingOlderMessages?: boolean;
  readonly onLoadOlderMessages?: () => void;
  readonly onFindBotMessage?: FindBotMessage;
  readonly streamingChatMessage?: {
    readonly messageId: string;
    readonly conversationId?: string;
    readonly content: string;
    readonly startedAt?: number;
  } | null;
  readonly roomWorkingItems?: readonly WorkingRoomItem[];
  readonly onStopRoom?: (roomId: string, turnSeq?: number) => void;
  readonly onChangeRoom?: (roomId: string, change: BotRoomChange) => Promise<PostStopBotRoomResult>;
  readonly onEndRoom?: (roomId: string) => Promise<PostStopBotRoomResult>;
  readonly genUiBlocks?: readonly BotGenUiBlockRow[];
  readonly activeConversationId?: string | null;
  readonly onSubmitGenUiForm?: (
    botId: string,
    blockId: string,
    values: Record<string, string>,
  ) => Promise<void> | void;
  readonly onLoadResultChecklist?: (
    botId: string,
    blockId: string,
    signal?: AbortSignal,
  ) => Promise<BotResultChecklistResult>;
  readonly onToggleResultChecklistItem?: (
    botId: string,
    blockId: string,
    itemId: string,
    body: PatchBotResultChecklistItemRequest,
  ) => Promise<BotResultChecklistResult>;
  readonly botMaterialRef?: MaterialDraftRef | null;
  readonly onChangeBotMaterialRef?: (material: MaterialDraftRef | null) => void;
  readonly roomMaterialRef?: MaterialDraftRef | null;
  readonly onChangeRoomMaterialRef?: (material: MaterialDraftRef | null) => void;
  readonly runBusy?: boolean;
  readonly estopActive?: boolean;
  readonly onRunBot?: (
    botId: string,
    prompt: string,
    projectId?: string,
    materialRef?: MaterialRef,
    upload?: BotUpload,
    modelSelection?: BotModelSelection | null,
  ) => unknown;
  readonly onToggleRoutine?: (
    botId: string,
    routineId: string,
    paused: boolean,
  ) => void | Promise<string | null | undefined>;
  readonly onOpenCreateBot?: () => void;
  readonly boardCount?: number;
  readonly onOpenBoard?: () => void;
  readonly boardSnapshot?: WorkBoardSnapshot | null;
  readonly boardStreamMessage?: WorkBoardStreamMessage | null;
  readonly onSubscribeBoardStream?: (
    onMessage: (msg: WorkBoardStreamMessage) => void,
  ) => () => void;
  readonly guaranteeGrade?: GuaranteeGradeBadgeInfo | null;
  readonly estopEpoch?: number;
  readonly activeStopReason?: StopReason | null;
  readonly reviewReceipt?: VerifiedScopeReceipt | null;
  readonly onAcceptFirstChatProposal?: (botId: string, templateId: string) => void;
  readonly onRefreshWorkspace?: () => void;
  readonly listProjectSlashCommands?: CodeDenClient["listProjectSlashCommands"];
  readonly browserStatesByBotId?: Readonly<Record<string, BotBrowserActivityState>>;
  readonly onUpdateBotCapabilities?: (
    botId: string,
    capabilities: ReadonlyArray<{ readonly capability: string; readonly scopeJson?: string }>,
  ) => Promise<void> | void;
  readonly onResolveBrowserWall?: (
    botId: string,
    action: "finish" | "abort",
    runId?: string | null,
  ) => Promise<void> | void;
  readonly onCommitRoomCard?: (
    roomId: string,
    cardId: string,
    payload?: CommitRoomCardPayload,
  ) => Promise<CommitRoomCardResult>;
  readonly onSendRoomMessage?: (
    roomId: string,
    payload: PostBotRoomMessagePayload,
  ) => Promise<PostBotRoomMessageResult>;
  readonly onRefreshRoom?: (roomId: string) => void;
  readonly onRecheckRoomDelivery?: (
    roomId: string,
    clientMessageId: string,
  ) => Promise<RoomDeliveryLookupOutcome>;
  readonly loading?: boolean;
  readonly loadError?: string | null;
  readonly retrying?: boolean;
  readonly onRetryLoad?: () => void;
  readonly onBeforeOpenOverlay?: (afterClose?: () => void) => void;
  readonly searchReturnFocusRef?: RefObject<HTMLElement | null>;
  readonly renderBotChrome?: (args: {
    readonly header: ReactNode;
    readonly headerSearch?: ReactNode;
    readonly botMenuItems: ReactNode;
    readonly botSearchOpen?: boolean;
    readonly thread: ReactNode;
    readonly rail?: ReactNode;
    readonly composer: ReactNode;
    readonly inspector: ReactNode;
    readonly inspectorOpen: boolean;
  }) => ReactNode;
  readonly onOpenCodingSessionPrefill?: (prefill: {
    readonly projectId: string | null;
    readonly task: string;
    readonly branchName: string;
    readonly defaultBranch?: string | null;
  }) => void;
}

const INSPECTOR_TABS: ReadonlyArray<{ id: BotInspectorTab; label: string }> = [
  { id: "overview", label: "설정" },
  { id: "permissions", label: "확인 기준" },
  { id: "history", label: "기록" },
];

const BOT_COMPUTER_STATE_ORDER: readonly BotComputerState[] = [
  "BLOCKED_RECOVERY",
  "AUTONOMOUS",
  "WAITING_HUMAN_WALL",
  "WAITING_APPROVAL",
  "HUMAN_CONTROL",
  "HANDBACK_VERIFIED",
];

const ROOM_STATE_ORDER: readonly RoomState[] = [
  "IDLE",
  "ROUTING",
  "TURN_ACTIVE",
  "AWAITING_OWNER",
  "HALTED_LOOP",
  "HALTED_BUDGET",
  "ESTOPPED",
];

const ENDED_RUN_STATES: ReadonlySet<string> = new Set(["DONE", "FAILED", "CANCELLED", "ESTOPPED"]);

function mapComputerStateToFsm(state: BotRosterItem["computerState"]): BotComputerState {
  if (state === "bot_control") return "AUTONOMOUS";
  if (state === "wall_wait") return "WAITING_HUMAN_WALL";
  if (state === "human_control") return "HUMAN_CONTROL";
  return "HANDBACK_VERIFIED";
}

export function isBudgetHaltedRoom(
  room: Pick<BotRoomSummary, "activeChainStatus" | "state">,
): boolean {
  return room.state?.trim().toUpperCase() === "HALTED_BUDGET";
}

export function isHaltedRoom(room: Pick<BotRoomSummary, "activeChainStatus" | "state">): boolean {
  if (room.activeChainStatus === "halted" || room.activeChainStatus === "halted_loop") {
    return true;
  }
  const normalizedState = room.state?.trim().toUpperCase() ?? "";
  return (
    normalizedState === "HALTED_LOOP" ||
    normalizedState === "HALTED_BUDGET" ||
    normalizedState === "ESTOPPED" ||
    normalizedState === "HALTED"
  );
}

function matchesRoomAttachments(
  draft: ComposerAttachment[],
  sent: NonNullable<PostBotRoomMessagePayload["attachments"]>,
) {
  return (
    draft.length === sent.length &&
    toInputAttachments(draft).every((item, index) => {
      const other = sent[index];
      return (
        item.type === other?.type &&
        item.name === other.name &&
        item.mediaType === other.mediaType &&
        ((!item.source && !other.source) ||
          (item.source?.type === "base64" &&
            other.source?.type === "base64" &&
            item.source.data === other.source.data)) &&
        (item.type !== "file" || (other.type === "file" && item.path === other.path))
      );
    })
  );
}

function roomComposerMode(room: BotRoomSummary): "send" | "resume" | "blocked" {
  const state = room.state?.trim().toUpperCase();
  if (state === "HALTED_BUDGET" || state === "HALTED_LOOP") {
    return room.turnSeq === undefined ? "blocked" : "resume";
  }
  return state === "ARCHIVED" || isHaltedRoom(room) ? "blocked" : "send";
}

export function mapRoomStatusToFsm(status: BotRoomChainStatus, state?: string): RoomState {
  const normalizedState = state?.trim().toUpperCase() ?? "";
  if (normalizedState === "HALTED_BUDGET") return "HALTED_BUDGET";
  if (normalizedState === "HALTED_LOOP") return "HALTED_LOOP";
  if (normalizedState === "ESTOPPED") return "ESTOPPED";
  if (normalizedState === "AWAITING_OWNER") return "AWAITING_OWNER";
  if (normalizedState === "ROUTING") return "ROUTING";
  if (normalizedState === "TURN_ACTIVE") return "TURN_ACTIVE";
  if (status === "running") return "TURN_ACTIVE";
  if (status === "halted" || status === "halted_loop") return "HALTED_LOOP";
  return "IDLE";
}

function usageCostLabel(costUsd: number | null): string {
  return costUsd === null ? "—" : `$${costUsd.toFixed(2)}`;
}

function formatBotStatusKo(status: BotRosterItem["status"]): string {
  switch (status) {
    case "thinking":
      return "작업 중";
    case "browsing":
      return "화면 확인 중";
    case "waiting":
      return "확인 대기";
    case "delegating":
      return "협업 중";
    case "paused":
      return "멈춤";
    default:
      return "대기";
  }
}

interface BotSlashEntry {
  readonly skillId?: string;
  readonly name: string;
  readonly description: string;
  readonly kind: "command" | "skill";
  readonly argumentHint?: string;
  readonly pinned?: boolean;
  readonly version?: string | null;
  readonly origin?: string;
  readonly withdrawn?: BotPinnedSkillWithdrawn | null;
}

const BOT_WORKSPACE_COMMANDS: ReadonlyArray<BotSlashEntry> = [
  {
    name: "status",
    description: "봇의 현재 상태와 최근 실행 요약을 확인합니다",
    kind: "command",
  },
  {
    name: "skills",
    description: "현재 봇에서 사용할 수 있는 스킬 목록을 확인합니다",
    kind: "command",
  },
];

function canEditBotPrompt(epoch: number) {
  return epoch === getComposerDraftAuthEpoch() && !draftsLocked(useConnectionStore.getState());
}

function ActiveComposerVoiceSlot({
  enabled,
  hiddenByInspector = false,
  baseText,
  draftKey,
  epoch,
  onText,
  busy,
  stopWork,
  stopping,
  onVoiceSend,
  children,
}: {
  enabled: boolean;
  hiddenByInspector?: boolean;
  baseText: string;
  draftKey: string;
  epoch: number;
  onText: (text: string, previous: string) => boolean;
  busy?: boolean;
  stopWork?: () => void;
  stopping?: boolean;
  onVoiceSend?: () => void;
  children: (voice: {
    active: boolean;
    toolbar: ReactNode;
    button: ReactNode;
    notice: ReactNode;
  }) => ReactNode;
}) {
  const dictationLanguage = useOptionalSnapshotData(
    (s) => s.settings.voice.dictation.language,
    null,
  );
  const dictation = useDictation({
    baseText,
    draftKey,
    epoch,
    enabled,
    allowStart: !hiddenByInspector,
    onText,
    language: dictationLanguage,
  });
  const active = dictation.phase !== "idle";
  const isListening = dictation.phase === "listening";
  const stopDictationRef = useRef(dictation.stop);
  stopDictationRef.current = dictation.stop;
  const requested = useRef<{ draftKey: string; epoch: number; text: string } | null>(null);
  useLayoutEffect(() => {
    if (hiddenByInspector && isListening) {
      stopDictationRef.current();
    }
    const request = requested.current;
    if (!request) return;
    if (
      busy ||
      !enabled ||
      hiddenByInspector ||
      !onVoiceSend ||
      request.epoch !== epoch ||
      request.draftKey !== draftKey
    ) {
      requested.current = null;
      return;
    }
    if (active) return;
    requested.current = null;
    if (
      request.text !== baseText ||
      getComposerDraftAuthEpoch() !== epoch ||
      draftsLocked(useConnectionStore.getState()) ||
      useConnectionStore.getState().viewOnly
    )
      return;
    onVoiceSend();
  }, [
    active,
    baseText,
    busy,
    draftKey,
    enabled,
    epoch,
    hiddenByInspector,
    isListening,
    onVoiceSend,
  ]);

  const inputBlocked = !enabled || hiddenByInspector;
  const targetNotice = useDictationTargetNotice(
    !inputBlocked && !active && dictation.engine.supported,
  );

  const toolbar = (
    <DictationToolbar
      dictation={dictation}
      busy={busy}
      stopWork={stopWork}
      stopping={stopping}
      send={
        !inputBlocked && onVoiceSend && !busy
          ? () =>
              dictation.stop((text) => {
                requested.current = { draftKey, epoch, text };
              })
          : undefined
      }
    />
  );

  const button = <ComposerVoiceButton dictation={dictation} disabled={inputBlocked} />;
  const notice = targetNotice?.warning ? <DictationTargetNotice notice={targetNotice} /> : null;

  return <>{children({ active, toolbar, button, notice })}</>;
}

function ComposerVoiceSlot(props: Parameters<typeof ActiveComposerVoiceSlot>[0]) {
  const hasQueryClient = Boolean(useContext(QueryClientContext));
  const hasClient = Boolean(useOptionalClient());
  if (!hasQueryClient || !hasClient) {
    return <>{props.children({ active: false, toolbar: null, button: null, notice: null })}</>;
  }
  return <ActiveComposerVoiceSlot {...props} />;
}

function isPausedAllowedLocalCommand(prompt: string): boolean {
  const token = prompt.trim().split(/\s+/, 1)[0]?.toLowerCase() ?? "";
  return token === "/status" || token === "/skills";
}

const WIDE_DESKTOP_QUERY = "(min-width: 1024px)";

function isWideDesktopViewport(): boolean {
  if (
    typeof globalThis.window === "undefined" ||
    typeof globalThis.window.matchMedia !== "function"
  ) {
    return true;
  }
  return globalThis.window.matchMedia(WIDE_DESKTOP_QUERY).matches;
}

function subscribeWideDesktopViewport(onChange: () => void): () => void {
  if (typeof globalThis.window === "undefined") {
    return () => {};
  }
  const media =
    typeof globalThis.window.matchMedia === "function"
      ? globalThis.window.matchMedia(WIDE_DESKTOP_QUERY)
      : null;
  media?.addEventListener?.("change", onChange);
  globalThis.window.addEventListener("resize", onChange);
  return () => {
    media?.removeEventListener?.("change", onChange);
    globalThis.window.removeEventListener("resize", onChange);
  };
}

const BOT_BUILTIN_SKILLS: ReadonlyArray<BotSlashEntry> = [
  {
    name: "status-brief",
    description:
      "현재 저장소, 실행 상태, 미확인 항목을 읽기 전용으로 요약해 브리핑 초안을 작성합니다.",
    kind: "skill",
  },
  {
    name: "pr-review-checklist",
    description: "PR 변경분과 테스트 근거를 점검해 읽기 전용 리뷰 체크리스트 초안을 작성합니다.",
    kind: "skill",
  },
];

interface AutonomyModeMeta {
  readonly level: 0 | 1 | 2 | 3;
  readonly title: string;
  readonly short: string;
  readonly badge: string;
  readonly description: string;
}

const AUTONOMY_MODE_MAP: Record<0 | 1 | 2 | 3, AutonomyModeMeta> = {
  0: {
    level: 0,
    title: "매번 확인",
    short: "매번 확인",
    badge: "매번 확인",
    description: "외부 발송·변경 작업을 실행하기 전에 매번 확인합니다.",
  },
  1: {
    level: 1,
    title: "위험할 때만 확인",
    short: "위험할 때만 확인",
    badge: "위험할 때만 확인",
    description: "조회·조사·초안 작성은 바로 실행하고, 외부 전송과 변경만 확인합니다.",
  },
  2: {
    level: 2,
    title: "바로 실행",
    short: "바로 실행",
    badge: "바로 실행",
    description: "허용된 범위의 작업을 확인 없이 바로 실행합니다.",
  },
  3: {
    level: 3,
    title: "맡김 — 위험한 것만 물어봄",
    short: "맡김",
    badge: "위험한 것만 물어봄",
    description:
      "돈·삭제·자격 증명만 남기고 알아서 합니다. 허용된 외부 발송과 프로젝트 작업 맡기기까지 바로 실행합니다.",
  },
};

const PRIMARY_APPROVAL_MODES: ReadonlyArray<AutonomyModeMeta> = [
  AUTONOMY_MODE_MAP[0],
  AUTONOMY_MODE_MAP[1],
  AUTONOMY_MODE_MAP[2],
];

const BOT_WRITE_MODES: ReadonlyArray<{
  readonly mode: BotWriteMode;
  readonly title: string;
  readonly description: string;
}> = [
  {
    mode: "read_only",
    title: "읽기 전용",
    description: "파일을 읽고 분석·초안만 작성하며 폴더 내용을 변경하지 않습니다.",
  },
  {
    mode: "workspace_write",
    title: "작업 폴더 수정",
    description:
      "전용 작업 폴더 안에서 파일을 만들고 수정합니다. 프로젝트 저장소 안에서는 읽기 전용입니다.",
  },
];

const COMPUTER_STATE_META: Record<
  BotRosterItem["computerState"],
  { tone: ToneKey; label: string; owner: "bot" | "human" | "system" | "none" }
> = {
  idle: { tone: "idle", label: "대기", owner: "none" },
  bot_control: { tone: "running", label: "봇 조작 중", owner: "bot" },
  wall_wait: { tone: "needs", label: "확인 대기", owner: "none" },
  human_control: { tone: "human", label: "직접 제어 중", owner: "human" },
};

const CONTROL_OWNERS: ReadonlyArray<{
  readonly id: "bot" | "human" | "system" | "none";
  readonly label: string;
  readonly tone: ToneKey;
  readonly note: string;
}> = [
  { id: "bot", label: "봇", tone: "running", note: "도구·화면 열림" },
  { id: "human", label: "사람", tone: "human", note: "봇 관측 차단" },
  { id: "system", label: "시스템", tone: "refusal", note: "민감 정보 입력 보호" },
  { id: "none", label: "잠금", tone: "failed", note: "안전 차단 대기" },
];

const ROOM_CHAIN_META: Record<
  BotRoomChainStatus,
  { tone: ToneKey; label: string; glyph: "idle" | "working" | "blocked" | "done" }
> = {
  idle: { tone: "idle", label: "대기", glyph: "idle" },
  running: { tone: "running", label: "대화 중", glyph: "working" },
  completed: { tone: "done", label: "완료", glyph: "done" },
  halted: { tone: "taint", label: "중단됨", glyph: "blocked" },
  halted_loop: { tone: "taint", label: "반복 중단", glyph: "blocked" },
  archived: { tone: "idle", label: "보관됨", glyph: "idle" },
};

export function resolveRoomChainMeta(
  room: Pick<BotRoomSummary, "activeChainStatus" | "state" | "haltReason">,
): {
  tone: ToneKey;
  label: string;
  glyph: "idle" | "working" | "blocked" | "done";
} {
  const normalizedState = room.state?.trim().toUpperCase() ?? "";
  if (normalizedState === "HALTED_BUDGET") {
    return { tone: "taint", label: "예산 중단", glyph: "blocked" };
  }
  if (normalizedState === "HALTED_LOOP") {
    if (room.haltReason === "manual_halt")
      return { tone: "idle", label: "직접 멈춤", glyph: "idle" };
    return { tone: "taint", label: "반복 중단", glyph: "blocked" };
  }
  if (normalizedState === "ESTOPPED") {
    return { tone: "failed", label: "전체 정지", glyph: "blocked" };
  }
  if (normalizedState === "AWAITING_OWNER") {
    return { tone: "needs", label: "확인 필요", glyph: "working" };
  }
  return ROOM_CHAIN_META[room.activeChainStatus] ?? ROOM_CHAIN_META.idle;
}

export function formatOwnerCardKindKo(kind: string): string {
  switch (kind) {
    case "ask_owner":
      return "확인 요청";
    case "halted_loop":
      return "반복 중단";
    case "halted_budget":
      return "예산 중단";
    case "action_proposal":
      return "다음 작업 제안";
    default:
      return "그룹 알림";
  }
}

export function formatOwnerCardSettledSummaryKo(
  card: Pick<RoomOwnerCard, "status" | "expiresAt" | "committedAction">,
  nowMs: number = Date.now(),
): string | null {
  const statusMeta = formatOwnerCardStatusKo(card, nowMs);
  if (!statusMeta.settled) return null;
  switch (card.committedAction?.trim().toLowerCase()) {
    case "save_research_artifact":
      return "문서 저장 완료";
    case "generate_wireframe_preview":
      return "프리뷰 생성 완료";
    case "start_coding_new_branch":
      return "새 브랜치 작업 준비됨";
    case "create_new_project":
      return "새 프로젝트 준비됨";
    case "continue_with_bot":
      return "1:1 대화로 이어감";
    case "dismiss":
      return "취소됨";
    default:
      return statusMeta.label;
  }
}

export function formatOwnerCardStatusKo(
  card: Pick<RoomOwnerCard, "status" | "expiresAt">,
  nowMs: number = Date.now(),
): { label: string; tone: ToneKey; settled: boolean } {
  const normalized = card.status?.trim().toLowerCase() ?? "pending";
  if (normalized === "committed") {
    return { label: "실행됨", tone: "done", settled: true };
  }
  if (normalized === "dismissed") {
    return { label: "취소됨", tone: "idle", settled: true };
  }
  if (normalized === "expired") {
    return { label: "만료됨", tone: "refusal", settled: true };
  }
  if (typeof card.expiresAt === "number" && card.expiresAt > 0) {
    const expiresMs = card.expiresAt < 10_000_000_000 ? card.expiresAt * 1000 : card.expiresAt;
    if (nowMs >= expiresMs) {
      return { label: "만료됨", tone: "refusal", settled: true };
    }
  }
  return { label: "대기 중", tone: "needs", settled: false };
}

const VALID_ROOM_ACTION_KINDS = new Set<RoomActionKind>([
  "save_research_artifact",
  "generate_wireframe_preview",
  "start_coding_new_branch",
  "create_new_project",
  "continue_with_bot",
  "dismiss",
]);

export function formatRoomActionKindLabelKo(actionKind: RoomActionKind | string): string {
  switch (actionKind.trim().toLowerCase()) {
    case "save_research_artifact":
      return "시장조사 문서 저장";
    case "generate_wireframe_preview":
      return "와이어프레임 프리뷰 생성";
    case "start_coding_new_branch":
      return "기존 프로젝트 새 브랜치로 코딩 시작";
    case "create_new_project":
      return "새 프로젝트 만들기";
    case "continue_with_bot":
      return "담당 봇 1:1로 이어가기";
    case "dismiss":
      return "닫기";
    default:
      return actionKind;
  }
}

export function parseRoomOwnerCardOptions(
  card: Pick<RoomOwnerCard, "optionsJson">,
): RoomActionProposalOption[] {
  const raw = card.optionsJson;
  if (!raw) return [];
  let decoded: unknown = raw;
  if (typeof raw === "string") {
    try {
      decoded = JSON.parse(raw);
    } catch {
      return [];
    }
  }
  const items = Array.isArray(decoded)
    ? decoded
    : decoded &&
        typeof decoded === "object" &&
        Array.isArray((decoded as { options?: unknown }).options)
      ? (decoded as { options: unknown[] }).options
      : [];
  const parsed: RoomActionProposalOption[] = [];
  for (let idx = 0; idx < items.length; idx += 1) {
    const item = items[idx];
    if (!item || typeof item !== "object" || Array.isArray(item)) continue;
    const obj = item as Record<string, unknown>;
    const rawKind =
      typeof obj.actionKind === "string"
        ? obj.actionKind
        : typeof obj.action_kind === "string"
          ? obj.action_kind
          : typeof obj.action === "string"
            ? obj.action
            : typeof obj.kind === "string"
              ? obj.kind
              : "";
    const normalizedKind = rawKind.trim().toLowerCase() as RoomActionKind;
    if (!VALID_ROOM_ACTION_KINDS.has(normalizedKind)) continue;
    const rawOptionId =
      typeof obj.optionId === "string"
        ? obj.optionId
        : typeof obj.option_id === "string"
          ? obj.option_id
          : typeof obj.id === "string"
            ? obj.id
            : "";
    const optionId = rawOptionId.trim() || `opt-${normalizedKind}-${idx}`;
    const rawLabel =
      typeof obj.label === "string" ? obj.label : typeof obj.title === "string" ? obj.title : "";
    const label = rawLabel.trim() || formatRoomActionKindLabelKo(normalizedKind);
    const rawDescription =
      typeof obj.description === "string"
        ? obj.description
        : typeof obj.subtitle === "string"
          ? obj.subtitle
          : typeof obj.detail === "string"
            ? obj.detail
            : "";
    const description = rawDescription.trim() || undefined;
    const params =
      obj.params && typeof obj.params === "object" && !Array.isArray(obj.params)
        ? (obj.params as Record<string, unknown>)
        : undefined;
    parsed.push({
      optionId,
      actionKind: normalizedKind,
      label,
      ...(description ? { description } : {}),
      ...(params ? { params } : {}),
    });
  }
  return parsed;
}

export function formatRoomReplyTargetLabel(
  target: RoomReplyTarget | null,
  members: ReadonlyArray<{ readonly botId: string; readonly name: string }>,
  bots: readonly BotRosterItem[],
): string {
  if (!target) return "답장: 자동";
  if (target.mode === "all") return "답장: 모든 봇";
  const matched =
    members.find((m) => m.botId === target.botId)?.name ??
    bots.find((b) => b.botId === target.botId)?.name ??
    target.botId;
  return `답장: ${matched}`;
}

export function formatRoomDurationKo(durationMs?: number | null): string | null {
  if (typeof durationMs !== "number" || !Number.isFinite(durationMs) || durationMs <= 0) {
    return null;
  }
  const seconds = Math.max(1, Math.round(durationMs / 1000));
  return `${seconds}s 작업 완료`;
}

export function resolveRoomWorkspaceLabel(
  room: Pick<BotRoomSummary, "workspaceLabel" | "workspacePath">,
): string | null {
  const direct = room.workspaceLabel?.trim();
  if (direct) return direct;
  const rawPath = room.workspacePath?.trim();
  if (!rawPath) return null;
  const parts = rawPath.split(/[/\\]+/).filter((seg) => seg.length > 0);
  return parts[parts.length - 1] ?? null;
}

function roomHasExecutionHold(room: BotRoomSummary, clientMessageId: string | undefined) {
  return Boolean(
    room.roomSendScope &&
      clientMessageId &&
      room.messages?.some(
        (message) =>
          message.roomId === room.roomId &&
          message.executionHold?.clientMessageId === clientMessageId,
      ),
  );
}

function isUserRoomMessage(msg: Pick<BotRoomMessageRow, "senderRole">): boolean {
  const normalized = msg.senderRole.trim().toLowerCase();
  return normalized === "user" || normalized === "owner";
}

export function reconcileRoomReplyTarget(
  target: RoomReplyTarget | null,
  activeMembers: ReadonlyArray<{ readonly botId: string }>,
): RoomReplyTarget | null {
  if (!target || target.mode === "all") return target;
  return activeMembers.some((member) => member.botId === target.botId) ? target : null;
}

export function compareRoomMessages(a: BotRoomMessageRow, b: BotRoomMessageRow): number {
  const seqA = a.seqOrder ?? a.turnSeq ?? null;
  const seqB = b.seqOrder ?? b.turnSeq ?? null;
  const bucketA = seqA !== null ? 0 : 1;
  const bucketB = seqB !== null ? 0 : 1;
  if (bucketA !== bucketB) return bucketA - bucketB;
  if (seqA !== null && seqB !== null && seqA !== seqB) {
    return seqA - seqB;
  }
  const createdA = typeof a.createdAt === "number" ? a.createdAt : 0;
  const createdB = typeof b.createdAt === "number" ? b.createdAt : 0;
  if (createdA !== createdB) return createdA - createdB;
  return a.messageId.localeCompare(b.messageId);
}

export function mergeRoomMessages(
  baseMessages: readonly BotRoomMessageRow[],
  extraMessages: readonly BotRoomMessageRow[],
): BotRoomMessageRow[] {
  const seenIds = new Set<string>();
  const seenFallbackKeys = new Set<string>();
  const fallbackKeyOf = (m: BotRoomMessageRow): string =>
    `${m.senderRole.trim().toLowerCase()}\0${m.senderBotId ?? ""}\0${m.content.trim()}`;
  for (const msg of baseMessages) {
    const trimmedId = msg.messageId.trim();
    if (trimmedId.length > 0) {
      seenIds.add(trimmedId);
    }
    seenFallbackKeys.add(fallbackKeyOf(msg));
  }
  const merged: BotRoomMessageRow[] = [...baseMessages];
  for (const msg of extraMessages) {
    const trimmedId = msg.messageId.trim();
    if (trimmedId.length > 0) {
      if (seenIds.has(trimmedId)) continue;
      seenIds.add(trimmedId);
    } else {
      const fbKey = fallbackKeyOf(msg);
      if (seenFallbackKeys.has(fbKey)) continue;
      seenFallbackKeys.add(fbKey);
    }
    merged.push(msg);
  }
  return merged.sort(compareRoomMessages);
}

function mapRunStateMeta(state: string): {
  tone: ToneKey;
  glyph: StatusGlyphKind;
  label: string;
} {
  const normalized = state.toLowerCase();
  if (normalized === "done" || normalized === "completed" || normalized === "succeeded") {
    return { tone: "done", glyph: "done", label: "완료" };
  }
  if (normalized === "failed" || normalized === "error") {
    return { tone: "failed", glyph: "alert", label: "실패" };
  }
  if (normalized === "cancelled" || normalized === "aborted" || normalized === "estopped") {
    return { tone: "failed", glyph: "cancelled", label: "종료됨" };
  }
  if (normalized === "paused") {
    return { tone: "refusal", glyph: "paused", label: "멈춤" };
  }
  if (normalized === "waiting" || normalized === "needs_you" || normalized === "wall_wait") {
    return { tone: "needs", glyph: "needs", label: "확인 필요" };
  }
  if (normalized === "running" || normalized === "executing" || normalized === "thinking") {
    return { tone: "running", glyph: "working", label: "진행 중" };
  }
  if (normalized === "queued" || normalized === "pending") {
    return { tone: "idle", glyph: "queued", label: "대기 중" };
  }
  return { tone: "idle", glyph: "idle", label: state };
}

function hasOverflowScrollY(el: HTMLElement): boolean {
  const y = window.getComputedStyle(el).overflowY;
  return y === "auto" || y === "scroll";
}

function findOuterScrollParent(el: HTMLElement): HTMLElement | null {
  for (let p = el.parentElement; p; p = p.parentElement) {
    if (hasOverflowScrollY(p)) return p;
  }
  return null;
}

function botChatScroller(listEl: HTMLElement): HTMLElement | null {
  return hasOverflowScrollY(listEl) && listEl.scrollHeight > listEl.clientHeight
    ? listEl
    : findOuterScrollParent(listEl);
}

function computeOuterScrollTop(
  parent: HTMLElement,
  listEl: HTMLElement,
  formEl: HTMLFormElement | null,
): number {
  const parentRect = parent.getBoundingClientRect();
  const listRect = listEl.getBoundingClientRect();
  const formRect = formEl && parent.contains(formEl) ? formEl.getBoundingClientRect() : null;
  const anchorBottom =
    formRect && formRect.bottom - listRect.bottom < parentRect.height
      ? formRect.bottom
      : listRect.bottom;
  const maxTop = Math.max(0, parent.scrollHeight - parent.clientHeight);
  return Math.max(0, Math.min(maxTop, parent.scrollTop + anchorBottom - parentRect.bottom));
}

function makeStableClientId(prefix: string): string {
  const random =
    typeof globalThis.crypto?.randomUUID === "function"
      ? globalThis.crypto.randomUUID().replaceAll("-", "")
      : `${Date.now()}_${Math.random().toString(36).slice(2, 10)}`;
  return `${prefix}_${random}`;
}

function parseStructuredImprovementReport(raw: string): ImprovementReport | null {
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      return null;
    }
    const obj = parsed as Record<string, unknown>;
    if (obj.schema !== "improvement-report/1") return null;
    if (typeof obj.projectId !== "string" || !obj.projectId.trim()) return null;
    if (typeof obj.asOfMs !== "number" || !Number.isFinite(obj.asOfMs)) return null;
    if (!Array.isArray(obj.coverage) || !Array.isArray(obj.measurements)) return null;
    if (!Array.isArray(obj.findings) || !Array.isArray(obj.gaps)) return null;
    return parsed as ImprovementReport;
  } catch {
    return null;
  }
}

export function BotImprovementReportPanel({
  botId,
  conversationId,
  initialProjectId = "",
  locked,
  handoffSupported = false,
}: {
  readonly botId: string;
  readonly conversationId: string;
  readonly initialProjectId?: string;
  readonly locked: boolean;
  readonly handoffSupported?: boolean;
}) {
  const { t } = useI18n();
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const handoffAvailable =
    handoffSupported && isCapabilityAvailable(capabilities, "bots.project_improvement_handoff");
  const [open, setOpen] = useState(false);
  const [projectId, setProjectId] = useState(initialProjectId);
  const [reportId, setReportId] = useState("");
  const [inputMode, setInputMode] = useState<"message" | "structured">("message");
  const [sourceMessageId, setSourceMessageId] = useState("");
  const [structuredJson, setStructuredJson] = useState("");
  const [report, setReport] = useState<GetImprovementReportResponse | null>(null);
  const [loading, setLoading] = useState(false);
  const [creating, setCreating] = useState(false);
  const [busyCandidateId, setBusyCandidateId] = useState<string | null>(null);
  const [selectingCandidateId, setSelectingCandidateId] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const submitKeysRef = useRef<Map<string, string>>(new Map());
  const refuteKeysRef = useRef<Map<string, string>>(new Map());
  const selectKeysRef = useRef<Map<string, string>>(new Map());
  const mountedRef = useRef(true);
  const requestSeqRef = useRef(0);
  const scopeKey = `${botId}|${conversationId}|${initialProjectId}|${projectId}`;
  const scopeRef = useRef(scopeKey);
  if (scopeRef.current !== scopeKey) {
    scopeRef.current = scopeKey;
    requestSeqRef.current += 1;
  }

  const attachLifecycleRef = useCallback((node: HTMLDetailsElement | null) => {
    mountedRef.current = node !== null;
    if (node === null) {
      requestSeqRef.current += 1;
    }
  }, []);

  const isActiveRequest = (seq: number, reqScope: string): boolean =>
    mountedRef.current && scopeRef.current === reqScope && requestSeqRef.current === seq;

  const getStableSubmitKey = (intentKey: string): string => {
    const existing = submitKeysRef.current.get(intentKey);
    if (existing) return existing;
    const next = makeStableClientId("report");
    submitKeysRef.current.set(intentKey, next);
    return next;
  };

  const getStableRefuteKey = (intentKey: string): string => {
    const existing = refuteKeysRef.current.get(intentKey);
    if (existing) return existing;
    const next = makeStableClientId("refute");
    refuteKeysRef.current.set(intentKey, next);
    return next;
  };

  const getStableSelectKey = (intentKey: string): string => {
    const existing = selectKeysRef.current.get(intentKey);
    if (existing) return existing;
    const next = makeStableClientId("select");
    selectKeysRef.current.set(intentKey, next);
    return next;
  };

  const fetchReportForSeq = async (pid: string, rid: string, seq: number, reqScope: string) => {
    setLoading(true);
    setError(null);
    setNotice(null);
    const res = await getImprovementReport(pid, rid);
    if (!isActiveRequest(seq, reqScope)) return;
    setLoading(false);
    if (!res.ok) {
      setReport(null);
      setError(res.error || t("bots.improvement.loadFailed"));
      return;
    }
    setReport(res.data);
  };

  const loadReport = async (pidOverride?: string, ridOverride?: string) => {
    const pid = (pidOverride ?? projectId).trim();
    const rid = (ridOverride ?? reportId).trim();
    if (!pid || !rid) return;
    const seq = ++requestSeqRef.current;
    setCreating(false);
    setBusyCandidateId(null);
    setSelectingCandidateId(null);
    await fetchReportForSeq(pid, rid, seq, scopeKey);
  };

  const submitReport = async () => {
    const pid = projectId.trim();
    if (!pid || !conversationId || locked) return;
    let source: ImprovementReportSource;
    let rawIntentPayload: string;
    if (inputMode === "message") {
      const mid = sourceMessageId.trim();
      if (!mid) return;
      source = { messageId: mid };
      rawIntentPayload = `msg:${mid}`;
    } else {
      const parsed = parseStructuredImprovementReport(structuredJson.trim());
      if (!parsed) {
        setError(t("bots.improvement.invalidJson"));
        return;
      }
      source = parsed;
      rawIntentPayload = `json:${JSON.stringify(parsed)}`;
    }
    const intentKey = `${pid}|${botId}|${conversationId}|${rawIntentPayload}`;
    const clientMessageId = getStableSubmitKey(intentKey);
    const seq = ++requestSeqRef.current;
    const reqScope = scopeKey;
    setLoading(false);
    setBusyCandidateId(null);
    setSelectingCandidateId(null);
    setCreating(true);
    setError(null);
    setNotice(null);
    const res = await createImprovementReport(pid, {
      botId,
      conversationId,
      clientMessageId,
      report: source,
    });
    if (!isActiveRequest(seq, reqScope)) return;
    setCreating(false);
    if (!res.ok) {
      setError(res.error || t("bots.improvement.createFailed"));
      return;
    }
    submitKeysRef.current.delete(intentKey);
    setReportId(res.data.reportId);
    await fetchReportForSeq(pid, res.data.reportId, seq, reqScope);
  };

  const requestRefutation = async (candidateId: string) => {
    if (!report || locked) return;
    const targetProjectId = report.projectId;
    const targetReportId = report.reportId;
    const targetRevision = report.revision;
    const intentKey = `${targetProjectId}|${targetReportId}|${targetRevision}|${candidateId}`;
    const clientMessageId = getStableRefuteKey(intentKey);
    const seq = ++requestSeqRef.current;
    const reqScope = scopeKey;
    setLoading(false);
    setCreating(false);
    setSelectingCandidateId(null);
    setBusyCandidateId(candidateId);
    setError(null);
    setNotice(null);
    try {
      const res = await refuteImprovementCandidate(targetProjectId, targetReportId, {
        candidateId,
        expectedRevision: targetRevision,
        clientMessageId,
      });
      if (!isActiveRequest(seq, reqScope)) return;
      if (!res.ok) {
        setError(res.error || t("bots.improvement.refuteFailed"));
        return;
      }
      refuteKeysRef.current.delete(intentKey);
      setNotice(t("bots.improvement.refuteRequested"));
      const refreshed = await getImprovementReport(targetProjectId, targetReportId);
      if (!isActiveRequest(seq, reqScope)) return;
      if (refreshed.ok) {
        setReport(refreshed.data);
      }
    } finally {
      if (isActiveRequest(seq, reqScope)) {
        setBusyCandidateId(null);
      }
    }
  };

  const requestSelection = async (candidateId: string) => {
    if (!report || locked || !handoffAvailable) return;
    const targetProjectId = report.projectId;
    const targetReportId = report.reportId;
    const targetRevision = report.revision;
    const intentKey = `${targetProjectId}|${targetReportId}|${targetRevision}|${candidateId}`;
    const clientMessageId = getStableSelectKey(intentKey);
    const seq = ++requestSeqRef.current;
    const reqScope = scopeKey;
    setLoading(false);
    setCreating(false);
    setBusyCandidateId(null);
    setSelectingCandidateId(candidateId);
    setError(null);
    setNotice(null);
    try {
      const res = await selectImprovementCandidate(targetProjectId, targetReportId, {
        candidateId,
        expectedRevision: targetRevision,
        clientMessageId,
      });
      if (!isActiveRequest(seq, reqScope)) return;
      if (!res.ok) {
        setError(res.error || t("bots.improvement.selectFailed"));
        return;
      }
      selectKeysRef.current.delete(intentKey);
      setReport((prev) => {
        if (!prev || prev.reportId !== targetReportId || prev.revision !== targetRevision) {
          return prev;
        }
        return {
          ...prev,
          selectedCandidateId: res.data.candidateId,
          candidates: prev.candidates.map((cand) =>
            cand.id === res.data.candidateId
              ? {
                  ...cand,
                  approvalId: res.data.approvalId,
                  handoffStatus: cand.handoffStatus ?? "pending",
                }
              : cand,
          ),
        };
      });
      setNotice(t("bots.improvement.selectRequested"));
      const refreshed = await getImprovementReport(targetProjectId, targetReportId);
      if (!isActiveRequest(seq, reqScope)) return;
      if (refreshed.ok) {
        setReport(refreshed.data);
      } else {
        setError(refreshed.error || t("bots.improvement.loadFailed"));
      }
    } finally {
      if (isActiveRequest(seq, reqScope)) {
        setSelectingCandidateId(null);
      }
    }
  };

  const isBusy = loading || creating || busyCandidateId !== null || selectingCandidateId !== null;
  const hasSelectedCandidate = Boolean(report?.selectedCandidateId);
  const canSubmit =
    !locked &&
    !isBusy &&
    Boolean(projectId.trim()) &&
    Boolean(conversationId) &&
    (inputMode === "message" ? Boolean(sourceMessageId.trim()) : Boolean(structuredJson.trim()));

  return (
    <details
      ref={attachLifecycleRef}
      open={open}
      onToggle={(event) => {
        event.stopPropagation();
        setOpen(event.currentTarget.open);
      }}
      data-testid="inspector-disclosure-project-improvement"
      className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2"
    >
      <summary className="flex cursor-pointer list-none items-center justify-between gap-2 text-[length:var(--t-2xs)] font-semibold text-foreground">
        <span>{t("bots.improvement.title")}</span>
        {report ? (
          <span className="font-mono text-[length:var(--t-2xs)] text-muted-foreground tabular-nums">
            r{report.revision}
          </span>
        ) : null}
      </summary>
      {open ? (
        <div data-testid="bot-improvement-report" className="mt-2 flex flex-col gap-2 text-xs">
          <div className="flex flex-col gap-1.5">
            <input
              type="text"
              value={projectId}
              onChange={(event) => {
                requestSeqRef.current += 1;
                setProjectId(event.target.value);
                setLoading(false);
                setCreating(false);
                setBusyCandidateId(null);
                setSelectingCandidateId(null);
                setError(null);
                setNotice(null);
                setReport(null);
              }}
              placeholder={t("bots.improvement.projectIdPlaceholder")}
              aria-label={t("bots.improvement.projectIdPlaceholder")}
              className="rounded-[var(--r-sm)] border border-[var(--line,var(--border))] bg-background px-2 py-1 text-xs"
            />
            <div className="flex gap-1.5">
              <input
                type="text"
                value={reportId}
                onChange={(event) => setReportId(event.target.value)}
                placeholder={t("bots.improvement.reportIdPlaceholder")}
                aria-label={t("bots.improvement.reportIdPlaceholder")}
                className="min-w-0 flex-1 rounded-[var(--r-sm)] border border-[var(--line,var(--border))] bg-background px-2 py-1 text-xs"
              />
              <Button
                type="button"
                size="sm"
                variant="outline"
                disabled={isBusy || !projectId.trim() || !reportId.trim()}
                onClick={() => void loadReport()}
              >
                {t("bots.improvement.load")}
              </Button>
            </div>
            <div className="flex gap-1.5" role="group" aria-label={t("bots.improvement.title")}>
              <Button
                type="button"
                size="sm"
                variant={inputMode === "message" ? "default" : "outline"}
                onClick={() => {
                  setInputMode("message");
                  setError(null);
                }}
              >
                {t("bots.improvement.modeMessage")}
              </Button>
              <Button
                type="button"
                size="sm"
                variant={inputMode === "structured" ? "default" : "outline"}
                onClick={() => {
                  setInputMode("structured");
                  setError(null);
                }}
              >
                {t("bots.improvement.modeStructured")}
              </Button>
            </div>
            {inputMode === "message" ? (
              <div className="flex gap-1.5">
                <input
                  type="text"
                  value={sourceMessageId}
                  onChange={(event) => setSourceMessageId(event.target.value)}
                  placeholder={t("bots.improvement.messageIdPlaceholder")}
                  aria-label={t("bots.improvement.messageIdPlaceholder")}
                  className="min-w-0 flex-1 rounded-[var(--r-sm)] border border-[var(--line,var(--border))] bg-background px-2 py-1 text-xs"
                />
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={!canSubmit}
                  onClick={() => void submitReport()}
                >
                  {creating ? t("bots.improvement.creating") : t("bots.improvement.create")}
                </Button>
              </div>
            ) : (
              <div className="flex flex-col gap-1.5">
                <textarea
                  value={structuredJson}
                  onChange={(event) => setStructuredJson(event.target.value)}
                  placeholder={t("bots.improvement.structuredPlaceholder")}
                  aria-label={t("bots.improvement.structuredPlaceholder")}
                  rows={4}
                  className="min-w-0 rounded-[var(--r-sm)] border border-[var(--line,var(--border))] bg-background px-2 py-1 font-mono text-[length:var(--t-2xs)]"
                />
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  disabled={!canSubmit}
                  onClick={() => void submitReport()}
                >
                  {creating ? t("bots.improvement.creating") : t("bots.improvement.create")}
                </Button>
              </div>
            )}
          </div>
          {loading ? (
            <p role="status" className="text-muted-foreground">
              {t("bots.improvement.loading")}
            </p>
          ) : null}
          {error ? (
            <p role="alert" className="text-destructive">
              {error}
            </p>
          ) : null}
          {notice ? (
            <p role="status" className="text-muted-foreground">
              {notice}
            </p>
          ) : null}
          {report ? (
            <div className="flex flex-col gap-2" data-testid="bot-improvement-candidates">
              <p className="text-muted-foreground">
                {t(`bots.improvement.status.${report.statusCode}`)} · r{report.revision}
              </p>
              {report.candidates.length === 0 ? (
                <p className="text-muted-foreground">{t("bots.improvement.noCandidates")}</p>
              ) : (
                <ul className="divide-y divide-[var(--line)]">
                  {report.candidates.map((cand) => (
                    <li key={cand.id} className="flex flex-col gap-1 py-2">
                      <div className="flex items-center justify-between gap-2">
                        <span className="truncate font-medium text-foreground">{cand.target}</span>
                        <span className="shrink-0 text-muted-foreground">
                          {t(`bots.improvement.risk.${cand.risk}`)} ·{" "}
                          {t(`bots.improvement.verdict.${cand.verdict}`)}
                        </span>
                      </div>
                      <p className="break-words text-muted-foreground">{cand.task}</p>
                      {cand.reasonCode ? (
                        <p className="font-mono text-[length:var(--t-2xs)] text-muted-foreground">
                          {cand.reasonCode}
                        </p>
                      ) : null}
                      {cand.approvalId ? (
                        <p className="font-mono text-[length:var(--t-2xs)] text-muted-foreground">
                          {t("bots.improvement.approvalLabel")}: {cand.approvalId}
                          {cand.handoffStatus === "pending"
                            ? ` · ${t("bots.improvement.handoffStatus.pending")}`
                            : cand.handoffStatus === "denied"
                              ? ` · ${t("bots.improvement.handoffStatus.denied")}`
                              : cand.handoffStatus === "executed"
                                ? ` · ${t("bots.improvement.handoffStatus.executed")}`
                                : cand.handoffStatus === "submitted"
                                  ? ` · ${t("bots.improvement.handoffStatus.submitted")}`
                                  : cand.handoffStatus
                                    ? ` · ${cand.handoffStatus}`
                                    : ""}
                          {cand.handoffRef ? ` · ${cand.handoffRef}` : ""}
                        </p>
                      ) : null}
                      <div className="flex flex-wrap gap-1.5 pt-1">
                        <Button
                          type="button"
                          size="sm"
                          variant="outline"
                          disabled={locked || isBusy}
                          onClick={() => void requestRefutation(cand.id)}
                        >
                          {busyCandidateId === cand.id
                            ? t("bots.improvement.refuting")
                            : t("bots.improvement.refute")}
                        </Button>
                        {cand.verdict === "proceed" && !cand.approvalId && !hasSelectedCandidate ? (
                          handoffAvailable ? (
                            <Button
                              type="button"
                              size="sm"
                              variant="default"
                              disabled={locked || isBusy}
                              onClick={() => void requestSelection(cand.id)}
                            >
                              {selectingCandidateId === cand.id
                                ? t("bots.improvement.selecting")
                                : t("bots.improvement.select")}
                            </Button>
                          ) : (
                            <span
                              data-testid="bot-improvement-handoff-closed"
                              className="self-center text-[length:var(--t-2xs)] text-muted-foreground"
                            >
                              {t("bots.improvement.handoffClosed")}
                            </span>
                          )
                        ) : null}
                      </div>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          ) : (
            <p className="text-muted-foreground">{t("bots.improvement.empty")}</p>
          )}
        </div>
      ) : null}
    </details>
  );
}

export function BotWorkspace({
  bots,
  rooms,
  needsYouCards,
  afProjects,
  onDispatchTicket,
  settlingApprovalIds,
  onTakeControl,
  onHandBackControl,
  onAutonomyChange,
  onWriteModeChange,
  onSubscribeComputerFrames,
  selectedBotId: controlledBotId,
  onSelectBot,
  selectedRoomId: controlledRoomId,
  onSelectRoom,
  liveComputerFrame,
  liveComputerConnected,
  onToggleBotState,
  onStopBotConversation,
  onDeleteBot,
  focusBotTrigger,
  initialOpenSettings = false,
  onInitialSettingsConsumed,
  botRuns = [],
  botMessages = [],
  hasOlderMessages = false,
  loadingOlderMessages = false,
  onLoadOlderMessages,
  onFindBotMessage,
  streamingChatMessage = null,
  roomWorkingItems,
  onStopRoom,
  onChangeRoom,
  onEndRoom,
  genUiBlocks = [],
  activeConversationId = null,
  onSubmitGenUiForm,
  onLoadResultChecklist,
  onToggleResultChecklistItem,
  botMaterialRef = null,
  onChangeBotMaterialRef,
  roomMaterialRef = null,
  onChangeRoomMaterialRef,
  runBusy = false,
  estopActive = false,
  onRunBot,
  onToggleRoutine,
  onOpenCreateBot,
  boardCount = 0,
  onOpenBoard,
  boardSnapshot,
  boardStreamMessage = null,
  onSubscribeBoardStream,
  guaranteeGrade = null,
  estopEpoch = 0,
  activeStopReason = null,
  reviewReceipt = null,
  onAcceptFirstChatProposal,
  onRefreshWorkspace,
  browserStatesByBotId,
  onUpdateBotCapabilities,
  onResolveBrowserWall,
  onCommitRoomCard,
  onSendRoomMessage,
  onRefreshRoom,
  onRecheckRoomDelivery,
  loading = false,
  loadError = null,
  retrying = false,
  onRetryLoad,
  onBeforeOpenOverlay,
  searchReturnFocusRef,
  renderBotChrome,
  onOpenCodingSessionPrefill,
}: BotWorkspaceProps) {
  const orderedBots = useMemo(() => {
    return [...bots].sort((a, b) => Number(b.isPrimary) - Number(a.isPrimary));
  }, [bots]);

  const { lang, t } = useI18n();
  const router = useRouter({ warn: false });
  const slashListId = useId();
  const mentionListId = useId();
  const runPromptRef = useRef<HTMLTextAreaElement | HTMLElement | null>(null);
  const roomPromptRef = useRef<HTMLTextAreaElement | HTMLElement | null>(null);
  const botHistoryByKeyRef = useRef<Record<string, ComposerDocHistory>>({});
  const botSelectionRef = useRef({ anchor: 0, focus: 0 });
  const roomHistoryByKeyRef = useRef<Record<string, ComposerDocHistory>>({});
  const roomSelectionRef = useRef({ anchor: 0, focus: 0 });
  const roomDraftGenRef = useRef<Record<string, number>>({});
  const roomPromptRevision = useRef(0);
  const botFileInputRef = useRef<HTMLInputElement>(null);
  const readingBotFiles = useRef(false);
  const [botFilesBusy, setBotFilesBusy] = useState(false);
  const roomFileInputRef = useRef<HTMLInputElement>(null);
  const roomReplyTriggerRef = useRef<HTMLButtonElement>(null);
  const botThreadContentRef = useRef<HTMLDivElement>(null);
  const botRunsListRef = useRef<HTMLDivElement>(null);
  const roomSectionRef = useRef<HTMLElement>(null);
  const roomMessagesListRef = useRef<HTMLDivElement>(null);
  const roomComposerFormRef = useRef<HTMLFormElement>(null);
  const messageSearchRef = useRef<BotMessageSearchHandle>(null);
  const [botSearchState, setBotSearchState] = useState<{ key: string; open: boolean } | null>(null);
  const inspectorRef = useRef<HTMLElement>(null);
  const botRunFormRef = useRef<HTMLFormElement>(null);
  const botScrollStickRef = useRef(true);
  const [botAwayFromEnd, setBotAwayFromEnd] = useState(false);
  const [botHasNewResponse, setBotHasNewResponse] = useState(false);
  const botHasNewResponseRef = useRef(false);
  const lastBotSeenRef = useRef<{ key: string; tailId: string | undefined }>({
    key: "",
    tailId: undefined,
  });
  const [botScrollEl, setBotScrollEl] = useState<HTMLElement | null>(null);
  const [botContentEl, setBotContentEl] = useState<HTMLElement | null>(null);
  const [botRailState, setBotRailState] = useState<{
    readonly key: string;
    readonly activeId: string | null;
    readonly jumpId: string | null;
    readonly announcement: string;
  }>({ key: "", activeId: null, jumpId: null, announcement: "" });
  const botJumpTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const botHighlightTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const botHighlightElRef = useRef<{ readonly el: HTMLElement; readonly key: string } | null>(null);
  const botRailItemsRef = useRef<readonly TurnRailItem[]>([]);
  const botRailRafRef = useRef<number | null>(null);
  const olderScrollAnchorRef = useRef<{
    readonly botId: string;
    readonly firstId: string | null;
    readonly prevHeight: number;
    readonly prevTop: number;
  } | null>(null);
  const openPalette = useUiStore((s) => s.setPaletteOpen);
  const selectionRafRef = useRef<number | null>(null);
  const [roomSegmentsByRoomId, setRoomSegmentsByRoomId] = useState<
    Record<string, ComposerSegment[] | undefined>
  >({});
  const roomSegmentsRef = useRef(roomSegmentsByRoomId);
  roomSegmentsRef.current = roomSegmentsByRoomId;
  const [roomPromptByRoomId, setRoomPromptByRoomId] = useState<Record<string, string>>({});
  const roomPromptRefMap = useRef(roomPromptByRoomId);
  roomPromptRefMap.current = roomPromptByRoomId;
  const [roomAttachmentsByRoomId, setRoomAttachmentsByRoomId] = useState<
    Record<string, ComposerAttachment[]>
  >({});
  const roomAttachmentsRef = useRef(roomAttachmentsByRoomId);
  roomAttachmentsRef.current = roomAttachmentsByRoomId;
  const [roomDragging, setRoomDragging] = useState(false);
  const [roomReplyTargetByRoomId, setRoomReplyTargetByRoomId] = useState<
    Record<string, RoomReplyTarget | "reselect" | null>
  >({});
  const [roomReplyMenuOpen, setRoomReplyMenuOpen] = useState(false);
  const [roomSendBusyByRoomId, setRoomSendBusyByRoomId] = useState<Record<string, boolean>>({});
  const [roomSendErrorByRoomId, setRoomSendErrorByRoomId] = useState<Record<string, string | null>>(
    {},
  );
  const [committingCardById, setCommittingCardById] = useState<Record<string, string>>({});
  const [cardFeedbackById, setCardFeedbackById] = useState<
    Record<string, { readonly tone: "done" | "failed" | "idle"; readonly text: string }>
  >({});
  const [optimisticCardsByRoomId, setOptimisticCardsByRoomId] = useState<
    Record<string, Record<string, RoomOwnerCard>>
  >({});
  const [optimisticMessagesByRoomId, setOptimisticMessagesByRoomId] = useState<
    Record<string, BotRoomMessageRow[]>
  >({});
  const [internalSelectedBotId, setInternalSelectedBotId] = useState<string>(
    orderedBots[0]?.botId ?? "",
  );
  const [internalSelectedRoomId, setInternalSelectedRoomId] = useState<string | null>(
    controlledRoomId ?? null,
  );
  const [inspectorOpen, setInspectorOpen] = useState(initialOpenSettings);
  const prevInitialOpenSettingsRef = useRef(false);
  useLayoutEffect(() => {
    const changed = initialOpenSettings && !prevInitialOpenSettingsRef.current;
    prevInitialOpenSettingsRef.current = initialOpenSettings;
    if (changed) {
      setInspectorOpen(true);
      setInspectorTab("overview");
      onInitialSettingsConsumed?.();
    }
  }, [initialOpenSettings, onInitialSettingsConsumed]);
  const isWideDesktop = useSyncExternalStore(
    subscribeWideDesktopViewport,
    isWideDesktopViewport,
    () => true,
  );
  useLayoutEffect(() => {
    if (!isWideDesktop && inspectorOpen) messageSearchRef.current?.dismiss();
  }, [inspectorOpen, isWideDesktop]);
  const closeInspectorOnCompact = () => {
    if (!isWideDesktop && inspectorOpen) {
      setInspectorOpen(false);
      return true;
    }
    return false;
  };
  const [msgContextMenu, setMsgContextMenu] = useState<BotMessageMenuTarget | null>(null);
  const openMessageMenu = (
    event: MouseEvent<HTMLElement>,
    messageId: string,
    sender: string,
    content: string,
  ) =>
    setMsgContextMenu({
      messageId,
      sender,
      content,
      ...messageMenuPlace(event, botRunsListRef.current),
    });
  const [inspectorTab, setInspectorTab] = useState<BotInspectorTab>("overview");
  const toggleInspectorFromMenu = () => {
    flushSync(() => setInspectorOpen(!inspectorOpen));
    const panel = inspectorRef.current;
    if (panel) panel.scrollTop = 0;
    panel
      ?.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]')
      ?.focus({ preventScroll: true });
  };
  const openBotSettings = (fromMenu = false) => {
    const focusAndScroll = () => {
      scrollInspectorTarget('[data-testid="inspector-toggle-bot-state"]');
      const panel = inspectorRef.current;
      if (!panel) return;
      const target = panel.querySelector<HTMLElement>('[data-testid="inspector-toggle-bot-state"]');
      const canFocusTarget = target && !(target instanceof HTMLButtonElement && target.disabled);
      const focusEl =
        (canFocusTarget ? target : null) ??
        panel.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]');
      focusEl?.focus({ preventScroll: true });
    };
    if (fromMenu && onBeforeOpenOverlay) {
      onBeforeOpenOverlay(focusAndScroll);
      flushSync(() => {
        setInspectorOpen(true);
        setInspectorTab("overview");
      });
      return;
    }
    flushSync(() => {
      setInspectorOpen(true);
      setInspectorTab("overview");
    });
    focusAndScroll();
  };
  const [routinesDisclosureOpen, setRoutinesDisclosureOpen] = useState(false);
  const [workflowsDisclosureOpen, setWorkflowsDisclosureOpen] = useState(false);
  const [knowledgeOpenBotId, setKnowledgeOpenBotId] = useState<string | null>(null);
  const onboardingScrollCleanupRef = useRef<(() => void) | null>(null);
  const scrollInspectorTarget = useCallback((selector: string) => {
    onboardingScrollCleanupRef.current?.();
    const inspectorEl = inspectorRef.current;
    if (!inspectorEl) return;
    let active = true;
    let observer: ResizeObserver | null = null;
    let timeoutId: ReturnType<typeof setTimeout> | null = null;
    const win = typeof globalThis.window !== "undefined" ? globalThis.window : null;
    const stop = () => {
      if (!active) return;
      active = false;
      if (timeoutId !== null) {
        clearTimeout(timeoutId);
        timeoutId = null;
      }
      observer?.disconnect();
      observer = null;
      inspectorEl.removeEventListener("wheel", stop);
      inspectorEl.removeEventListener("touchstart", stop);
      inspectorEl.removeEventListener("pointerdown", stop);
      inspectorEl.removeEventListener("keydown", stop);
      win?.removeEventListener("wheel", stop);
      win?.removeEventListener("touchstart", stop);
      if (onboardingScrollCleanupRef.current === stop) {
        onboardingScrollCleanupRef.current = null;
      }
    };
    const scrollNow = () => {
      if (!inspectorEl.isConnected) {
        stop();
        return;
      }
      inspectorRef.current?.querySelector<HTMLElement>(selector)?.scrollIntoView?.({
        block: "nearest",
      });
    };
    const keepInView = () => {
      if (!inspectorEl.isConnected) {
        stop();
        return;
      }
      const target = inspectorRef.current?.querySelector<HTMLElement>(selector);
      if (!target) return;
      const rect = target.getBoundingClientRect();
      const vh = globalThis.innerHeight || 0;
      const parentRect = inspectorRef.current?.getBoundingClientRect() ?? null;
      const clipTop = parentRect ? Math.max(0, parentRect.top) : 0;
      const clipBottom = parentRect && vh > 0 ? Math.min(vh, parentRect.bottom) : vh;
      const visibleHeight = Math.min(rect.bottom, clipBottom) - Math.max(rect.top, clipTop);
      if (clipBottom > clipTop && visibleHeight < Math.min(rect.height, 64)) {
        target.scrollIntoView?.({ block: "nearest" });
      }
    };
    onboardingScrollCleanupRef.current = stop;
    inspectorEl.addEventListener("wheel", stop, { passive: true });
    inspectorEl.addEventListener("touchstart", stop, { passive: true });
    inspectorEl.addEventListener("pointerdown", stop, { passive: true });
    inspectorEl.addEventListener("keydown", stop);
    win?.addEventListener("wheel", stop, { passive: true });
    win?.addEventListener("touchstart", stop, { passive: true });
    if (typeof globalThis.requestAnimationFrame === "function") {
      globalThis.requestAnimationFrame(() => {
        if (!active) return;
        scrollNow();
        globalThis.requestAnimationFrame(() => {
          if (!active) return;
          scrollNow();
        });
      });
    } else {
      scrollNow();
    }
    if (typeof globalThis.ResizeObserver === "function") {
      observer = new globalThis.ResizeObserver(() => {
        if (!active) return;
        keepInView();
      });
      observer.observe(inspectorEl);
      const overviewEl = inspectorEl.querySelector<HTMLElement>(
        '[data-testid="inspector-panel-overview"]',
      );
      if (overviewEl) {
        observer.observe(overviewEl);
      }
    }
    timeoutId = setTimeout(stop, 1500);
  }, []);
  const [dismissedOnboardingBotIds, setDismissedOnboardingBotIds] = useState<
    Readonly<Record<string, true>>
  >(() => readDismissedOnboardingBotIds());
  const dismissOnboardingForBot = useCallback((botId: string) => {
    setDismissedOnboardingBotIds((prev) => {
      if (prev[botId]) return prev;
      const next = { ...prev, [botId]: true as const };
      writeDismissedOnboardingBotIds(next);
      return next;
    });
  }, []);
  const [workflowOptionsByBotId, setWorkflowOptionsByBotId] = useState<
    Record<string, readonly WorkflowDefinitionRecordWeb[]>
  >({});
  const [runBusyStartedAt, setRunBusyStartedAt] = useState<number | null>(null);
  const [streamFallbackStartedAt, setStreamFallbackStartedAt] = useState<number | null>(null);
  const [roomStartedAt] = useState<number>(() => Date.now());
  const snapshotHostMode = useOptionalSnapshotData((s) => s.hostMode ?? "normal", "normal");

  const streamingMessageId = streamingChatMessage?.messageId ?? null;
  useEffect(() => {
    if (streamingMessageId) {
      setStreamFallbackStartedAt((prev) => prev ?? Date.now());
    } else {
      setStreamFallbackStartedAt(null);
    }
  }, [streamingMessageId]);
  const storeHostMode = useConnectionStore((s) => s.hostMode);
  const isUnauthorized = useConnectionStore((s) => s.auth === "unauthorized");
  const bootHold = snapshotHostMode === "boot-hold" || storeHostMode === "boot-hold";
  const [liveComputerOpen, setLiveComputerOpen] = useState(false);
  const draftEpoch = useComposerDraftAuthEpoch();
  const authLocked = useConnectionStore(draftsLocked);
  const botSendLocked = authLocked || storeHostMode !== "normal" || snapshotHostMode !== "normal";
  const disconnected = useClientDisconnected();
  const [promptEpoch, setPromptEpoch] = useState(draftEpoch);
  const promptLocked = authLocked || promptEpoch !== draftEpoch;
  const [pendingStarter, setPendingStarter] = useState<string | null>(null);
  const [starterUndo, setStarterUndo] = useState<{ before: string; after: string } | null>(null);
  const composingPrompt = useRef<BotDraftHandle | null>(null);
  const [slashDismissedAt, setSlashDismissedAt] = useState<number | null>(null);
  const [slashActive, setSlashActive] = useState(0);
  const [mentionDismissedAt, setMentionDismissedAt] = useState<number | null>(null);
  const [mentionActive, setMentionActive] = useState(0);
  const [botPinnedSkillsState, setBotPinnedSkillsState] = useState<BotPinnedSkillsState>({
    kind: "idle",
    botId: null,
  });
  const activeBotIdRef = useRef<string | null>(null);
  const botSkillsSeqRef = useRef(0);
  const botSkillsAbortRef = useRef<AbortController | null>(null);
  const refreshBotSkillsRef = useRef<(targetBotId: string) => Promise<void>>(async () => undefined);
  const localCommandPanelRef = useRef<HTMLDivElement>(null);
  const [localCommandView, setLocalCommandView] = useState<{
    readonly kind: "status" | "skills";
    readonly botId: string;
  } | null>(null);
  const [browserStateByBotId, setBrowserStateByBotId] = useState<
    Record<string, BotBrowserActivityState>
  >({});
  const [browserWallBusyByBotId, setBrowserWallBusyByBotId] = useState<Record<string, boolean>>({});
  const [optimisticCapabilitiesByBotId, setOptimisticCapabilitiesByBotId] = useState<
    Record<
      string,
      ReadonlyArray<{
        readonly capability: string;
        readonly granted: boolean;
        readonly scopeJson?: string;
      }>
    >
  >({});
  const [optimisticWriteModeByBotId, setOptimisticWriteModeByBotId] = useState<
    Record<string, BotWriteMode>
  >({});
  const browserCapInFlightRef = useRef<Set<string>>(new Set());
  const [browserCapBusyByBotId, setBrowserCapBusyByBotId] = useState<Record<string, boolean>>({});
  const [browserCapErrorByBotId, setBrowserCapErrorByBotId] = useState<Record<string, string>>({});
  const [loadedBoardSnapshot, setLoadedBoardSnapshot] = useState<WorkBoardSnapshot | null>(null);
  const [boardProjection, setBoardProjection] = useState(() =>
    boardSnapshot
      ? applyWorkBoardSnapshot(createEmptyWorkBoardProjection(), boardSnapshot)
      : createEmptyWorkBoardProjection(),
  );

  useEffect(() => {
    if (controlledRoomId !== undefined) {
      setInternalSelectedRoomId(controlledRoomId);
    }
  }, [controlledRoomId]);

  useEffect(() => {
    if (boardSnapshot !== undefined) return;
    let active = true;
    fetchWorkBoardSnapshot()
      .then((snap) => {
        if (active && snap && typeof snap.epoch === "number" && Array.isArray(snap.rows)) {
          setLoadedBoardSnapshot(snap);
        }
      })
      .catch(() => {
        if (active) {
          setLoadedBoardSnapshot(null);
        }
      });
    return () => {
      active = false;
    };
  }, [boardSnapshot]);

  const effectiveBoardSnapshot = boardSnapshot ?? loadedBoardSnapshot;

  useEffect(() => {
    if (!effectiveBoardSnapshot || !Array.isArray(effectiveBoardSnapshot.rows)) return;
    setBoardProjection((prev) => applyWorkBoardSnapshot(prev, effectiveBoardSnapshot));
  }, [effectiveBoardSnapshot]);

  useEffect(() => {
    if (!boardStreamMessage) return;
    setBoardProjection((prev) => applyWorkBoardStreamMessage(prev, boardStreamMessage));
  }, [boardStreamMessage]);

  useEffect(() => {
    if (!onSubscribeBoardStream) return;
    return onSubscribeBoardStream((msg) => {
      setBoardProjection((prev) => applyWorkBoardStreamMessage(prev, msg));
    });
  }, [onSubscribeBoardStream]);

  const effectiveBotId = controlledBotId ?? internalSelectedBotId;
  const activeBot = useMemo(
    () => orderedBots.find((b) => b.botId === effectiveBotId) ?? orderedBots[0] ?? null,
    [orderedBots, effectiveBotId],
  );
  const activeBotId = activeBot?.botId ?? null;
  const [shownBotId, setShownBotId] = useState<string | null>(activeBotId);
  if (shownBotId !== activeBotId) {
    setShownBotId(activeBotId);
    setLiveComputerOpen(false);
    setRoutinesDisclosureOpen(false);
    setWorkflowsDisclosureOpen(false);
    setMsgContextMenu(null);
    setSlashDismissedAt(null);
    setSlashActive(0);
    setMentionDismissedAt(null);
    setMentionActive(0);
    setRunBusyStartedAt(null);
    setStreamFallbackStartedAt(null);
  }
  const workflowOptions = activeBotId !== null ? (workflowOptionsByBotId[activeBotId] ?? []) : [];
  const sendBusy = useBotSendPending(activeBotId) || runBusy;
  useEffect(() => {
    void activeBotId;
    if (sendBusy) {
      setRunBusyStartedAt((prev) => prev ?? Date.now());
    } else {
      setRunBusyStartedAt(null);
    }
  }, [sendBusy, activeBotId]);
  const authEpoch = useBotDraftStore((state) => state.authEpoch);
  const accountScopeKey = useConnectionStore(
    (state) => `${state.hostInstanceId ?? ""}\0${state.accountScope ?? ""}`,
  );
  useLayoutEffect(() => {
    void authEpoch;
    void draftEpoch;
    void accountScopeKey;
    botHistoryByKeyRef.current = {};
    roomHistoryByKeyRef.current = {};
    roomDraftGenRef.current = {};
  }, [authEpoch, draftEpoch, accountScopeKey]);
  const [claimedHandle, setClaimedHandle] = useState<BotDraftHandle | null>(null);
  useLayoutEffect(() => {
    void authEpoch;
    if (!activeBotId || isUnauthorized) {
      setClaimedHandle(null);
      return;
    }
    const issued = useBotDraftStore.getState().issueHandle(activeBotId);
    setClaimedHandle(issued);
    return () => {
      useBotDraftStore.getState().flushComposition(issued);
    };
  }, [activeBotId, authEpoch, isUnauthorized]);
  const activeHandle: BotDraftHandle | null =
    claimedHandle && claimedHandle.botId === activeBotId ? claimedHandle : null;
  const activeBotDraftEntry = useBotDraftStore((state) => {
    const key = state.resolveHandleKey(activeHandle);
    return key ? state.entries[key] : undefined;
  });
  const runPrompt = !promptLocked ? (activeBotDraftEntry?.text ?? "") : "";
  const runPromptSegments = !promptLocked ? activeBotDraftEntry?.segments : undefined;
  const botFiles = promptLocked ? undefined : activeBotDraftEntry?.attachments;
  const hasBotFiles = Boolean(botFiles?.length);
  const runPromptCaret = activeBotDraftEntry?.caret ?? runPrompt.length;
  const setRunPromptCaret = useCallback(
    (caret: number) => {
      useBotDraftStore.getState().writeCaret(activeHandle, caret);
    },
    [activeHandle],
  );

  const effectiveRoomId = controlledRoomId ?? internalSelectedRoomId;
  const activeRoom = useMemo(
    () => (effectiveRoomId ? (rooms.find((r) => r.roomId === effectiveRoomId) ?? null) : null),
    [rooms, effectiveRoomId],
  );
  const roomProgressByBotId = useRoomProgressMap(activeRoom?.roomId);

  const scope = activeRoom?.roomSendScope;
  const roomOutbox = useRoomOutbox({
    activeRoomScope: promptLocked ? undefined : scope,
    hasCustomSend: Boolean(onSendRoomMessage),
    hasRefreshRoom: Boolean(onRefreshRoom),
    onRestored: (restoredScope, pending, attachments) => {
      roomDraftGenRef.current[restoredScope] = (roomDraftGenRef.current[restoredScope] ?? 0) + 1;
      delete roomHistoryByKeyRef.current[restoredScope];
      const restoredSegments = rebuildSegmentsWithChips(pending.content, attachments);
      const restoredText = restoredSegments
        ? serializeSegments(restoredSegments, attachments)
        : pending.content;
      roomSegmentsRef.current = { ...roomSegmentsRef.current, [restoredScope]: restoredSegments };
      roomPromptRefMap.current = { ...roomPromptRefMap.current, [restoredScope]: restoredText };
      roomAttachmentsRef.current = { ...roomAttachmentsRef.current, [restoredScope]: attachments };
      setRoomSegmentsByRoomId((prev) => {
        const next = { ...prev, [restoredScope]: restoredSegments };
        roomSegmentsRef.current = next;
        return next;
      });
      setRoomPromptByRoomId((prev) => {
        const nextMap = { ...prev, [restoredScope]: restoredText };
        roomPromptRefMap.current = nextMap;
        return nextMap;
      });
      setRoomAttachmentsByRoomId((prev) => {
        const nextMap = { ...prev, [restoredScope]: attachments };
        roomAttachmentsRef.current = nextMap;
        return nextMap;
      });
      setRoomReplyTargetByRoomId((prev) => ({
        ...prev,
        [restoredScope]: pending.replyTarget ?? null,
      }));
    },
    onClearError: (draftKey) => {
      setRoomSendErrorByRoomId((prev) => ({ ...prev, [draftKey]: null }));
    },
  });
  const attachRoomComposerForm = useCallback(
    (form: HTMLFormElement | null) => {
      roomComposerFormRef.current = form;
      const cleanup = roomOutbox.composerFormRef(form);
      if (!form) return cleanup;
      return () => {
        if (roomComposerFormRef.current === form) {
          roomComposerFormRef.current = null;
        }
        cleanup?.();
      };
    },
    [roomOutbox.composerFormRef],
  );

  const selectedView: "bot" | "room" | "empty" = activeRoom ? "room" : activeBot ? "bot" : "empty";
  const {
    requestPause,
    requestArchive,
    confirmDialog: pauseDialog,
  } = useBotStateConfirmations(
    (id) => (selectedView === "bot" && activeBot?.botId === id ? activeBot.name : undefined),
    {
      pause: onToggleBotState ? (id) => onToggleBotState(id, "paused") : undefined,
      archive: onDeleteBot ? (id) => onDeleteBot(id) : undefined,
    },
  );
  useLayoutEffect(() => {
    void activeBotId;
    void selectedView;
    if (promptEpoch !== draftEpoch) {
      setPromptEpoch(draftEpoch);
    }
    setStarterUndo(null);
  }, [activeBotId, selectedView, draftEpoch, promptEpoch]);

  useLayoutEffect(() => {
    void activeBotId;
    void effectiveRoomId;
    void selectedView;
    void promptLocked;
    setPendingStarter(null);
    composingPrompt.current = null;
    setRoomReplyMenuOpen(false);
    setRoomDragging(false);
    if (promptLocked) {
      botHistoryByKeyRef.current = {};
      roomHistoryByKeyRef.current = {};
    }
  }, [activeBotId, effectiveRoomId, selectedView, promptLocked]);

  const activeBotPackCopy = useMemo(
    () => (activeBot ? resolveLocalizedPackCopy(activeBot, lang) : null),
    [activeBot, lang],
  );
  const activeBotDisplayName = activeBot ? resolveBotDisplayName(activeBot, lang) : "";
  const directBotRecipientLabel = activeBot
    ? t("bots.workspace.toBot", { name: activeBot.name })
    : "";

  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const changesLocked = estopActive || viewOnly;
  const runPromptInputDisabled = promptLocked || changesLocked || sendBusy;
  const canEditRunPrompt = () =>
    !runPromptInputDisabled &&
    !useConnectionStore.getState().viewOnly &&
    canEditBotPrompt(draftEpoch);
  const setRunPrompt = useCallback(
    (value: string, caret?: number) => {
      if (
        runPromptInputDisabled ||
        useConnectionStore.getState().viewOnly ||
        !canEditBotPrompt(draftEpoch)
      )
        return;
      useBotDraftStore.getState().writeDraft(activeHandle, value, caret);
    },
    [activeHandle, draftEpoch, runPromptInputDisabled],
  );
  const composerHiddenByInspector = Boolean(inspectorOpen && activeBot && !isWideDesktop);
  const liveBotVoiceGuardRef = useRef({
    selectedView,
    activeHandle,
    runPromptInputDisabled,
    promptLocked,
    composerHiddenByInspector,
  });
  liveBotVoiceGuardRef.current = {
    selectedView,
    activeHandle,
    runPromptInputDisabled,
    promptLocked,
    composerHiddenByInspector,
  };
  const liveRoomVoiceGuardRef = useRef<{
    draftKey: string;
    draftLocked: boolean;
  } | null>(null);
  if (selectedView !== "room") {
    liveRoomVoiceGuardRef.current = null;
  }
  const directSendDisabled =
    botFilesBusy ||
    botSendLocked ||
    disconnected ||
    changesLocked ||
    sendBusy ||
    Boolean(controlledBotId && controlledBotId !== activeBotId);
  const activeBotModelScopeKey =
    selectedView === "bot" && activeBotId && !promptLocked
      ? `${activeBotId}:${draftEpoch}:${authEpoch}`
      : null;
  const [botModelSelectionState, setBotModelSelectionState] = useState<{
    readonly scopeKey: string;
    readonly value: BotModelSelection;
  } | null>(null);
  const activeBotModelScopeKeyRef = useRef<string | null>(activeBotModelScopeKey);
  activeBotModelScopeKeyRef.current = activeBotModelScopeKey;
  const draftScope = useConnectionStore((s) => s.draftScope);
  const accountScope = useConnectionStore((s) => s.accountScope);
  const connectionPeriod = useConnectionStore((s) => s.connectionPeriod);
  const snapshotProjects = useOptionalSnapshotData((s) => s.projects, EMPTY_BOT_PROJECTS);
  const selectableBotProjects = useMemo(() => {
    const active = snapshotProjects.filter((project) => !project.archivedAt);
    if (active.length > 0) {
      return active.map((project) => ({ id: project.id, name: project.name }));
    }
    return afProjects.map((project) => ({ id: project.id, name: project.name }));
  }, [snapshotProjects, afProjects]);
  const [selectedProjectIdByMemoryKey, setSelectedProjectIdByMemoryKey] = useState<
    Readonly<Record<string, string>>
  >({});
  useLayoutEffect(() => {
    void authEpoch;
    void draftEpoch;
    void accountScopeKey;
    void connectionPeriod;
    setSelectedProjectIdByMemoryKey((prev) => (Object.keys(prev).length === 0 ? prev : {}));
  }, [authEpoch, draftEpoch, accountScopeKey, connectionPeriod]);
  const boundBotProjectId = activeBot?.projectId?.trim() || "";
  const attachedMaterialProjectId = botMaterialRef?.projectId?.trim() || "";
  const activeBotProjectMemoryKey =
    selectedView === "bot" && activeBotId ? `${activeBotId}:${draftEpoch}:${authEpoch}` : null;
  const activeBotProjectPersistKey =
    selectedView === "bot" && activeBotId && draftScope
      ? `${draftScope.origin}::${draftScope.hostEnvironmentId}::${accountScope ?? draftScope.accountScope ?? ""}::${activeBotId}`
      : null;
  const activeBotProjectId = useMemo(() => {
    if (selectedView !== "bot" || !activeBotId) return "";
    if (attachedMaterialProjectId) return attachedMaterialProjectId;
    const hasMemoryOverride =
      activeBotProjectMemoryKey !== null &&
      Object.hasOwn(selectedProjectIdByMemoryKey, activeBotProjectMemoryKey);
    const persistedMap = activeBotProjectPersistKey ? readSelectedBotProjectIds() : null;
    const hasPersistedOverride =
      activeBotProjectPersistKey !== null &&
      persistedMap !== null &&
      Object.hasOwn(persistedMap, activeBotProjectPersistKey);
    const override =
      activeBotProjectMemoryKey && hasMemoryOverride
        ? (selectedProjectIdByMemoryKey[activeBotProjectMemoryKey] ?? "")
        : activeBotProjectPersistKey && hasPersistedOverride
          ? (persistedMap?.[activeBotProjectPersistKey] ?? "")
          : null;
    const raw = boundBotProjectId ? override || boundBotProjectId : (override ?? "");
    if (!raw) return "";
    if (
      selectableBotProjects.length > 0 &&
      !selectableBotProjects.some((project) => project.id === raw)
    ) {
      return boundBotProjectId &&
        selectableBotProjects.some((project) => project.id === boundBotProjectId)
        ? boundBotProjectId
        : "";
    }
    return raw;
  }, [
    activeBotId,
    activeBotProjectMemoryKey,
    activeBotProjectPersistKey,
    attachedMaterialProjectId,
    boundBotProjectId,
    selectableBotProjects,
    selectedProjectIdByMemoryKey,
    selectedView,
  ]);
  const handleSelectBotProject = useCallback(
    (nextValue: string) => {
      if (!activeBotProjectMemoryKey || attachedMaterialProjectId) return;
      if (boundBotProjectId && nextValue === BOT_PROJECT_NONE_VALUE) return;
      const nextProjectId = nextValue === BOT_PROJECT_NONE_VALUE ? "" : nextValue;
      setSelectedProjectIdByMemoryKey((prev) => ({
        ...prev,
        [activeBotProjectMemoryKey]: nextProjectId,
      }));
      if (activeBotProjectPersistKey) {
        const persisted = readSelectedBotProjectIds();
        writeSelectedBotProjectIds({
          ...persisted,
          [activeBotProjectPersistKey]: nextProjectId,
        });
      }
    },
    [
      activeBotProjectMemoryKey,
      activeBotProjectPersistKey,
      attachedMaterialProjectId,
      boundBotProjectId,
    ],
  );
  const botModelPickerBaseDisabled = directSendDisabled || runPromptInputDisabled || !activeHandle;
  const botModelChangeBlockedRef = useRef(botModelPickerBaseDisabled);
  botModelChangeBlockedRef.current = botModelPickerBaseDisabled;
  const selectedBotModel: BotModelSelection | null =
    activeBotModelScopeKey && botModelSelectionState?.scopeKey === activeBotModelScopeKey
      ? botModelSelectionState.value
      : null;
  const failedModelSelection = activeBotDraftEntry?.failedSend?.modelSelection;
  useLayoutEffect(() => {
    setBotModelSelectionState((prev) => {
      if (prev?.scopeKey === activeBotModelScopeKey) return prev;
      return activeBotModelScopeKey && failedModelSelection
        ? { scopeKey: activeBotModelScopeKey, value: failedModelSelection }
        : null;
    });
  }, [activeBotModelScopeKey, failedModelSelection]);
  const handleBotModelChange = useCallback(
    (targetScopeKey: string, next: BotModelSelection | null) => {
      if (
        !targetScopeKey ||
        activeBotModelScopeKeyRef.current !== targetScopeKey ||
        botModelChangeBlockedRef.current ||
        draftEpoch !== getComposerDraftAuthEpoch() ||
        draftsLocked(useConnectionStore.getState()) ||
        useConnectionStore.getState().viewOnly
      ) {
        return;
      }
      setBotModelSelectionState(next ? { scopeKey: targetScopeKey, value: next } : null);
      useBotDraftStore.getState().writeFailedSendModel(activeHandle, next ?? undefined);
    },
    [activeHandle, draftEpoch],
  );

  const prevFocusBotTriggerRef = useRef(focusBotTrigger);
  const wasStopped = useRef(estopActive);
  const blurRafRef = useRef<number | null>(null);

  useLayoutEffect(() => {
    if (!activeHandle) return;
    if (selectedView !== "bot" || runPromptInputDisabled) {
      if (composingPrompt.current === activeHandle) {
        composingPrompt.current = null;
      }
      useBotDraftStore.getState().flushComposition(activeHandle);
    }
  }, [selectedView, activeHandle, runPromptInputDisabled]);

  useEffect(() => {
    const triggerChanged = focusBotTrigger !== prevFocusBotTriggerRef.current;
    prevFocusBotTriggerRef.current = focusBotTrigger;
    const resuming = wasStopped.current && !estopActive;
    wasStopped.current = estopActive;
    if (!triggerChanged && resuming && document.activeElement !== document.body) return;
    if (!triggerChanged && document.activeElement?.closest("[data-keep-focus]")) return;
    if (
      selectedView !== "bot" ||
      !activeHandle ||
      runPromptInputDisabled ||
      liveBotVoiceGuardRef.current.composerHiddenByInspector
    )
      return;
    const saved = useBotDraftStore.getState().readDraft(activeHandle);
    const shouldFocus = triggerChanged || saved?.wasFocused !== false;
    const el = runPromptRef.current;
    if (shouldFocus && el && document.activeElement !== el) {
      el.focus({ preventScroll: true });
      useBotDraftStore.getState().writeFocus(activeHandle, true);
      if (saved) {
        const pos = Math.min(Math.max(0, saved.caret), saved.text.length);
        if (el instanceof HTMLTextAreaElement) {
          el.setSelectionRange(pos, pos);
        } else {
          setDomSelection(el, { anchor: pos, focus: pos });
        }
      }
    }
  }, [selectedView, activeHandle, focusBotTrigger, runPromptInputDisabled, estopActive]);

  const subscribeFramesRef = useRef(onSubscribeComputerFrames);
  subscribeFramesRef.current = onSubscribeComputerFrames;
  const hasFrameSubscriber = Boolean(onSubscribeComputerFrames);
  const botHoldsScreen = Boolean(
    activeBot &&
      (activeBot.computerState !== "idle" ||
        (liveComputerFrame && liveComputerFrame.botId === activeBot.botId)),
  );
  const showLiveComputerPanel =
    selectedView === "bot" && Boolean(activeBotId) && botHoldsScreen && liveComputerOpen;

  useEffect(() => {
    if (
      !showLiveComputerPanel ||
      !activeBotId ||
      !hasFrameSubscriber ||
      !subscribeFramesRef.current
    ) {
      return;
    }
    const unsubscribe = subscribeFramesRef.current(activeBotId);
    return () => {
      unsubscribe();
    };
  }, [showLiveComputerPanel, activeBotId, hasFrameSubscriber]);

  useEffect(() => {
    const handleEvent = (event: BotRealtimeEvent) => {
      switch (event.type) {
        case "bot.browser.step":
          setBrowserStateByBotId((prev) => {
            const botId = event.payload.botId;
            const current = prev[botId] ?? createEmptyBotBrowserState();
            return { ...prev, [botId]: applyBotBrowserStep(current, event.payload) };
          });
          break;
        case "bot.browser.screenshot":
          setBrowserStateByBotId((prev) => {
            const botId = event.payload.botId;
            const current = prev[botId] ?? createEmptyBotBrowserState();
            return { ...prev, [botId]: applyBotBrowserScreenshot(current, event.payload) };
          });
          break;
        case "bot.browser.wall":
          setBrowserStateByBotId((prev) => {
            const botId = event.payload.botId;
            const current = prev[botId] ?? createEmptyBotBrowserState();
            return { ...prev, [botId]: applyBotBrowserWall(current, event.payload) };
          });
          break;
        case "bot.approval_resolved":
          setBrowserStateByBotId((prev) => {
            const botId = event.payload.botId;
            const current = prev[botId];
            if (
              !current?.pendingApproval ||
              current.pendingApproval.approvalId !== event.payload.approvalId
            ) {
              return prev;
            }
            return { ...prev, [botId]: { ...current, pendingApproval: null } };
          });
          break;
        case "bot.skill.pinned":
        case "bot.skill.unpinned":
        case "bot.skill.installed":
        case "bot.skill.activated":
          if (event.payload.botId === activeBotIdRef.current) {
            void refreshBotSkillsRef.current(event.payload.botId);
          }
          break;
      }
    };
    const offBot = onBotEvent(handleEvent);
    const offLive = onLiveEvent((env) => {
      if (!isBotEnvelope(env)) return;
      handleEvent({
        type: env.type,
        payload: env.payload,
        ts: env.ts,
      } as BotRealtimeEvent);
    });
    return () => {
      offBot();
      offLive();
    };
  }, []);

  const prevServerCapsRef = useRef<Map<string, string>>(new Map());
  useEffect(() => {
    const changedBotIds: string[] = [];
    const nextMap = new Map<string, string>();
    for (const bot of bots) {
      const sig = bot.capabilities
        .map((c) => `${c.capability}:${c.granted ? 1 : 0}:${c.scopeJson ?? ""}`)
        .sort()
        .join(",");
      nextMap.set(bot.botId, sig);
      if (prevServerCapsRef.current.get(bot.botId) !== sig) {
        changedBotIds.push(bot.botId);
      }
    }
    prevServerCapsRef.current = nextMap;
    if (changedBotIds.length > 0) {
      setOptimisticCapabilitiesByBotId((prev) => {
        let mutated = false;
        const next = { ...prev };
        for (const id of changedBotIds) {
          if (id in next) {
            delete next[id];
            mutated = true;
          }
        }
        return mutated ? next : prev;
      });
    }
  }, [bots]);

  const activeBotCards = useMemo(() => {
    if (!activeBot) return [];
    return needsYouCards.filter((card) => card.botId === activeBot.botId);
  }, [needsYouCards, activeBot]);

  const activeBotCapabilities = useMemo(() => {
    if (!activeBot) return [];
    return optimisticCapabilitiesByBotId[activeBot.botId] ?? activeBot.capabilities;
  }, [activeBot, optimisticCapabilitiesByBotId]);

  const activeBotBrowserReadEnabled = activeBotCapabilities.some(
    (c) => c.capability === BOT_BROWSER_READ_CAPABILITY && c.granted,
  );
  const activeBotBrowserInteractEnabled =
    activeBotBrowserReadEnabled &&
    activeBotCapabilities.some(
      (c) => c.capability === BOT_BROWSER_INTERACT_CAPABILITY && c.granted,
    );

  const activeBotBrowserState = useMemo<BotBrowserActivityState>(() => {
    if (!activeBot) return createEmptyBotBrowserState();
    const base =
      browserStatesByBotId?.[activeBot.botId] ??
      browserStateByBotId[activeBot.botId] ??
      createEmptyBotBrowserState();
    const matchingBrowserApproval = activeBotCards.find(
      (card) =>
        card.kind === "approval" &&
        (card.descriptor.tool === "browser_click" || card.descriptor.tool === "browser_type"),
    );
    if (!matchingBrowserApproval) {
      return base;
    }
    const enrichedApproval: BotBrowserPendingApproval = {
      cardId: matchingBrowserApproval.cardId,
      approvalId: matchingBrowserApproval.approvalId,
      botId: matchingBrowserApproval.botId,
      runId: matchingBrowserApproval.runId,
      tool: matchingBrowserApproval.descriptor.tool,
      origin: base.pendingApproval?.origin || matchingBrowserApproval.descriptor.target,
      url: base.pendingApproval?.url || matchingBrowserApproval.descriptor.target,
      targetSummary:
        base.pendingApproval?.targetSummary || matchingBrowserApproval.descriptor.target,
      impactSummary:
        matchingBrowserApproval.descriptor.tool === "browser_click"
          ? "페이지 요소를 클릭하면 화면 상태나 외부 요청이 바뀔 수 있습니다."
          : "페이지 입력란에 텍스트를 입력하면 내용이 전송되거나 저장될 수 있습니다.",
      payloadSha256: matchingBrowserApproval.payloadSha256,
      policyEpoch: matchingBrowserApproval.policyEpoch,
      stepId: base.pendingApproval?.stepId,
    };
    return {
      ...base,
      pendingApproval: enrichedApproval,
    };
  }, [activeBot, activeBotCards, browserStateByBotId, browserStatesByBotId]);

  const activeBotWriteMode: BotWriteMode = activeBot
    ? ((onWriteModeChange
        ? activeBot.writeMode
        : (optimisticWriteModeByBotId[activeBot.botId] ?? activeBot.writeMode)) ?? "read_only")
    : "read_only";

  const readOnlyProviders = (useOptionalSnapshotData((s) => s.providers, undefined) ?? []).flatMap(
    (p) => (p.capabilities?.readOnly && p.enabled !== false ? [p.displayName || p.id] : []),
  );
  const writeScopeLine = describeWriteScope(activeBot?.effectiveWriteScope, readOnlyProviders);

  const handleSelectWriteMode = useCallback(
    (botId: string, writeMode: BotWriteMode) => {
      if (estopActive || bootHold) return;
      if (onWriteModeChange) {
        onWriteModeChange(botId, writeMode);
        return;
      }
      setOptimisticWriteModeByBotId((prev) => ({ ...prev, [botId]: writeMode }));
      void patchBot(botId, { writeMode }).then((res) => {
        if (res.ok) {
          onRefreshWorkspace?.();
        }
        setOptimisticWriteModeByBotId((prev) => {
          if (prev[botId] !== writeMode) return prev;
          const next = { ...prev };
          delete next[botId];
          return next;
        });
      });
    },
    [bootHold, estopActive, onRefreshWorkspace, onWriteModeChange],
  );

  const handleSetBrowserCapabilities = useCallback(
    async (botId: string, readEnabled: boolean, interactEnabled: boolean) => {
      if (
        changesLocked ||
        bootHold ||
        browserCapBusyByBotId[botId] ||
        browserCapInFlightRef.current.has(botId)
      ) {
        return;
      }
      const targetBot = bots.find((b) => b.botId === botId);
      const baseCaps = optimisticCapabilitiesByBotId[botId] ?? targetBot?.capabilities ?? [];
      const grantedBaseCaps = baseCaps.filter((c) => c.granted);
      const preserved = grantedBaseCaps.filter(
        (c) =>
          c.capability !== BOT_BROWSER_READ_CAPABILITY &&
          c.capability !== BOT_BROWSER_INTERACT_CAPABILITY,
      );
      const existingRead = grantedBaseCaps.find(
        (c) => c.capability === BOT_BROWSER_READ_CAPABILITY,
      );
      const existingInteract = grantedBaseCaps.find(
        (c) => c.capability === BOT_BROWSER_INTERACT_CAPABILITY,
      );
      const nextCapsRoster = [
        ...preserved,
        ...(readEnabled
          ? [
              {
                capability: BOT_BROWSER_READ_CAPABILITY,
                granted: true,
                scopeJson: existingRead?.scopeJson ?? '{"enabled":true}',
              },
            ]
          : []),
        ...(readEnabled && interactEnabled
          ? [
              {
                capability: BOT_BROWSER_INTERACT_CAPABILITY,
                granted: true,
                scopeJson: existingInteract?.scopeJson ?? "{}",
              },
            ]
          : []),
      ];
      const nextCapsPayload = nextCapsRoster.map((c) => ({
        capability: c.capability,
        scopeJson:
          c.capability === BOT_BROWSER_READ_CAPABILITY
            ? '{"enabled":true}'
            : c.capability === BOT_BROWSER_INTERACT_CAPABILITY
              ? "{}"
              : (c.scopeJson ?? "{}"),
      }));
      const expectedCapabilities: Array<{ capability: string; scopeJson: string }> = [];
      let hasCompleteExpected = true;
      for (const cap of grantedBaseCaps) {
        if (typeof cap.scopeJson !== "string") {
          hasCompleteExpected = false;
          break;
        }
        expectedCapabilities.push({ capability: cap.capability, scopeJson: cap.scopeJson });
      }

      browserCapInFlightRef.current.add(botId);
      setBrowserCapErrorByBotId((prev) => {
        if (!(botId in prev)) return prev;
        const next = { ...prev };
        delete next[botId];
        return next;
      });
      setBrowserCapBusyByBotId((prev) => ({ ...prev, [botId]: true }));
      setOptimisticCapabilitiesByBotId((prev) => ({ ...prev, [botId]: nextCapsRoster }));

      try {
        if (onUpdateBotCapabilities) {
          await onUpdateBotCapabilities(botId, nextCapsPayload);
        } else {
          const result = await patchBot(botId, {
            capabilities: nextCapsPayload,
            ...(hasCompleteExpected ? { expectedCapabilities } : {}),
          });
          if (!result.ok) {
            setOptimisticCapabilitiesByBotId((prev) => {
              const next = { ...prev };
              delete next[botId];
              return next;
            });
            if (result.code === "bot_capabilities_changed") {
              setBrowserCapErrorByBotId((prev) => ({
                ...prev,
                [botId]: BOT_CAPABILITIES_CHANGED_MESSAGE,
              }));
              onRefreshWorkspace?.();
            } else {
              setBrowserCapErrorByBotId((prev) => ({ ...prev, [botId]: result.error }));
            }
            return;
          }
        }
        onRefreshWorkspace?.();
      } catch (err) {
        setOptimisticCapabilitiesByBotId((prev) => {
          const next = { ...prev };
          delete next[botId];
          return next;
        });
        setBrowserCapErrorByBotId((prev) => ({
          ...prev,
          [botId]: err instanceof Error ? err.message : "브라우저 권한을 저장하지 못했습니다.",
        }));
      } finally {
        browserCapInFlightRef.current.delete(botId);
        setBrowserCapBusyByBotId((prev) => ({ ...prev, [botId]: false }));
      }
    },
    [
      bootHold,
      bots,
      browserCapBusyByBotId,
      changesLocked,
      onRefreshWorkspace,
      onUpdateBotCapabilities,
      optimisticCapabilitiesByBotId,
    ],
  );

  const handleBrowserApprovalAction = useCallback(
    (approval: BotBrowserPendingApproval, action: "approve" | "deny" | "later") => {
      if (action === "later") {
        setBrowserStateByBotId((prev) => {
          const current = prev[approval.botId];
          if (!current) return prev;
          return { ...prev, [approval.botId]: { ...current, pendingApproval: null } };
        });
        return;
      }
      if (approval.cardId && approval.payloadSha256 && typeof approval.policyEpoch === "number") {
        onDispatchTicket({
          cardId: approval.cardId,
          approvalId: approval.approvalId,
          action,
          payloadSha256: approval.payloadSha256,
          policyEpoch: approval.policyEpoch,
        });
      }
      if (action === "deny") {
        setBrowserStateByBotId((prev) => {
          const current = prev[approval.botId];
          if (!current) return prev;
          return { ...prev, [approval.botId]: { ...current, pendingApproval: null } };
        });
      }
    },
    [onDispatchTicket],
  );

  const [resolvedWallRunIds, setResolvedWallRunIds] = useState<readonly string[]>([]);
  const [wallErrorByBotId, setWallErrorByBotId] = useState<
    Record<string, BotBrowserWallError | null>
  >({});
  const shownBrowserState = botRuns.some(
    (run) =>
      run.runId === activeBotBrowserState.activeWall?.runId && ENDED_RUN_STATES.has(run.state),
  )
    ? { ...activeBotBrowserState, activeWall: null }
    : activeBotBrowserState;
  const waitingWallRunId =
    botRuns.find(
      (run) => run.state === "WAITING_HUMAN_WALL" && !resolvedWallRunIds.includes(run.runId),
    )?.runId ?? null;

  const handleResolveBrowserWall = useCallback(
    async (botId: string, action: "finish" | "abort", runId: string | null) => {
      if (browserWallBusyByBotId[botId]) return;
      setBrowserWallBusyByBotId((prev) => ({ ...prev, [botId]: true }));
      setWallErrorByBotId((prev) => ({ ...prev, [botId]: null }));
      try {
        if (onResolveBrowserWall) {
          await onResolveBrowserWall(botId, action, runId);
        } else {
          const result = await postResolveBotBrowserWall(botId, { action, runId });
          if (!result.ok) throw new Error(result.error);
        }
        if (runId) setResolvedWallRunIds((prev) => [...prev, runId]);
        setBrowserStateByBotId((prev) => {
          const current = prev[botId];
          if (!current) return prev;
          return { ...prev, [botId]: { ...current, activeWall: null } };
        });
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        setWallErrorByBotId((prev) => ({ ...prev, [botId]: { runId, message } }));
      } finally {
        setBrowserWallBusyByBotId((prev) => ({ ...prev, [botId]: false }));
        onRefreshWorkspace?.();
      }
    },
    [browserWallBusyByBotId, onRefreshWorkspace, onResolveBrowserWall],
  );

  const chronologicalRuns = useMemo(() => {
    return [...botRuns].sort((a, b) => (a.createdAt ?? 0) - (b.createdAt ?? 0));
  }, [botRuns]);

  const chronologicalMessages = useMemo(() => {
    return [...botMessages].sort(compareBotChatMessages);
  }, [botMessages]);

  const activeBotConversationId =
    activeConversationId?.trim() || chronologicalMessages.at(-1)?.conversationId?.trim() || null;
  const messageSearchKey = useMemo(
    () => JSON.stringify([activeBot?.botId, activeBotConversationId]),
    [activeBot?.botId, activeBotConversationId],
  );
  const botSearchOpen =
    selectedView === "bot" && botSearchState?.key === messageSearchKey && botSearchState.open;
  useLayoutEffect(() => {
    setBotSearchState((prev) =>
      prev && (selectedView !== "bot" || prev.key !== messageSearchKey) ? null : prev,
    );
  }, [messageSearchKey, selectedView]);
  const avatarEditorKey = useMemo(
    () => JSON.stringify([activeBot?.botId, draftEpoch]),
    [activeBot?.botId, draftEpoch],
  );
  const botRailContextKey =
    selectedView === "room" && activeRoom
      ? `room:${activeRoom.roomId}`
      : `${selectedView}:${activeBot?.botId ?? ""}:${activeBotConversationId ?? ""}`;
  const botRailContextKeyRef = useRef(botRailContextKey);
  botRailContextKeyRef.current = botRailContextKey;
  const activeBotTurnId = botRailState.key === botRailContextKey ? botRailState.activeId : null;
  const jumpBotTurnId = botRailState.key === botRailContextKey ? botRailState.jumpId : null;
  const botRailAnnouncement =
    botRailState.key === botRailContextKey ? botRailState.announcement : "";
  const setActiveBotTurnId = useCallback((updater: (prev: string | null) => string | null) => {
    const key = botRailContextKeyRef.current;
    setBotRailState((cur) => {
      const base = cur.key === key ? cur : { key, activeId: null, jumpId: null, announcement: "" };
      const nextActive = updater(base.activeId);
      return cur.key === key && nextActive === base.activeId
        ? cur
        : { ...base, activeId: nextActive };
    });
  }, []);
  const setJumpBotTurnId = useCallback((nextJump: string | null) => {
    const key = botRailContextKeyRef.current;
    setBotRailState((cur) => {
      const base = cur.key === key ? cur : { key, activeId: null, jumpId: null, announcement: "" };
      return cur.key === key && nextJump === base.jumpId ? cur : { ...base, jumpId: nextJump };
    });
  }, []);
  const setBotRailAnnouncement = useCallback((nextAnnouncement: string) => {
    const key = botRailContextKeyRef.current;
    setBotRailState((cur) => {
      const base = cur.key === key ? cur : { key, activeId: null, jumpId: null, announcement: "" };
      return cur.key === key && nextAnnouncement === base.announcement
        ? cur
        : { ...base, announcement: nextAnnouncement };
    });
  }, []);
  const streamConversationId = streamingChatMessage?.conversationId?.trim() || null;
  const scopedStreamingChatMessage =
    streamingChatMessage &&
    (!activeBotConversationId ||
      !streamConversationId ||
      streamConversationId === activeBotConversationId)
      ? streamingChatMessage
      : null;
  const lastFinishedAnswerId = chronologicalMessages.findLast(
    (message) => message.role === "assistant" && isBotChatRowTerminal(message),
  )?.messageId;

  const liveBotProgress = useBotChatProgress(
    activeBot?.botId ?? null,
    activeBotConversationId ?? streamConversationId,
    chronologicalMessages,
  );

  const stopConversationId =
    liveBotProgress?.conversationId?.trim() ||
    scopedStreamingChatMessage?.conversationId?.trim() ||
    activeBotConversationId ||
    null;
  const activeBotIdForStop = activeBot?.botId ?? null;
  const activeBotStopMessageId =
    liveBotProgress?.messageId?.trim() || scopedStreamingChatMessage?.messageId?.trim() || null;
  const hasActiveBotAnswer = Boolean(scopedStreamingChatMessage || liveBotProgress || sendBusy);
  const botStopPending = useBotConversationStopLocked(
    activeBotIdForStop,
    stopConversationId,
    activeBotStopMessageId,
  );

  useLayoutEffect(() => {
    const anchor = olderScrollAnchorRef.current;
    if (anchor && anchor.botId === activeBotIdForStop) {
      const nextFirstId = chronologicalMessages[0]?.messageId ?? null;
      if (nextFirstId && nextFirstId !== anchor.firstId) {
        const listEl = botRunsListRef.current;
        const scrollEl = listEl
          ? hasOverflowScrollY(listEl) && listEl.scrollHeight > listEl.clientHeight
            ? listEl
            : findOuterScrollParent(listEl)
          : null;
        if (scrollEl) {
          const delta = scrollEl.scrollHeight - anchor.prevHeight;
          if (delta > 0) {
            scrollEl.scrollTop = anchor.prevTop + delta;
          }
        }
        olderScrollAnchorRef.current = null;
      } else if (!loadingOlderMessages) {
        olderScrollAnchorRef.current = null;
      }
    }
    if (activeRoom || !activeBotIdForStop || !stopConversationId) return;
    useBotConversationStopStore
      .getState()
      .reconcileTranscript(activeBotIdForStop, stopConversationId, chronologicalMessages);
  }, [
    activeBotIdForStop,
    activeRoom,
    chronologicalMessages,
    loadingOlderMessages,
    stopConversationId,
  ]);

  const botStopBtnRef = useRef<HTMLButtonElement | null>(null);
  const botStopRestoreFocusRef = useRef<{
    botId: string;
    conversationId: string;
    keyboard: boolean;
  } | null>(null);
  const prevBotStopPendingRef = useRef(botStopPending);

  useLayoutEffect(() => {
    const wasPending = prevBotStopPendingRef.current;
    prevBotStopPendingRef.current = botStopPending;
    const target = botStopRestoreFocusRef.current;
    if (botStopPending) {
      if (!target) return;
      if (
        target.botId !== activeBotIdForStop ||
        target.conversationId !== (stopConversationId ?? "")
      ) {
        botStopRestoreFocusRef.current = null;
        return;
      }
      const clearIntent = (event: Event) => {
        const btn = botStopBtnRef.current;
        if (!btn || !(event.target instanceof Node) || !btn.contains(event.target)) {
          botStopRestoreFocusRef.current = null;
        }
      };
      document.addEventListener("focusin", clearIntent, true);
      document.addEventListener("pointerdown", clearIntent, true);
      return () => {
        document.removeEventListener("focusin", clearIntent, true);
        document.removeEventListener("pointerdown", clearIntent, true);
      };
    }
    if (wasPending && target) {
      botStopRestoreFocusRef.current = null;
      const btn = botStopBtnRef.current;
      if (
        !viewOnly &&
        btn &&
        !btn.disabled &&
        target.botId === activeBotIdForStop &&
        target.conversationId === (stopConversationId ?? "") &&
        document.activeElement === document.body
      ) {
        btn.focus({ preventScroll: true });
        const scroller = target.keyboard && findOuterScrollParent(btn);
        if (scroller && scroller.scrollHeight > scroller.clientHeight) {
          const button = btn.getBoundingClientRect();
          const bounds = scroller.getBoundingClientRect();
          if (button.bottom > bounds.bottom) scroller.scrollTop = scroller.scrollHeight;
          else if (button.top < bounds.top) scroller.scrollTop += button.top - bounds.top;
        }
      }
    }
  }, [activeBotIdForStop, botStopPending, stopConversationId, viewOnly]);

  const handleStopActiveBotAnswer = useMemo<(() => void) | undefined>(() => {
    if (!activeBotIdForStop) return undefined;
    if (onStopBotConversation && (stopConversationId || runBusy)) {
      return () => {
        if (useConnectionStore.getState().viewOnly) return;
        useBotConversationStopStore
          .getState()
          .requestStop(
            activeBotIdForStop,
            stopConversationId ?? "",
            activeBotStopMessageId,
            async (conversationId) => {
              try {
                return (await onStopBotConversation(activeBotIdForStop, conversationId)) === true;
              } catch {
                toast.error("답변을 멈추지 못했습니다.");
                return false;
              }
            },
          );
      };
    }
    if (!onStopBotConversation && onToggleBotState) {
      return () => {
        if (useConnectionStore.getState().viewOnly) return;
        onToggleBotState(activeBotIdForStop, "paused");
      };
    }
    return undefined;
  }, [
    activeBotIdForStop,
    activeBotStopMessageId,
    onStopBotConversation,
    onToggleBotState,
    runBusy,
    stopConversationId,
  ]);
  const canShowBotStop =
    hasActiveBotAnswer && !runPrompt.trim() && !hasBotFiles && Boolean(handleStopActiveBotAnswer);

  const normalizedGenUiBlocks = useMemo(() => {
    return genUiBlocks
      .filter((row) => row.status === "open")
      .map((row) => normalizeServerGenUiBlock(row.content, row.blockId));
  }, [genUiBlocks]);

  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const resultChecklistsSupported = isCapabilityAvailable(capabilities, "bots.result_checklists");
  const projectImprovementSupported = isCapabilityAvailable(
    capabilities,
    "bots.project_improvement",
  );
  const projectImprovementHandoffSupported = isCapabilityAvailable(
    capabilities,
    "bots.project_improvement_handoff",
  );
  const materialsCopy = useMemo(() => getProjectMaterialsCopy(lang), [lang]);
  const ambientQueryClient = useContext(QueryClientContext);
  const checklistQueryClient = ambientQueryClient ?? fallbackChecklistQueryClient;
  const connectorsQuery = useQuery(unifiedConnectorsQuery, checklistQueryClient);
  const botBindingsQuery = useQuery(
    {
      queryKey: ["bot-channel-bindings", activeBotId ?? ""],
      queryFn: async ({ signal }) => {
        const res = await fetchBotChannelBindings(activeBotId ?? "", signal);
        return Array.isArray(res?.bindings) ? res.bindings : [];
      },
      enabled: Boolean(ambientQueryClient && activeBotId && !disconnected),
      retry: false,
    },
    checklistQueryClient,
  );

  type ChecklistBlockState = {
    readonly items: Record<string, boolean>;
    readonly readOnly: boolean;
    readonly pendingItemId: string | null;
    readonly error: { readonly code?: string; readonly message: string } | null;
  };
  const [checklistScope] = useState(() => nextChecklistScope++);
  const [checklistToggles, setChecklistToggles] = useState<readonly ChecklistToggle[]>([]);
  const [botMaterialBlockedByBotId, setBotMaterialBlockedByBotId] = useState<
    Record<string, BlockedMaterialSend>
  >({});
  const botMaterialBlocked = activeBotId ? (botMaterialBlockedByBotId[activeBotId] ?? null) : null;
  const [roomMaterialBlockedByScope, setRoomMaterialBlockedByScope] = useState<
    Record<string, BlockedMaterialSend>
  >({});
  const botMaterialRefRef = useRef(botMaterialRef);
  botMaterialRefRef.current = botMaterialRef;
  const roomMaterialRefRef = useRef(roomMaterialRef);
  roomMaterialRefRef.current = roomMaterialRef;

  const toggleBlockIds = useMemo(() => {
    if (!activeBot || !resultChecklistsSupported) return [];
    return normalizedGenUiBlocks
      .filter((b) => b.kind === "toggle_group")
      .map((b) => b.id ?? b.blockId)
      .filter((id): id is string => Boolean(id));
  }, [activeBot, normalizedGenUiBlocks, resultChecklistsSupported]);

  const checklistLoader = onLoadResultChecklist ?? fetchBotResultChecklist;
  const checklistQueries = useQueries(
    {
      queries: toggleBlockIds.map((blockId) => ({
        queryKey: botResultChecklistKey(checklistScope, activeBot?.botId ?? "", blockId),
        enabled: Boolean(
          ambientQueryClient && activeBot && resultChecklistsSupported && !disconnected,
        ),
        staleTime: 0,
        retry: false,
        networkMode: "always" as const,
        queryFn: async ({ signal }: { signal: AbortSignal }): Promise<ChecklistServerState> => {
          const botId = activeBot?.botId ?? "";
          const result = await checklistLoader(botId, blockId, signal);
          if (result.ok) {
            if (!signal.aborted) {
              setChecklistToggles((toggles) =>
                withoutConfirmedToggles(toggles, `${botId}:${blockId}`, result.checklist),
              );
            }
            return { checklist: result.checklist, failure: null };
          }
          if (result.statusCode === 404) return { checklist: null, failure: null };
          const known = checklistQueryClient.getQueryData<ChecklistServerState>(
            botResultChecklistKey(checklistScope, botId, blockId),
          );
          return { checklist: known?.checklist ?? null, failure: result };
        },
      })),
    },
    checklistQueryClient,
  );

  const checklistStateByKey = useMemo(() => {
    const out: Record<string, ChecklistBlockState> = {};
    if (!activeBot || !resultChecklistsSupported) return out;
    toggleBlockIds.forEach((blockId, index) => {
      const stateKey = `${activeBot.botId}:${blockId}`;
      const server = checklistQueries[index]?.data;
      const toggles = checklistToggles.filter((toggle) => toggle.stateKey === stateKey);
      const pending = toggles.filter((toggle) => !toggle.failure);
      const items: Record<string, boolean> = {};
      for (const item of [...(server?.checklist?.items ?? []), ...pending]) {
        items[item.itemId] = item.checked;
      }
      const notices = [server, ...toggles].flatMap((source) => {
        if (!source?.failure) return [];
        const { code, statusCode } = source.failure;
        return [{ code, ...formatChecklistErrorMessage(lang, code, statusCode) }];
      });
      const notice = notices.findLast(({ readOnly }) => readOnly) ?? notices.at(-1) ?? null;
      out[stateKey] = {
        items,
        readOnly: notice?.readOnly ?? false,
        pendingItemId: pending.at(-1)?.itemId ?? null,
        error: notice,
      };
    });
    return out;
  }, [
    activeBot,
    checklistQueries,
    checklistToggles,
    lang,
    resultChecklistsSupported,
    toggleBlockIds,
  ]);
  const checklistRequestByItemRef = useRef(new Map<string, Promise<void>>());
  const checklistWritesRef = useRef(Promise.resolve());

  const handleToggleChecklistItem = useCallback(
    async (botId: string, blockId: string, itemId: string, nextChecked: boolean) => {
      if (!resultChecklistsSupported) return;
      const stateKey = `${botId}:${blockId}`;
      const itemKey = `${stateKey}:${itemId}`;
      const queryKey = botResultChecklistKey(checklistScope, botId, blockId);
      const known = checklistQueryClient.getQueryData<ChecklistServerState>(queryKey);
      const conversationId = known?.checklist?.conversationId ?? activeConversationId;
      const toggle: ChecklistToggle = { stateKey, itemId, checked: nextChecked, failure: null };
      setChecklistToggles((toggles) => [
        ...toggles.filter((other) => other.stateKey !== stateKey || other.itemId !== itemId),
        toggle,
      ]);
      const patcher = onToggleResultChecklistItem ?? patchBotResultChecklistItem;
      const send = async (): Promise<BotResultChecklistResult> => {
        try {
          return await patcher(botId, blockId, itemId, {
            checked: nextChecked,
            ...(conversationId ? { conversationId } : {}),
          });
        } catch {
          return { ok: false, error: "Failed to save checklist item" };
        }
      };
      const settle = async (result: BotResultChecklistResult) => {
        const hadOutdatedRead = checklistQueryClient.isFetching({ queryKey }) > 0;
        await checklistQueryClient.cancelQueries({ queryKey }, { revert: false });
        if (result.ok) {
          const saved = result.checklist;
          checklistQueryClient.setQueryData<ChecklistServerState>(queryKey, (current) => ({
            checklist: mergeSavedChecklist(current?.checklist, saved, itemId),
            failure: current?.failure ?? null,
          }));
        }
        const server = checklistQueryClient.getQueryData<ChecklistServerState>(queryKey);
        setChecklistToggles((toggles) => {
          const others = toggles.filter((other) => other !== toggle);
          if (result.ok) return withoutConfirmedToggles(others, stateKey, server?.checklist);
          return others.length < toggles.length
            ? [...others, { ...toggle, failure: result }]
            : toggles;
        });
        if (!result.ok || hadOutdatedRead || server?.failure) {
          void checklistQueryClient.invalidateQueries({ queryKey });
        }
      };
      const requests = checklistRequestByItemRef.current;
      const earlierRequest = requests.get(itemKey);
      const request = (earlierRequest ? earlierRequest.then(send) : send()).then((result) => {
        checklistWritesRef.current = checklistWritesRef.current.then(() => settle(result));
        return checklistWritesRef.current;
      });
      requests.set(itemKey, request);
      await request;
      if (requests.get(itemKey) === request) requests.delete(itemKey);
    },
    [
      activeConversationId,
      checklistQueryClient,
      checklistScope,
      onToggleResultChecklistItem,
      resultChecklistsSupported,
    ],
  );

  const selectBot = (botId: string) => {
    setInternalSelectedBotId(botId);
    setInternalSelectedRoomId(null);
    setRoomReplyMenuOpen(false);
    onSelectRoom?.(null);
    onSelectBot?.(botId);
    setLiveComputerOpen(false);
    setRoutinesDisclosureOpen(false);
  };

  const botsById = useMemo(
    () => new Map(orderedBots.map((bot) => [bot.botId, bot])),
    [orderedBots],
  );
  const activeRoomMembers = useMemo(() => {
    return (activeRoom?.members ?? []).flatMap((id) => {
      const bot = botsById.get(id);
      return bot && bot.status !== "paused" ? [{ botId: id, name: bot.name }] : [];
    });
  }, [activeRoom?.members, botsById]);
  const roomDelegateMembers = useMemo(() => {
    return (activeRoom?.members ?? []).flatMap((id) => {
      const bot = botsById.get(id);
      return bot && bot.autonomyLevel === 3 && bot.status !== "paused"
        ? [{ botId: id, name: bot.name }]
        : [];
    });
  }, [activeRoom?.members, botsById]);
  const roomAudience = useMemo(
    () => activeRoom?.members?.map((id) => botsById.get(id)?.name ?? id).join(", "),
    [activeRoom?.members, botsById],
  );
  const activeRoomDraftKey = activeRoom ? (activeRoom.roomSendScope ?? activeRoom.roomId) : "";
  const activeRoomMessages = useMemo(
    () =>
      activeRoom
        ? mergeRoomMessages(
            activeRoom.messages ?? [],
            optimisticMessagesByRoomId[activeRoomDraftKey] ?? [],
          )
        : [],
    [activeRoom, activeRoomDraftKey, optimisticMessagesByRoomId],
  );
  const roomTarget = useRef({ activeRoom, activeRoomMembers, estopActive, botSendLocked });
  useLayoutEffect(() => {
    roomTarget.current = { activeRoom, activeRoomMembers, estopActive, botSendLocked };
    return () => {
      roomTarget.current.activeRoom = null;
    };
  }, [activeRoom, activeRoomMembers, estopActive, botSendLocked]);

  const handleRoomReplyToBot = (roomId: string, botId: string) => {
    setRoomReplyTargetByRoomId((prev) => ({
      ...prev,
      [roomId]: { mode: "bot", botId },
    }));
    setRoomReplyMenuOpen(false);
    roomPromptRef.current?.focus();
  };

  const handleRoomReplyTargetChange = (roomId: string, nextTarget: RoomReplyTarget | null) => {
    setRoomReplyTargetByRoomId((prev) => ({
      ...prev,
      [roomId]: nextTarget,
    }));
    setRoomReplyMenuOpen(false);
  };

  const commitRoomDoc = (roomId: string, nextDoc: ComposerDocument) => {
    const hasChip = nextDoc.segments.some((seg) => seg.kind === "chip");
    const nextSegments = hasChip ? [...nextDoc.segments] : undefined;
    const nextSerialized = serializeSegments(nextDoc.segments, nextDoc.attachments);
    roomSelectionRef.current = nextDoc.selection;
    roomSegmentsRef.current = { ...roomSegmentsRef.current, [roomId]: nextSegments };
    roomPromptRefMap.current = { ...roomPromptRefMap.current, [roomId]: nextSerialized };
    roomAttachmentsRef.current = {
      ...roomAttachmentsRef.current,
      [roomId]: [...nextDoc.attachments],
    };
    setRoomSegmentsByRoomId((prev) => {
      const next = { ...prev, [roomId]: nextSegments };
      roomSegmentsRef.current = next;
      return next;
    });
    setRoomPromptByRoomId((prev) => {
      const nextMap = { ...prev, [roomId]: nextSerialized };
      roomPromptRefMap.current = nextMap;
      return nextMap;
    });
    setRoomAttachmentsByRoomId((prev) => {
      const nextList = [...nextDoc.attachments];
      const nextMap = { ...prev, [roomId]: nextList };
      roomAttachmentsRef.current = nextMap;
      return nextMap;
    });
  };

  const clearRoomDraftState = (roomId: string) => {
    roomDraftGenRef.current[roomId] = (roomDraftGenRef.current[roomId] ?? 0) + 1;
    delete roomHistoryByKeyRef.current[roomId];
    roomSegmentsRef.current = { ...roomSegmentsRef.current, [roomId]: undefined };
    roomPromptRefMap.current = { ...roomPromptRefMap.current, [roomId]: "" };
    roomAttachmentsRef.current = { ...roomAttachmentsRef.current, [roomId]: [] };
    setRoomSegmentsByRoomId((prev) => {
      const next = { ...prev, [roomId]: undefined };
      roomSegmentsRef.current = next;
      return next;
    });
    setRoomPromptByRoomId((prev) => ({ ...prev, [roomId]: "" }));
    setRoomAttachmentsByRoomId((prev) => {
      const nextMap = { ...prev, [roomId]: [] };
      roomAttachmentsRef.current = nextMap;
      return nextMap;
    });
  };

  const handleAttachBotFiles = async (files: File[], boundary?: number) => {
    if (!files.length || !activeHandle || readingBotFiles.current || !canEditRunPrompt()) return;
    const store = useBotDraftStore.getState();
    const existing = store.readDraft(activeHandle)?.attachments;
    readingBotFiles.current = true;
    setBotFilesBusy(true);
    try {
      const { attachments, issues } = await filesToAttachments(files, existing);
      const current = useBotDraftStore.getState();
      if (
        liveBotVoiceGuardRef.current.runPromptInputDisabled ||
        useConnectionStore.getState().viewOnly ||
        !canEditBotPrompt(draftEpoch) ||
        !current.resolveHandleKey(activeHandle)
      )
        return;
      for (const issue of issues) toast.error(issue.message);
      if (!attachments.length) return;
      const liveEntry = current.readDraft(activeHandle);
      const live = liveEntry?.attachments;
      if (live !== existing && (live?.length || existing?.length)) return;
      const botKey = activeHandle.scopeKey;
      const curDoc = resolveDocument(
        liveEntry?.text ?? "",
        live ?? [],
        liveEntry?.segments,
        botSelectionRef.current,
      );
      const at = boundary ?? curDoc.selection.focus;
      const prevHist = botHistoryByKeyRef.current[botKey] ?? createDocHistory();
      botHistoryByKeyRef.current[botKey] = pushDocHistory(prevHist, curDoc);
      const { doc: nextDoc } = insertFilesAtBoundary(curDoc, attachments, at);
      botSelectionRef.current = nextDoc.selection;
      current.writeDraft(
        activeHandle,
        serializeSegments(nextDoc.segments, nextDoc.attachments),
        nextDoc.selection.focus,
        nextDoc.attachments,
        nextDoc.segments,
      );
    } finally {
      readingBotFiles.current = false;
      setBotFilesBusy(false);
    }
  };

  const handleAttachRoomFiles = async (roomId: string, files: File[], boundary?: number) => {
    if (files.length === 0 || changesLocked || !canEditBotPrompt(draftEpoch)) return;
    const startGen = roomDraftGenRef.current[roomId] ?? 0;
    const startEpoch = draftEpoch;
    const existingSnapshot = roomAttachmentsRef.current[roomId] ?? [];
    const { attachments, tooLarge, issues } = await filesToAttachments(files, existingSnapshot);
    if (
      startEpoch !== getComposerDraftAuthEpoch() ||
      (roomDraftGenRef.current[roomId] ?? 0) !== startGen ||
      !canEditBotPrompt(startEpoch)
    )
      return;
    const mergedIssues = [...issues];
    let acceptedCount = 0;
    if (attachments.length > 0) {
      const latestAttachments = roomAttachmentsRef.current[roomId] ?? [];
      const latestText = roomPromptRefMap.current[roomId] ?? "";
      const latestSegments = roomSegmentsRef.current[roomId];
      const curDoc = resolveDocument(
        latestText,
        latestAttachments,
        latestSegments,
        roomSelectionRef.current,
      );
      const at = boundary ?? curDoc.selection.focus;
      const {
        doc: nextDoc,
        accepted,
        rejectedCount,
        rejectedSizeCount,
      } = insertFilesAtBoundary(curDoc, attachments, at);
      acceptedCount = accepted.length;
      if (accepted.length > 0) {
        const prevHist = roomHistoryByKeyRef.current[roomId] ?? createDocHistory();
        roomHistoryByKeyRef.current[roomId] = pushDocHistory(prevHist, curDoc);
        commitRoomDoc(roomId, nextDoc);
      }
      if (rejectedCount > 0 && !mergedIssues.some((issue) => issue.code === "max_count")) {
        mergedIssues.push({
          code: "max_count",
          message: `파일은 ${MAX_ATTACHMENTS_PER_MESSAGE}개까지 붙일 수 있어요. ${rejectedCount}개는 붙이지 못했어요.`,
        });
      }
      if (
        rejectedSizeCount > 0 &&
        !mergedIssues.some((issue) => issue.code === "total_too_large")
      ) {
        mergedIssues.push({
          code: "total_too_large",
          message: `전체 첨부 파일 크기는 ${MAX_TOTAL_ATTACHMENT_MB} MB를 넘을 수 없습니다.`,
        });
      }
    }
    if (tooLarge.length > 0) {
      toast.error(`파일당 최대 ${MAX_ATTACHMENT_MB} MB까지 첨부할 수 있습니다.`, {
        description: tooLarge.join(", "),
      });
    }
    for (const issue of mergedIssues) {
      if (issue.code !== "too_large") {
        toast.error(issue.message);
      }
    }
    if (mergedIssues.length > 0) {
      setRoomSendErrorByRoomId((prev) => ({
        ...prev,
        [roomId]: mergedIssues[0]?.message ?? null,
      }));
    } else if (acceptedCount > 0) {
      setRoomSendErrorByRoomId((prev) => ({ ...prev, [roomId]: null }));
    }
  };

  const handleRemoveRoomAttachment = (roomId: string, attachmentId: string) => {
    const existing = roomAttachmentsRef.current[roomId] ?? [];
    const liveText = roomPromptRefMap.current[roomId] ?? "";
    const curDoc = resolveDocument(
      liveText,
      existing,
      roomSegmentsRef.current[roomId],
      roomSelectionRef.current,
    );
    const prevHist = roomHistoryByKeyRef.current[roomId] ?? createDocHistory();
    roomHistoryByKeyRef.current[roomId] = pushDocHistory(prevHist, curDoc);
    const nextDoc = removeAttachmentAtomic(curDoc, attachmentId);
    commitRoomDoc(roomId, nextDoc);
  };

  const handleRoomDrop = (roomId: string, event: DragEvent<HTMLFormElement>) => {
    event.preventDefault();
    setRoomDragging(false);
    if (estopActive || roomOutbox.isSendingSync(roomId) || roomOutbox.hasPending(roomId)) return;
    const files = Array.from(event.dataTransfer.files);
    if (files.length === 0) return;
    void handleAttachRoomFiles(roomId, files);
  };

  const handleSendRoomMessage = async (
    room: BotRoomSummary,
    action: PostBotRoomMessagePayload["sendMode"] | "resume" = "steer",
  ) => {
    if (
      isClientDisconnected() ||
      roomOutbox.restoring ||
      botSendLocked ||
      !canEditBotPrompt(draftEpoch) ||
      (!room.roomSendScope && !onSendRoomMessage)
    )
      return;
    const draftKey = room.roomSendScope ?? room.roomId;
    const pending = roomOutbox.getPending(draftKey);
    if (
      pending &&
      (pending.deliveryState !== "retryable" ||
        roomHasExecutionHold(room, pending.payload.clientMessageId))
    )
      return;
    const attachedRoomMaterial = roomMaterialRef;
    const expectedWireMaterial = attachedRoomMaterial
      ? toWireMaterialRef(attachedRoomMaterial)
      : undefined;
    const pendingMaterial = pending?.payload.materialRef;
    const pendingMaterialMatches =
      (!pendingMaterial && !expectedWireMaterial) ||
      (Boolean(pendingMaterial) &&
        Boolean(expectedWireMaterial) &&
        pendingMaterial?.id === expectedWireMaterial?.id &&
        pendingMaterial?.projectId === expectedWireMaterial?.projectId &&
        pendingMaterial?.sha256 === expectedWireMaterial?.sha256 &&
        pendingMaterial?.kind === expectedWireMaterial?.kind);
    if (pending && !pendingMaterialMatches) {
      roomOutbox.cancelPending(draftKey, pending.payload.clientMessageId);
    }
    const retry = pending && pendingMaterialMatches ? pending.payload : undefined;
    const resume = retry ? retry.resume === true : action === "resume";
    const mode = roomComposerMode(room);
    if (
      mode === "blocked" ||
      (!retry && mode === "resume" && !resume) ||
      (!retry && resume && mode !== "resume")
    ) {
      return;
    }
    const rawText = roomPromptByRoomId[draftKey] ?? "";
    const trimmed = rawText.trim();
    const currentAttachments = roomAttachmentsRef.current[draftKey] ?? [];
    if (
      (!retry && trimmed.length === 0 && currentAttachments.length === 0) ||
      estopActive ||
      roomOutbox.isSendingSync(draftKey)
    ) {
      return;
    }
    const rawReplyTarget = roomReplyTargetByRoomId[draftKey] ?? null;
    if (rawReplyTarget === "reselect") return;
    const replyTarget = retry ? retry.replyTarget : (rawReplyTarget ?? undefined);
    if (replyTarget && !reconcileRoomReplyTarget(replyTarget, activeRoomMembers)) return;
    const payload: PostBotRoomMessagePayload = retry ?? {
      clientMessageId: roomRequestId(),
      ...(room.roomSendScope ? { roomSendScope: room.roomSendScope } : {}),
      content: trimmed,
      sendMode: action === "resume" ? "steer" : action,
      ...(resume ? { resume: true } : {}),
      ...(action !== "steer" ? { turnSeq: room.turnSeq } : {}),
      ...(replyTarget ? { replyTarget } : {}),
      ...(currentAttachments.length > 0
        ? { attachments: toInputAttachments(currentAttachments) }
        : {}),
      ...(expectedWireMaterial ? { materialRef: expectedWireMaterial } : {}),
    };
    const ticket = roomOutbox.beginSend(draftKey, payload.clientMessageId);
    if (!ticket) return;
    setRoomSendBusyByRoomId((prev) => ({ ...prev, [draftKey]: true }));
    setRoomSendErrorByRoomId((prev) => ({ ...prev, [draftKey]: null }));
    setRoomReplyMenuOpen(false);
    let settled = false;
    try {
      const send = onSendRoomMessage ?? postBotRoomMessage;
      await roomOutbox.persistBeforeSend(ticket, payload, Boolean(retry));
      const current = roomTarget.current;
      const live = current.activeRoom;
      const connection = useConnectionStore.getState();
      if (
        !live ||
        live.roomId !== room.roomId ||
        live.roomSendScope !== room.roomSendScope ||
        roomComposerMode(live) === "blocked" ||
        current.estopActive ||
        current.botSendLocked ||
        draftEpoch !== getComposerDraftAuthEpoch() ||
        draftsLocked(connection) ||
        connection.hostMode !== "normal" ||
        (replyTarget && !reconcileRoomReplyTarget(replyTarget, current.activeRoomMembers))
      ) {
        if (!retry) {
          roomOutbox.completeSend(ticket);
          settled = true;
        }
        return;
      }
      const result: PostBotRoomMessageResult = isClientDisconnected()
        ? { ok: false, error: offlineActionErrorMessage() }
        : await send(room.roomId, payload);
      if (!result.ok) {
        settled = true;
        roomOutbox.failSend(ticket, payload, result);
        if (draftEpoch !== getComposerDraftAuthEpoch()) return;
        const materialReason = attachedRoomMaterial ? classifyMaterialApiError(result) : null;
        if (attachedRoomMaterial && materialReason) {
          setRoomMaterialBlockedByScope((prev) => ({
            ...prev,
            [draftKey]: {
              projectId: attachedRoomMaterial.projectId,
              reason: materialReason,
              material: attachedRoomMaterial,
              serverMessage: result.error,
            },
          }));
        }
        if (
          replyTarget?.mode === "bot" &&
          (result.code === "invalid_reply_target" ||
            result.error.toLowerCase().includes("invalid_reply_target"))
        ) {
          setRoomReplyTargetByRoomId((prev) => ({ ...prev, [draftKey]: "reselect" }));
        }
        if (result.statusCode === 409 || result.statusCode === 401 || result.statusCode === 403) {
          onRefreshRoom?.(room.roomId);
        }
        setRoomSendErrorByRoomId((prev) => ({ ...prev, [draftKey]: result.error }));
        toast.error(result.error);
        return;
      }
      settled = true;
      roomOutbox.completeSend(ticket);
      if (draftEpoch !== getComposerDraftAuthEpoch()) return;
      if (attachedRoomMaterial) {
        setRoomMaterialBlockedByScope((prev) => {
          if (!(draftKey in prev)) return prev;
          const next = { ...prev };
          delete next[draftKey];
          return next;
        });
        const liveRoomMaterial = roomMaterialRefRef.current;
        if (
          liveRoomMaterial &&
          liveRoomMaterial.id === attachedRoomMaterial.id &&
          liveRoomMaterial.projectId === attachedRoomMaterial.projectId &&
          liveRoomMaterial.sha256 === attachedRoomMaterial.sha256 &&
          liveRoomMaterial.kind === attachedRoomMaterial.kind
        ) {
          onChangeRoomMaterialRef?.(null);
        }
      }
      if (result.queued) toast.success("대기열에 추가했어요.");
      else if (payload.sendMode === "stop_and_send" && result.message)
        toast.success("이전 답변을 중단하고 새 요청을 보냈어요.");
      clearRoomDraftState(draftKey);
      if (result.message) {
        const sentMessage = result.message;
        setOptimisticMessagesByRoomId((prev) => {
          const existing = prev[draftKey] ?? [];
          const nextMerged = mergeRoomMessages(existing, [sentMessage]);
          return { ...prev, [draftKey]: nextMerged };
        });
      }
      onRefreshRoom?.(room.roomId);
      onRefreshWorkspace?.();
    } finally {
      if (!settled) roomOutbox.abortSendAttempt(ticket);
      setRoomSendBusyByRoomId((prev) => ({ ...prev, [draftKey]: false }));
    }
  };

  const deliveryRequest = useRef<AbortController | null>(null);
  const [checkingDelivery, setCheckingDelivery] = useState(false);
  const [resumeOffer, setResumeOffer] = useState<{
    payload: PostBotRoomMessagePayload;
    token: string;
  } | null>(null);
  const deliveryLocked = botSendLocked || promptLocked || disconnected || estopActive;
  const deliveryOwner = useMemo(
    () => JSON.stringify([effectiveRoomId, scope, draftEpoch, deliveryLocked]),
    [effectiveRoomId, scope, draftEpoch, deliveryLocked],
  );
  useLayoutEffect(() => {
    void deliveryOwner;
    setResumeOffer(null);
    setCheckingDelivery(false);
    return () => {
      deliveryRequest.current?.abort();
      deliveryRequest.current = null;
    };
  }, [deliveryOwner]);

  const clearDeliveredDraft = (draftKey: string, payload: PostBotRoomMessagePayload) => {
    const prompt = roomPromptByRoomId[draftKey] ?? "";
    const attachments = roomAttachmentsByRoomId[draftKey];
    const roomEl = roomPromptRef.current;
    const roomElValue =
      roomEl instanceof HTMLTextAreaElement
        ? roomEl.value
        : (roomEl?.getAttribute("data-serialized-value") ?? prompt);
    if (
      roomElValue === prompt &&
      prompt.trim() === payload.content &&
      roomAttachmentsRef.current[draftKey] === attachments &&
      matchesRoomAttachments(attachments ?? [], payload.attachments ?? [])
    ) {
      roomDraftGenRef.current[draftKey] = (roomDraftGenRef.current[draftKey] ?? 0) + 1;
      delete roomHistoryByKeyRef.current[draftKey];
      setRoomSegmentsByRoomId((prev) => {
        const next = { ...prev, [draftKey]: undefined };
        roomSegmentsRef.current = next;
        return next;
      });
      setRoomPromptByRoomId((prev) =>
        prev[draftKey] === prompt ? { ...prev, [draftKey]: "" } : prev,
      );
      setRoomAttachmentsByRoomId((prev) => {
        if (prev[draftKey] !== attachments) return prev;
        const nextMap = { ...prev, [draftKey]: [] };
        roomAttachmentsRef.current = nextMap;
        return nextMap;
      });
    }
  };

  const handleRecheckBlockedRoomDelivery = async (
    room: BotRoomSummary,
    pending: PendingRoomRetry,
    confirmResume = false,
  ) => {
    const draftKey = room.roomSendScope;
    const payload = pending.payload;
    if (
      !draftKey ||
      draftKey !== payload.roomSendScope ||
      deliveryLocked ||
      deliveryRequest.current ||
      roomOutbox.getPending(draftKey) !== pending ||
      !canEditBotPrompt(draftEpoch) ||
      isClientDisconnected() ||
      useConnectionStore.getState().hostMode !== "normal"
    )
      return;
    if (
      confirmResume &&
      (!resumeOffer || resumeOffer.payload !== payload || roomComposerMode(room) === "blocked")
    )
      return;
    const promptRevision = roomPromptRevision.current;
    const resumeToken = confirmResume ? resumeOffer?.token : undefined;
    const controller = new AbortController();
    const current = () =>
      !controller.signal.aborted &&
      deliveryRequest.current === controller &&
      canEditBotPrompt(draftEpoch) &&
      roomTarget.current.activeRoom?.roomId === room.roomId &&
      roomTarget.current.activeRoom.roomSendScope === draftKey;
    deliveryRequest.current = controller;
    setCheckingDelivery(true);
    setResumeOffer(null);
    try {
      const outcome = await roomOutbox.recheckBlockedDelivery(
        draftKey,
        payload.clientMessageId,
        async (id) => {
          try {
            const result =
              onRecheckRoomDelivery && !confirmResume
                ? await onRecheckRoomDelivery(room.roomId, id)
                : await checkRoomDelivery(
                    room.roomId,
                    draftKey,
                    id,
                    controller.signal,
                    resumeToken,
                  );
            if (!current()) return null;
            if (confirmResume && result.status !== "accepted") return { status: "lookup_failed" };
            return result;
          } catch {
            return current() ? { status: "lookup_failed" } : null;
          }
        },
      );
      if (!outcome || !current()) return;
      if (outcome.status === "accepted") {
        if (roomPromptRevision.current === promptRevision) clearDeliveredDraft(draftKey, payload);
        toast.success("요청이 접수됐어요. 답변은 이 대화에 표시됩니다.");
        onRefreshRoom?.(room.roomId);
        onRefreshWorkspace?.();
        return;
      }
      if (outcome.status === "resumable") {
        setResumeOffer({ payload, token: outcome.resumeToken });
      }
      const message =
        outcome.status === "resumable"
          ? null
          : outcome.status === "reserved"
            ? "원래 요청이 대기 중이거나 실행을 준비하고 있어요."
            : outcome.status === "unknown"
              ? "아직 실행 여부를 확인할 수 없어요. 잠시 후 다시 확인해 주세요."
              : confirmResume
                ? "재개 여부를 확인할 수 없어요. 전송 상태를 다시 확인해 주세요."
                : "전송 결과를 확인할 수 없어요. 잠시 후 다시 확인해 주세요.";
      setRoomSendErrorByRoomId((prev) => ({ ...prev, [draftKey]: message }));
    } finally {
      if (deliveryRequest.current === controller) {
        deliveryRequest.current = null;
        setCheckingDelivery(false);
      }
    }
  };

  const handleRoomComposerSubmit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!activeRoom) return;
    void handleSendRoomMessage(activeRoom);
  };

  const handleRoomPromptKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      if (activeRoom) {
        void handleSendRoomMessage(activeRoom);
      }
    }
  };

  const cardDraftEpochs = useRef<Record<string, number>>({});
  const commitRoomCardMutation = useCommitRoomCardMutation({
    commitFn: (roomId, cardId, payload) =>
      onCommitRoomCard
        ? onCommitRoomCard(roomId, cardId, payload)
        : commitRoomCard(roomId, cardId, payload),
    onOptimistic: (roomId, cardId, optimisticCard) => {
      setOptimisticCardsByRoomId((prev) => ({
        ...prev,
        [roomId]: { ...(prev[roomId] ?? {}), [cardId]: optimisticCard },
      }));
    },
    onRollback: (roomId, cardId) => {
      setOptimisticCardsByRoomId((prev) => {
        const roomMap = prev[roomId];
        if (!roomMap || !(cardId in roomMap)) return prev;
        const nextRoom = { ...roomMap };
        delete nextRoom[cardId];
        return { ...prev, [roomId]: nextRoom };
      });
    },
    onFailed: (vars, result) => {
      setCardFeedbackById((prev) => ({
        ...prev,
        [vars.card.cardId]: { tone: "failed", text: result.error },
      }));
      toast.error(result.error);
      if (result.statusCode === 410 || result.code === "card_expired") {
        onRefreshRoom?.(vars.roomId);
        onRefreshWorkspace?.();
      }
    },
    onReconciled: (vars, result, settledCard) => {
      const { roomId, card, payload } = vars;
      if (result.alreadySettled) {
        if (settledCard) {
          setOptimisticCardsByRoomId((prev) => ({
            ...prev,
            [roomId]: { ...(prev[roomId] ?? {}), [card.cardId]: settledCard },
          }));
        }
        const settledNotice = "이미 처리된 제안 카드입니다.";
        setCardFeedbackById((prev) => ({
          ...prev,
          [card.cardId]: { tone: "idle", text: settledNotice },
        }));
        toast(settledNotice);
        onRefreshRoom?.(roomId);
        onRefreshWorkspace?.();
        return;
      }

      const resolvedAction = result.committedAction || payload.actionKind || "";
      if (settledCard) {
        setOptimisticCardsByRoomId((prev) => ({
          ...prev,
          [roomId]: { ...(prev[roomId] ?? {}), [card.cardId]: settledCard },
        }));
      }

      if (resolvedAction === "continue_with_bot") {
        if (cardDraftEpochs.current[card.cardId] !== getComposerDraftAuthEpoch()) return;
        const paramBotId =
          typeof payload.params?.botId === "string" ? payload.params.botId.trim() : "";
        const targetBotId = result.prefill?.botId?.trim() || paramBotId || card.botId?.trim() || "";
        const targetBotExists =
          targetBotId.length > 0 && orderedBots.some((bot) => bot.botId === targetBotId);
        const paramPrompt =
          typeof payload.params?.prompt === "string" ? payload.params.prompt.trim() : "";
        const prefillPrompt =
          result.prefill?.prompt?.trim() ||
          paramPrompt ||
          card.prompt?.trim() ||
          card.reason?.trim() ||
          "";
        if (!targetBotExists) {
          const missingBotText = "대상 봇을 찾을 수 없어 1:1 대화를 열 수 없습니다.";
          setCardFeedbackById((prev) => ({
            ...prev,
            [card.cardId]: { tone: "failed", text: missingBotText },
          }));
          toast.error(missingBotText);
        } else {
          const prefill = useBotDraftStore
            .getState()
            .prefillIfEmpty(activeHandle, targetBotId, prefillPrompt);
          selectBot(targetBotId);
          if (prefill.applied) {
            schedulePromptSelection(prefillPrompt, prefillPrompt.length);
          }
          toast.success(
            prefill.existingNonEmpty
              ? "1:1 대화로 이동했습니다. 기존 작성 중인 초안은 유지했습니다."
              : (result.message ?? "1:1 대화로 이어갑니다."),
          );
        }
      } else if (resolvedAction === "start_coding_new_branch") {
        if (result.delegated && result.afRunId) {
          const delegatedText = result.message ?? `af 코딩 실행을 시작했습니다 (${result.afRunId})`;
          setCardFeedbackById((prev) => ({
            ...prev,
            [card.cardId]: { tone: "done", text: delegatedText },
          }));
          toast.success(delegatedText);
        } else {
          const paramProjectId =
            typeof payload.params?.projectId === "string" ? payload.params.projectId.trim() : "";
          const paramBranch =
            typeof payload.params?.branchName === "string" ? payload.params.branchName.trim() : "";
          const paramTask =
            typeof payload.params?.task === "string" ? payload.params.task.trim() : "";
          const projectId = result.prefill?.projectId?.trim() || paramProjectId || null;
          const branchName = result.prefill?.branchName?.trim() || paramBranch || "";
          const task =
            result.prefill?.task?.trim() ||
            paramTask ||
            card.prompt?.trim() ||
            card.reason?.trim() ||
            "";
          const defaultBranch = result.prefill?.defaultBranch ?? null;
          if (onOpenCodingSessionPrefill) {
            onOpenCodingSessionPrefill({ projectId, task, branchName, defaultBranch });
            const prefillText =
              result.message ??
              (branchName
                ? `새 브랜치 코딩 초안을 채웠습니다 (${branchName})`
                : "새 코딩 세션 초안을 채웠습니다.");
            setCardFeedbackById((prev) => ({
              ...prev,
              [card.cardId]: { tone: "done", text: prefillText },
            }));
            toast.success(prefillText);
          } else if (!projectId) {
            const missingProjectText =
              "연결된 프로젝트가 지정되지 않아 코딩 세션 초안을 열 수 없습니다. 프로젝트를 선택해 진행해 주세요.";
            setCardFeedbackById((prev) => ({
              ...prev,
              [card.cardId]: { tone: "idle", text: missingProjectText },
            }));
            toast(missingProjectText);
          } else {
            const draftKey = newSessionDraftKey(projectId);
            const existingDraftText = (
              useComposerStore.getState().drafts[draftKey]?.text ?? ""
            ).trim();
            const existingWorkKey = (
              useNewSessionStore.getState().drafts[projectId]?.workKey ?? ""
            ).trim();
            const draftText =
              branchName && task && !task.includes(branchName)
                ? `브랜치: ${branchName}\n\n${task}`
                : task || (branchName ? `브랜치: ${branchName}` : "");
            const keptExistingDraft = existingDraftText.length > 0;
            if (draftText && !keptExistingDraft) {
              useComposerStore.getState().setText(draftKey, draftText);
            }
            if (branchName && existingWorkKey.length === 0) {
              useNewSessionStore.getState().setWorkKey(projectId, branchName);
            }
            void router?.navigate({ to: "/projects/$projectId/new", params: { projectId } });
            const prefillText = keptExistingDraft
              ? "기존 새 세션 초안을 유지한 채 프로젝트 화면으로 이동합니다."
              : (result.message ??
                (branchName
                  ? `새 브랜치 코딩 초안을 채웠습니다 (${branchName})`
                  : "새 코딩 세션 초안을 채웠습니다."));
            setCardFeedbackById((prev) => ({
              ...prev,
              [card.cardId]: { tone: "done", text: prefillText },
            }));
            toast.success(prefillText);
          }
        }
      } else if (resolvedAction === "save_research_artifact") {
        const savedText =
          result.message ??
          (result.artifactPath
            ? `조사 문서를 저장했습니다 (${result.artifactPath})`
            : "조사 문서를 저장했습니다.");
        setCardFeedbackById((prev) => ({
          ...prev,
          [card.cardId]: { tone: "done", text: savedText },
        }));
        toast.success(savedText);
      } else if (resolvedAction === "generate_wireframe_preview") {
        const previewText =
          result.message ??
          (result.previewPath
            ? `와이어프레임 프리뷰를 생성했습니다 (${result.previewPath})`
            : "와이어프레임 프리뷰를 생성했습니다.");
        setCardFeedbackById((prev) => ({
          ...prev,
          [card.cardId]: { tone: "done", text: previewText },
        }));
        toast.success(previewText);
      } else if (resolvedAction === "create_new_project") {
        const projectText =
          result.message ??
          (result.prefill?.name
            ? `새 프로젝트 초안을 준비했습니다 (${result.prefill.name})`
            : "새 프로젝트 초안을 준비했습니다.");
        setCardFeedbackById((prev) => ({
          ...prev,
          [card.cardId]: { tone: "done", text: projectText },
        }));
        toast.success(projectText);
      } else if (resolvedAction === "dismiss") {
        const dismissText = result.message ?? "제안 카드를 닫았습니다.";
        setCardFeedbackById((prev) => ({
          ...prev,
          [card.cardId]: { tone: "idle", text: dismissText },
        }));
        toast(dismissText);
      } else {
        toast.success(result.message ?? "제안 카드를 실행했습니다.");
      }

      onRefreshRoom?.(roomId);
      onRefreshWorkspace?.();
    },
    onReleased: (cardId) => {
      delete cardDraftEpochs.current[cardId];
      setCommittingCardById((prev) => {
        const next = { ...prev };
        delete next[cardId];
        return next;
      });
    },
  });

  const handleCommitRoomCard = (
    room: BotRoomSummary,
    card: RoomOwnerCard,
    payload: CommitRoomCardPayload,
  ) => {
    if (committingCardById[card.cardId]) return;
    const activeKey = payload.optionId ?? payload.actionKind ?? "commit";
    setCommittingCardById((prev) => ({ ...prev, [card.cardId]: activeKey }));
    setCardFeedbackById((prev) => {
      if (!(card.cardId in prev)) return prev;
      const next = { ...prev };
      delete next[card.cardId];
      return next;
    });
    if (commitRoomCardMutation.commit({ roomId: room.roomId, card, payload })) {
      cardDraftEpochs.current[card.cardId] = draftEpoch;
    } else {
      setCommittingCardById((prev) => {
        const next = { ...prev };
        delete next[card.cardId];
        return next;
      });
    }
  };

  const activeComputerMeta = activeBot ? COMPUTER_STATE_META[activeBot.computerState] : null;
  const activeControlOwner =
    liveComputerFrame?.botId === activeBot?.botId && liveComputerFrame?.arbiterOwner
      ? liveComputerFrame.arbiterOwner
      : (activeComputerMeta?.owner ?? "none");

  activeBotIdRef.current = selectedView === "bot" ? (activeBotId ?? null) : null;

  const refreshBotSkills = useCallback(async (targetBotId: string) => {
    if (!targetBotId || activeBotIdRef.current !== targetBotId) {
      return;
    }
    const seq = ++botSkillsSeqRef.current;
    botSkillsAbortRef.current?.abort();
    const controller = new AbortController();
    botSkillsAbortRef.current = controller;
    setBotPinnedSkillsState((prev) =>
      prev.botId === targetBotId && prev.kind === "ready"
        ? prev
        : { kind: "loading", botId: targetBotId },
    );
    const result = await fetchBotPinnedSkills(targetBotId, controller.signal);
    if (
      controller.signal.aborted ||
      activeBotIdRef.current !== targetBotId ||
      botSkillsSeqRef.current !== seq
    ) {
      return;
    }
    if (result.kind === "ready") {
      setBotPinnedSkillsState({
        kind: "ready",
        botId: targetBotId,
        skills: result.skills,
      });
    } else {
      setBotPinnedSkillsState({
        kind: "error",
        botId: targetBotId,
        status: result.status,
        code: result.code,
        message: result.message,
      });
    }
  }, []);
  refreshBotSkillsRef.current = refreshBotSkills;

  useEffect(() => {
    if (selectedView !== "bot" || !activeBotId) {
      botSkillsSeqRef.current += 1;
      botSkillsAbortRef.current?.abort();
      botSkillsAbortRef.current = null;
      setBotPinnedSkillsState({ kind: "idle", botId: null });
      return;
    }
    void refreshBotSkills(activeBotId);
    const handleFocusSync = () => {
      if (activeBotIdRef.current === activeBotId) {
        void refreshBotSkills(activeBotId);
      }
    };
    const handleVisibilitySync = () => {
      if (document.visibilityState === "visible" && activeBotIdRef.current === activeBotId) {
        void refreshBotSkills(activeBotId);
      }
    };
    window.addEventListener("focus", handleFocusSync);
    document.addEventListener("visibilitychange", handleVisibilitySync);
    return () => {
      window.removeEventListener("focus", handleFocusSync);
      document.removeEventListener("visibilitychange", handleVisibilitySync);
      botSkillsSeqRef.current += 1;
      botSkillsAbortRef.current?.abort();
      botSkillsAbortRef.current = null;
    };
  }, [selectedView, activeBotId, refreshBotSkills]);

  const botTriggerSlice = useMemo(() => {
    if (runPromptSegments !== undefined) {
      return triggerSliceAtCaret(runPromptSegments, runPromptCaret);
    }
    return { text: runPrompt, caret: runPromptCaret, segmentStart: 0 };
  }, [runPromptSegments, runPrompt, runPromptCaret]);

  const slashTrigger = useMemo(() => {
    const detected = detectTrigger(botTriggerSlice.text, botTriggerSlice.caret);
    return detected?.kind === "command" && botTriggerSlice.segmentStart === 0 ? detected : null;
  }, [botTriggerSlice]);

  const slashTriggerQuery = slashTrigger?.query ?? "";
  const slashResetKey = `${slashTriggerQuery}\0${activeBotId ?? ""}`;
  const prevSlashResetKeyRef = useRef(slashResetKey);
  useEffect(() => {
    if (prevSlashResetKeyRef.current !== slashResetKey) {
      prevSlashResetKeyRef.current = slashResetKey;
      setSlashActive(0);
    }
  }, [slashResetKey]);

  const availableBotSkills = useMemo<BotSlashEntry[]>(() => {
    const skillMap = new Map<string, BotSlashEntry>();
    const knownNames = new Set<string>();
    const stateMatchesBot = activeBotId !== null && botPinnedSkillsState.botId === activeBotId;
    if (stateMatchesBot && botPinnedSkillsState.kind === "ready") {
      for (const skill of botPinnedSkillsState.skills) {
        const skillId = skill.skillId.trim();
        const name = (skill.name || skill.skillId).trim();
        if (!skillId || !name) continue;
        knownNames.add(name);
        skillMap.set(skillId, {
          skillId,
          name,
          description: skill.description,
          argumentHint: skill.argumentHint,
          kind: "skill",
          pinned: true,
          version: skill.version,
          origin: skill.origin,
          withdrawn: skill.withdrawn ?? null,
        });
      }
    } else if (!stateMatchesBot || botPinnedSkillsState.kind === "loading") {
      for (const skill of activeBot?.skills ?? []) {
        const skillId = skill.skillId.trim();
        const name = (skill.name || skill.skillId).trim();
        if (!skillId || !name) continue;
        knownNames.add(name);
        skillMap.set(skillId, {
          skillId,
          name,
          description: skill.description ?? "",
          argumentHint: skill.argumentHint,
          kind: "skill",
          pinned: true,
        });
      }
    }
    for (const skill of BOT_BUILTIN_SKILLS) {
      if (!skillMap.has(skill.name) && !knownNames.has(skill.name)) {
        skillMap.set(`builtin:${skill.name}`, { ...skill, pinned: false });
      }
    }
    return [...skillMap.values()];
  }, [activeBotId, activeBot?.skills, botPinnedSkillsState]);

  const slashSuggestions: Suggestion[] = useMemo(() => {
    if (!slashTrigger) return [];
    const ranked = rankCommands(
      [...BOT_WORKSPACE_COMMANDS, ...availableBotSkills],
      slashTrigger.query,
    );
    const toSuggestion = (entry: BotSlashEntry): Suggestion => {
      const isSkill = entry.kind === "skill";
      const label = entry.name.startsWith("skill:")
        ? `/${entry.name}`
        : isSkill
          ? `/skill:${entry.name}`
          : `/${entry.name}`;
      return {
        id: entry.skillId ?? entry.name,
        label,
        description: entry.description,
        argumentHint: entry.argumentHint ?? (isSkill ? "arguments" : undefined),
        group: isSkill ? "skill" : "command",
        icon: isSkill ? "skill" : "command",
        insert: label,
        ...(entry.withdrawn ? { withdrawn: entry.withdrawn } : {}),
      };
    };
    const commands = ranked.filter((entry) => entry.kind === "command").map(toSuggestion);
    const skills = ranked.filter((entry) => entry.kind === "skill").map(toSuggestion);
    return orderSuggestions([...commands, ...skills]);
  }, [slashTrigger, availableBotSkills]);

  useEffect(() => {
    setSlashActive((prev) =>
      slashSuggestions.length > 0 ? Math.min(prev, slashSuggestions.length - 1) : 0,
    );
  }, [slashSuggestions.length]);

  const clampedSlashActive =
    slashSuggestions.length > 0 ? Math.min(slashActive, slashSuggestions.length - 1) : 0;
  const slashMenuOpen =
    Boolean(slashTrigger) && !runPromptInputDisabled && slashDismissedAt !== slashTrigger?.start;
  const activeSlashItem = slashSuggestions[clampedSlashActive];

  const mentionCandidates = useMemo<BotMentionCandidate[]>(
    () =>
      orderedBots.map((bot) => ({
        botId: bot.botId,
        displayName: bot.name,
        slug: bot.botId,
        role: bot.role,
        avatarKey: bot.avatarSeed,
      })),
    [orderedBots],
  );
  const mentionBotNames = useMemo(() => orderedBots.map((bot) => bot.name), [orderedBots]);
  const mentionTrigger = useMemo(
    () =>
      slashMenuOpen ? null : extractAtMentionQuery(botTriggerSlice.text, botTriggerSlice.caret),
    [slashMenuOpen, botTriggerSlice],
  );
  const mentionMatches = useMemo(
    () => (mentionTrigger ? filterMentionCandidates(mentionCandidates, mentionTrigger.query) : []),
    [mentionCandidates, mentionTrigger],
  );
  const mentionResetKey = `${mentionTrigger?.query ?? ""}\0${activeBotId ?? ""}`;
  const prevMentionResetKeyRef = useRef(mentionResetKey);
  useEffect(() => {
    if (prevMentionResetKeyRef.current !== mentionResetKey) {
      prevMentionResetKeyRef.current = mentionResetKey;
      setMentionActive(0);
    }
  }, [mentionResetKey]);
  useEffect(() => {
    setMentionActive((prev) =>
      mentionMatches.length > 0 ? Math.min(prev, mentionMatches.length - 1) : 0,
    );
  }, [mentionMatches.length]);
  const clampedMentionActive =
    mentionMatches.length > 0 ? Math.min(mentionActive, mentionMatches.length - 1) : 0;
  const mentionMenuOpen =
    Boolean(mentionTrigger) &&
    mentionMatches.length > 0 &&
    !runPromptInputDisabled &&
    mentionDismissedAt !== mentionTrigger?.start;

  useEffect(() => {
    return () => {
      if (selectionRafRef.current !== null) {
        cancelAnimationFrame(selectionRafRef.current);
      }
      if (blurRafRef.current !== null) {
        cancelAnimationFrame(blurRafRef.current);
        blurRafRef.current = null;
      }
    };
  }, []);

  const schedulePromptSelection = (expectedText: string, caret: number) => {
    if (selectionRafRef.current !== null) {
      cancelAnimationFrame(selectionRafRef.current);
    }
    selectionRafRef.current = requestAnimationFrame(() => {
      selectionRafRef.current = null;
      const el = runPromptRef.current;
      if (!el) return;
      if (el instanceof HTMLTextAreaElement) {
        if (el.value !== expectedText) return;
        el.focus();
        el.setSelectionRange(caret, caret);
      } else {
        if ((el.getAttribute("data-serialized-value") ?? el.textContent ?? "") !== expectedText)
          return;
        el.focus();
        setDomSelection(el, { anchor: caret, focus: caret });
      }
    });
  };

  const handlePickSlashSuggestion = (suggestion: Suggestion) => {
    if (!slashTrigger) return;
    if (runPromptSegments !== undefined) {
      const doc = resolveDocument(
        runPrompt,
        botFiles ?? [],
        runPromptSegments,
        botSelectionRef.current,
      );
      const suffix = botTriggerSlice.text.slice(botTriggerSlice.caret);
      const separator = /^\s/.test(suffix) ? "" : " ";
      const nextDoc = replaceRangeAtomic(
        doc,
        botTriggerSlice.segmentStart + slashTrigger.start,
        botTriggerSlice.segmentStart + botTriggerSlice.caret,
        `${suggestion.insert}${separator}`,
      );
      const nextSerialized = serializeSegments(nextDoc.segments, nextDoc.attachments);
      botSelectionRef.current = nextDoc.selection;
      useBotDraftStore
        .getState()
        .writeDraft(
          activeHandle,
          nextSerialized,
          nextDoc.selection.focus,
          nextDoc.attachments,
          nextDoc.segments,
        );
      setSlashDismissedAt(null);
      schedulePromptSelection(nextSerialized, nextDoc.selection.focus);
      return;
    }
    const next = applyTrigger(runPrompt, runPromptCaret, slashTrigger, suggestion.insert);
    setRunPrompt(next.text, next.caret);
    setSlashDismissedAt(null);
    schedulePromptSelection(next.text, next.caret);
  };

  const handlePickMentionCandidate = (candidate: BotMentionCandidate) => {
    if (!mentionTrigger) return;
    if (runPromptSegments !== undefined) {
      const doc = resolveDocument(
        runPrompt,
        botFiles ?? [],
        runPromptSegments,
        botSelectionRef.current,
      );
      const replacement = `@${candidate.displayName} `;
      const nextDoc = replaceRangeAtomic(
        doc,
        botTriggerSlice.segmentStart + mentionTrigger.start,
        botTriggerSlice.segmentStart + mentionTrigger.end,
        replacement,
      );
      const nextSerialized = serializeSegments(nextDoc.segments, nextDoc.attachments);
      botSelectionRef.current = nextDoc.selection;
      useBotDraftStore
        .getState()
        .writeDraft(
          activeHandle,
          nextSerialized,
          nextDoc.selection.focus,
          nextDoc.attachments,
          nextDoc.segments,
        );
      setMentionDismissedAt(null);
      setMentionActive(0);
      schedulePromptSelection(nextSerialized, nextDoc.selection.focus);
      return;
    }
    const next = applyAtMention(runPrompt, mentionTrigger, candidate.displayName);
    setRunPrompt(next.text, next.caret);
    setMentionDismissedAt(null);
    setMentionActive(0);
    schedulePromptSelection(next.text, next.caret);
  };

  const clearRunPromptInput = useCallback(() => {
    if (activeHandle) {
      delete botHistoryByKeyRef.current[activeHandle.scopeKey];
    }
    const store = useBotDraftStore.getState();
    const live = store.readDraft(activeHandle);
    const liveAttachments = live?.attachments ?? [];
    const keptChips = liveAttachments
      .filter(isNumberableImage)
      .map((item) => ({ kind: "chip" as const, id: item.id }));
    const nextText = keptChips.length > 0 ? serializeSegments(keptChips, liveAttachments) : "";
    store.writeDraft(
      activeHandle,
      nextText,
      keptChips.length,
      liveAttachments,
      keptChips.length > 0 ? keptChips : undefined,
    );
    setSlashDismissedAt(null);
    setMentionDismissedAt(null);
    return { text: nextText, caret: keptChips.length };
  }, [activeHandle]);

  const scrollBotChatToBottom = useCallback((behavior: ScrollBehavior = "auto") => {
    const listEl = botRunsListRef.current;
    if (!listEl) return;
    const scrollTarget = (el: HTMLElement, top: number) => {
      if (typeof el.scrollTo === "function") {
        el.scrollTo({ top, behavior });
      } else {
        el.scrollTop = top;
      }
    };
    if (hasOverflowScrollY(listEl) && listEl.scrollHeight > listEl.clientHeight) {
      scrollTarget(listEl, listEl.scrollHeight);
    }
    const outerEl = findOuterScrollParent(listEl);
    if (outerEl && outerEl.scrollHeight > outerEl.clientHeight) {
      scrollTarget(outerEl, computeOuterScrollTop(outerEl, listEl, botRunFormRef.current));
    }
  }, []);

  useEffect(() => {
    botScrollStickRef.current = true;
    const activeConvKey =
      selectedView === "room" && activeRoom
        ? `room:${activeRoom.roomId}`
        : `${selectedView}:${activeBot?.botId ?? ""}:${activeBotConversationId ?? ""}`;
    if (botHighlightElRef.current && botHighlightElRef.current.key !== activeConvKey) {
      botHighlightElRef.current.el.removeAttribute("data-focused");
      botHighlightElRef.current = null;
    }
    const isRoom = selectedView === "room" && Boolean(activeRoom?.roomId);
    const isBot = selectedView === "bot" && Boolean(activeBot?.botId);
    if (!isBot && !isRoom) return;
    const listEl = isRoom ? roomMessagesListRef.current : botRunsListRef.current;
    if (!listEl) return;
    const scrollEl = botChatScroller(listEl);
    if (!scrollEl) return;
    const anchorPrefix = isRoom ? "room-message-" : "bot-chat-msg-";
    const distanceToEnd = () =>
      (scrollEl === listEl
        ? Math.max(0, scrollEl.scrollHeight - scrollEl.clientHeight)
        : computeOuterScrollTop(
            scrollEl,
            listEl,
            isRoom ? roomComposerFormRef.current : botRunFormRef.current,
          )) - scrollEl.scrollTop;
    const onScroll = () => {
      botScrollStickRef.current = Math.abs(distanceToEnd()) < 48;
      if (botScrollStickRef.current) {
        botHasNewResponseRef.current = false;
        setBotHasNewResponse(false);
      }
      if (botRailRafRef.current !== null) return;
      botRailRafRef.current = requestAnimationFrame(() => {
        botRailRafRef.current = null;
        const currentItems = botRailItemsRef.current;
        if (currentItems.length === 0) return;
        if (botScrollStickRef.current) {
          const lastId = currentItems.at(-1)?.id ?? null;
          setActiveBotTurnId((prev) => (prev === lastId ? prev : lastId));
          return;
        }
        const readingLine = scrollEl.getBoundingClientRect().top + scrollEl.clientHeight / 3;
        let activeCandidate = currentItems[0]?.id ?? null;
        for (const item of currentItems) {
          const el = listEl.querySelector<HTMLElement>(
            `[data-testid="${CSS.escape(`${anchorPrefix}${item.anchorId}`)}"]`,
          );
          if (!el) continue;
          const rect = el.getBoundingClientRect();
          if (rect.top <= readingLine) activeCandidate = item.id;
          else break;
        }
        setActiveBotTurnId((prev) => (prev === activeCandidate ? prev : activeCandidate));
      });
    };
    scrollEl.addEventListener("scroll", onScroll, { passive: true });
    const candidateContent = isRoom ? roomSectionRef.current : botThreadContentRef.current;
    const contentEl =
      candidateContent && scrollEl.contains(candidateContent) ? candidateContent : listEl;
    setBotScrollEl(scrollEl);
    setBotContentEl(contentEl);
    const stopObserving = isBot
      ? observeScrollEnd({
          scroller: scrollEl,
          content: contentEl,
          distanceToEnd,
          isFollowing: () => botScrollStickRef.current,
          hasNewResponse: () => botHasNewResponseRef.current,
          onChange: setBotAwayFromEnd,
        })
      : () => {};
    return () => {
      scrollEl.removeEventListener("scroll", onScroll);
      if (botRailRafRef.current !== null) {
        cancelAnimationFrame(botRailRafRef.current);
        botRailRafRef.current = null;
      }
      if (botJumpTimerRef.current !== null) {
        clearTimeout(botJumpTimerRef.current);
        botJumpTimerRef.current = null;
      }
      setBotRailState((cur) => (cur.jumpId === null ? cur : { ...cur, jumpId: null }));
      if (botHighlightTimerRef.current !== null) {
        clearTimeout(botHighlightTimerRef.current);
        botHighlightTimerRef.current = null;
      }
      if (botHighlightElRef.current) {
        botHighlightElRef.current.el.removeAttribute("data-focused");
        botHighlightElRef.current = null;
      }
      stopObserving();
      setBotScrollEl(null);
      setBotContentEl(null);
      setBotAwayFromEnd(false);
      botHasNewResponseRef.current = false;
      setBotHasNewResponse(false);
    };
  }, [
    activeBot?.botId,
    activeBotConversationId,
    activeRoom?.roomId,
    selectedView,
    setActiveBotTurnId,
  ]);

  const lastBotMessage = chronologicalMessages.at(-1);
  const messageCount = chronologicalMessages.length;
  const runCount = chronologicalRuns.length;
  const lastMessageId = lastBotMessage?.messageId;
  const lastMessageLength = lastBotMessage?.content.length ?? 0;
  const streamingMessageLength = streamingChatMessage?.content.length ?? 0;
  const liveProgressPhase = liveBotProgress?.phase;
  const liveProgressLabel = liveBotProgress?.label;

  useEffect(() => {
    const scopeKey = `${selectedView}:${activeBot?.botId ?? ""}:${activeBotConversationId ?? ""}:${activeRoom?.roomId ?? ""}`;
    const tailId = streamingMessageId ?? lastMessageId;
    const prev = lastBotSeenRef.current;
    if (prev.key !== scopeKey) {
      lastBotSeenRef.current = { key: scopeKey, tailId };
      botHasNewResponseRef.current = false;
      setBotHasNewResponse(false);
    } else {
      const tailChanged =
        tailId !== undefined && prev.tailId !== undefined && tailId !== prev.tailId;
      if (tailId !== undefined) {
        lastBotSeenRef.current = { key: scopeKey, tailId };
      }
      if (tailChanged && !botScrollStickRef.current) {
        botHasNewResponseRef.current = true;
        setBotHasNewResponse(true);
        botScrollEl?.dispatchEvent(new Event("scroll"));
      }
    }
    if (!botScrollStickRef.current) return;
    if (
      messageCount ||
      runCount ||
      lastMessageId ||
      lastMessageLength ||
      streamingMessageId ||
      streamingMessageLength ||
      liveProgressPhase ||
      liveProgressLabel ||
      sendBusy
    ) {
      scrollBotChatToBottom();
    }
  }, [
    activeBot?.botId,
    activeBotConversationId,
    activeRoom?.roomId,
    selectedView,
    messageCount,
    runCount,
    lastMessageId,
    lastMessageLength,
    streamingMessageId,
    streamingMessageLength,
    liveProgressPhase,
    liveProgressLabel,
    sendBusy,
    botScrollEl,
    scrollBotChatToBottom,
  ]);

  const findOriginalMessage: FindBotMessage | undefined = onFindBotMessage
    ? async (messageId, signal) => {
        const result = await onFindBotMessage(messageId, signal);
        if (result === "found" && !signal.aborted) botScrollStickRef.current = false;
        return result;
      }
    : undefined;

  const submitDirectRun = useCallback(() => {
    if (
      !activeBot ||
      !activeHandle ||
      readingBotFiles.current ||
      directSendDisabled ||
      composingPrompt.current ||
      !canEditBotPrompt(draftEpoch) ||
      useConnectionStore.getState().hostMode !== "normal" ||
      isClientDisconnected()
    ) {
      return;
    }
    const trimmed = runPrompt.trim();
    if (!trimmed && !botFiles?.length) {
      return;
    }
    const live = useBotDraftStore.getState().readDraft(activeHandle);
    if (live?.text !== runPrompt || live.attachments !== botFiles) return;
    const commandToken = trimmed.split(/\s+/, 1)[0]?.toLowerCase() ?? "";
    if (commandToken === "/status") {
      botScrollStickRef.current = false;
      flushSync(() => {
        if (isWideDesktopViewport()) {
          setInspectorOpen(true);
          setInspectorTab("overview");
        } else {
          setInspectorOpen(false);
        }
        setLocalCommandView({ kind: "status", botId: activeBot.botId });
      });
      localCommandPanelRef.current?.scrollIntoView?.({ block: "nearest" });
      clearRunPromptInput();
      return;
    }
    if (commandToken === "/skills") {
      botScrollStickRef.current = false;
      flushSync(() => {
        setLocalCommandView({ kind: "skills", botId: activeBot.botId });
      });
      localCommandPanelRef.current?.scrollIntoView?.({ block: "start" });
      clearRunPromptInput();
      return;
    }
    if (activeBot.status === "paused" || !onRunBot) {
      return;
    }
    botScrollStickRef.current = true;
    scrollBotChatToBottom();
    requestAnimationFrame(() => scrollBotChatToBottom());
    const submittedBotId = activeBot.botId;
    const attachedBotMaterial = botMaterialRef;
    const submittedModelEntry =
      activeBotModelScopeKey && botModelSelectionState?.scopeKey === activeBotModelScopeKey
        ? botModelSelectionState
        : null;
    const submittedModelSelection = submittedModelEntry?.value;
    setBotMaterialBlockedByBotId((prev) => {
      if (!(submittedBotId in prev)) return prev;
      const next = { ...prev };
      delete next[submittedBotId];
      return next;
    });
    const submittedProjectId = activeBotProjectId || undefined;
    const material = attachedBotMaterial ? toWireMaterialRef(attachedBotMaterial) : undefined;
    const retryKey = JSON.stringify([submittedProjectId, material, submittedModelSelection]);
    const clientMessageId =
      live.failedSend?.key === retryKey ? live.failedSend.clientMessageId : roomRequestId();
    const upload = botFiles?.length
      ? { clientMessageId, attachments: toInputAttachments([...botFiles]) }
      : undefined;
    const submitToken = useBotDraftStore.getState().beginSubmit(activeHandle);
    if (!submitToken) return;
    delete botHistoryByKeyRef.current[activeHandle.scopeKey];
    const sendToken = useBotConversationSendStore
      .getState()
      .beginSend(submittedBotId, clientMessageId);
    if (sendToken === null) return;
    setPendingStarter(null);
    setStarterUndo(null);
    setSlashDismissedAt(null);
    const restoreSubmittedDraft = (error: string | null) => {
      useBotConversationSendStore.getState().endSend(sendToken);
      useBotDraftStore.getState().restoreFailedSubmit(submitToken, {
        error,
        key: retryKey,
        clientMessageId,
        modelSelection: submittedModelSelection,
      });
    };
    const handleSendOutcome = (outcome: unknown) => {
      if (outcome === false) {
        restoreSubmittedDraft(null);
        return;
      }
      if (outcome && typeof outcome === "object" && "ok" in outcome) {
        const res = outcome as {
          ok: boolean;
          error?: string;
          code?: string;
          statusCode?: number;
        };
        if (!res.ok) {
          restoreSubmittedDraft(res.error ?? null);
          const materialReason = attachedBotMaterial ? classifyMaterialApiError(res) : null;
          if (attachedBotMaterial && materialReason) {
            setBotMaterialBlockedByBotId((prev) => ({
              ...prev,
              [submittedBotId]: {
                projectId: attachedBotMaterial.projectId,
                reason: materialReason,
                material: attachedBotMaterial,
                serverMessage: res.error,
              },
            }));
          }
          return;
        }
      }
      useBotConversationSendStore.getState().endSend(sendToken);
      if (submittedModelEntry) {
        setBotModelSelectionState((prev) => (prev === submittedModelEntry ? null : prev));
      }
      if (attachedBotMaterial) {
        setBotMaterialBlockedByBotId((prev) => {
          if (!(submittedBotId in prev)) return prev;
          const next = { ...prev };
          delete next[submittedBotId];
          return next;
        });
        const liveBotMaterial = botMaterialRefRef.current;
        if (
          liveBotMaterial &&
          liveBotMaterial.id === attachedBotMaterial.id &&
          liveBotMaterial.projectId === attachedBotMaterial.projectId &&
          liveBotMaterial.sha256 === attachedBotMaterial.sha256 &&
          liveBotMaterial.kind === attachedBotMaterial.kind
        ) {
          onChangeBotMaterialRef?.(null);
        }
      }
    };
    let result: unknown;
    try {
      result = submittedModelSelection
        ? onRunBot(
            submittedBotId,
            trimmed,
            submittedProjectId,
            material,
            upload,
            submittedModelSelection,
          )
        : upload
          ? onRunBot(submittedBotId, trimmed, submittedProjectId, material, upload)
          : attachedBotMaterial
            ? onRunBot(submittedBotId, trimmed, submittedProjectId, material)
            : submittedProjectId
              ? onRunBot(submittedBotId, trimmed, submittedProjectId)
              : onRunBot(submittedBotId, trimmed);
    } catch (err) {
      restoreSubmittedDraft(err instanceof Error ? err.message : null);
      return;
    }
    if (result && typeof (result as PromiseLike<unknown>).then === "function") {
      void (result as PromiseLike<unknown>).then(handleSendOutcome, (err: unknown) => {
        restoreSubmittedDraft(err instanceof Error ? err.message : null);
      });
    } else {
      handleSendOutcome(result);
    }
  }, [
    activeBot,
    activeBotModelScopeKey,
    activeBotProjectId,
    activeHandle,
    botMaterialRef,
    botModelSelectionState,
    botFiles,
    clearRunPromptInput,
    directSendDisabled,
    draftEpoch,
    onChangeBotMaterialRef,
    onRunBot,
    onToggleBotState,
    runPrompt,
    scrollBotChatToBottom,
  ]);

  const handleRunPromptKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    const unmodified = !event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey;
    if (slashMenuOpen) {
      if (event.key === "ArrowDown" && unmodified && slashSuggestions.length > 0) {
        event.preventDefault();
        setSlashActive((clampedSlashActive + 1) % slashSuggestions.length);
        return;
      }
      if (event.key === "ArrowUp" && unmodified && slashSuggestions.length > 0) {
        event.preventDefault();
        setSlashActive(
          (clampedSlashActive - 1 + slashSuggestions.length) % slashSuggestions.length,
        );
        return;
      }
      if (
        (event.key === "Enter" || event.key === "Tab") &&
        unmodified &&
        slashSuggestions.length > 0
      ) {
        event.preventDefault();
        const picked = slashSuggestions[clampedSlashActive];
        if (picked && !picked.disabledReason && !picked.withdrawn) {
          handlePickSlashSuggestion(picked);
        }
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        if (slashTrigger) {
          setSlashDismissedAt(slashTrigger.start);
        }
      }
      return;
    }
    if (mentionMenuOpen) {
      if (event.key === "ArrowDown") {
        event.preventDefault();
        setMentionActive((clampedMentionActive + 1) % mentionMatches.length);
        return;
      }
      if (event.key === "ArrowUp") {
        event.preventDefault();
        setMentionActive(
          (clampedMentionActive - 1 + mentionMatches.length) % mentionMatches.length,
        );
        return;
      }
      if ((event.key === "Enter" || event.key === "Tab") && unmodified) {
        event.preventDefault();
        const picked = mentionMatches[clampedMentionActive];
        if (picked) {
          handlePickMentionCandidate(picked);
        }
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        if (mentionTrigger) {
          setMentionDismissedAt(mentionTrigger.start);
        }
        return;
      }
    }
    if (event.key === "Enter" && unmodified) {
      event.preventDefault();
      submitDirectRun();
    }
  };

  const applyBotStarter = (starter: string, mode: "fill" | "append" | "replace") => {
    if (runPromptInputDisabled || composingPrompt.current || !canEditBotPrompt(draftEpoch)) return;
    const after = applySuggestionDraftText(runPrompt, starter, mode);
    setStarterUndo(runPrompt ? { before: runPrompt, after } : null);
    setRunPrompt(after, after.length);
    setSlashDismissedAt(null);
    schedulePromptSelection(after, after.length);
  };

  const handlePickStarterPrompt = (starter: string) => {
    if (runPromptInputDisabled || composingPrompt.current || runPrompt === starter) return;
    if (runPrompt) setPendingStarter(starter);
    else applyBotStarter(starter, "fill");
  };

  const handleDirectRunSubmit = (event: FormEvent) => {
    event.preventDefault();
    submitDirectRun();
  };

  const activeBotGuaranteeGradeLabel =
    selectedView === "bot" && activeBot
      ? (activeBot.guaranteeGrade?.labelKo ?? guaranteeGrade?.labelKo ?? "중단 보장 수준 확인 중")
      : "";
  const activeBotModeAndStatusLabel =
    selectedView === "bot" && activeBot
      ? `${AUTONOMY_MODE_MAP[activeBot.autonomyLevel].short} · ${formatBotStatusKo(activeBot.status)}`
      : "";
  const botMenuItemsNode =
    selectedView === "bot" && activeBot ? (
      renderBotChrome ? (
        <>
          <DropdownMenuItem
            data-testid="toggle-inspector-btn"
            onSelect={() => {
              openBotSettings(true);
            }}
          >
            {t("botMenu.settings")}
          </DropdownMenuItem>
          {onOpenBoard ? (
            <DropdownMenuItem
              data-testid="bot-header-board-item"
              onSelect={() => {
                onBeforeOpenOverlay?.();
                onOpenBoard();
              }}
            >
              <span className="min-w-0 flex-1">{t("bots.board.title")}</span>
              <span className="shrink-0 text-[length:var(--t-3xs)] text-fg3 tabular-nums">
                {t("bots.board.group.count", { count: boardCount })}
              </span>
            </DropdownMenuItem>
          ) : null}
          <DropdownMenuSeparator />
          {onAutonomyChange ? (
            <>
              <DropdownMenuLabel className="px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-3xs)] font-normal text-fg3">
                {t("botMenu.confirmRule")}
              </DropdownMenuLabel>
              <DropdownMenuRadioGroup
                value={String(activeBot.autonomyLevel >= 2 ? 2 : activeBot.autonomyLevel)}
                onValueChange={(value) => {
                  if (viewOnly || disconnected || estopActive) return;
                  const parsed = Number(value);
                  if (parsed === 0 || parsed === 1 || parsed === 2) {
                    onAutonomyChange(activeBot.botId, parsed);
                  }
                }}
              >
                <DropdownMenuRadioItem value="0" disabled={viewOnly || disconnected || estopActive}>
                  {t("botMenu.confirmAlways")}
                </DropdownMenuRadioItem>
                <DropdownMenuRadioItem value="1" disabled={viewOnly || disconnected || estopActive}>
                  {t("botMenu.confirmRisky")}
                </DropdownMenuRadioItem>
                <DropdownMenuRadioItem value="2" disabled={viewOnly || disconnected || estopActive}>
                  {t("botMenu.confirmAuto")}
                </DropdownMenuRadioItem>
              </DropdownMenuRadioGroup>
            </>
          ) : (
            <DropdownMenuItem
              onSelect={() => {
                setInspectorOpen(true);
                setInspectorTab("permissions");
              }}
            >
              확인 기준
            </DropdownMenuItem>
          )}
          {activeBot.routines.length > 0 ? (
            <DropdownMenuItem
              onSelect={() => {
                setInspectorOpen(true);
                setInspectorTab("overview");
                setRoutinesDisclosureOpen(true);
              }}
            >
              예약 확인
            </DropdownMenuItem>
          ) : null}
          <DropdownMenuSeparator />
          {onToggleBotState ? (
            <DropdownMenuItem
              disabled={viewOnly || disconnected || (estopActive && activeBot.status === "paused")}
              onSelect={() => {
                if (activeBot.status === "paused") {
                  onToggleBotState(activeBot.botId, "active");
                } else {
                  onBeforeOpenOverlay?.();
                  requestPause(activeBot.botId);
                }
              }}
            >
              {activeBot.status === "paused" ? t("botMenu.resume") : t("botMenu.pause")}
            </DropdownMenuItem>
          ) : null}
          <DropdownMenuItem
            onSelect={() => {
              const clipboard = navigator.clipboard;
              if (!clipboard?.writeText) {
                toast.error(t("botMenu.copyIdFailed"));
                return;
              }
              void clipboard.writeText(activeBot.botId).then(
                () => toast.success(t("botMenu.copyIdDone")),
                () => toast.error(t("botMenu.copyIdFailed")),
              );
            }}
          >
            {t("botMenu.copyId")}
          </DropdownMenuItem>
          {onDeleteBot ? (
            <>
              <DropdownMenuSeparator />
              <DropdownMenuItem
                variant="destructive"
                disabled={viewOnly || disconnected}
                onSelect={() => {
                  onBeforeOpenOverlay?.();
                  requestArchive(activeBot.botId);
                }}
              >
                {t("botMenu.delete")}
              </DropdownMenuItem>
            </>
          ) : null}
          <DropdownMenuSeparator />
          <DropdownMenuLabel className="flex flex-col gap-[var(--s0_5u)] px-[var(--s2u)] py-[var(--s1u)] font-normal">
            <span className="text-[length:var(--t-2xs)] font-medium text-fg">
              {activeBotModeAndStatusLabel}
            </span>
            <span className="text-[length:var(--t-3xs)] text-fg3">
              {activeBotGuaranteeGradeLabel}
            </span>
          </DropdownMenuLabel>
        </>
      ) : (
        <>
          <DropdownMenuLabel className="flex flex-col gap-[var(--s0_5u)] px-[var(--s2u)] py-[var(--s1_5u)] font-normal min-[1400px]:hidden">
            <span className="text-[length:var(--t-2xs)] font-medium text-fg xl:hidden">
              {activeBotModeAndStatusLabel}
            </span>
            <span className="text-[length:var(--t-3xs)] text-fg3">
              {activeBotGuaranteeGradeLabel}
            </span>
          </DropdownMenuLabel>
          <DropdownMenuSeparator className="min-[1400px]:hidden" />
          <DropdownMenuItem
            className="md:hidden"
            onSelect={() => {
              onBeforeOpenOverlay?.(() => messageSearchRef.current?.focusInput());
              messageSearchRef.current?.open();
            }}
          >
            대화에서 찾기
          </DropdownMenuItem>
          <DropdownMenuItem className="lg:hidden" onSelect={() => openPalette(true)}>
            {t("nav.search")}
          </DropdownMenuItem>
          <DropdownMenuItem
            onSelect={() => {
              setInspectorOpen(true);
              setInspectorTab("permissions");
            }}
          >
            확인 기준
          </DropdownMenuItem>
          {activeBot.routines.length > 0 ? (
            <DropdownMenuItem
              onSelect={() => {
                setInspectorOpen(true);
                setInspectorTab("overview");
                setRoutinesDisclosureOpen(true);
              }}
            >
              예약 확인
            </DropdownMenuItem>
          ) : null}
          <DropdownMenuItem
            onSelect={() => {
              openBotSettings(true);
            }}
          >
            {t("botMenu.settings")}
          </DropdownMenuItem>
          {onToggleBotState ? (
            <DropdownMenuItem
              disabled={viewOnly || disconnected || (estopActive && activeBot.status === "paused")}
              onSelect={() => {
                if (activeBot.status === "paused") {
                  onToggleBotState(activeBot.botId, "active");
                } else {
                  onBeforeOpenOverlay?.();
                  requestPause(activeBot.botId);
                }
              }}
            >
              {activeBot.status === "paused" ? t("botMenu.resume") : t("botMenu.pause")}
            </DropdownMenuItem>
          ) : null}
          {onDeleteBot ? (
            <>
              <DropdownMenuSeparator />
              <DropdownMenuItem
                variant="destructive"
                disabled={viewOnly || disconnected}
                onSelect={() => {
                  onBeforeOpenOverlay?.();
                  requestArchive(activeBot.botId);
                }}
              >
                {t("botMenu.delete")}
              </DropdownMenuItem>
            </>
          ) : null}
        </>
      )
    ) : null;

  const botHeaderTitleNode =
    selectedView === "bot" && activeBot && renderBotChrome
      ? (() => {
          const stateBadgeText =
            activeBot.status === "paused"
              ? t("status.afRun.paused")
              : viewOnly
                ? t("botMenu.viewOnly")
                : null;
          return (
            <div className="flex min-w-0 items-center gap-[var(--s2u)]">
              <BotAvatar
                bot={activeBot}
                state={deriveBotCharacterState(activeBot.status, activeBot.computerState)}
                size={28}
                ground="var(--bg)"
                className="shrink-0 max-[360px]:hidden"
                testId={`bot-header-avatar-${activeBot.botId}`}
              />
              <div className="flex min-w-0 items-center gap-[var(--s1_5u)]">
                <h2
                  title={activeBotDisplayName}
                  className="min-w-0 truncate text-[length:var(--t-body)] font-semibold text-fg"
                >
                  {activeBotDisplayName}
                </h2>
                {stateBadgeText ? (
                  <span
                    data-testid="bot-header-state"
                    className="shrink-0 whitespace-nowrap rounded-full bg-s2 px-1.5 py-0.5 text-[length:var(--t-2xs)] font-normal text-fg3"
                  >
                    {stateBadgeText}
                  </span>
                ) : null}
              </div>
            </div>
          );
        })()
      : null;

  const botHeaderSearchNode =
    selectedView === "bot" && activeBot && renderBotChrome ? (
      <BotMessageSearch
        ref={messageSearchRef}
        key={messageSearchKey}
        inline
        open={botSearchOpen}
        botId={activeBot.botId}
        conversationId={activeBotConversationId}
        messages={chronologicalMessages}
        feed={botRunsListRef}
        hasOlder={Boolean(hasOlderMessages)}
        returnFocusTo={searchReturnFocusRef}
        onBeforeOpen={closeInspectorOnCompact}
        onOpenChange={(open) =>
          setBotSearchState(open ? { key: messageSearchKey, open: true } : null)
        }
      />
    ) : null;

  const botHeaderRow =
    selectedView === "bot" && activeBot && !renderBotChrome
      ? (() => {
          const guaranteeGradeLabel = activeBotGuaranteeGradeLabel;
          const modeAndStatusLabel = activeBotModeAndStatusLabel;
          const botRoleLabel = sanitizeBotSummaryDisplay(activeBot.role);
          return (
            <>
              <div className="flex min-w-0 flex-1 basis-0 items-center gap-[var(--s2u)]">
                <BotAvatar
                  bot={activeBot}
                  state={deriveBotCharacterState(activeBot.status, activeBot.computerState)}
                  size={28}
                  ground="var(--bg)"
                  className="shrink-0 max-[360px]:hidden"
                  testId={`bot-header-avatar-${activeBot.botId}`}
                />
                <div className="min-w-0 flex-1">
                  <div className="flex min-w-0 items-center gap-[var(--s1_5u)]">
                    <h2
                      title={activeBotDisplayName}
                      className="min-w-0 truncate text-[length:var(--t-body)] font-semibold text-fg"
                    >
                      {activeBotDisplayName}
                    </h2>
                    {activeBotPackCopy?.packId &&
                    activeBotPackCopy.title !== activeBotDisplayName ? (
                      <span
                        data-testid="bot-thread-localized-title"
                        title={activeBotPackCopy.title}
                        className="hidden shrink-0 truncate text-[length:var(--t-2xs)] font-medium text-fg3 xl:inline"
                      >
                        {activeBotPackCopy.title}
                      </span>
                    ) : null}
                  </div>
                  <p
                    title={botRoleLabel}
                    className="hidden truncate text-[length:var(--t-2xs)] text-fg3 md:block"
                  >
                    {botRoleLabel}
                  </p>
                </div>
              </div>
              <BotMessageSearch
                ref={messageSearchRef}
                key={messageSearchKey}
                botId={activeBot.botId}
                conversationId={activeBotConversationId}
                messages={chronologicalMessages}
                feed={botRunsListRef}
                hasOlder={Boolean(hasOlderMessages)}
                triggerClassName="max-md:hidden"
                returnFocusTo={searchReturnFocusRef}
                onBeforeOpen={closeInspectorOnCompact}
                badges={
                  <>
                    <span
                      data-testid="m4-guarantee-grade"
                      title={guaranteeGradeLabel}
                      className="hidden shrink-0 whitespace-nowrap text-[length:var(--t-2xs)] text-fg3 min-[1400px]:inline"
                    >
                      {guaranteeGradeLabel}
                    </span>
                    <span
                      aria-hidden="true"
                      className="hidden shrink-0 text-[length:var(--t-2xs)] text-fg4 min-[1400px]:inline"
                    >
                      ·
                    </span>
                    <span
                      title={modeAndStatusLabel}
                      className="hidden shrink-0 whitespace-nowrap text-[length:var(--t-2xs)] font-medium text-fg2 xl:inline"
                    >
                      {modeAndStatusLabel}
                    </span>
                  </>
                }
              >
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  data-testid="toggle-inspector-btn"
                  aria-expanded={inspectorOpen}
                  onClick={() => {
                    setInspectorOpen((prev) => !prev);
                  }}
                  className="shrink-0 whitespace-nowrap px-[var(--s2_5u)] max-md:min-h-[var(--sz-control-lg)]"
                >
                  {inspectorOpen ? "설정 닫기" : "설정"}
                </Button>
                <DropdownMenu>
                  <DropdownMenuTrigger asChild>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon-sm"
                      data-testid="bot-header-more-btn"
                      aria-label="봇 더 보기"
                      className="shrink-0 max-md:size-[var(--sz-control-lg)]"
                    >
                      <MoreHorizontal aria-hidden="true" />
                    </Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="end" className="w-56">
                    {botMenuItemsNode}
                  </DropdownMenuContent>
                </DropdownMenu>
              </BotMessageSearch>
            </>
          );
        })()
      : null;

  const emptySectionNode =
    selectedView === "empty" ? (
      <section
        data-testid="bot-empty-state"
        className="flex flex-col items-center justify-center gap-[var(--s3u)] px-[var(--s4u)] py-[var(--s7u)] text-center"
      >
        {loading ? (
          <div
            data-testid="bots-loading-state"
            className="w-full max-w-[var(--sz-composer-max-width)] text-left"
          >
            <RowSkeleton count={3} />
          </div>
        ) : loadError ? (
          <div
            role="alert"
            data-testid="bots-load-error"
            className="flex w-full max-w-[var(--sz-composer-max-width)] flex-wrap items-center justify-between gap-[var(--s3u)] rounded-[var(--r-lg)] bg-s1 px-[var(--s4u)] py-[var(--s3u)] text-left"
          >
            <div className="min-w-0 flex-1">
              <p className="text-[length:var(--t-body)] font-medium text-failed">
                봇 목록을 불러오지 못했어요
              </p>
              <p className="mt-[var(--s1u)] break-words text-[length:var(--t-ui)] text-fg3">
                {loadError}
              </p>
            </div>
            {onRetryLoad ? (
              <Button
                type="button"
                variant="outline"
                size="sm"
                data-testid="bots-retry-btn"
                disabled={retrying}
                pending={retrying}
                onClick={onRetryLoad}
                className="shrink-0 max-md:min-h-[var(--sz-control-lg)]"
              >
                다시 시도
              </Button>
            ) : null}
          </div>
        ) : (
          <EmptyView
            title="아직 추가된 봇이 없어요"
            description="봇 만들기를 눌러 첫 봇을 만들거나 아래 추천 팩에서 바로 시작해요."
            actions={
              onOpenCreateBot ? (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  data-testid="empty-create-bot-btn"
                  disabled={estopActive}
                  onClick={onOpenCreateBot}
                  className="max-md:min-h-[var(--sz-control-lg)]"
                >
                  봇 만들기
                </Button>
              ) : null
            }
          />
        )}
        {needsYouCards.length > 0 ? (
          <div
            data-testid="bot-inline-approvals"
            className="mt-[var(--s4u)] flex w-full flex-col gap-[var(--s2_5u)] text-left"
          >
            {needsYouCards.map((card) => (
              <BotCardView
                key={card.cardId}
                card={card}
                avatarSeed={botsById.get(card.botId)?.avatarSeed}
                gateBlocked={estopActive}
                submitting={settlingApprovalIds?.includes(card.approvalId) ?? false}
                onDispatchTicket={onDispatchTicket}
              />
            ))}
          </div>
        ) : null}
      </section>
    ) : null;

  const botThreadBeforeForm =
    selectedView === "bot" && activeBot ? (
      <>
        {activeBotPackCopy?.summary ? (
          <p
            data-testid="bot-thread-description"
            className="break-keep border-b border-line pb-[var(--s2u)] text-[length:var(--t-ui)] leading-relaxed text-fg3"
          >
            {sanitizeBotSummaryDisplay(activeBotPackCopy.summary)}
          </p>
        ) : null}

        {(() => {
          const resolvedStopReason: StopReason | null =
            activeStopReason ??
            activeBot.activeStopReason ??
            (estopActive
              ? { kind: "estop", estopEpoch }
              : activeBot.status === "paused"
                ? { kind: "human_hold", mode: "paused" }
                : activeBot.computerState === "human_control"
                  ? { kind: "human_hold", mode: "held" }
                  : null);
          return resolvedStopReason ? (
            <StopReasonBanner
              reason={resolvedStopReason}
              asOf={boardProjection.asOf || undefined}
            />
          ) : null;
        })()}

        {(() => {
          const effectiveReviewReceipt = reviewReceipt ?? activeBot.reviewReceipt;
          return effectiveReviewReceipt ? (
            <ReviewAlphaCard receipt={effectiveReviewReceipt} />
          ) : null;
        })()}

        {(() => {
          const proposal = activeBot.firstChatProposal;
          if (!proposal || proposal.accepted) return null;
          return (
            <div
              data-testid="first-chat-onboarding-card"
              className="flex flex-wrap items-center justify-between gap-[var(--s2u)] rounded-[var(--r-lg)] border border-border bg-[var(--card)] px-[var(--s3_5u)] py-[var(--s2_5u)] text-[length:var(--t-2xs)]"
            >
              <div className="min-w-0 flex-1">
                <div className="font-semibold text-fg">첫 대화 제안: {proposal.title}</div>
                <p className="mt-[var(--s0_5u)] text-[length:var(--t-2xs)] text-fg3">
                  {sanitizeBotSummaryDisplay(proposal.summaryKo)}
                </p>
              </div>
              <Button
                type="button"
                variant="outline"
                size="sm"
                data-testid="first-chat-accept-btn"
                disabled={changesLocked}
                onClick={() => onAcceptFirstChatProposal?.(activeBot.botId, proposal.templateId)}
                className="max-md:min-h-[var(--sz-control-lg)]"
              >
                멈춤 상태로 예약 추가
              </Button>
            </div>
          );
        })()}

        {(() => {
          const usableConnectors = (connectorsQuery.data?.connectors ?? []).filter(
            (connector) => connector.state === "connected" && connector.hasCredentials !== false,
          );
          const usableConnectorCount = usableConnectors.length;
          const hasUsableConnectors = usableConnectorCount > 0;
          const usableConnectorIds = new Set(usableConnectors.map((connector) => connector.id));
          const boundUsableConnectorCount = (botBindingsQuery.data ?? []).filter((binding) =>
            usableConnectorIds.has(binding.connectorId),
          ).length;
          const hasBoundUsableConnector = boundUsableConnectorCount > 0;
          const activeRoutineCount = activeBot.routines.filter((r) => !r.paused).length;
          const hasPausedRoutine = activeBot.routines.some((r) => r.paused);
          const hasActiveRoutine = activeRoutineCount > 0;
          const hasSetupAlertState =
            activeBot.autonomyLevel === 0 || activeBot.status === "paused" || hasPausedRoutine;
          const needsInitialSetup =
            hasSetupAlertState ||
            (chronologicalMessages.length === 0 &&
              (!hasBoundUsableConnector || activeBot.routines.length === 0));
          if (!needsInitialSetup || dismissedOnboardingBotIds[activeBot.botId]) return null;
          const headline =
            activeBot.autonomyLevel === 0
              ? "매번 확인 모드로 시작했습니다"
              : activeBot.status === "paused"
                ? "이 봇이 멈춤 상태입니다"
                : hasPausedRoutine
                  ? "멈춤 상태인 예약이 있습니다"
                  : "다음 단계로 비서 설정을 마치세요";
          const connectorDescription = hasBoundUsableConnector
            ? `이 봇에 연결됨 ${boundUsableConnectorCount}개`
            : hasUsableConnectors
              ? `연결 가능한 채널 ${usableConnectorCount}개 · 이 봇에 연결`
              : "Telegram · Slack · Gmail · 캘린더";
          const routineDescription = hasActiveRoutine
            ? `활성 예약 ${activeRoutineCount}개`
            : activeBot.routines.length > 0
              ? `멈춤 상태 예약 ${activeBot.routines.length}개`
              : "아침 요약과 반복 작업 설정";
          const openExternalConnections = () => {
            if (!hasUsableConnectors && router) {
              void router.navigate({ to: "/channels" });
              return;
            }
            flushSync(() => {
              setInspectorOpen(true);
              setInspectorTab("overview");
            });
            scrollInspectorTarget('[data-testid="bot-connector-bindings"]');
          };
          const openRoutinesSetup = () => {
            flushSync(() => {
              setInspectorOpen(true);
              setInspectorTab("overview");
              setRoutinesDisclosureOpen(true);
            });
            scrollInspectorTarget('[data-testid="inspector-panel-routines"]');
          };
          const startChatNow = () => {
            if (runPromptInputDisabled) return;
            dismissOnboardingForBot(activeBot.botId);
            const inputEl = runPromptRef.current;
            if (inputEl) {
              inputEl.scrollIntoView?.({ block: "nearest" });
              inputEl.focus({ preventScroll: true });
            }
          };
          const hasCompetingPrimaryButton =
            runPrompt.trim().length > 0 ||
            hasBotFiles ||
            (inspectorOpen && inspectorTab === "overview") ||
            Boolean(activeBotBrowserState.pendingApproval) ||
            Boolean(activeBotBrowserState.activeWall);
          return (
            <div
              data-testid="bot-setup-guidance"
              className="flex shrink-0 min-w-0 flex-col gap-[var(--s2_5u)] rounded-[var(--r-lg)] border border-border bg-[var(--card)] px-[var(--s3_5u)] py-[var(--s3u)] text-[length:var(--t-2xs)]"
            >
              <div className="flex items-start justify-between gap-[var(--s2u)]">
                <div className="flex min-w-0 items-center gap-[var(--s2u)]">
                  <span className="shrink-0 text-fg2">
                    <StatusGlyph
                      kind={hasSetupAlertState ? "needs" : "shield"}
                      className="size-4"
                    />
                  </span>
                  <div className="min-w-0">
                    <div className="break-keep font-semibold text-fg">{headline}</div>
                    <p className="mt-[var(--s0_5u)] break-keep text-fg3">
                      외부 연결과 예약을 마치거나 바로 대화를 시작할 수 있습니다.
                    </p>
                  </div>
                </div>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-xs"
                  data-testid="bot-onboarding-dismiss-btn"
                  aria-label="다음 단계 카드 닫기"
                  onClick={() => dismissOnboardingForBot(activeBot.botId)}
                  className="shrink-0 text-fg3 hover:text-fg max-md:size-[var(--sz-control-lg)]"
                >
                  <X className="size-3.5" />
                </Button>
              </div>

              <ul className="flex flex-col divide-y divide-border rounded-[var(--r-md)] border border-border bg-bg">
                <li className="flex flex-col gap-[var(--s2u)] px-[var(--s2_5u)] py-[var(--s2u)] sm:flex-row sm:items-center sm:justify-between">
                  <div className="flex min-w-0 flex-1 items-center gap-[var(--s2u)]">
                    <span
                      className={hasBoundUsableConnector ? "shrink-0 text-fg" : "shrink-0 text-fg3"}
                    >
                      <StatusGlyph
                        kind={hasBoundUsableConnector ? "done" : "idle"}
                        className="size-3.5"
                      />
                    </span>
                    <div className="min-w-0">
                      <div className="font-medium text-fg">외부 연결</div>
                      <div className="break-keep text-fg3">{connectorDescription}</div>
                    </div>
                  </div>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    data-testid="bot-onboarding-connect-btn"
                    onClick={openExternalConnections}
                    className="w-full shrink-0 sm:w-auto max-md:min-h-[var(--sz-control-lg)]"
                  >
                    외부 연결 설정
                  </Button>
                </li>

                <li className="flex flex-col gap-[var(--s2u)] px-[var(--s2_5u)] py-[var(--s2u)] sm:flex-row sm:items-center sm:justify-between">
                  <div className="flex min-w-0 flex-1 items-center gap-[var(--s2u)]">
                    <span className={hasActiveRoutine ? "shrink-0 text-fg" : "shrink-0 text-fg3"}>
                      <StatusGlyph
                        kind={hasActiveRoutine ? "done" : hasPausedRoutine ? "paused" : "idle"}
                        className="size-3.5"
                      />
                    </span>
                    <div className="min-w-0">
                      <div className="font-medium text-fg">예약 · 아침 브리핑</div>
                      <div className="break-keep text-fg3">{routineDescription}</div>
                    </div>
                  </div>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    data-testid="bot-guidance-routines-btn"
                    onClick={openRoutinesSetup}
                    className="w-full shrink-0 sm:w-auto max-md:min-h-[var(--sz-control-lg)]"
                  >
                    예약 · 아침 브리핑 설정
                  </Button>
                </li>
              </ul>

              <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
                <div className="flex flex-wrap items-center gap-[var(--s1_5u)]">
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    data-testid="bot-guidance-permissions-btn"
                    onClick={() => {
                      setInspectorOpen(true);
                      setInspectorTab("permissions");
                    }}
                    className="max-md:min-h-[var(--sz-control-lg)]"
                  >
                    확인 기준
                  </Button>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    data-testid="bot-guidance-settings-btn"
                    onClick={() => {
                      openBotSettings(false);
                    }}
                    className="max-md:min-h-[var(--sz-control-lg)]"
                  >
                    {activeBot.status === "paused" ? "봇 설정에서 관리" : "봇 설정 열기"}
                  </Button>
                </div>
                <Button
                  type="button"
                  variant={
                    hasCompetingPrimaryButton || runPromptInputDisabled ? "outline" : "default"
                  }
                  size="sm"
                  data-testid="bot-onboarding-start-chat-btn"
                  disabled={runPromptInputDisabled}
                  onClick={startChatNow}
                  className="shrink-0 max-md:min-h-[var(--sz-control-lg)]"
                >
                  바로 대화 시작
                </Button>
              </div>
            </div>
          );
        })()}

        {botHoldsScreen ? (
          <div
            data-testid="live-computer-banner"
            style={toneSurfaceStyle()}
            className="flex flex-col gap-3 rounded-[var(--r-md)] p-3 text-xs"
          >
            <div className="flex flex-wrap items-center justify-between gap-2.5">
              <div className="flex min-w-0 items-center gap-2.5">
                <BotAvatar
                  bot={activeBot}
                  state={deriveBotCharacterState(activeBot.status, activeBot.computerState)}
                  size={32}
                  ground="var(--s1, var(--card))"
                  testId="live-computer-banner-avatar"
                />
                <div className="min-w-0">
                  <div
                    className="font-semibold"
                    style={{ color: TONE_VARS[activeComputerMeta?.tone ?? "running"] }}
                  >
                    {activeBot.computerState === "human_control"
                      ? "입력 소유자: 사람 — 봇 관측 완전 차단"
                      : `실시간 화면 · ${BOT_COMPUTER_STATES[mapComputerStateToFsm(activeBot.computerState)].labelKo}`}
                  </div>
                  <p className="mt-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                    {activeBot.computerState === "human_control"
                      ? "프레임·화면 요소·키 입력·네트워크 본문 전송이 전면 차단됩니다."
                      : "봇이 화면을 점유하고 있을 때만 실시간 화면과 제어권 인계를 표시합니다."}
                  </p>
                </div>
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                <ToneBadge
                  tone={activeComputerMeta?.tone ?? "idle"}
                  glyph={activeBot.computerState === "human_control" ? "lock" : "working"}
                >
                  {liveComputerConnected && showLiveComputerPanel
                    ? "실시간 연결됨"
                    : (activeComputerMeta?.label ?? "대기")}
                </ToneBadge>
                <button
                  type="button"
                  data-testid="live-computer-toggle-btn"
                  aria-expanded={showLiveComputerPanel}
                  onClick={() => setLiveComputerOpen((prev) => !prev)}
                  className={AF_BTN_SECONDARY}
                >
                  {showLiveComputerPanel ? "실시간 화면 닫기" : "실시간 화면"}
                </button>
              </div>
            </div>

            {showLiveComputerPanel ? (
              <div
                data-testid="live-computer-panel"
                className="ds-card-enter flex flex-col gap-3 border-t border-[var(--line,var(--border))] pt-3"
              >
                <div
                  style={toneSurfaceStyle()}
                  className="flex flex-wrap items-center gap-3 rounded-[var(--r-md)] p-3"
                >
                  <BotAvatar
                    bot={activeBot}
                    state={deriveBotCharacterState(activeBot.status, activeBot.computerState)}
                    size={38}
                    ground="var(--s1, var(--card))"
                    testId="live-computer-bot-avatar"
                  />
                  <div className="min-w-0 flex-1">
                    <div
                      className="text-[length:var(--t-ui)] font-semibold"
                      style={{ color: TONE_VARS[activeComputerMeta?.tone ?? "idle"] }}
                    >
                      {activeBot.computerState === "human_control"
                        ? "입력 소유자: 사람 — 봇 관측 완전 차단"
                        : `제어 상태: ${activeComputerMeta?.label ?? "대기"}`}
                    </div>
                    <p className="mt-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                      {activeBot.computerState === "human_control"
                        ? "프레임·화면 요소·키 입력·네트워크 본문 전송이 모두 차단됩니다."
                        : "제어권 인계는 이 컴퓨터 로컬 전용으로 보호됩니다."}
                    </p>
                  </div>
                  <div className="flex flex-wrap gap-1.5">
                    <button
                      type="button"
                      onClick={() => onTakeControl?.(activeBot.botId)}
                      className={AF_BTN_ACTION}
                    >
                      직접 제어
                    </button>
                    <button
                      type="button"
                      onClick={() => onHandBackControl?.(activeBot.botId)}
                      className={AF_BTN_SECONDARY}
                    >
                      봇에게 돌려주기
                    </button>
                  </div>
                </div>

                <div
                  data-testid="live-computer-fsm-states"
                  className="flex flex-wrap items-center gap-1.5"
                >
                  {BOT_COMPUTER_STATE_ORDER.map((fsmState) => {
                    const meta = BOT_COMPUTER_STATES[fsmState];
                    const isCurrent = mapComputerStateToFsm(activeBot.computerState) === fsmState;
                    return (
                      <span
                        key={fsmState}
                        data-active={isCurrent ? "true" : "false"}
                        style={isCurrent ? tonePillStyle(meta.tone) : undefined}
                        className={`inline-flex items-center gap-1.5 rounded-full border px-2 py-0.5 text-[length:var(--t-2xs)] ${
                          isCurrent
                            ? "border-transparent font-bold"
                            : "border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] text-muted-foreground"
                        }`}
                      >
                        <span
                          className="size-1.5 rounded-full"
                          style={{ background: TONE_VARS[meta.tone] }}
                        />
                        <span>{meta.labelKo}</span>
                      </span>
                    );
                  })}
                </div>

                {liveComputerFrame && liveComputerFrame.botId === activeBot.botId ? (
                  <div
                    data-testid="live-computer-frame-panel"
                    className="overflow-hidden rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))]"
                  >
                    <div className="flex items-center justify-between gap-2 border-b border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-3 py-2 font-mono text-[length:var(--t-2xs)] text-muted-foreground">
                      <span className="flex min-w-0 items-center gap-1.5">
                        <StatusGlyph kind="lock" className="size-3.5 shrink-0" />
                        <span className="truncate text-foreground">
                          {liveComputerFrame.url ?? "about:blank"}
                        </span>
                      </span>
                      <span className="shrink-0 rounded-full border border-[var(--line-2,var(--border))] bg-[var(--sunk,var(--panel))] px-2 py-0.5 text-[length:var(--t-2xs)]">
                        {liveComputerFrame.redacted ? "차단됨" : "화면"}
                      </span>
                    </div>
                    <div className="p-2.5">
                      {liveComputerFrame.previewUrl ? (
                        <img
                          src={liveComputerFrame.previewUrl}
                          alt={`Live computer frame for ${activeBot.name}`}
                          className="max-h-48 w-full rounded-[var(--r-md)] border border-[var(--line,var(--border))] object-contain"
                        />
                      ) : (
                        <div className="rounded-[var(--r-md)] border border-dashed border-[var(--line-2,var(--border))] px-3 py-5 text-center text-[length:var(--t-2xs)] text-muted-foreground">
                          {liveComputerFrame.redacted
                            ? "직접 제어 중 · 화면 관측이 가려졌습니다"
                            : `화면 프레임 #${liveComputerFrame.seq ?? 0}`}
                        </div>
                      )}
                    </div>
                  </div>
                ) : null}

                <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                  <div className={`${AF_SURFACE_WELL} p-2.5`}>
                    <p className="mb-1.5 text-[length:var(--t-2xs)] font-bold tracking-[0.08em] text-muted-foreground uppercase">
                      제어권 상태
                    </p>
                    <div className="flex flex-col gap-1">
                      {CONTROL_OWNERS.map((item) => {
                        const isCurrent = activeControlOwner === item.id;
                        return (
                          <div
                            key={item.id}
                            className="flex items-center gap-2 text-[length:var(--t-2xs)]"
                          >
                            <span
                              className="size-2 shrink-0 rounded-full"
                              style={{
                                background: TONE_VARS[item.tone],
                                opacity: isCurrent ? 1 : 0.3,
                              }}
                            />
                            <span
                              className={
                                isCurrent ? "font-bold text-foreground" : "text-muted-foreground"
                              }
                            >
                              {item.label}
                            </span>
                            <span className="truncate text-[length:var(--t-2xs)] text-muted-foreground">
                              {item.note}
                            </span>
                          </div>
                        );
                      })}
                    </div>
                  </div>

                  <div className={`${AF_SURFACE_WELL} p-2.5`}>
                    <p className="mb-1.5 text-[length:var(--t-2xs)] font-bold tracking-[0.08em] text-muted-foreground uppercase">
                      사람 확인이 필요한 경우
                    </p>
                    <p className="text-[length:var(--t-2xs)]">
                      봇 실행을 멈추고 사람의 확인을 기다립니다.
                    </p>
                  </div>
                </div>
              </div>
            ) : null}
          </div>
        ) : null}

        <BotBrowserCard
          key={`browser:${activeBot.botId}`}
          botId={activeBot.botId}
          botName={activeBot.name}
          state={shownBrowserState}
          waitingWallRunId={waitingWallRunId}
          gateBlocked={estopActive || bootHold}
          busy={Boolean(browserWallBusyByBotId[activeBot.botId])}
          onApproveStep={(approval) => handleBrowserApprovalAction(approval, "approve")}
          onRejectStep={(approval) => handleBrowserApprovalAction(approval, "deny")}
          onLaterStep={(approval) => handleBrowserApprovalAction(approval, "later")}
          wallError={wallErrorByBotId[activeBot.botId] ?? null}
          onResolveWall={(action, runId) => {
            void handleResolveBrowserWall(activeBot.botId, action, runId);
          }}
        />

        <div
          ref={botRunsListRef}
          data-testid="bot-runs-list"
          className="flex min-h-[calc(var(--s9u)*3)] flex-1 flex-col gap-[var(--s3u)] pb-[var(--s4u)]"
        >
          {chronologicalMessages.length === 0 &&
          chronologicalRuns.length === 0 &&
          !streamingChatMessage &&
          !liveBotProgress &&
          !sendBusy ? (
            <div className="my-auto flex flex-col items-center justify-center gap-[var(--s1_5u)] px-[var(--s4u)] py-[var(--s7u)] text-center text-[length:var(--t-2xs)] text-fg3">
              <p className="font-medium text-fg">{activeBot.name}와 대화를 시작하세요</p>
              <p className="text-[length:var(--t-2xs)]">
                아직 대화 기록이 없습니다. 아래 입력창에 바로 지시하거나 Enter로 전송하세요.
              </p>
            </div>
          ) : (
            <>
              {hasOlderMessages ? (
                <div className="flex justify-center pb-1">
                  <button
                    type="button"
                    data-testid="bot-chat-load-older-btn"
                    disabled={loadingOlderMessages}
                    onClick={() => {
                      botScrollStickRef.current = false;
                      const listEl = botRunsListRef.current;
                      const scrollEl = listEl
                        ? hasOverflowScrollY(listEl) && listEl.scrollHeight > listEl.clientHeight
                          ? listEl
                          : findOuterScrollParent(listEl)
                        : null;
                      if (scrollEl) {
                        olderScrollAnchorRef.current = {
                          botId: activeBot.botId,
                          firstId: chronologicalMessages[0]?.messageId ?? null,
                          prevHeight: scrollEl.scrollHeight,
                          prevTop: scrollEl.scrollTop,
                        };
                      }
                      onLoadOlderMessages?.();
                    }}
                    className={AF_BTN_SECONDARY}
                  >
                    {loadingOlderMessages ? "이전 대화 불러오는 중..." : "이전 대화 더 보기"}
                  </button>
                </div>
              ) : null}
              <ul className="flex flex-col gap-3.5 pb-3 [&>li:focus]:outline-[length:var(--border-focus)] [&>li:focus]:outline-[var(--fg3)] [&>li:focus]:outline-offset-[calc(-1*var(--border-focus))]">
                {chronologicalMessages.map((msg) => {
                  const speaker = resolveBotChatSpeaker(msg, activeBot, orderedBots);
                  const isCtxOpen = msgContextMenu?.messageId === msg.messageId;
                  const timestampLabel = formatBotChatTimestamp(msg.createdAt);
                  const timestampIso =
                    Number.isFinite(msg.createdAt) && msg.createdAt > 0
                      ? new Date(msg.createdAt).toISOString()
                      : undefined;
                  if (speaker.kind === "user") {
                    return (
                      <li
                        key={msg.messageId}
                        data-testid={`bot-chat-msg-${msg.messageId}`}
                        data-message-role="user"
                        data-message-owner={speaker.ownerId}
                        className="ds-card-enter flex flex-col items-end gap-[var(--s0_5u)] text-xs"
                        onContextMenu={(event) =>
                          openMessageMenu(event, msg.messageId, speaker.label, msg.content)
                        }
                      >
                        <div className="flex items-center gap-[var(--s1_5u)] px-[var(--s1u)] t-3xs text-muted-foreground">
                          <span data-testid={`bot-chat-msg-speaker-${msg.messageId}`}>
                            {speaker.label}
                          </span>
                          {timestampLabel ? (
                            <time
                              dateTime={timestampIso}
                              data-testid={`bot-chat-msg-time-${msg.messageId}`}
                              className="font-mono tabular-nums"
                            >
                              {timestampLabel}
                            </time>
                          ) : null}
                        </div>
                        <div
                          data-ctx-open={isCtxOpen ? "" : undefined}
                          className="keep max-w-[min(78%,528px)] rounded-[var(--r-lg)] border-0 bg-[var(--s2)] px-4 py-3 text-[length:var(--t-message)] leading-[var(--lh-message)] tracking-normal text-foreground shadow-none"
                        >
                          <MentionHighlightedText text={msg.content} botNames={mentionBotNames} />
                        </div>
                      </li>
                    );
                  }
                  const phaseMeta = resolveBotChatPhaseMeta(msg);
                  const statusMeta =
                    msg.phase !== undefined
                      ? {
                          tone: phaseMeta.tone,
                          glyph: phaseMeta.glyph,
                          label: phaseMeta.label,
                        }
                      : mapRunStateMeta(msg.statusCode ?? "completed");
                  const avatarState =
                    phaseMeta.isInProgress || statusMeta.tone === "running"
                      ? "WORKING"
                      : statusMeta.tone === "needs"
                        ? "NEEDS_YOU"
                        : "IDLE";
                  const showStatusBadge =
                    msg.phase !== undefined
                      ? phaseMeta.isInProgress ||
                        phaseMeta.phase === "failed" ||
                        (phaseMeta.phase === "done" && Boolean(msg.linkedRunId))
                      : Boolean(msg.statusCode && msg.statusCode !== "completed");
                  const toolEvents = msg.toolEvents ?? [];
                  const botCallItems = parseBotCallToolEvents(toolEvents);
                  const regularToolEvents = toolEvents.filter((ev) => !isBotCallToolEvent(ev));
                  const cleanContent = sanitizeBotSummaryDisplay(msg.content);
                  if (!speaker.isBot) {
                    return (
                      <li
                        key={msg.messageId}
                        data-testid={`bot-chat-msg-${msg.messageId}`}
                        data-message-role={msg.role}
                        data-message-owner={speaker.ownerId}
                        data-message-phase={phaseMeta.phase}
                        data-message-final={phaseMeta.isFinal ? "true" : "false"}
                        data-coding-run-complete="false"
                        className="flex items-start gap-[var(--s2u)] text-xs"
                        onContextMenu={(event) =>
                          openMessageMenu(event, msg.messageId, speaker.label, cleanContent)
                        }
                      >
                        <div
                          data-ctx-open={isCtxOpen ? "" : undefined}
                          className="min-w-0 flex-1 space-y-[var(--s1_5u)] rounded-[var(--r-lg)] border border-dashed border-[var(--line-2,var(--border))] bg-[var(--s2,var(--secondary))] px-[var(--s3_5u)] py-[var(--s2u)]"
                        >
                          <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
                            <div className="flex items-center gap-[var(--s2u)]">
                              <span
                                data-testid={`bot-chat-msg-speaker-${msg.messageId}`}
                                className="t-2xs font-semibold text-muted-foreground"
                              >
                                {speaker.label}
                              </span>
                              {timestampLabel ? (
                                <time
                                  dateTime={timestampIso}
                                  data-testid={`bot-chat-msg-time-${msg.messageId}`}
                                  className="font-mono t-3xs text-muted-foreground tabular-nums"
                                >
                                  {timestampLabel}
                                </time>
                              ) : null}
                            </div>
                            {showStatusBadge ? (
                              <ToneBadge tone={statusMeta.tone} glyph={statusMeta.glyph}>
                                {statusMeta.label}
                              </ToneBadge>
                            ) : null}
                          </div>
                          <div className="text-xs leading-relaxed text-foreground">
                            <Markdown>{cleanContent}</Markdown>
                          </div>
                          {phaseMeta.phase === "failed" && msg.reasonCode ? (
                            <p
                              data-testid={`bot-chat-msg-reason-${msg.messageId}`}
                              className="font-mono t-3xs text-muted-foreground"
                            >
                              사유: {msg.reasonCode}
                            </p>
                          ) : null}
                        </div>
                      </li>
                    );
                  }
                  return (
                    <li
                      key={msg.messageId}
                      data-testid={`bot-chat-msg-${msg.messageId}`}
                      data-message-role={msg.role}
                      data-message-owner={speaker.ownerId}
                      data-message-phase={phaseMeta.phase}
                      data-message-final={phaseMeta.isFinal ? "true" : "false"}
                      data-coding-run-complete="false"
                      className="flex items-start gap-2.5 text-xs"
                      onContextMenu={(event) =>
                        openMessageMenu(event, msg.messageId, speaker.label, cleanContent)
                      }
                    >
                      <BotCharacter
                        seed={speaker.avatarSeed}
                        fallbackKey={speaker.ownerId}
                        state={avatarState}
                        size={24}
                        ground="var(--s1, var(--card))"
                        showPip={avatarState !== "IDLE"}
                        className="mt-0.5 shrink-0"
                      />
                      <div
                        data-ctx-open={isCtxOpen ? "" : undefined}
                        className="min-w-0 flex-1 space-y-1.5 rounded-[var(--r-lg)] rounded-tl-[var(--r-xs)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3.5 py-2.5"
                      >
                        <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
                          <div className="flex items-center gap-[var(--s2u)]">
                            <span
                              data-testid={`bot-chat-msg-speaker-${msg.messageId}`}
                              className="t-2xs font-semibold text-muted-foreground"
                            >
                              {speaker.label}
                            </span>
                            {timestampLabel ? (
                              <time
                                dateTime={timestampIso}
                                data-testid={`bot-chat-msg-time-${msg.messageId}`}
                                className="font-mono t-3xs text-muted-foreground tabular-nums"
                              >
                                {timestampLabel}
                              </time>
                            ) : null}
                          </div>
                          {showStatusBadge ? (
                            <ToneBadge tone={statusMeta.tone} glyph={statusMeta.glyph}>
                              {statusMeta.label}
                            </ToneBadge>
                          ) : null}
                        </div>
                        <div className="text-[length:var(--t-ui)] leading-relaxed text-foreground">
                          <Markdown>{cleanContent}</Markdown>
                        </div>
                        {phaseMeta.phase === "done" && msg.linkedRunId ? (
                          <p
                            data-testid={`bot-chat-coding-non-promotion-${msg.messageId}`}
                            className="t-3xs text-muted-foreground"
                          >
                            대화 응답 완료 · 코딩 실행({msg.linkedRunId.slice(0, 12)}) 완료는
                            run.done 기준 별도 확인
                          </p>
                        ) : null}
                        {phaseMeta.phase === "failed" && msg.reasonCode ? (
                          <p
                            data-testid={`bot-chat-msg-reason-${msg.messageId}`}
                            className="font-mono t-3xs text-muted-foreground"
                          >
                            사유: {msg.reasonCode}
                          </p>
                        ) : null}
                        <BotCallCardList items={botCallItems} bots={bots} />
                        {regularToolEvents.length > 0 ? (
                          <details
                            data-testid={`bot-chat-tools-${msg.messageId}`}
                            className="pt-1 text-[length:var(--t-2xs)] text-muted-foreground"
                          >
                            <summary className="cursor-pointer select-none font-medium hover:text-foreground">
                              사용한 도구 ({regularToolEvents.length})
                            </summary>
                            <div className="mt-1.5 flex flex-col gap-1 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-2.5 py-1.5 font-mono text-[length:var(--t-2xs)]">
                              {regularToolEvents.map((ev) => (
                                <div
                                  key={`${msg.messageId}-tool-${ev.tool}-${ev.status}-${ev.approvalId ?? ev.summary ?? ""}`}
                                  className="flex flex-wrap items-center gap-2"
                                >
                                  <span className="font-semibold text-foreground">{ev.tool}</span>
                                  <span>{ev.status}</span>
                                  {ev.summary ? (
                                    <span className="truncate text-muted-foreground">
                                      {sanitizeBotSummaryDisplay(ev.summary)}
                                    </span>
                                  ) : null}
                                </div>
                              ))}
                            </div>
                          </details>
                        ) : null}
                      </div>
                    </li>
                  );
                })}
                {chronologicalMessages.length === 0
                  ? chronologicalRuns.map((run) => {
                      const meta = mapRunStateMeta(run.state);
                      return (
                        <li
                          key={run.runId}
                          data-testid={`bot-run-item-${run.runId}`}
                          className="flex flex-col gap-2 text-xs"
                        >
                          <div className="flex justify-end">
                            <div className="max-w-[min(78%,528px)] rounded-[var(--r-lg)] border-0 bg-[var(--s2)] px-4 py-3 text-[length:var(--t-message)] leading-[var(--lh-message)] break-words text-foreground shadow-none">
                              {run.prompt}
                            </div>
                          </div>
                          <div className="flex items-start gap-2.5">
                            <BotAvatar
                              bot={activeBot}
                              state={
                                meta.tone === "running"
                                  ? "WORKING"
                                  : meta.tone === "needs"
                                    ? "NEEDS_YOU"
                                    : "IDLE"
                              }
                              size={24}
                              ground="var(--s1, var(--card))"
                              showPip={false}
                              className="mt-0.5 shrink-0"
                            />
                            <div className="min-w-0 flex-1 space-y-1.5 rounded-[var(--r-lg)] rounded-tl-[var(--r-xs)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3.5 py-2.5">
                              <div className="flex items-center justify-between gap-2">
                                <span className="text-[length:var(--t-2xs)] font-semibold text-muted-foreground">
                                  {activeBot.name}
                                </span>
                                <ToneBadge tone={meta.tone} glyph={meta.glyph}>
                                  {meta.label}
                                </ToneBadge>
                              </div>
                              {run.summary ? (
                                <div className="text-[length:var(--t-ui)] leading-relaxed text-foreground">
                                  <Markdown>{sanitizeBotSummaryDisplay(run.summary)}</Markdown>
                                </div>
                              ) : (
                                <p className="text-[length:var(--t-2xs)] text-muted-foreground">
                                  {meta.tone === "running"
                                    ? "응답을 준비하고 있습니다..."
                                    : "실행 상태를 업데이트했습니다."}
                                </p>
                              )}
                              <details
                                data-testid={`bot-run-activity-${run.runId}`}
                                className="pt-1 text-[length:var(--t-2xs)] text-muted-foreground"
                              >
                                <summary className="cursor-pointer select-none font-medium hover:text-foreground">
                                  작업 단계 보기
                                </summary>
                                <div className="mt-1.5 flex flex-wrap gap-2 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-2.5 py-1.5 font-mono text-[length:var(--t-2xs)]">
                                  <span>상태: {meta.label}</span>
                                  <span>기록: {run.runId.slice(0, 12)}</span>
                                </div>
                              </details>
                            </div>
                          </div>
                        </li>
                      );
                    })
                  : null}
                {scopedStreamingChatMessage ? (
                  <li
                    key={`streaming-${activeBot.botId}-${scopedStreamingChatMessage.messageId}`}
                    data-testid="bot-chat-streaming"
                    data-progress-phase={liveBotProgress?.phase ?? "streaming"}
                    className="flex flex-col"
                  >
                    <WorkingCard
                      bot={{
                        id: activeBot.botId,
                        name: activeBot.name,
                        avatarSeed: activeBot.avatarSeed,
                      }}
                      stage={scopedStreamingChatMessage.content.length > 0 ? "writing" : "thinking"}
                      status={
                        liveBotProgress?.phase === "waiting_workspace" ? "waiting" : undefined
                      }
                      statusText={
                        liveBotProgress?.phase === "waiting_workspace"
                          ? liveBotProgress.label
                          : undefined
                      }
                      steps={liveBotProgress?.phase === "waiting_workspace" ? [] : undefined}
                      startedAt={
                        scopedStreamingChatMessage.startedAt ??
                        liveBotProgress?.startedAt ??
                        streamFallbackStartedAt ??
                        runBusyStartedAt ??
                        roomStartedAt
                      }
                      lastActivityAt={liveBotProgress?.updatedAt}
                      liveText={liveBotProgress?.label}
                      streamingText={scopedStreamingChatMessage.content}
                      testId="bot-chat-streaming-card"
                    />
                  </li>
                ) : liveBotProgress ? (
                  <li
                    key={`working-${activeBot.botId}-${liveBotProgress.messageId ?? "busy"}`}
                    data-testid="bot-chat-progress"
                    data-progress-phase={liveBotProgress.phase ?? "thinking"}
                    className="flex flex-col"
                  >
                    <WorkingCard
                      bot={{
                        id: activeBot.botId,
                        name: activeBot.name,
                        avatarSeed: activeBot.avatarSeed,
                      }}
                      stage={
                        liveBotProgress.phase === "pass2" || liveBotProgress.hasOutput
                          ? "writing"
                          : "thinking"
                      }
                      status={liveBotProgress.phase === "waiting_workspace" ? "waiting" : undefined}
                      startedAt={liveBotProgress.startedAt ?? runBusyStartedAt ?? roomStartedAt}
                      lastActivityAt={liveBotProgress.updatedAt}
                      liveText={liveBotProgress.label}
                      statusText={liveBotProgress.label}
                      steps={liveBotProgress.phase === "waiting_workspace" ? [] : undefined}
                      testId="bot-chat-working-card"
                    />
                  </li>
                ) : sendBusy ? (
                  <li
                    key={`working-${activeBot.botId}-busy`}
                    data-testid="bot-chat-working"
                    data-progress-phase="thinking"
                    className="flex flex-col"
                  >
                    <WorkingCard
                      bot={{
                        id: activeBot.botId,
                        name: activeBot.name,
                        avatarSeed: activeBot.avatarSeed,
                      }}
                      stage="thinking"
                      startedAt={runBusyStartedAt ?? roomStartedAt}
                      testId="bot-chat-working-card"
                    />
                  </li>
                ) : null}
              </ul>
            </>
          )}

          {normalizedGenUiBlocks.length > 0 ? (
            <BotDecisionCards key={activeBot.botId} onFind={findOriginalMessage}>
              {normalizedGenUiBlocks.map((block) => {
                const resolvedBlockId = block.id ?? block.blockId;
                const isChecklistBlock = block.kind === "toggle_group" && Boolean(resolvedBlockId);
                const checklistState =
                  isChecklistBlock && resolvedBlockId
                    ? checklistStateByKey[`${activeBot.botId}:${resolvedBlockId}`]
                    : undefined;
                return (
                  <GenUiSurface
                    key={`${activeBot.botId}:${block.id}`}
                    agentName={activeBot.name}
                    block={block}
                    locale={lang}
                    readOnly={viewOnly}
                    onCardReply={({ blockId, values }) => {
                      const targetId = blockId ?? block.id;
                      if (targetId) {
                        void onSubmitGenUiForm?.(activeBot.botId, targetId, values);
                      }
                    }}
                    onSubmitReview={({ blockId, values }) => {
                      const targetId = blockId ?? block.id;
                      if (targetId) {
                        void onSubmitGenUiForm?.(activeBot.botId, targetId, values);
                      }
                    }}
                    confirmChoice={block.kind === "choice_list"}
                    onConfirmChoice={({ blockId, choiceId }) => {
                      const targetId = blockId ?? block.id;
                      if (targetId) {
                        void onSubmitGenUiForm?.(activeBot.botId, targetId, {
                          choice: choiceId,
                        });
                      }
                    }}
                    onToggle={
                      isChecklistBlock && resultChecklistsSupported && resolvedBlockId
                        ? (itemId, enabled) => {
                            void handleToggleChecklistItem(
                              activeBot.botId,
                              resolvedBlockId,
                              itemId,
                              enabled,
                            );
                          }
                        : undefined
                    }
                    toggleStates={
                      isChecklistBlock && resultChecklistsSupported
                        ? (checklistState?.items ?? {})
                        : undefined
                    }
                    toggleDisabled={
                      isChecklistBlock && resultChecklistsSupported
                        ? Boolean(checklistState?.readOnly)
                        : undefined
                    }
                    togglePendingItemId={
                      isChecklistBlock && resultChecklistsSupported
                        ? (checklistState?.pendingItemId ?? null)
                        : undefined
                    }
                    toggleStatusNote={
                      isChecklistBlock && resultChecklistsSupported
                        ? materialsCopy.checklistNonTruthNote
                        : undefined
                    }
                    toggleError={
                      isChecklistBlock && resultChecklistsSupported
                        ? (checklistState?.error ?? null)
                        : undefined
                    }
                    toggleMeta={
                      isChecklistBlock && resultChecklistsSupported
                        ? { isRunDoneTruth: false, createsApproval: false }
                        : undefined
                    }
                  />
                );
              })}
            </BotDecisionCards>
          ) : null}

          {activeBotCards.length > 0 ? (
            <div
              data-testid="bot-inline-approvals"
              data-part="ask"
              data-state="waiting"
              className="flex flex-col gap-2.5 border-t border-[var(--line,var(--border))] pt-3"
            >
              <div className="flex flex-wrap items-baseline justify-between gap-x-2 gap-y-0.5">
                <span className="shrink-0 text-[length:var(--t-2xs)] font-semibold text-foreground">
                  확인이 필요한 작업 ({activeBotCards.length})
                </span>
                <span className="min-w-0 text-[length:var(--t-2xs)] text-muted-foreground">
                  대화를 계속하면서 승인하거나 거절할 수 있습니다
                </span>
              </div>
              {activeBotCards.map((card) => (
                <BotCardView
                  key={card.cardId}
                  card={card}
                  avatarSeed={botsById.get(card.botId)?.avatarSeed}
                  gateBlocked={estopActive}
                  submitting={settlingApprovalIds?.includes(card.approvalId) ?? false}
                  onDispatchTicket={onDispatchTicket}
                />
              ))}
            </div>
          ) : null}
        </div>
      </>
    ) : null;

  const botRunFormNode =
    selectedView === "bot" && activeBot ? (
      <form
        ref={botRunFormRef}
        data-testid="bot-run-form"
        onSubmit={handleDirectRunSubmit}
        className={cn("message-dock relative", !renderBotChrome && "mt-auto")}
      >
        <ScrollToEndPill
          visible={botAwayFromEnd}
          hasNewResponse={botHasNewResponse}
          testId="bot-chat-latest-btn"
          className="bottom-full mb-2"
          onSelect={() => {
            const listEl = botRunsListRef.current;
            const scrollEl = listEl && botChatScroller(listEl);
            if (!scrollEl) return;
            botScrollStickRef.current = true;
            botHasNewResponseRef.current = false;
            setBotHasNewResponse(false);
            jumpToEnd(scrollEl, scrollBotChatToBottom);
          }}
        />
        {viewOnly ? (
          <p
            role="status"
            data-testid="bot-view-only-notice"
            style={toneSurfaceStyle()}
            className="mx-3.5 mt-3 rounded-[var(--r-md)] px-3 py-2 text-xs text-foreground"
          >
            {VIEW_ONLY_SEND_REASON}
          </p>
        ) : null}
        {estopActive || activeBot.status === "paused" ? (
          <div className="flex items-center justify-end gap-2 px-3.5 pt-3 pb-2">
            {estopActive ? (
              <ToneBadge tone="failed" glyph="lock">
                전체 봇 멈춤
              </ToneBadge>
            ) : (
              <ToneBadge tone="refusal" glyph="paused">
                멈춤
              </ToneBadge>
            )}
          </div>
        ) : null}
        {pendingStarter && !promptLocked && (
          <StarterOverwriteDialog
            open
            lang={lang}
            copy={getStarterCopy(lang)}
            hasText={runPrompt.length > 0}
            existingText={runPrompt}
            attachmentCount={0}
            onOpenChange={(open) => {
              if (!open) setPendingStarter(null);
            }}
            onAppend={() => applyBotStarter(pendingStarter, "append")}
            onReplace={() => applyBotStarter(pendingStarter, "replace")}
            onKeep={() => setPendingStarter(null)}
            onCloseAutoFocus={(event) => {
              event.preventDefault();
              runPromptRef.current?.focus();
            }}
          />
        )}
        {starterUndo && runPrompt === starterUndo.after && (
          <button
            type="button"
            className="min-h-11 self-start px-3 text-xs text-foreground"
            disabled={runPromptInputDisabled}
            onClick={() => {
              if (composingPrompt.current) return;
              setRunPrompt(starterUndo.before);
              setRunPromptCaret(starterUndo.before.length);
              schedulePromptSelection(starterUndo.before, starterUndo.before.length);
              setStarterUndo(null);
            }}
          >
            {getStarterCopy(lang).undoReplace}
          </button>
        )}
        {botMessages.length === 0 &&
        botRuns.length === 0 &&
        activeBotPackCopy &&
        activeBotPackCopy.starters.length > 0 ? (
          <div data-testid="bot-starter-chips" className="flex flex-col gap-1.5 px-3.5 pb-2.5">
            <p className="text-[length:var(--t-2xs)] font-medium text-muted-foreground">
              {t("bots.workspace.startersHeading")}
            </p>
            <div className="flex flex-wrap gap-1.5">
              {activeBotPackCopy.starters.map((starter, idx) => {
                const isActiveStarter = runPrompt === starter;
                return (
                  <button
                    key={starter}
                    type="button"
                    data-testid={`bot-starter-chip-${idx}`}
                    aria-pressed={isActiveStarter}
                    disabled={runPromptInputDisabled}
                    onClick={() => handlePickStarterPrompt(starter)}
                    className={`ds-press break-keep rounded-full border px-2.5 py-1 text-left text-[length:var(--t-2xs)] disabled:opacity-45 ${
                      isActiveStarter
                        ? "border-[var(--line-2)] bg-[var(--s3)] font-medium text-foreground shadow-[var(--lift-1)]"
                        : "border-[var(--line)] bg-[var(--s2)] text-foreground/90 hover:border-[var(--line-2)] hover:bg-[var(--s3)]"
                    }`}
                  >
                    {starter}
                  </button>
                );
              })}
            </div>
          </div>
        ) : null}
        <ComposerVoiceSlot
          enabled={!runPromptInputDisabled && Boolean(activeHandle) && canEditRunPrompt()}
          hiddenByInspector={composerHiddenByInspector}
          baseText={runPrompt}
          draftKey={
            activeHandle
              ? `bot:${activeHandle.scopeKey}:${activeHandle.authEpoch}:${activeHandle.editGen}:${draftEpoch}`
              : ""
          }
          epoch={draftEpoch}
          onText={(text, previous) => {
            const live = liveBotVoiceGuardRef.current;
            if (
              !activeHandle ||
              live.selectedView !== "bot" ||
              live.activeHandle !== activeHandle ||
              live.runPromptInputDisabled ||
              live.promptLocked ||
              composingPrompt.current !== null ||
              useConnectionStore.getState().viewOnly ||
              !canEditBotPrompt(draftEpoch)
            )
              return false;
            const store = useBotDraftStore.getState();
            const entry = store.readDraft(activeHandle);
            const current = entry?.text ?? "";
            if (current !== previous) return false;
            if (entry?.segments !== undefined) {
              const doc = resolveDocument(entry.text, entry.attachments, entry.segments);
              const nextDoc = applyDictationToDoc(doc, text, previous);
              if (!nextDoc) return false;
              botSelectionRef.current = nextDoc.selection;
              store.writeDraft(
                activeHandle,
                serializeSegments(nextDoc.segments, nextDoc.attachments),
                nextDoc.selection.focus,
                nextDoc.attachments,
                nextDoc.segments,
              );
              return true;
            }
            store.writeDraft(activeHandle, text, text.length);
            return true;
          }}
          busy={hasActiveBotAnswer}
          stopWork={!viewOnly && handleStopActiveBotAnswer ? handleStopActiveBotAnswer : undefined}
          stopping={botStopPending}
          onVoiceSend={
            !directSendDisabled && activeBot.status !== "paused"
              ? () =>
                  queueMicrotask(() => {
                    if (!liveBotVoiceGuardRef.current.composerHiddenByInspector) {
                      botRunFormRef.current?.requestSubmit();
                    }
                  })
              : undefined
          }
        >
          {(voice) => (
            <ComposerBox
              label={directBotRecipientLabel}
              legend={directBotRecipientLabel}
              notice={voice.notice}
              pinnedBanner={
                botMaterialRef || botMaterialBlocked || selectableBotProjects.length > 0 ? (
                  <div className="flex flex-col gap-1.5">
                    {selectableBotProjects.length > 0 ? (
                      <div className="flex items-center gap-2 px-3 pt-2 pb-1 text-xs">
                        <span className="shrink-0 text-[length:var(--t-2xs)] font-medium text-muted-foreground">
                          {t("bots.project.aria")}
                        </span>
                        <Select
                          value={activeBotProjectId || BOT_PROJECT_NONE_VALUE}
                          disabled={
                            botModelPickerBaseDisabled ||
                            voice.active ||
                            Boolean(attachedMaterialProjectId)
                          }
                          onValueChange={handleSelectBotProject}
                        >
                          <SelectTrigger
                            size="sm"
                            data-testid="bot-project-select"
                            aria-label={t("bots.project.aria")}
                            className="h-7 max-w-56 min-w-0"
                          >
                            <SelectValue placeholder={t("bots.project.placeholder")} />
                          </SelectTrigger>
                          <SelectContent>
                            {boundBotProjectId ? null : (
                              <SelectItem value={BOT_PROJECT_NONE_VALUE}>
                                {t("bots.project.none")}
                              </SelectItem>
                            )}
                            {selectableBotProjects.map((project) => (
                              <SelectItem key={project.id} value={project.id}>
                                {project.name}
                              </SelectItem>
                            ))}
                          </SelectContent>
                        </Select>
                      </div>
                    ) : null}
                    {botMaterialRef || botMaterialBlocked ? (
                      <MaterialDraftBanner
                        lang={lang}
                        material={botMaterialRef}
                        blocked={botMaterialBlocked}
                        busy={sendBusy}
                        onUnlink={() => {
                          const targetBotId = activeBot.botId;
                          setBotMaterialBlockedByBotId((prev) => {
                            if (!(targetBotId in prev)) return prev;
                            const next = { ...prev };
                            delete next[targetBotId];
                            return next;
                          });
                          onChangeBotMaterialRef?.(null);
                        }}
                        testIdPrefix="bot-material"
                      />
                    ) : null}
                  </div>
                ) : undefined
              }
              attachments={botFiles ?? []}
              onRemoveAttachment={(id) => {
                if (readingBotFiles.current || !botFiles || !canEditRunPrompt() || !activeHandle)
                  return;
                const botKey = activeHandle.scopeKey;
                const curDoc = resolveDocument(
                  runPrompt,
                  botFiles,
                  runPromptSegments,
                  botSelectionRef.current,
                );
                const prevHist = botHistoryByKeyRef.current[botKey] ?? createDocHistory();
                botHistoryByKeyRef.current[botKey] = pushDocHistory(prevHist, curDoc);
                const nextDoc = removeAttachmentAtomic(curDoc, id);
                botSelectionRef.current = nextDoc.selection;
                useBotDraftStore
                  .getState()
                  .writeDraft(
                    activeHandle,
                    serializeSegments(nextDoc.segments, nextDoc.attachments),
                    nextDoc.selection.focus,
                    nextDoc.attachments,
                    nextDoc.segments,
                  );
              }}
              recording={voice.active}
              voiceToolbar={voice.toolbar}
              voiceButton={voice.button}
              field={
                <div className="relative flex w-full items-start">
                  {!voice.active && slashMenuOpen && (
                    <SuggestionMenu
                      id={slashListId}
                      title="명령어 및 스킬"
                      commandGroupLabel="명령어"
                      skillGroupLabel="스킬"
                      items={slashSuggestions}
                      active={clampedSlashActive}
                      onHover={setSlashActive}
                      onPick={handlePickSlashSuggestion}
                    />
                  )}
                  {!voice.active && mentionMenuOpen && (
                    <BotMentionPopup
                      id={mentionListId}
                      candidates={mentionMatches}
                      activeIndex={clampedMentionActive}
                      onHover={setMentionActive}
                      onPick={handlePickMentionCandidate}
                    />
                  )}
                  <span role="status" className="sr-only">
                    {suggestionStatus(
                      !voice.active && slashMenuOpen,
                      false,
                      slashSuggestions.length,
                      slashTrigger,
                    )}
                  </span>
                  {(() => {
                    const botKey = activeHandle?.scopeKey ?? activeBot.botId;
                    const botDoc = resolveDocument(
                      runPrompt,
                      botFiles ?? [],
                      runPromptSegments,
                      botSelectionRef.current,
                    );
                    const applyBotDoc = (nextDoc: ComposerDocument, recordHistory: boolean) => {
                      if (voice.active || !canEditRunPrompt() || !activeHandle) return;
                      if (recordHistory) {
                        const prevHist = botHistoryByKeyRef.current[botKey] ?? createDocHistory();
                        botHistoryByKeyRef.current[botKey] = pushDocHistory(prevHist, botDoc);
                      }
                      botSelectionRef.current = nextDoc.selection;
                      setStarterUndo(null);
                      if (selectionRafRef.current !== null) {
                        cancelAnimationFrame(selectionRafRef.current);
                        selectionRafRef.current = null;
                      }
                      const nextSerialized = serializeSegments(
                        nextDoc.segments,
                        nextDoc.attachments,
                      );
                      useBotDraftStore
                        .getState()
                        .writeDraft(
                          activeHandle,
                          nextSerialized,
                          nextDoc.selection.focus,
                          nextDoc.attachments,
                          nextDoc.segments,
                        );
                      setMentionDismissedAt(null);
                      if (
                        !nextSerialized.startsWith("/") ||
                        (nextSerialized === "/" && runPrompt !== "/")
                      ) {
                        setSlashDismissedAt(null);
                      }
                    };
                    return (
                      <ComposerInlineEditor
                        key={`${activeBot.botId}:${authEpoch}`}
                        editorRef={runPromptRef}
                        doc={botDoc}
                        onDocChange={applyBotDoc}
                        onDropFiles={(files, boundary) =>
                          void handleAttachBotFiles(files, boundary)
                        }
                        onPasteFiles={(files, boundary) =>
                          void handleAttachBotFiles(files, boundary)
                        }
                        onUndo={() => {
                          const hist = botHistoryByKeyRef.current[botKey];
                          if (!hist) return false;
                          const undone = undoDocHistory(hist, botDoc);
                          if (!undone) return false;
                          botHistoryByKeyRef.current[botKey] = undone.history;
                          applyBotDoc(undone.doc, false);
                          return true;
                        }}
                        onRedo={() => {
                          const hist = botHistoryByKeyRef.current[botKey];
                          if (!hist) return false;
                          const redone = redoDocHistory(hist, botDoc);
                          if (!redone) return false;
                          botHistoryByKeyRef.current[botKey] = redone.history;
                          applyBotDoc(redone.doc, false);
                          return true;
                        }}
                        onImeDropBlocked={() =>
                          toast.error(
                            lang === "ko"
                              ? "글자 입력을 마친 뒤 다시 붙여 주세요"
                              : "Finish composing text before pasting files",
                          )
                        }
                        onSelectionChange={(sel) => {
                          botSelectionRef.current = sel;
                          setRunPromptCaret(sel.focus);
                        }}
                        onFocus={() => {
                          if (blurRafRef.current !== null) {
                            cancelAnimationFrame(blurRafRef.current);
                            blurRafRef.current = null;
                          }
                          useBotDraftStore.getState().writeFocus(activeHandle, true);
                        }}
                        onBlur={(next) => {
                          if (blurRafRef.current !== null) {
                            cancelAnimationFrame(blurRafRef.current);
                            blurRafRef.current = null;
                          }
                          if (next instanceof Element && next.closest("[data-keep-focus]")) {
                            useBotDraftStore.getState().writeFocus(activeHandle, false);
                            return;
                          }
                          const blurredHandle = activeHandle;
                          const el = runPromptRef.current;
                          blurRafRef.current = requestAnimationFrame(() => {
                            blurRafRef.current = null;
                            if (el?.isConnected && document.activeElement !== el) {
                              useBotDraftStore.getState().writeFocus(blurredHandle, false);
                            }
                          });
                        }}
                        onCompositionChange={(composing, liveText, liveCaret, liveSegments) => {
                          if (!activeHandle) return;
                          const text = liveText ?? runPrompt;
                          const caret = liveCaret ?? botSelectionRef.current.focus;
                          if (composing) {
                            composingPrompt.current = activeHandle;
                            useBotDraftStore
                              .getState()
                              .beginComposition(activeHandle, text, caret, liveSegments);
                          } else if (composingPrompt.current === activeHandle) {
                            composingPrompt.current = null;
                            useBotDraftStore
                              .getState()
                              .endComposition(activeHandle, text, caret, liveSegments);
                          }
                        }}
                        onCompositionUpdate={(liveText, liveCaret, liveSegments) => {
                          if (!activeHandle || composingPrompt.current !== activeHandle) return;
                          useBotDraftStore
                            .getState()
                            .updateComposition(activeHandle, liveText, liveCaret, liveSegments);
                        }}
                        onKeyDown={
                          voice.active
                            ? (event) => {
                                if (event.key === "Enter") event.preventDefault();
                              }
                            : handleRunPromptKeyDown
                        }
                        disabled={runPromptInputDisabled}
                        readOnly={voice.active}
                        ariaLabel="봇 실행 프롬프트"
                        testId="bot-run-prompt-input"
                        combobox={
                          !voice.active
                            ? {
                                listId: slashListId,
                                open: slashMenuOpen,
                                activeId: activeSlashItem
                                  ? suggestionOptionId(slashListId, activeSlashItem)
                                  : undefined,
                              }
                            : undefined
                        }
                        placeholder={
                          activeBot.status === "paused"
                            ? "이 봇이 멈췄습니다. 봇 설정에서 다시 켤 수 있습니다."
                            : `${activeBot.name}에게 바로 말해보세요… (Enter 전송 · Shift+Enter 줄바꿈)`
                        }
                        className="message-body keep min-w-0 flex-1 disabled:opacity-45 [@container_writing_(width<=556px)]:min-h-[max(var(--sz-control-lg),2lh)]"
                      />
                    );
                  })()}
                  {runPrompt.length > 0 && !voice.active ? (
                    <button
                      type="button"
                      data-testid="bot-run-clear-btn"
                      aria-label={t("bots.workspace.clearPrompt")}
                      title={t("bots.workspace.clearPrompt")}
                      disabled={runPromptInputDisabled}
                      onClick={() => {
                        const cleared = clearRunPromptInput();
                        schedulePromptSelection(cleared.text, cleared.caret);
                      }}
                      className="ds-press mr-1.5 inline-flex size-9 min-h-9 min-w-9 shrink-0 items-center justify-center rounded-full text-muted-foreground hover:bg-[var(--s2,var(--secondary))] hover:text-foreground disabled:opacity-50"
                    >
                      <X className="size-3.5" aria-hidden="true" />
                    </button>
                  ) : null}
                </div>
              }
              tools={
                <>
                  <input
                    key={activeHandle?.editGen}
                    ref={botFileInputRef}
                    data-testid="bot-attach-input"
                    type="file"
                    hidden
                    multiple
                    disabled={runPromptInputDisabled || botFilesBusy || !activeHandle}
                    onChange={(event) => {
                      const files = Array.from(event.currentTarget.files ?? []);
                      event.currentTarget.value = "";
                      void handleAttachBotFiles(files);
                    }}
                  />
                  {ambientQueryClient && !promptLocked ? (
                    <ComposerContextToolsButton
                      key={`${activeBot.botId}:${authEpoch}`}
                      data-testid="bot-attach-btn"
                      disabled={runPromptInputDisabled || botFilesBusy || !activeHandle}
                      recording={voice.active}
                      onAttach={() => botFileInputRef.current?.click()}
                      source={{
                        usageSessionId: `bot:${activeBot.botId}`,
                        conversationId: activeBotConversationId ?? `conv-${activeBot.botId}`,
                        refreshKey: lastFinishedAnswerId ?? "",
                      }}
                    />
                  ) : (
                    <ComposerToolsMenu
                      key={`tools:${activeBot.botId}`}
                      data-testid="bot-attach-btn"
                      alwaysMenu
                      disabled={runPromptInputDisabled || botFilesBusy || !activeHandle}
                      onAttach={() => botFileInputRef.current?.click()}
                    />
                  )}
                </>
              }
              options={
                <div className="message-options message-role-options flex items-center gap-1.5">
                  <BotModelPicker
                    key={activeBot.botId}
                    botId={activeBot.botId}
                    defaultLabel={activeBot.modelLabel}
                    value={selectedBotModel}
                    disabled={botModelPickerBaseDisabled || voice.active}
                    onChange={(next) => {
                      if (activeBotModelScopeKey) {
                        handleBotModelChange(activeBotModelScopeKey, next);
                      }
                    }}
                  />
                </div>
              }
            >
              {canShowBotStop ? (
                <button
                  ref={botStopBtnRef}
                  type="button"
                  data-testid="bot-run-stop-btn"
                  disabled={viewOnly || botStopPending}
                  aria-label="답변 멈추기"
                  onKeyDown={(event) => {
                    if (event.repeat && (event.key === "Enter" || event.key === " ")) {
                      event.preventDefault();
                    }
                  }}
                  onClick={(event) => {
                    if (viewOnly || botStopPending) return;
                    botStopRestoreFocusRef.current =
                      document.activeElement === event.currentTarget && activeBotIdForStop
                        ? {
                            botId: activeBotIdForStop,
                            conversationId: stopConversationId ?? "",
                            keyboard: event.detail === 0,
                          }
                        : null;
                    handleStopActiveBotAnswer?.();
                  }}
                  data-composer-stop=""
                  className="ds-press"
                >
                  <Square className="size-3 fill-current" />
                </button>
              ) : (
                <ComposerSubmitButton
                  type="submit"
                  data-testid="bot-run-submit-btn"
                  disabled={
                    directSendDisabled ||
                    (!runPrompt.trim() && !hasBotFiles) ||
                    (activeBot.status === "paused" && !isPausedAllowedLocalCommand(runPrompt))
                  }
                  aria-label={sendBusy ? "전송 중..." : "보내기"}
                  className="ds-press"
                />
              )}
            </ComposerBox>
          )}
        </ComposerVoiceSlot>
      </form>
    ) : null;

  const botThreadAfterForm =
    selectedView === "bot" && activeBot ? (
      <>
        {localCommandView?.botId === activeBot.botId && localCommandView.kind === "status" ? (
          <div
            ref={localCommandPanelRef}
            data-testid="bot-status-summary-panel"
            className="flex flex-col gap-2 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3 text-xs"
          >
            <div className="flex items-center justify-between gap-2">
              <span className="font-semibold text-foreground">봇 상태 요약 · {activeBot.name}</span>
              <button
                type="button"
                onClick={() => setLocalCommandView(null)}
                className={AF_BTN_SECONDARY}
              >
                닫기
              </button>
            </div>
            <div className="flex flex-wrap gap-3 text-[length:var(--t-2xs)] text-muted-foreground">
              <span>상태: {formatBotStatusKo(activeBot.status)}</span>
              <span>확인 기준: {AUTONOMY_MODE_MAP[activeBot.autonomyLevel].title}</span>
              <span>최근 대화: {botRuns.length}건</span>
              {botRuns[0]?.summary ? (
                <span>최근 요약: {sanitizeBotSummaryDisplay(botRuns[0].summary)}</span>
              ) : null}
            </div>
          </div>
        ) : null}

        {localCommandView?.botId === activeBot.botId && localCommandView.kind === "skills" ? (
          <div
            ref={localCommandPanelRef}
            data-testid="bot-skills-panel"
            className="flex flex-col gap-(--s2u) rounded-md border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-(--s3u) text-xs"
          >
            <div className="flex items-center justify-between gap-(--s2u)">
              <span className="font-semibold text-foreground">
                사용 가능한 스킬 ({availableBotSkills.length})
              </span>
              <div className="flex items-center gap-(--s2u)">
                <button
                  type="button"
                  onClick={() => void refreshBotSkills(activeBot.botId)}
                  className={AF_BTN_SECONDARY}
                >
                  새로고침
                </button>
                <button
                  type="button"
                  onClick={() => setLocalCommandView(null)}
                  className={AF_BTN_SECONDARY}
                >
                  닫기
                </button>
              </div>
            </div>
            <p className="text-3xs text-muted-foreground">
              명시적 고정 스킬과 자동 추천 스킬을 구분합니다. 카탈로그 표시만으로 비승인 스킬은
              실행되지 않습니다.
            </p>
            {botPinnedSkillsState.botId === activeBot.botId &&
            botPinnedSkillsState.kind === "error" ? (
              <div
                role="alert"
                data-testid="bot-skills-panel-error"
                className="rounded-sm border border-[var(--failed)]/40 bg-[var(--failed)]/10 px-(--s3u) py-(--s2u) text-3xs text-[var(--failed)]"
              >
                고정 스킬 조회 오류 (
                {botPinnedSkillsState.status > 0 ? `HTTP ${botPinnedSkillsState.status} · ` : ""}
                {botPinnedSkillsState.code}): {botPinnedSkillsState.message}
              </div>
            ) : null}
            <ul className="flex flex-col gap-(--s2u)">
              {availableBotSkills.map((skill) => {
                const insertPrefix = skill.name.startsWith("skill:")
                  ? `/${skill.name} `
                  : `/skill:${skill.name} `;
                return (
                  <li
                    key={skill.skillId ?? skill.name}
                    className="flex items-center justify-between gap-(--s2u) rounded-md border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-(--s3u) py-(--s2u)"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-(--s1u)">
                        <span className="font-mono text-2xs font-semibold text-foreground">
                          {insertPrefix.trim()}
                        </span>
                        {skill.pinned ? (
                          <span
                            data-testid="bot-skills-panel-pinned-badge"
                            className="rounded-sm border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-(--s1u) font-mono text-3xs text-foreground"
                          >
                            고정됨{skill.version ? ` v${skill.version}` : ""}
                          </span>
                        ) : (
                          <span
                            data-testid="bot-skills-panel-suggested-badge"
                            className="rounded-sm border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-(--s1u) font-mono text-3xs text-muted-foreground"
                          >
                            자동 추천 · 미고정
                          </span>
                        )}
                      </div>
                      {skill.description ? (
                        <p className="mt-(--s1u) truncate text-3xs text-muted-foreground">
                          {skill.description}
                        </p>
                      ) : null}
                    </div>
                    <button
                      type="button"
                      disabled={runPromptInputDisabled}
                      onClick={() => {
                        setRunPrompt(insertPrefix, insertPrefix.length);
                        setSlashDismissedAt(null);
                        schedulePromptSelection(insertPrefix, insertPrefix.length);
                      }}
                      className={AF_BTN_SECONDARY}
                    >
                      입력
                    </button>
                  </li>
                );
              })}
            </ul>
          </div>
        ) : null}
      </>
    ) : null;

  const roomSectionNode =
    selectedView === "room" && activeRoom
      ? (() => {
          const chainMeta = resolveRoomChainMeta(activeRoom);
          const activeRoomMeta =
            chainMeta === ROOM_CHAIN_META.completed && !activeRoom.replyProgress?.complete
              ? { ...ROOM_CHAIN_META.idle, label: t("bots.chainEnded") }
              : chainMeta;
          const activeRoomHalted = isHaltedRoom(activeRoom);
          const composerMode = roomComposerMode(activeRoom);
          const activeRoomBudgetHalted = isBudgetHaltedRoom(activeRoom);
          const effectiveTokenBudget =
            activeRoom.activeChainTokenBudget ?? activeRoom.chainTokenBudget ?? 0;
          const effectiveTokensUsed = activeRoom.activeChainTokensUsed ?? 0;
          const optimisticCardMap = optimisticCardsByRoomId[activeRoom.roomId] ?? {};
          const roomOwnerCards = (activeRoom.ownerCards ?? []).map((card) => {
            const statusMeta = formatOwnerCardStatusKo(card);
            if (statusMeta.settled) return card;
            return optimisticCardMap[card.cardId] ?? card;
          });
          const baseRoomMessages = activeRoom.messages ?? [];
          const draftKey = activeRoomDraftKey;
          const roomMessages = activeRoomMessages;
          const activeRoomPrompt = promptLocked ? "" : (roomPromptByRoomId[draftKey] ?? "");
          const activeRoomAttachments = promptLocked
            ? []
            : (roomAttachmentsByRoomId[draftKey] ?? []);
          const selectedTarget = promptLocked ? null : (roomReplyTargetByRoomId[draftKey] ?? null);
          const activeRoomReplyTarget =
            selectedTarget === "reselect"
              ? null
              : reconcileRoomReplyTarget(selectedTarget, activeRoomMembers);
          const staleTarget = Boolean(selectedTarget && !activeRoomReplyTarget);
          const activeRoomMemberIds = new Set(activeRoomMembers.map((m) => m.botId));
          const activeRoomSendBusy = Boolean(roomSendBusyByRoomId[draftKey]);
          const activeRoomMaterialBlocked = roomMaterialBlockedByScope[draftKey] ?? null;
          const pendingRetry = promptLocked ? null : roomOutbox.getPending(draftKey);
          const retry = pendingRetry?.payload;
          const heldRetry = roomHasExecutionHold(activeRoom, retry?.clientMessageId);
          const retryBlockedByLaunchState =
            pendingRetry !== null && pendingRetry.deliveryState !== "retryable";
          const canResumeDelivery =
            retryBlockedByLaunchState &&
            resumeOffer?.payload === retry &&
            composerMode !== "blocked";
          const draftLocked =
            promptLocked ||
            roomOutbox.restoring ||
            changesLocked ||
            activeRoomSendBusy ||
            Boolean(pendingRetry);
          liveRoomVoiceGuardRef.current = { draftKey, draftLocked };
          const sendDisabled =
            disconnected ||
            staleTarget ||
            botSendLocked ||
            roomOutbox.restoring ||
            (!scope && !onSendRoomMessage) ||
            changesLocked ||
            activeRoomSendBusy ||
            heldRetry ||
            retryBlockedByLaunchState ||
            (!retry && !activeRoomPrompt.trim() && activeRoomAttachments.length === 0);
          const activeRoomSendError = promptLocked
            ? null
            : (roomSendErrorByRoomId[draftKey] ?? null);
          const resolvedWorkspaceLabel = resolveRoomWorkspaceLabel(activeRoom);
          const replyTargetLabel = staleTarget
            ? t("bots.workspace.reselectReply")
            : formatRoomReplyTargetLabel(activeRoomReplyTarget, activeRoomMembers, orderedBots);
          const roomWorkingItemsResolved: readonly WorkingRoomItem[] =
            roomWorkingItems && roomWorkingItems.length > 0
              ? roomWorkingItems.map(({ onStop: _onStop, ...item }) => {
                  const isActiveItem = item.status === "running" || item.status === "late";
                  const liveProgress = isActiveItem ? roomProgressByBotId[item.id] : undefined;
                  return {
                    ...item,
                    progressLabel: item.progressLabel ?? liveProgress?.label ?? null,
                    lastActivityAt: liveProgress?.heardAt ?? item.lastActivityAt,
                  };
                })
              : activeRoom.activeChainStatus === "running" && activeRoom.turnOwner
                ? activeRoomMembers
                    .map((member) => botsById.get(member.botId))
                    .filter((bot): bot is BotRosterItem => bot !== undefined)
                    .map((participant) => {
                      const isActiveOwner =
                        participant.status !== "paused" &&
                        participant.botId === activeRoom.turnOwner;
                      const liveProgress = isActiveOwner
                        ? roomProgressByBotId[participant.botId]
                        : undefined;
                      return {
                        id: participant.botId,
                        bot: {
                          id: participant.botId,
                          name: participant.name,
                          avatarSeed: participant.avatarSeed,
                        },
                        stage: liveProgress?.hasOutput ? "writing" : "thinking",
                        status:
                          participant.status === "paused"
                            ? "stopped"
                            : isActiveOwner
                              ? "running"
                              : "waiting",
                        startedAt: roomStartedAt,
                        lastActivityAt: liveProgress?.heardAt,
                        progressLabel: liveProgress?.label ?? null,
                      };
                    })
                : [];
          const hasActiveRoomWorkingItem = roomWorkingItemsResolved.some(
            (item) => item.status === "running" || item.status === "late",
          );
          const phase = mapRoomStatusToFsm(activeRoom.activeChainStatus, activeRoom.state);
          const responding =
            composerMode === "send" &&
            (phase === "TURN_ACTIVE" || phase === "ROUTING" || hasActiveRoomWorkingItem);
          const disableSendIntervention = sendDisabled || activeRoom.turnSeq === undefined;
          const activeRoomStopHandler = onStopRoom
            ? () => onStopRoom(activeRoom.roomId, activeRoom.turnSeq)
            : onToggleBotState && hasActiveRoomWorkingItem
              ? () => {
                  for (const item of roomWorkingItemsResolved) {
                    if (item.status === "running" || item.status === "late") {
                      onToggleBotState(item.id, "paused");
                    }
                  }
                }
              : undefined;
          return (
            <section
              ref={roomSectionRef}
              data-testid="room-thread-view"
              className="mx-auto flex w-full min-w-0 max-w-[47.5rem] flex-1 flex-col gap-3"
            >
              <header className="flex flex-wrap items-center justify-between gap-2">
                <div className="min-w-0 wrap-anywhere">
                  <h2 className="text-[length:var(--t-title)] font-semibold text-foreground">
                    {activeRoom.name}
                  </h2>
                  <p className="mt-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                    참여 봇 {activeRoom.memberCount}명 · {activeRoomMeta.label}
                  </p>
                  {roomAudience ? (
                    <p
                      data-testid="room-audience"
                      className="mt-0.5 text-[length:var(--t-2xs)] text-muted-foreground wrap-anywhere"
                    >
                      {t("bots.roomAudienceLabel", { members: roomAudience })}
                    </p>
                  ) : null}
                  {activeRoom.replyProgress && (
                    <RoomReplySummary progress={activeRoom.replyProgress} />
                  )}
                </div>
                <div className="flex flex-wrap items-center gap-1.5">
                  <ToneBadge tone={activeRoomMeta.tone} glyph={activeRoomMeta.glyph}>
                    {activeRoomMeta.label}
                  </ToneBadge>
                  {effectiveTokenBudget > 0 ? (
                    <ToneBadge
                      tone={activeRoomBudgetHalted ? "taint" : "idle"}
                      glyph={activeRoomBudgetHalted ? "blocked" : "idle"}
                      testId="room-token-budget-badge"
                    >
                      토큰 {effectiveTokensUsed.toLocaleString()} /{" "}
                      {effectiveTokenBudget.toLocaleString()}
                    </ToneBadge>
                  ) : null}
                  {activeRoom.taint !== undefined && (
                    <ToneBadge
                      tone={activeRoom.taint ? "taint" : "idle"}
                      testId="room-taint-indicator"
                      glyph={activeRoom.taint ? "alert" : "idle"}
                    >
                      {activeRoom.taint ? "외부 입력 감지" : "외부 입력 감지 기록 없음"}
                    </ToneBadge>
                  )}
                  {!viewOnly && activeRoom.memberCount > 0 && (
                    <RoomDelegateAf
                      key={`room-delegate-af-${activeRoom.roomId}`}
                      roomId={activeRoom.roomId}
                      members={roomDelegateMembers}
                      tainted={Boolean(activeRoom.taint)}
                      disabled={
                        changesLocked ||
                        bootHold ||
                        roomDelegateMembers.length === 0 ||
                        activeRoom.activeChainStatus === "archived" ||
                        activeRoom.state?.trim().toUpperCase() === "ARCHIVED"
                      }
                    />
                  )}
                  {onChangeRoom && !viewOnly && (
                    <RoomSettings
                      key={activeRoom.roomId}
                      room={activeRoom}
                      bots={orderedBots}
                      onChange={onChangeRoom}
                    />
                  )}
                  {activeBot ? (
                    <button
                      type="button"
                      onClick={() => selectBot(activeBot.botId)}
                      className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[length:var(--t-2xs)]`}
                    >
                      봇 대화로 돌아가기
                    </button>
                  ) : null}
                </div>
              </header>

              <details
                key={`room-status-guide:${activeRoom.roomId}`}
                className="group min-w-0 space-y-2"
              >
                <Button
                  asChild
                  variant="ghost"
                  size="sm"
                  className="max-md:h-[var(--sz-control-lg)]"
                >
                  <summary className="cursor-pointer list-none [&::-webkit-details-marker]:hidden">
                    상태 안내
                    <ChevronDown aria-hidden="true" className="group-open:rotate-180" />
                  </summary>
                </Button>
                <div
                  data-testid="room-fsm-states"
                  className="flex flex-wrap items-center gap-1.5 rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2"
                >
                  {ROOM_STATE_ORDER.map((roomState) => {
                    const meta = ROOM_STATES[roomState];
                    const isCurrent = phase === roomState;
                    return (
                      <span
                        key={roomState}
                        data-active={isCurrent ? "true" : "false"}
                        aria-current={isCurrent ? "step" : undefined}
                        style={isCurrent ? tonePillStyle(meta.tone) : undefined}
                        className={`inline-flex items-center gap-1.5 rounded-full border px-2 py-0.5 text-[length:var(--t-2xs)] ${
                          isCurrent
                            ? "border-transparent font-bold"
                            : "border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] text-muted-foreground"
                        }`}
                      >
                        <span
                          className="size-1.5 rounded-full"
                          style={{ background: TONE_VARS[meta.tone] }}
                        />
                        <span>
                          {isCurrent &&
                          roomState === "HALTED_LOOP" &&
                          activeRoom.haltReason === "manual_halt"
                            ? activeRoomMeta.label
                            : meta.labelKo}
                        </span>
                      </span>
                    );
                  })}
                </div>
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                  <div
                    data-testid="room-anti-loop-banner"
                    className="rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3"
                  >
                    <p className="mb-2 text-[length:var(--t-3xs)] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                      파이프라인 턴 전달 중단 조건
                    </p>
                    <dl className="kv text-[length:var(--t-2xs)]">
                      {ANTI_LOOP_CONDITIONS.map((cond) => (
                        <div key={cond.id} className="contents">
                          <dt className="text-muted-foreground">{cond.label}</dt>
                          <dd className="font-mono text-foreground">
                            {cond.id === "max_hops" && activeRoom.pipelineMaxHops !== undefined
                              ? `${activeRoom.pipelineMaxHops}회 초과`
                              : cond.limit}
                          </dd>
                        </div>
                      ))}
                    </dl>
                  </div>

                  <details
                    data-diagnostics-drawer="true"
                    className="rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3"
                  >
                    <summary className="cursor-pointer select-none text-[length:var(--t-2xs)] font-semibold text-muted-foreground hover:text-foreground">
                      체인 보안 원장 · 보안 실행 기록
                    </summary>
                    <dl className="kv mt-2 text-[length:var(--t-2xs)]">
                      <dt className="text-muted-foreground">그룹 ID</dt>
                      <dd className="truncate font-mono text-foreground">{activeRoom.roomId}</dd>
                      <dt className="text-muted-foreground">권한 기준</dt>
                      <dd className="text-foreground">사용자 승인 우선</dd>
                      <dt className="text-muted-foreground">상태</dt>
                      <dd className="text-foreground">{activeRoomMeta.label}</dd>
                    </dl>
                  </details>
                </div>

                <div
                  className={`${AF_SURFACE_WELL} px-3 py-2 text-[length:var(--t-2xs)] text-muted-foreground`}
                >
                  수신 봇은 송신 봇의 권한을 상속하지 않습니다 · 순차 전달 전용 · 사용자 메시지 도착
                  시 현재 작업을 안전하게 넘깁니다
                </div>
              </details>

              {roomWorkingItemsResolved.length > 0 ? (
                <WorkingRoom
                  key={`working:${activeRoom.roomId}`}
                  roomName={activeRoom.name}
                  items={roomWorkingItemsResolved}
                  testId="room-working-panel"
                />
              ) : null}

              {activeRoomHalted ? (
                <div style={toneSurfaceStyle()} className="rounded-[var(--r-md)] p-3.5 text-xs">
                  <p
                    className="flex items-center gap-1.5 font-semibold"
                    style={{ color: TONE_VARS.taint }}
                  >
                    <StatusGlyph kind="alert" className="size-4" />
                    <span>
                      {activeRoomBudgetHalted
                        ? "토큰 예산 한도 도달 · 대화 일시 중단됨"
                        : activeRoomMeta.label}
                    </span>
                  </p>
                  <p className="mt-1 text-foreground/80">
                    {composerMode === "resume"
                      ? "내용을 확인하고 ‘재개하고 보내기’를 눌러 대화를 이어가세요."
                      : "그룹 대화가 멈췄습니다."}
                  </p>
                  {onEndRoom && !viewOnly && (
                    <div className="mt-3">
                      <EndRoomButton key={activeRoom.roomId} room={activeRoom} onEnd={onEndRoom} />
                    </div>
                  )}
                </div>
              ) : null}

              {activeRoom.ownerCardsParseError ? (
                <div
                  role="alert"
                  data-testid="room-owner-cards-parse-error"
                  className="rounded-[var(--r-md)] border border-line bg-s1 p-2.5 t-2xs text-fg2"
                >
                  {activeRoom.ownerCardsParseError}
                </div>
              ) : null}

              {roomOwnerCards.length > 0 ? (
                <div
                  data-testid="room-owner-cards"
                  className="flex flex-col gap-2 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3"
                >
                  <p className="text-[length:var(--t-2xs)] font-bold tracking-[0.06em] text-muted-foreground">
                    확인 및 제안 카드 ({roomOwnerCards.length})
                  </p>
                  <ul className="flex flex-col gap-2">
                    {roomOwnerCards.map((card) => {
                      const manualHalt =
                        card.kind === "halted_loop" && card.reason === "manual_halt";
                      const statusMeta = formatOwnerCardStatusKo(card);
                      const settledSummary = formatOwnerCardSettledSummaryKo(card);
                      const isActionProposalPending =
                        card.kind === "action_proposal" && !statusMeta.settled;
                      const allCardOptions =
                        card.kind === "action_proposal" ? parseRoomOwnerCardOptions(card) : [];
                      const roomDecision =
                        card.kind === "action_proposal"
                          ? parseRoomOwnerCardDecision(card, allCardOptions)
                          : null;
                      const parsedOptions = isActionProposalPending ? allCardOptions : [];
                      const actionOptions = parsedOptions.filter(
                        (opt) => opt.actionKind !== "dismiss",
                      );
                      const dismissOption =
                        parsedOptions.find((opt) => opt.actionKind === "dismiss") ?? null;
                      const activeCommitKey = committingCardById[card.cardId] ?? null;
                      const cardFeedback = cardFeedbackById[card.cardId] ?? null;
                      return (
                        <li
                          key={card.cardId}
                          data-testid={`room-owner-card-${card.cardId}`}
                          data-card-kind={card.kind}
                          data-card-settled={statusMeta.settled ? "true" : "false"}
                          className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-2.5 text-xs"
                        >
                          <div className="flex flex-wrap items-center justify-between gap-1.5">
                            <span className="font-semibold text-foreground">
                              {manualHalt ? "직접 멈춤" : formatOwnerCardKindKo(card.kind)}
                            </span>
                            <ToneBadge
                              tone={statusMeta.tone}
                              glyph={statusMeta.settled ? "done" : "needs"}
                            >
                              {statusMeta.label}
                            </ToneBadge>
                          </div>
                          {card.prompt ? (
                            <p className="mt-1 text-foreground/90">{card.prompt}</p>
                          ) : null}
                          {card.reason ? (
                            <p className="mt-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                              {manualHalt
                                ? "새 메시지를 보내면 대화를 이어갈 수 있어요."
                                : card.reason}
                            </p>
                          ) : null}
                          {settledSummary && settledSummary !== statusMeta.label ? (
                            <p className="mt-1 text-[length:var(--t-2xs)] font-medium text-muted-foreground">
                              {settledSummary}
                            </p>
                          ) : null}
                          {roomDecision ? (
                            <DecisionRoomCardEvidence
                              cardId={card.cardId}
                              decision={roomDecision}
                            />
                          ) : null}
                          {isActionProposalPending ? (
                            <div
                              data-testid={`room-owner-card-actions-${card.cardId}`}
                              className="mt-2 flex flex-wrap items-center gap-1.5"
                            >
                              {actionOptions.map((option) => {
                                const isOptionBusy = activeCommitKey === option.optionId;
                                const isRecommendedOption =
                                  roomDecision?.evidence.recommendation?.optionId ===
                                  option.optionId;
                                return (
                                  <button
                                    key={option.optionId}
                                    type="button"
                                    data-testid={`room-owner-card-commit-${card.cardId}-${option.optionId}`}
                                    data-action-kind={option.actionKind}
                                    disabled={Boolean(activeCommitKey) || changesLocked}
                                    onClick={() => {
                                      void handleCommitRoomCard(activeRoom, card, {
                                        actionKind: option.actionKind,
                                        optionId: option.optionId,
                                        ...(option.params ? { params: option.params } : {}),
                                      });
                                    }}
                                    className={`${AF_BTN_ACTION} inline-flex items-center gap-1.5 px-2.5 py-1 text-[length:var(--t-2xs)]`}
                                  >
                                    <span>{isOptionBusy ? "처리 중..." : option.label}</span>
                                    {isRecommendedOption ? <DecisionRecommendationBadge /> : null}
                                  </button>
                                );
                              })}
                              <button
                                type="button"
                                data-testid={`room-owner-card-dismiss-${card.cardId}`}
                                data-action-kind="dismiss"
                                disabled={Boolean(activeCommitKey) || viewOnly}
                                onClick={() => {
                                  void handleCommitRoomCard(activeRoom, card, {
                                    actionKind: "dismiss",
                                    ...(dismissOption ? { optionId: dismissOption.optionId } : {}),
                                  });
                                }}
                                className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[length:var(--t-2xs)]`}
                              >
                                {activeCommitKey === (dismissOption?.optionId ?? "dismiss")
                                  ? "처리 중..."
                                  : (dismissOption?.label ?? "닫기")}
                              </button>
                            </div>
                          ) : null}
                          {cardFeedback ? (
                            <p
                              data-testid={`room-owner-card-feedback-${card.cardId}`}
                              className="mt-1.5 text-[length:var(--t-2xs)] font-medium"
                              style={{
                                color:
                                  cardFeedback.tone === "failed"
                                    ? TONE_VARS.failed
                                    : cardFeedback.tone === "done"
                                      ? TONE_VARS.done
                                      : TONE_VARS.idle,
                              }}
                            >
                              {cardFeedback.text}
                            </p>
                          ) : null}
                        </li>
                      );
                    })}
                  </ul>
                </div>
              ) : null}

              <div
                ref={roomMessagesListRef}
                data-testid="room-messages-list"
                className="flex flex-col gap-2 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3"
              >
                {roomMessages.length === 0 ? (
                  <p className="text-xs text-muted-foreground">
                    아직 그룹 대화가 없습니다. 아래 입력창에서 메시지를 보내 대화를 시작하세요.
                  </p>
                ) : (
                  roomMessages.map((msg, idx) => {
                    const fromUser = isUserRoomMessage(msg);
                    const isAssistantMessage = msg.senderRole.trim().toLowerCase() === "assistant";
                    const replyableBotId =
                      isAssistantMessage &&
                      msg.senderBotId &&
                      activeRoomMemberIds.has(msg.senderBotId)
                        ? msg.senderBotId
                        : null;
                    const senderLabel = fromUser
                      ? "나"
                      : ((msg.senderBotId ? botsById.get(msg.senderBotId)?.name : null) ??
                        msg.senderBotId ??
                        msg.authorRef ??
                        "시스템");
                    const durationBadge = fromUser ? null : formatRoomDurationKo(msg.durationMs);
                    const msgKey = msg.messageId || `room-msg-${idx}`;
                    return (
                      <article
                        key={msgKey}
                        data-testid={`room-message-${msgKey}`}
                        className={`rounded-[var(--r-md)] border px-3 py-2 text-xs ${
                          fromUser
                            ? "border-[var(--line-2,var(--border))] bg-[var(--s2,var(--secondary))]"
                            : "border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))]"
                        }`}
                      >
                        <div className="mb-1 flex min-w-0 items-center justify-between gap-1.5">
                          <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5">
                            {!fromUser ? (
                              <span
                                aria-hidden="true"
                                className="inline-flex size-5 shrink-0 items-center justify-center rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] text-[length:var(--t-2xs)] font-bold text-foreground"
                              >
                                {senderLabel.slice(0, 1)}
                              </span>
                            ) : null}
                            <span className="min-w-0 truncate font-semibold text-foreground">
                              {senderLabel}
                            </span>
                            {durationBadge ? (
                              <span
                                data-testid={`room-msg-duration-${msgKey}`}
                                className="shrink-0 whitespace-nowrap rounded-full border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-2 py-0.5 font-mono text-[length:var(--t-2xs)] text-muted-foreground"
                              >
                                {durationBadge}
                              </span>
                            ) : null}
                          </div>
                          {replyableBotId ? (
                            <button
                              type="button"
                              data-testid={`room-msg-reply-btn-${msgKey}`}
                              aria-label={`${senderLabel}에게 답장`}
                              title="이 봇에게 답장"
                              onClick={() =>
                                !draftLocked && handleRoomReplyToBot(draftKey, replyableBotId)
                              }
                              className="inline-flex shrink-0 items-center gap-1 rounded-[var(--r-sm)] border border-transparent px-1.5 py-0.5 text-[length:var(--t-2xs)] text-muted-foreground transition-colors hover:border-[var(--line,var(--border))] hover:bg-[var(--s2,var(--secondary))] hover:text-foreground"
                            >
                              <span aria-hidden="true">↩</span>
                            </button>
                          ) : null}
                        </div>
                        <div className="text-foreground/95">
                          <Markdown>{msg.content}</Markdown>
                        </div>
                        {activeRoom.replyProgress && msg.roomId === activeRoom.roomId && (
                          <RoomReplyEvidence
                            progress={activeRoom.replyProgress}
                            origin={msg.messageId}
                            recipientName={(id) => botsById.get(id)?.name ?? id}
                          />
                        )}
                        {msg.executionHold &&
                          msg.roomId === activeRoom.roomId &&
                          scope &&
                          !promptLocked && (
                            <RoomExecutionHoldNotice
                              key={JSON.stringify([
                                draftEpoch,
                                activeRoom.roomId,
                                scope,
                                msg.executionHold.clientMessageId,
                              ])}
                              hold={msg.executionHold}
                              roomId={activeRoom.roomId}
                              scope={scope}
                              locked={deliveryLocked || composerMode === "blocked"}
                              busy={activeRoomSendBusy || roomOutbox.restoring || checkingDelivery}
                              promptRevision={roomPromptRevision}
                              outbox={roomOutbox}
                              onAccepted={(payload) => {
                                if (payload) clearDeliveredDraft(scope, payload);
                                onRefreshRoom?.(activeRoom.roomId);
                                onRefreshWorkspace?.();
                              }}
                            />
                          )}
                      </article>
                    );
                  })
                )}
              </div>

              {afProjects.length > 0 ? (
                <div
                  data-testid="room-af-delegation-link"
                  className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--r-lg)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3.5 py-2.5 text-xs"
                >
                  <div className="min-w-0 flex-1">
                    <div className="font-semibold text-foreground">
                      연결된 프로젝트 · {afProjects[0]?.name}
                    </div>
                    <p className="mt-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                      승인과 병합은 해당 프로젝트 화면에서 진행합니다.
                    </p>
                  </div>
                  <a
                    href={`/projects/${encodeURIComponent(afProjects[0]?.id ?? "")}`}
                    className="inline-flex shrink-0 items-center gap-1 text-xs font-semibold underline underline-offset-2"
                    style={{ color: TONE_VARS.human }}
                  >
                    프로젝트 열기
                  </a>
                </div>
              ) : null}

              <div className="mt-auto flex min-w-0 flex-col gap-1.5 md:gap-1">
                <form
                  ref={attachRoomComposerForm}
                  data-testid="room-composer-form"
                  onSubmit={handleRoomComposerSubmit}
                  onDragOver={(event) => {
                    event.preventDefault();
                    if (draftLocked) {
                      if (event.dataTransfer) {
                        event.dataTransfer.dropEffect = "none";
                      }
                      setRoomDragging(false);
                      return;
                    }
                    setRoomDragging(true);
                  }}
                  onDragLeave={() => setRoomDragging(false)}
                  onDrop={(event) =>
                    draftLocked ? event.preventDefault() : handleRoomDrop(draftKey, event)
                  }
                  className="message-dock"
                  aria-label="그룹 대화 메시지 입력"
                >
                  <ComposerVoiceSlot
                    enabled={!draftLocked && canEditBotPrompt(draftEpoch)}
                    baseText={activeRoomPrompt}
                    draftKey={`room:${draftKey}:${draftEpoch}`}
                    epoch={draftEpoch}
                    onText={(text, previous) => {
                      const live = liveRoomVoiceGuardRef.current;
                      if (
                        !live ||
                        live.draftKey !== draftKey ||
                        live.draftLocked ||
                        useConnectionStore.getState().viewOnly ||
                        !canEditBotPrompt(draftEpoch)
                      )
                        return false;
                      if ((roomPromptRefMap.current[draftKey] ?? "") !== previous) return false;
                      roomPromptRevision.current += 1;
                      roomOutbox.dismissRecoveryNotice(draftKey);
                      const liveSegments = roomSegmentsRef.current[draftKey];
                      if (liveSegments !== undefined) {
                        const doc = resolveDocument(
                          previous,
                          roomAttachmentsRef.current[draftKey] ?? [],
                          liveSegments,
                        );
                        const nextDoc = applyDictationToDoc(doc, text, previous);
                        if (!nextDoc) return false;
                        commitRoomDoc(draftKey, nextDoc);
                        return true;
                      }
                      roomPromptRefMap.current = {
                        ...roomPromptRefMap.current,
                        [draftKey]: text,
                      };
                      setRoomPromptByRoomId((prev) => {
                        if ((prev[draftKey] ?? "") !== previous) return prev;
                        const next = { ...prev, [draftKey]: text };
                        roomPromptRefMap.current = next;
                        return next;
                      });
                      return true;
                    }}
                    busy={Boolean(
                      !pendingRetry && responding && !estopActive && !activeRoomSendBusy,
                    )}
                    stopWork={
                      !viewOnly && activeRoomStopHandler ? activeRoomStopHandler : undefined
                    }
                    onVoiceSend={
                      composerMode === "send" &&
                      !pendingRetry &&
                      !disconnected &&
                      !staleTarget &&
                      !botSendLocked &&
                      !roomOutbox.restoring &&
                      (scope || onSendRoomMessage) &&
                      !changesLocked &&
                      !activeRoomSendBusy &&
                      !heldRetry &&
                      !retryBlockedByLaunchState
                        ? () => {
                            if (activeRoomPrompt.trim() || activeRoomAttachments.length > 0) {
                              void handleSendRoomMessage(activeRoom);
                            }
                          }
                        : undefined
                    }
                  >
                    {(voice) => (
                      <ComposerBox
                        label="그룹 대화 메시지"
                        dragging={roomDragging}
                        attachments={activeRoomAttachments}
                        onRemoveAttachment={(id) => {
                          if (!draftLocked) handleRemoveRoomAttachment(draftKey, id);
                        }}
                        pinnedBanner={
                          roomMaterialRef || activeRoomMaterialBlocked ? (
                            <MaterialDraftBanner
                              lang={lang}
                              material={roomMaterialRef}
                              blocked={activeRoomMaterialBlocked}
                              busy={activeRoomSendBusy}
                              onUnlink={() => {
                                setRoomMaterialBlockedByScope((prev) => {
                                  if (!(draftKey in prev)) return prev;
                                  const next = { ...prev };
                                  delete next[draftKey];
                                  return next;
                                });
                                const retryablePending = roomOutbox.getPending(draftKey);
                                if (
                                  retryablePending &&
                                  retryablePending.deliveryState === "retryable" &&
                                  retryablePending.payload.materialRef &&
                                  !roomOutbox.isSendingSync(draftKey)
                                ) {
                                  roomOutbox.cancelPending(
                                    draftKey,
                                    retryablePending.payload.clientMessageId,
                                  );
                                }
                                onChangeRoomMaterialRef?.(null);
                              }}
                              testIdPrefix="room-material"
                            />
                          ) : undefined
                        }
                        notice={
                          viewOnly || voice.notice ? (
                            <>
                              {viewOnly ? (
                                <p
                                  role="status"
                                  data-testid="room-view-only-notice"
                                  style={toneSurfaceStyle()}
                                  className="mx-3.5 mt-3 mb-2 rounded-[var(--r-md)] px-3 py-2 text-xs text-foreground"
                                >
                                  {VIEW_ONLY_SEND_REASON}
                                </p>
                              ) : null}
                              {voice.notice}
                            </>
                          ) : null
                        }
                        recording={voice.active}
                        voiceToolbar={voice.toolbar}
                        voiceButton={voice.button}
                        field={
                          <>
                            <div className="min-w-0">
                              {(() => {
                                const roomDoc = resolveDocument(
                                  activeRoomPrompt,
                                  activeRoomAttachments,
                                  promptLocked ? undefined : roomSegmentsByRoomId[draftKey],
                                  roomSelectionRef.current,
                                );
                                const applyRoomDoc = (
                                  nextDoc: ComposerDocument,
                                  recordHistory: boolean,
                                ) => {
                                  if (
                                    voice.active ||
                                    draftLocked ||
                                    useConnectionStore.getState().viewOnly ||
                                    !canEditBotPrompt(draftEpoch)
                                  )
                                    return;
                                  if (recordHistory) {
                                    const prevHist =
                                      roomHistoryByKeyRef.current[draftKey] ?? createDocHistory();
                                    roomHistoryByKeyRef.current[draftKey] = pushDocHistory(
                                      prevHist,
                                      roomDoc,
                                    );
                                  }
                                  roomPromptRevision.current += 1;
                                  roomOutbox.dismissRecoveryNotice(draftKey);
                                  commitRoomDoc(draftKey, nextDoc);
                                };
                                return (
                                  <ComposerInlineEditor
                                    editorRef={roomPromptRef}
                                    doc={roomDoc}
                                    onDocChange={applyRoomDoc}
                                    onDropFiles={(files, boundary) => {
                                      setRoomDragging(false);
                                      if (
                                        estopActive ||
                                        roomOutbox.isSendingSync(draftKey) ||
                                        roomOutbox.hasPending(draftKey)
                                      )
                                        return;
                                      void handleAttachRoomFiles(draftKey, files, boundary);
                                    }}
                                    onPasteFiles={(files, boundary) => {
                                      if (
                                        estopActive ||
                                        roomOutbox.isSendingSync(draftKey) ||
                                        roomOutbox.hasPending(draftKey)
                                      )
                                        return;
                                      void handleAttachRoomFiles(draftKey, files, boundary);
                                    }}
                                    onUndo={() => {
                                      const hist = roomHistoryByKeyRef.current[draftKey];
                                      if (!hist) return false;
                                      const undone = undoDocHistory(hist, roomDoc);
                                      if (!undone) return false;
                                      roomHistoryByKeyRef.current[draftKey] = undone.history;
                                      applyRoomDoc(undone.doc, false);
                                      return true;
                                    }}
                                    onRedo={() => {
                                      const hist = roomHistoryByKeyRef.current[draftKey];
                                      if (!hist) return false;
                                      const redone = redoDocHistory(hist, roomDoc);
                                      if (!redone) return false;
                                      roomHistoryByKeyRef.current[draftKey] = redone.history;
                                      applyRoomDoc(redone.doc, false);
                                      return true;
                                    }}
                                    onImeDropBlocked={() =>
                                      toast.error(
                                        lang === "ko"
                                          ? "글자 입력을 마친 뒤 다시 붙여 주세요"
                                          : "Finish composing text before pasting files",
                                      )
                                    }
                                    onSelectionChange={(sel) => {
                                      roomSelectionRef.current = sel;
                                    }}
                                    onKeyDown={
                                      voice.active
                                        ? (event) => {
                                            if (event.key === "Enter") event.preventDefault();
                                          }
                                        : handleRoomPromptKeyDown
                                    }
                                    disabled={draftLocked}
                                    readOnly={voice.active}
                                    ariaLabel="그룹 대화 메시지"
                                    testId="room-composer-input"
                                    placeholder="그룹에 메시지 보내기, @로 봇 멘션"
                                    className="message-body keep disabled:opacity-45"
                                  />
                                );
                              })()}
                              {!promptLocked && roomOutbox.restoring && !scope ? (
                                <button
                                  type="button"
                                  className="text-xs text-muted-foreground"
                                  onClick={() => onRefreshRoom?.(activeRoom.roomId)}
                                >
                                  전송 정보 다시 불러오기
                                </button>
                              ) : null}
                              {roomOutbox.outboxUnavailable ? (
                                <p
                                  data-testid="room-outbox-unavailable-notice"
                                  className="text-xs text-muted-foreground"
                                >
                                  {roomOutbox.unavailableReason === "ownership_conflict"
                                    ? "다른 탭이 이 세션의 전송 기록을 소유하고 있어요. 이 탭의 전송은 현재 화면에서만 유지되며 결과를 확인할 때까지 화면을 유지하세요."
                                    : "이 환경에서는 새로고침하면 재전송 정보가 사라져요. 결과를 확인할 때까지 화면을 유지하세요."}
                                </p>
                              ) : null}
                              {roomOutbox.recoveryNotice ? (
                                <p
                                  data-testid="room-outbox-recovery-lost-notice"
                                  className="text-xs text-muted-foreground"
                                >
                                  {roomOutbox.recoveryNotice}
                                </p>
                              ) : null}
                              {activeRoomSendError && !isViewOnlyReason(activeRoomSendError) ? (
                                <p
                                  data-testid="room-composer-error"
                                  className="mt-1.5 text-[length:var(--t-2xs)] font-medium"
                                  style={{ color: TONE_VARS.failed }}
                                >
                                  {activeRoomSendError}
                                </p>
                              ) : null}
                            </div>
                            {pendingRetry && !heldRetry ? (
                              <div className="flex flex-wrap items-center gap-2 px-3.5 pt-2 text-xs">
                                <span role="status">
                                  {checkingDelivery
                                    ? "서버 응답을 기다리고 있어요."
                                    : canResumeDelivery
                                      ? "처음 보낸 내용과 첨부로 대기 중인 요청을 재개할까요?"
                                      : retryBlockedByLaunchState
                                        ? "기존 요청의 상태를 먼저 확인해 주세요."
                                        : "이전 요청의 결과를 확인하지 못했어요."}
                                </span>
                                {canResumeDelivery ? (
                                  <fieldset
                                    aria-label="원본 요청 재개 확인"
                                    className="flex min-w-0 flex-wrap items-center gap-2"
                                  >
                                    <button
                                      type="button"
                                      className="rounded-lg bg-[var(--s2)] px-3 py-2 hover:bg-[var(--s3)]"
                                      onClick={() => setResumeOffer(null)}
                                    >
                                      취소
                                    </button>
                                    <button
                                      type="button"
                                      data-testid="room-delivery-confirm"
                                      disabled={
                                        viewOnly ||
                                        activeRoomSendBusy ||
                                        deliveryLocked ||
                                        checkingDelivery
                                      }
                                      onClick={() =>
                                        void handleRecheckBlockedRoomDelivery(
                                          activeRoom,
                                          pendingRetry,
                                          true,
                                        )
                                      }
                                      className="ds-press rounded-lg bg-[var(--action,var(--foreground))] px-3 py-2 font-medium text-[var(--action-ink,var(--background))] disabled:opacity-40"
                                    >
                                      원본 요청 재개
                                    </button>
                                  </fieldset>
                                ) : (
                                  <button
                                    type="button"
                                    disabled={activeRoomSendBusy || checkingDelivery}
                                    className="rounded-lg bg-[var(--s2)] px-2 py-1.5 hover:bg-[var(--s3)] disabled:opacity-45"
                                    onClick={() => {
                                      if (!roomOutbox.isSendingSync(draftKey)) {
                                        roomOutbox.cancelPending(
                                          draftKey,
                                          pendingRetry.payload.clientMessageId,
                                        );
                                      }
                                    }}
                                  >
                                    새 요청으로 편집
                                  </button>
                                )}
                              </div>
                            ) : responding &&
                              (activeRoomPrompt.trim() || activeRoomAttachments.length > 0) ? (
                              <div className="flex flex-wrap items-center gap-2 px-3.5 pt-2 text-xs">
                                <span className="text-muted-foreground">
                                  보내기: 답변을 이어서 진행
                                </span>
                                <button
                                  type="button"
                                  className="rounded-lg bg-[var(--s2)] px-2 py-1.5 hover:bg-[var(--s3)] disabled:opacity-45"
                                  disabled={disableSendIntervention}
                                  onClick={() => void handleSendRoomMessage(activeRoom, "queue")}
                                >
                                  대기열에 추가
                                </button>
                                <button
                                  type="button"
                                  className="rounded-lg bg-[var(--s2)] px-2 py-1.5 hover:bg-[var(--s3)] disabled:opacity-45"
                                  disabled={disableSendIntervention}
                                  onClick={() =>
                                    void handleSendRoomMessage(activeRoom, "stop_and_send")
                                  }
                                >
                                  답변 중단 후 보내기
                                </button>
                              </div>
                            ) : null}
                          </>
                        }
                        tools={
                          <>
                            <input
                              ref={roomFileInputRef}
                              type="file"
                              multiple
                              data-testid="room-file-input"
                              className="sr-only"
                              disabled={draftLocked}
                              onChange={(event) => {
                                const picked = Array.from(event.target.files ?? []);
                                event.target.value = "";
                                void handleAttachRoomFiles(draftKey, picked);
                              }}
                            />
                            {ambientQueryClient && !promptLocked ? (
                              <ComposerContextToolsButton
                                key={`${activeRoom.roomId}:${authEpoch}`}
                                data-testid="room-attach-btn"
                                disabled={draftLocked}
                                recording={voice.active}
                                onAttach={() => roomFileInputRef.current?.click()}
                                source={{
                                  usageSessionId: `room:${activeRoom.roomId}`,
                                  refreshKey: `${activeRoom.turnSeq}:${phase}:${baseRoomMessages.at(-1)?.messageId}`,
                                }}
                              />
                            ) : (
                              <ComposerToolsMenu
                                key={`tools:${activeRoom.roomId}`}
                                data-testid="room-attach-btn"
                                alwaysMenu
                                disabled={draftLocked}
                                onAttach={() => roomFileInputRef.current?.click()}
                              />
                            )}
                          </>
                        }
                        options={
                          <div
                            data-reply-target-options="true"
                            className="relative flex min-w-0 flex-1 items-center justify-start"
                          >
                            <button
                              ref={roomReplyTriggerRef}
                              type="button"
                              data-testid="room-reply-target-pill"
                              aria-haspopup="dialog"
                              aria-expanded={roomReplyMenuOpen && !draftLocked}
                              disabled={draftLocked}
                              onClick={() => setRoomReplyMenuOpen((open) => !open)}
                              className="inline-flex min-h-8 max-w-full min-w-0 items-center gap-[var(--s1u)] rounded-[var(--r-pill)] bg-[var(--s2,var(--secondary))] px-[var(--s3u)] py-[var(--s1u)] text-[var(--t-3xs)] font-medium text-foreground transition-colors hover:bg-[var(--s3,var(--accent))] disabled:opacity-45"
                            >
                              <span className="min-w-0 truncate text-left">{replyTargetLabel}</span>
                              <ChevronDown className="size-3.5 shrink-0 text-muted-foreground" />
                            </button>
                            <ActionSheetDialog
                              open={roomReplyMenuOpen && !draftLocked}
                              onOpenChange={setRoomReplyMenuOpen}
                              returnFocusTo={roomReplyTriggerRef}
                              testId="room-reply-target-menu"
                              title="답장할 봇 선택"
                              description="그룹 멤버 모두가 대화를 봅니다. 선택한 봇에게 답장을 요청합니다."
                              footer={
                                <Button
                                  type="button"
                                  variant="secondary"
                                  size="sm"
                                  data-testid="room-reply-cancel-btn"
                                  onClick={() => setRoomReplyMenuOpen(false)}
                                >
                                  취소
                                </Button>
                              }
                            >
                              <fieldset
                                aria-label="답장할 봇 선택"
                                className="m-0 flex flex-col gap-[var(--s2u)] border-0 p-0"
                                onKeyDown={(event) => {
                                  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
                                  const buttons = Array.from(
                                    event.currentTarget.querySelectorAll<HTMLButtonElement>(
                                      'button[data-reply-option="true"]',
                                    ),
                                  );
                                  if (buttons.length === 0) return;
                                  const currentIdx = buttons.indexOf(
                                    document.activeElement as HTMLButtonElement,
                                  );
                                  event.preventDefault();
                                  const nextIdx =
                                    event.key === "ArrowDown"
                                      ? (currentIdx + 1) % buttons.length
                                      : (currentIdx - 1 + buttons.length) % buttons.length;
                                  buttons[nextIdx]?.focus();
                                }}
                              >
                                <button
                                  type="button"
                                  data-reply-option="true"
                                  aria-pressed={!staleTarget && activeRoomReplyTarget === null}
                                  data-testid="room-reply-option-auto"
                                  onClick={() => handleRoomReplyTargetChange(draftKey, null)}
                                  className={`flex min-h-11 w-full items-center justify-between rounded-[var(--r-lg)] border px-[var(--s3u)] py-[var(--s2u)] text-left text-xs transition-colors ${
                                    !staleTarget && activeRoomReplyTarget === null
                                      ? "border-[var(--line-2)] bg-[var(--s3)] font-semibold text-foreground"
                                      : "border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] text-foreground/90 hover:bg-[var(--s3,var(--accent))]"
                                  }`}
                                >
                                  <span>자동 (기본)</span>
                                  {!staleTarget && activeRoomReplyTarget === null ? (
                                    <span className="text-[var(--t-3xs)] text-muted-foreground">
                                      선택됨
                                    </span>
                                  ) : null}
                                </button>
                                <button
                                  type="button"
                                  data-reply-option="true"
                                  aria-pressed={activeRoomReplyTarget?.mode === "all"}
                                  data-testid="room-reply-option-all"
                                  onClick={() =>
                                    handleRoomReplyTargetChange(draftKey, { mode: "all" })
                                  }
                                  className={`flex min-h-11 w-full items-center justify-between rounded-[var(--r-lg)] border px-[var(--s3u)] py-[var(--s2u)] text-left text-xs transition-colors ${
                                    activeRoomReplyTarget?.mode === "all"
                                      ? "border-[var(--line-2)] bg-[var(--s3)] font-semibold text-foreground"
                                      : "border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] text-foreground/90 hover:bg-[var(--s3,var(--accent))]"
                                  }`}
                                >
                                  <span>모든 봇</span>
                                  {activeRoomReplyTarget?.mode === "all" ? (
                                    <span className="text-[var(--t-3xs)] text-muted-foreground">
                                      선택됨
                                    </span>
                                  ) : null}
                                </button>
                                {activeRoomMembers.length > 0 ? (
                                  <div
                                    data-testid="room-reply-target-members"
                                    className="mt-[var(--s1u)] flex max-h-64 flex-col gap-[var(--s2u)] overflow-y-auto border-t border-[var(--line-2,var(--border))] pt-[var(--s3u)]"
                                  >
                                    {activeRoomMembers.map((member) => {
                                      const isSelected =
                                        activeRoomReplyTarget?.mode === "bot" &&
                                        activeRoomReplyTarget.botId === member.botId;
                                      return (
                                        <button
                                          key={member.botId}
                                          type="button"
                                          data-reply-option="true"
                                          aria-pressed={isSelected}
                                          data-testid={`room-reply-option-bot-${member.botId}`}
                                          onClick={() =>
                                            handleRoomReplyTargetChange(draftKey, {
                                              mode: "bot",
                                              botId: member.botId,
                                            })
                                          }
                                          className={`flex min-h-11 w-full items-center justify-between rounded-[var(--r-lg)] border px-[var(--s3u)] py-[var(--s2u)] text-left text-xs transition-colors ${
                                            isSelected
                                              ? "border-[var(--line-2)] bg-[var(--s3)] font-semibold text-foreground"
                                              : "border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] text-foreground/90 hover:bg-[var(--s3,var(--accent))]"
                                          }`}
                                        >
                                          <span className="min-w-0 wrap-anywhere">
                                            {member.name}
                                          </span>
                                          {isSelected ? (
                                            <span className="shrink-0 text-[var(--t-3xs)] text-muted-foreground">
                                              선택됨
                                            </span>
                                          ) : null}
                                        </button>
                                      );
                                    })}
                                  </div>
                                ) : null}
                              </fieldset>
                            </ActionSheetDialog>
                          </div>
                        }
                      >
                        {!pendingRetry &&
                        responding &&
                        !estopActive &&
                        !activeRoomSendBusy &&
                        !activeRoomPrompt.trim() &&
                        activeRoomAttachments.length === 0 &&
                        activeRoomStopHandler ? (
                          <button
                            type="button"
                            data-testid="room-composer-stop-btn"
                            disabled={viewOnly}
                            aria-label="대화 멈추기"
                            onClick={activeRoomStopHandler}
                            data-composer-stop=""
                            className="ds-press"
                          >
                            <Square className="size-3 fill-current" />
                          </button>
                        ) : heldRetry ? null : pendingRetry && retryBlockedByLaunchState ? (
                          <button
                            type="button"
                            data-testid="room-composer-recheck-btn"
                            disabled={
                              activeRoomSendBusy ||
                              deliveryLocked ||
                              checkingDelivery ||
                              canResumeDelivery
                            }
                            onClick={() =>
                              void handleRecheckBlockedRoomDelivery(activeRoom, pendingRetry)
                            }
                            className="ds-press shrink-0 rounded-full bg-[var(--action,var(--foreground))] px-3 py-2 text-xs font-medium text-[var(--action-ink,var(--background))] disabled:opacity-40"
                          >
                            전송 상태 다시 확인
                          </button>
                        ) : pendingRetry ? (
                          <button
                            type="submit"
                            data-testid="room-composer-retry-btn"
                            disabled={sendDisabled || composerMode === "blocked"}
                            className="ds-press shrink-0 rounded-full bg-[var(--action,var(--foreground))] px-3 py-2 text-xs font-medium text-[var(--action-ink,var(--background))] disabled:opacity-40"
                          >
                            같은 요청 다시 보내기
                          </button>
                        ) : composerMode === "resume" ? (
                          <button
                            type="button"
                            data-testid="room-composer-resume-btn"
                            onClick={() => void handleSendRoomMessage(activeRoom, "resume")}
                            disabled={sendDisabled}
                            className="ds-press shrink-0 rounded-full bg-[var(--action,var(--foreground))] px-3 py-2 text-xs font-medium text-[var(--action-ink,var(--background))] disabled:opacity-40"
                          >
                            재개하고 보내기
                          </button>
                        ) : (
                          <ComposerSubmitButton
                            type="submit"
                            data-testid="room-composer-submit-btn"
                            aria-label={activeRoomSendBusy ? "전송 중..." : "보내기"}
                            disabled={composerMode !== "send" || sendDisabled}
                            className="ds-press shrink-0"
                          />
                        )}
                      </ComposerBox>
                    )}
                  </ComposerVoiceSlot>
                </form>
                {resolvedWorkspaceLabel ? (
                  <div
                    data-testid="room-workspace-footer"
                    title={activeRoom.workspacePath ?? resolvedWorkspaceLabel}
                    className="flex min-w-0 items-center justify-center gap-1.5 px-1.5 text-[length:var(--t-2xs)] text-muted-foreground md:leading-5"
                  >
                    <span aria-hidden="true" className="shrink-0">
                      📁
                    </span>
                    <span className="min-w-0 truncate font-mono">{resolvedWorkspaceLabel}</span>
                  </div>
                ) : null}
              </div>
            </section>
          );
        })()
      : null;

  const botInspectorNode =
    inspectorOpen && activeBot ? (
      <section
        ref={inspectorRef}
        aria-label="봇 설정"
        data-testid="bot-inspector"
        className={
          renderBotChrome
            ? "ds-drawer-enter flex min-h-0 min-w-0 flex-col gap-[var(--s3u)] overflow-y-auto overscroll-contain scroll-thin border-t border-line bg-bg px-[var(--s4u)] py-[var(--s3u)] max-lg:relative max-lg:z-10 max-lg:col-start-1 max-lg:row-start-1 lg:col-span-4 lg:col-start-9 lg:row-span-2 lg:row-start-1 lg:border-t-0 lg:border-l"
            : "ds-drawer-enter flex min-w-0 flex-col gap-[var(--s3u)] border-t border-line bg-bg py-[var(--s3u)] lg:col-span-4 lg:border-t-0 lg:border-l lg:pl-[var(--s4u)]"
        }
      >
        <div className="flex items-center gap-[var(--s2u)]">
          <div
            role="tablist"
            aria-label="봇 설정 탭"
            className="grid min-w-0 flex-1 grid-cols-3 items-center gap-1 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-1"
          >
            {INSPECTOR_TABS.map((tab) => {
              const active = inspectorTab === tab.id;
              return (
                <button
                  key={tab.id}
                  type="button"
                  role="tab"
                  aria-selected={active}
                  onClick={() => setInspectorTab(tab.id)}
                  className={`rounded-[var(--r-md)] px-2.5 py-1.5 text-[length:var(--t-2xs)] font-semibold transition-colors ${
                    active
                      ? "bg-[var(--s2,var(--secondary))] text-foreground shadow-[inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line,var(--border))]"
                      : "text-muted-foreground hover:text-foreground"
                  }`}
                >
                  {tab.label}
                </button>
              );
            })}
          </div>
          <Button
            type="button"
            variant="ghost"
            size="icon-sm"
            data-testid="inspector-close-btn"
            aria-label={t("settings.close")}
            title={t("settings.close")}
            className="shrink-0 max-md:size-[var(--sz-control-lg)]"
            onClick={() => {
              flushSync(() => setInspectorOpen(false));
              searchReturnFocusRef?.current?.focus({ preventScroll: true });
            }}
          >
            <X aria-hidden="true" />
          </Button>
        </div>

        <div
          data-testid={`inspector-panel-${inspectorTab}`}
          className="flex flex-col gap-3 text-xs text-foreground"
        >
          {viewOnly ? (
            <p
              data-testid="inspector-view-only-notice"
              style={toneSurfaceStyle()}
              className="rounded-[var(--r-md)] px-3 py-2 text-xs"
            >
              {VIEW_ONLY_CHANGE_REASON}
            </p>
          ) : null}
          {inspectorTab === "overview" ? (
            <div className="flex flex-col gap-2.5">
              <div className="flex items-center gap-3 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-3 shadow-[inset_0_1px_0_var(--hl)]">
                <BotAvatar
                  bot={activeBot}
                  state={deriveBotCharacterState(activeBot.status, activeBot.computerState)}
                  size={38}
                  ground="var(--s2, var(--secondary))"
                  testId="inspector-bot-avatar"
                />
                <div className="min-w-0 flex-1">
                  <div className="truncate text-[length:var(--t-body)] font-semibold text-foreground">
                    {activeBotDisplayName}
                  </div>
                  {activeBotPackCopy?.packId && activeBotPackCopy.title !== activeBotDisplayName ? (
                    <div
                      data-testid="inspector-bot-localized-title"
                      className="truncate text-[length:var(--t-2xs)] font-medium text-muted-foreground"
                    >
                      {activeBotPackCopy.title}
                    </div>
                  ) : null}
                  <div className="truncate text-[length:var(--t-2xs)] text-muted-foreground">
                    역할: {sanitizeBotSummaryDisplay(activeBot.role)}
                  </div>
                </div>
                <BotAvatarEditor
                  key={avatarEditorKey}
                  botId={activeBot.botId}
                  name={activeBot.name}
                  seed={resolveBotAvatarSeed(activeBot)}
                  locked={
                    changesLocked ||
                    bootHold ||
                    isUnauthorized ||
                    disconnected ||
                    Boolean(controlledBotId && controlledBotId !== activeBot.botId)
                  }
                  onSaved={onRefreshWorkspace}
                />
              </div>

              <BotC10PersonaPanel
                key={`persona:${activeBot.botId}`}
                botId={activeBot.botId}
                initialRole={activeBot.role}
                initialInstructionsMd={activeBot.instructionsMd}
                estopActive={changesLocked}
                bootHold={bootHold}
                onRefreshWorkspace={onRefreshWorkspace}
              />

              <BotDashboardPanel
                key={`dashboard:${activeBot.botId}`}
                botId={activeBot.botId}
                readOnly={viewOnly || changesLocked || bootHold}
                currentDraft={runPrompt}
                onApplyStarterDraft={(nextDraft) => {
                  useBotDraftStore.getState().writeDraft(activeHandle, nextDraft, nextDraft.length);
                }}
              />

              {activeBotPackCopy?.summary ? (
                <div
                  data-testid="inspector-bot-description"
                  className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3"
                >
                  <p className="mb-1 text-[length:var(--t-2xs)] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                    {t("bots.workspace.descriptionLabel")}
                  </p>
                  <p className="break-keep text-[length:var(--t-2xs)] leading-[1.55] text-foreground/90">
                    {sanitizeBotSummaryDisplay(activeBotPackCopy.summary)}
                  </p>
                </div>
              ) : null}

              <div className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3">
                <p className="mb-2 flex items-center gap-1.5 text-[length:var(--t-2xs)] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                  <StatusGlyph kind="shield" className="size-3.5" />
                  <span>모델 · 스킬 · 확인</span>
                </p>
                <dl className="kv text-[length:var(--t-2xs)]">
                  <dt className="font-semibold text-muted-foreground">상태</dt>
                  <dd className="text-foreground">{formatBotStatusKo(activeBot.status)}</dd>
                  <dt className="font-semibold text-muted-foreground">확인 기준</dt>
                  <dd className="text-foreground">
                    {AUTONOMY_MODE_MAP[activeBot.autonomyLevel].title}
                  </dd>
                  <dt className="font-semibold text-muted-foreground">모델</dt>
                  <dd className="font-mono break-all text-foreground">{activeBot.modelLabel}</dd>
                  <dt className="font-semibold text-muted-foreground">스킬</dt>
                  <dd className="text-foreground">{availableBotSkills.length}개 사용 가능</dd>
                </dl>
                {activeBot.subagentConfigStatus === "corrupt" ? (
                  <div
                    data-testid="bot-subagent-config-corrupt-banner"
                    role="alert"
                    style={toneSurfaceStyle()}
                    className="mt-2.5 rounded-[var(--r-md)] p-2.5 text-xs"
                  >
                    <p className="font-semibold" style={{ color: TONE_VARS.failed }}>
                      서브에이전트 설정 손상
                    </p>
                    <p className="mt-0.5 text-foreground/90">
                      저장된 서브에이전트 설정을 읽지 못해 소유자 전용 보호가 잠겨 있습니다. 설정을
                      다시 저장하거나 초기화하세요.
                    </p>
                  </div>
                ) : null}
              </div>

              <div
                data-testid="inspector-browser-settings"
                className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3"
              >
                <div className="mb-2 flex items-center justify-between gap-2">
                  <span className="text-[length:var(--t-2xs)] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                    내장 브라우저
                  </span>
                  <span className="rounded-[var(--r-pill,999px)] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2 py-0.5 text-[length:var(--t-2xs)] font-medium text-muted-foreground">
                    로컬 · 클라우드 지원
                  </span>
                </div>
                <div className="flex flex-col gap-1.5">
                  <button
                    type="button"
                    data-testid="settings-browser-read-toggle"
                    aria-pressed={activeBotBrowserReadEnabled}
                    disabled={
                      changesLocked || bootHold || Boolean(browserCapBusyByBotId[activeBot.botId])
                    }
                    onClick={() => {
                      const nextRead = !activeBotBrowserReadEnabled;
                      void handleSetBrowserCapabilities(
                        activeBot.botId,
                        nextRead,
                        nextRead ? activeBotBrowserInteractEnabled : false,
                      );
                    }}
                    className={`flex items-center justify-between gap-2 rounded-[var(--r-sm,7px)] border px-2.5 py-1.5 text-[length:var(--t-2xs)] transition-colors disabled:cursor-not-allowed disabled:opacity-45 ${
                      activeBotBrowserReadEnabled
                        ? "border-[var(--action,var(--foreground))] bg-[var(--s2,var(--secondary))] font-semibold text-foreground"
                        : "border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] text-muted-foreground hover:text-foreground"
                    }`}
                  >
                    <span>내장 브라우저</span>
                    <span>{activeBotBrowserReadEnabled ? "켜짐" : "꺼짐"}</span>
                  </button>
                  <button
                    type="button"
                    data-testid="settings-browser-interact-toggle"
                    aria-pressed={activeBotBrowserInteractEnabled}
                    disabled={
                      changesLocked ||
                      bootHold ||
                      Boolean(browserCapBusyByBotId[activeBot.botId]) ||
                      !activeBotBrowserReadEnabled
                    }
                    onClick={() => {
                      if (!activeBotBrowserReadEnabled) return;
                      void handleSetBrowserCapabilities(
                        activeBot.botId,
                        true,
                        !activeBotBrowserInteractEnabled,
                      );
                    }}
                    className={`flex items-center justify-between gap-2 rounded-[var(--r-sm,7px)] border px-2.5 py-1.5 text-[length:var(--t-2xs)] transition-colors disabled:cursor-not-allowed disabled:opacity-45 ${
                      activeBotBrowserInteractEnabled
                        ? "border-[var(--action,var(--foreground))] bg-[var(--s2,var(--secondary))] font-semibold text-foreground"
                        : "border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] text-muted-foreground hover:text-foreground"
                    }`}
                  >
                    <span>페이지 조작 (매번 확인)</span>
                    <span>{activeBotBrowserInteractEnabled ? "켜짐" : "꺼짐"}</span>
                  </button>
                </div>
                {estopActive || bootHold ? (
                  <p className="mt-1.5 text-[length:var(--t-2xs)] text-muted-foreground">
                    전체 봇 멈춤 또는 시작 확인 중에는 브라우저 권한을 변경할 수 없습니다.
                  </p>
                ) : null}
                {browserCapErrorByBotId[activeBot.botId] ? (
                  <p
                    role="alert"
                    className="mt-1.5 text-[length:var(--t-2xs)] text-[var(--failed,var(--status-failed))]"
                  >
                    {browserCapErrorByBotId[activeBot.botId]}
                  </p>
                ) : null}
              </div>

              <BotConnectorBindings
                key={`connector-bindings-${activeBot.botId}`}
                botId={activeBot.botId}
                connectors={connectorsQuery.data?.connectors ?? []}
              />

              <details
                open={routinesDisclosureOpen}
                onToggle={(event) => setRoutinesDisclosureOpen(event.currentTarget.open)}
                data-testid="inspector-disclosure-routines"
                className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2"
              >
                <summary className="flex cursor-pointer list-none items-center justify-between gap-2 text-[length:var(--t-2xs)] font-semibold text-foreground">
                  <span>예약</span>
                  <span className="font-mono text-[length:var(--t-2xs)] text-muted-foreground tabular-nums">
                    {activeBot.routines.length}
                  </span>
                </summary>
                <div data-testid="inspector-panel-routines" className="mt-2.5">
                  <RoutineEditor
                    key={`routines:${activeBot.botId}`}
                    botId={activeBot.botId}
                    routines={activeBot.routines}
                    estopActive={estopActive}
                    bootHold={bootHold}
                    workflowOptions={workflowOptions.map((w) => ({
                      workflowId: w.workflowId,
                      name: w.name,
                    }))}
                    onToggleRoutine={(routineId, paused) =>
                      onToggleRoutine?.(activeBot.botId, routineId, paused)
                    }
                    onRoutineSaved={onRefreshWorkspace}
                  />
                </div>
              </details>

              <details
                open={workflowsDisclosureOpen}
                onToggle={(event) => setWorkflowsDisclosureOpen(event.currentTarget.open)}
                data-testid="inspector-disclosure-workflows"
                className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2"
              >
                <summary className="flex cursor-pointer list-none items-center justify-between gap-2 text-[length:var(--t-2xs)] font-semibold text-foreground">
                  <span>워크플로우</span>
                  <span className="font-mono text-[length:var(--t-2xs)] text-muted-foreground tabular-nums">
                    {workflowOptions.length}
                  </span>
                </summary>
                <div data-testid="inspector-panel-workflows" className="mt-2.5">
                  <WorkflowBuilder
                    key={`workflows:${activeBot.botId}`}
                    botId={activeBot.botId}
                    estopActive={estopActive}
                    bootHold={bootHold}
                    readOnly={viewOnly}
                    availableBots={orderedBots.map((b) => ({
                      botId: b.botId,
                      name: b.name,
                    }))}
                    skillsState={botPinnedSkillsState}
                    availableSkills={availableBotSkills
                      .filter(
                        (sk): sk is BotSlashEntry & { readonly skillId: string } =>
                          sk.kind === "skill" && sk.pinned === true && Boolean(sk.skillId),
                      )
                      .map((sk) => ({
                        skillId: sk.skillId,
                        name: sk.name,
                        withdrawn: sk.withdrawn ?? null,
                      }))}
                    onDefinitionsChanged={(defs) =>
                      setWorkflowOptionsByBotId((prev) => ({
                        ...prev,
                        [activeBot.botId]: Array.isArray(defs) ? defs : [],
                      }))
                    }
                  />
                </div>
              </details>

              <details
                key={`knowledge-${activeBot.botId}`}
                open={knowledgeOpenBotId === activeBot.botId}
                onToggle={(event) =>
                  setKnowledgeOpenBotId(event.currentTarget.open ? activeBot.botId : null)
                }
                data-testid="inspector-disclosure-knowledge"
                className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2"
              >
                <summary className="cursor-pointer list-none text-[length:var(--t-2xs)] font-semibold text-foreground">
                  {t("bots.folders.title")}
                </summary>
                {knowledgeOpenBotId === activeBot.botId && (
                  <div className="mt-2.5">
                    <BotKnowledgeFolders
                      botId={activeBot.botId}
                      disabled={changesLocked || bootHold}
                    />
                  </div>
                )}
              </details>

              {activeBot.autonomyLevel === 3 && activeBot.status !== "paused" && (
                <BotDelegateAf
                  key={`delegate-af-${activeBot.botId}`}
                  botId={activeBot.botId}
                  conversationId={activeBotConversationId ?? undefined}
                  disabled={changesLocked || bootHold}
                />
              )}

              <BotPinnedSkillsSection
                key={`pinned-skills-${activeBot.botId}`}
                botId={activeBot.botId}
                skillsState={botPinnedSkillsState}
                estopActive={changesLocked}
                bootHold={bootHold}
                onRefreshSkills={refreshBotSkills}
                onMutationCompleted={() => onRefreshWorkspace?.()}
              />

              <BotRoutingPanel
                key={activeBot.botId}
                botId={activeBot.botId}
                answer={activeBot.answer}
                estopActive={changesLocked}
                onAnswerChanged={onRefreshWorkspace}
              />

              <BotHelpersPanel
                key={`helpers:${activeBot.botId}`}
                botId={activeBot.botId}
                readOnly={changesLocked || bootHold}
                onSaved={() => onRefreshWorkspace?.()}
              />

              <details
                key={`memory-disclosure:${activeBot.botId}`}
                data-testid="inspector-disclosure-memory"
                className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2"
              >
                <summary className="flex cursor-pointer list-none items-center justify-between gap-2 text-[length:var(--t-2xs)] font-semibold text-foreground">
                  <span>메모리</span>
                  <span className="font-mono text-[length:var(--t-2xs)] text-muted-foreground tabular-nums">
                    {activeBot.memoryNotes.length}
                  </span>
                </summary>
                <BotMemoryPanel
                  key={`memory:${activeBot.botId}`}
                  botId={activeBot.botId}
                  readOnly={viewOnly || changesLocked || bootHold}
                  fallbackNotes={activeBot.memoryNotes}
                  onMemoryChanged={() => onRefreshWorkspace?.()}
                />
                {viewOnly ? null : (
                  <BotForgottenMemory
                    key={`forgotten:${activeBot.botId}`}
                    botId={activeBot.botId}
                    noteCount={activeBot.memoryNotes.length}
                    locked={changesLocked || Boolean(bootHold)}
                    onRestored={() => onRefreshWorkspace?.()}
                  />
                )}
              </details>

              {projectImprovementSupported ? (
                <BotImprovementReportPanel
                  key={`improvement:${activeBot.botId}:${activeConversationId ?? ""}:${activeBotProjectId || activeBot.projectId || ""}`}
                  botId={activeBot.botId}
                  conversationId={activeConversationId ?? ""}
                  initialProjectId={activeBotProjectId || activeBot.projectId || ""}
                  locked={viewOnly || changesLocked || Boolean(bootHold)}
                  handoffSupported={projectImprovementHandoffSupported}
                />
              ) : null}

              <details
                key={`library-disclosure:${activeBot.botId}`}
                data-testid="inspector-disclosure-library"
                className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2"
              >
                <summary className="flex cursor-pointer list-none items-center justify-between gap-2 text-[length:var(--t-2xs)] font-semibold text-foreground">
                  <span>결과 · 자격 증명</span>
                  <span className="font-mono text-[length:var(--t-2xs)] text-muted-foreground tabular-nums">
                    {activeBot.deliverables.length + activeBot.vaultCredentialRefs.length}
                  </span>
                </summary>
                <div className="mt-2.5 flex flex-col gap-2.5">
                  <div className={`${AF_SURFACE_WELL} p-2.5`}>
                    <p className="mb-1.5 text-[length:var(--t-2xs)] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                      산출물
                    </p>
                    {activeBot.deliverables.length === 0 ? (
                      <p className="text-[length:var(--t-2xs)] text-muted-foreground">
                        생성된 산출물이 없습니다.
                      </p>
                    ) : (
                      <ul className="flex flex-col gap-1.5">
                        {activeBot.deliverables.map((del) => {
                          const tone: ToneKey =
                            del.receiptStatus === "sealed"
                              ? "sealed"
                              : del.receiptStatus === "failed"
                                ? "failed"
                                : "needs";
                          return (
                            <li
                              key={del.artifactId}
                              className="flex items-center justify-between gap-2"
                            >
                              <span className="truncate font-mono text-[length:var(--t-2xs)] text-foreground">
                                {del.filename}
                              </span>
                              <ToneBadge tone={tone}>{del.receiptStatus}</ToneBadge>
                            </li>
                          );
                        })}
                      </ul>
                    )}
                  </div>

                  <div className={`${AF_SURFACE_WELL} p-2.5`}>
                    <div className="mb-1.5 flex items-center justify-between gap-2">
                      <span className="text-[length:var(--t-2xs)] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                        보관함 자격 증명 참조 (평문 비노출)
                      </span>
                      <ToneBadge tone="refusal" glyph="lock">
                        참조 전용
                      </ToneBadge>
                    </div>
                    {activeBot.vaultCredentialRefs.length === 0 ? (
                      <p className="text-[length:var(--t-2xs)] text-muted-foreground">
                        연결된 자격 증명 참조가 없습니다.
                      </p>
                    ) : (
                      <ul className="flex flex-col gap-1 font-mono text-[length:var(--t-2xs)]">
                        {activeBot.vaultCredentialRefs.map((ref) => (
                          <li key={ref.refId} className="truncate text-foreground/90">
                            {ref.label} · {ref.scopeHost} ({ref.refId})
                          </li>
                        ))}
                      </ul>
                    )}
                    <div className="mt-2 flex justify-end">
                      <a
                        href="/agents?tab=mcp"
                        className="text-[length:var(--t-2xs)] font-medium text-muted-foreground underline-offset-2 hover:text-foreground hover:underline"
                      >
                        MCP 마켓플레이스에서 연결 →
                      </a>
                    </div>
                  </div>
                </div>
              </details>

              <details
                key={`usage-disclosure:${activeBot.botId}`}
                data-testid="inspector-disclosure-usage"
                className="rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2"
              >
                <summary className="flex cursor-pointer list-none items-center justify-between gap-2 text-[length:var(--t-2xs)] font-semibold text-foreground">
                  <span>사용량</span>
                  <span className="font-mono text-[length:var(--t-2xs)] text-muted-foreground tabular-nums">
                    {usageCostLabel(activeBot.usageSummary.costUsd24h)}
                  </span>
                </summary>
                <div className="mt-2.5 flex flex-col gap-2.5">
                  <div className="grid grid-cols-2 gap-2">
                    <div className={`${AF_SURFACE_WELL} p-2.5`}>
                      <div className="text-[length:var(--t-2xs)] font-semibold tracking-[0.07em] text-muted-foreground uppercase">
                        24시간 토큰
                      </div>
                      <div className="mt-1 font-mono text-[length:var(--t-h2)] font-bold tracking-tight text-foreground tabular-nums">
                        {activeBot.usageSummary.tokens24h ?? "—"}
                      </div>
                    </div>
                    <div className={`${AF_SURFACE_WELL} p-2.5`}>
                      <div className="text-[length:var(--t-2xs)] font-semibold tracking-[0.07em] text-muted-foreground uppercase">
                        24시간 추정 비용
                      </div>
                      <div className="mt-1 font-mono text-[length:var(--t-h2)] font-bold tracking-tight text-foreground tabular-nums">
                        {usageCostLabel(activeBot.usageSummary.costUsd24h)}
                      </div>
                    </div>
                  </div>
                  {activeBot.usageSummary.detectorAlert ? (
                    <div
                      style={toneSurfaceStyle()}
                      className="rounded-[var(--r-md)] p-2.5 text-xs font-medium"
                    >
                      <span style={{ color: TONE_VARS.needs }}>
                        {activeBot.usageSummary.detectorAlert}
                      </span>
                    </div>
                  ) : null}
                </div>
              </details>

              <DiagnosticsDrawer key={`diagnostics:${activeBot.botId}`} bot={activeBot} />

              {onToggleBotState || onDeleteBot ? (
                <div className="flex flex-wrap gap-2 pt-0.5">
                  {onToggleBotState ? (
                    <button
                      type="button"
                      data-testid="inspector-toggle-bot-state"
                      disabled={
                        viewOnly || disconnected || (estopActive && activeBot.status === "paused")
                      }
                      onClick={() =>
                        activeBot.status === "paused"
                          ? onToggleBotState(activeBot.botId, "active")
                          : requestPause(activeBot.botId)
                      }
                      className={AF_BTN_SECONDARY}
                    >
                      {activeBot.status === "paused" ? t("botMenu.resume") : t("botMenu.pause")}
                    </button>
                  ) : null}
                  {onDeleteBot ? (
                    <button
                      type="button"
                      data-testid="inspector-archive-bot"
                      disabled={viewOnly || disconnected}
                      onClick={() => requestArchive(activeBot.botId)}
                      className={AF_BTN_DANGER}
                    >
                      {t("botMenu.delete")}
                    </button>
                  ) : null}
                </div>
              ) : null}
            </div>
          ) : null}

          {inspectorTab === "permissions" ? (
            <div className="flex flex-col gap-3">
              <div
                data-testid="bot-write-mode-selector"
                className={`${AF_SURFACE_WELL} flex flex-col gap-2.5 p-3`}
              >
                <div>
                  <p className="text-[length:var(--t-ui)] font-semibold text-foreground">
                    파일 권한
                  </p>
                  <p className="mt-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                    이 봇이 작업 폴더의 파일을 직접 수정할 수 있는지 선택합니다.
                  </p>
                </div>
                <div className="grid grid-cols-2 gap-1 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-1">
                  {BOT_WRITE_MODES.map((option) => {
                    const active = activeBotWriteMode === option.mode;
                    return (
                      <button
                        key={option.mode}
                        type="button"
                        data-testid={`bot-write-mode-${option.mode}`}
                        disabled={changesLocked || bootHold}
                        aria-pressed={active}
                        aria-describedby="bot-write-scope-status"
                        onClick={() => handleSelectWriteMode(activeBot.botId, option.mode)}
                        className={`rounded-[var(--r-sm)] px-2 py-1.5 text-center text-[length:var(--t-2xs)] font-semibold transition-colors ${
                          active
                            ? "bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))]"
                            : "text-muted-foreground hover:text-foreground"
                        }`}
                      >
                        {option.title}
                      </button>
                    );
                  })}
                </div>
                <p className="text-[length:var(--t-2xs)] leading-[1.4] text-muted-foreground">
                  {BOT_WRITE_MODES.find((item) => item.mode === activeBotWriteMode)?.description}
                </p>
                <div
                  id="bot-write-scope-status"
                  data-testid="bot-write-scope-status"
                  role="status"
                  className="flex flex-col"
                >
                  {writeScopeLine ? (
                    <div
                      data-testid="bot-write-scope-effective"
                      className="flex items-baseline justify-between gap-2 text-[length:var(--t-2xs)]"
                    >
                      <span className="text-muted-foreground">{WRITE_SCOPE_ROW_LABEL}</span>
                      <span className="font-semibold text-foreground">{writeScopeLine.label}</span>
                    </div>
                  ) : null}
                  {writeScopeLine?.notice ? (
                    <p
                      data-testid="bot-write-scope-notice"
                      className="mt-1 text-[length:var(--t-2xs)] leading-[1.4] text-foreground"
                    >
                      {writeScopeLine.notice}
                    </p>
                  ) : null}
                </div>
              </div>

              <div className={`${AF_SURFACE_WELL} flex flex-col gap-2.5 p-3`}>
                <div>
                  <p className="text-[length:var(--t-ui)] font-semibold text-foreground">
                    {AUTONOMY_MODE_MAP[activeBot.autonomyLevel].title}
                  </p>
                  <p className="mt-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                    {AUTONOMY_MODE_MAP[activeBot.autonomyLevel].description}
                  </p>
                </div>
                <BotPermissionQuickEnable
                  botId={activeBot.botId}
                  autonomyLevel={activeBot.autonomyLevel}
                  disabled={changesLocked}
                  onEnableDraftMode={onAutonomyChange}
                />
                <div
                  data-testid="autonomy-level-bar"
                  className="grid grid-cols-3 gap-1 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-1"
                >
                  {PRIMARY_APPROVAL_MODES.map((mode) => {
                    const active =
                      activeBot.autonomyLevel === mode.level ||
                      (mode.level === 2 && activeBot.autonomyLevel === 3);
                    return (
                      <button
                        key={mode.level}
                        type="button"
                        disabled={changesLocked}
                        aria-pressed={active}
                        onClick={() => onAutonomyChange?.(activeBot.botId, mode.level)}
                        className={`rounded-[var(--r-sm)] px-1.5 py-1.5 text-center text-[length:var(--t-2xs)] font-semibold transition-colors ${
                          active
                            ? "bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))]"
                            : "text-muted-foreground hover:text-foreground"
                        }`}
                      >
                        {mode.title}
                      </button>
                    );
                  })}
                </div>
                <div className="grid grid-cols-1 gap-1.5">
                  {PRIMARY_APPROVAL_MODES.map((mode) => {
                    const selected =
                      activeBot.autonomyLevel === mode.level ||
                      (mode.level === 2 && activeBot.autonomyLevel === 3);
                    return (
                      <button
                        key={mode.level}
                        type="button"
                        data-testid={`autonomy-mode-btn-${mode.level}`}
                        disabled={changesLocked}
                        onClick={() => onAutonomyChange?.(activeBot.botId, mode.level)}
                        className={`flex flex-col gap-0.5 rounded-[var(--r-md)] border px-2.5 py-2 text-left transition-colors ${
                          selected
                            ? "border-[var(--action,var(--foreground))] bg-[var(--s2,var(--secondary))] text-foreground"
                            : "border-[var(--line,var(--border))] bg-transparent text-muted-foreground hover:text-foreground"
                        }`}
                      >
                        <div className="flex items-center justify-between gap-2">
                          <span className="text-[length:var(--t-2xs)] font-semibold text-foreground">
                            {mode.title}
                          </span>
                          {selected ? (
                            <span className="text-[length:var(--t-2xs)] font-medium text-foreground">
                              선택됨
                            </span>
                          ) : null}
                        </div>
                        <span className="text-[length:var(--t-2xs)] leading-[1.4] text-muted-foreground">
                          {mode.description}
                        </span>
                      </button>
                    );
                  })}
                </div>
              </div>

              {activeBot.guards.length > 0 ? (
                <div className={`${AF_SURFACE_WELL} p-3`}>
                  <p className="mb-2 text-[length:var(--t-2xs)] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                    안전 규칙
                  </p>
                  <ul className="flex flex-col gap-1.5">
                    {activeBot.guards.map((g) => (
                      <li
                        key={g.actionClass}
                        className="flex items-center justify-between font-mono text-[length:var(--t-2xs)]"
                      >
                        <span className="text-foreground">{g.actionClass}</span>
                        <span className="rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2 py-0.5 text-[length:var(--t-2xs)] text-muted-foreground">
                          {g.mode}
                        </span>
                      </li>
                    ))}
                  </ul>
                </div>
              ) : null}

              {activeBotCapabilities.length > 0 ? (
                <div className={`${AF_SURFACE_WELL} p-3`}>
                  <p className="mb-2 text-[length:var(--t-2xs)] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                    허용 기능
                  </p>
                  <ul className="flex flex-col gap-1.5">
                    {activeBotCapabilities.map((cap) => (
                      <li
                        key={cap.capability}
                        className="flex items-center justify-between font-mono text-[length:var(--t-2xs)]"
                      >
                        <span className="text-foreground">{cap.capability}</span>
                        <ToneBadge tone={cap.granted ? "done" : "needs"}>
                          {cap.granted ? "허용" : "요청됨"}
                        </ToneBadge>
                      </li>
                    ))}
                  </ul>
                </div>
              ) : null}

              <p className="px-1 text-[length:var(--t-2xs)] text-muted-foreground">
                확인 기준 변경은 이 컴퓨터 로컬에서만 적용되며, 결제·삭제 작업은 항상 다시
                확인합니다.
              </p>
            </div>
          ) : null}

          {inspectorTab === "history" ? (
            <div className="flex flex-col gap-3">
              <div className={`${AF_SURFACE_WELL} p-3`}>
                <div className="mb-2 flex items-center justify-between gap-2">
                  <span className="text-[length:var(--t-2xs)] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                    최근 실행 ({botRuns.length})
                  </span>
                </div>
                {botRuns.length === 0 ? (
                  <p className="py-2 text-center text-[length:var(--t-2xs)] text-muted-foreground">
                    아직 실행 기록이 없습니다.
                  </p>
                ) : (
                  <ul className="flex flex-col gap-2">
                    {botRuns.map((run) => {
                      const meta = mapRunStateMeta(run.state);
                      return (
                        <li
                          key={run.runId}
                          className="flex flex-col gap-1 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-2.5"
                        >
                          <div className="flex items-center justify-between gap-2">
                            <span className="truncate font-medium text-foreground">
                              {run.prompt}
                            </span>
                            <ToneBadge tone={meta.tone} glyph={meta.glyph}>
                              {meta.label}
                            </ToneBadge>
                          </div>
                          {run.summary ? (
                            <p className="text-[length:var(--t-2xs)] text-muted-foreground">
                              {sanitizeBotSummaryDisplay(run.summary)}
                            </p>
                          ) : null}
                        </li>
                      );
                    })}
                  </ul>
                )}
              </div>

              {activeBot.routines.length > 0 ? (
                <div className={`${AF_SURFACE_WELL} p-3`}>
                  <p className="mb-2 text-[length:var(--t-2xs)] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                    예약된 반복 작업 ({activeBot.routines.length})
                  </p>
                  <ul className="flex flex-col gap-1.5">
                    {activeBot.routines.map((rt) => (
                      <li
                        key={rt.routineId}
                        className="flex items-center justify-between gap-2 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-2.5 py-2"
                      >
                        <div className="min-w-0 flex-1 truncate font-medium text-foreground">
                          {rt.name}
                        </div>
                        <ToneBadge tone={rt.paused ? "refusal" : "done"}>
                          {rt.paused ? "멈춤" : "활성"}
                        </ToneBadge>
                      </li>
                    ))}
                  </ul>
                </div>
              ) : null}

              {activeBotCards.length > 0 ? (
                <div className={`${AF_SURFACE_WELL} p-3`}>
                  <p className="mb-2 text-[length:var(--t-2xs)] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                    대기 중인 확인 ({activeBotCards.length})
                  </p>
                  <ul className="flex flex-col gap-1.5 text-[length:var(--t-2xs)]">
                    {activeBotCards.map((card) => (
                      <li
                        key={card.cardId}
                        className="flex items-center justify-between gap-2 rounded-[var(--r-md)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-2.5 py-1.5"
                      >
                        <span className="truncate font-mono text-foreground">
                          {card.descriptor.tool} → {card.descriptor.target}
                        </span>
                        <ToneBadge tone="needs">{card.kind}</ToneBadge>
                      </li>
                    ))}
                  </ul>
                </div>
              ) : null}
            </div>
          ) : null}
        </div>
      </section>
    ) : null;

  const messageMenuNode = msgContextMenu ? (
    <BotMessageMenu
      target={msgContextMenu}
      botId={activeBot?.botId}
      settingsOpen={inspectorOpen}
      onFind={() => messageSearchRef.current?.open()}
      onToggleSettings={toggleInspectorFromMenu}
      onClose={() => setMsgContextMenu(null)}
    />
  ) : null;

  const hasLiveBotProgress = Boolean(liveBotProgress);
  const railLabels = useMemo(() => buildTurnRailLabels(t), [t]);
  const railItems = useMemo(
    () =>
      selectedView === "bot" && activeBot
        ? extractBotTurnItems({
            messages: chronologicalMessages,
            activeBot,
            bots: orderedBots,
            streamingMessage: scopedStreamingChatMessage,
            hasActiveProgress: hasLiveBotProgress,
            labels: railLabels,
          })
        : selectedView === "room" && activeRoom
          ? extractRoomTurnItems({
              messages: activeRoomMessages,
              roomId: activeRoom.roomId,
              resolveBotName: (id) => botsById.get(id)?.name,
              activeChainRunning: activeRoom.activeChainStatus === "running",
              labels: railLabels,
            })
          : [],
    [
      activeBot,
      activeRoom,
      activeRoomMessages,
      botsById,
      chronologicalMessages,
      hasLiveBotProgress,
      orderedBots,
      railLabels,
      scopedStreamingChatMessage,
      selectedView,
    ],
  );
  botRailItemsRef.current = railItems;
  const handleRailJump = useCallback(
    (item: TurnRailItem) => {
      const isRoom = item.scope === "room";
      const listEl = isRoom ? roomMessagesListRef.current : botRunsListRef.current;
      const prefix = isRoom ? "room-message-" : "bot-chat-msg-";
      const row = listEl?.querySelector<HTMLElement>(
        `[data-testid="${CSS.escape(`${prefix}${item.anchorId}`)}"]`,
      );
      if (!row) {
        setBotRailAnnouncement(t("turnRail.changed"));
        return;
      }
      botScrollStickRef.current = false;
      setBotRailAnnouncement("");
      setJumpBotTurnId(item.id);
      setActiveBotTurnId(() => item.id);
      row.scrollIntoView({ block: "center" });
      if (botHighlightElRef.current && botHighlightElRef.current.el !== row) {
        botHighlightElRef.current.el.removeAttribute("data-focused");
      }
      const highlightKey = botRailContextKeyRef.current;
      botHighlightElRef.current = { el: row, key: highlightKey };
      row.setAttribute("data-focused", "true");
      if (botHighlightTimerRef.current !== null) clearTimeout(botHighlightTimerRef.current);
      botHighlightTimerRef.current = setTimeout(() => {
        botHighlightTimerRef.current = null;
        if (botHighlightElRef.current?.el === row) botHighlightElRef.current = null;
        row.removeAttribute("data-focused");
      }, 2400);
      if (botJumpTimerRef.current !== null) clearTimeout(botJumpTimerRef.current);
      botJumpTimerRef.current = setTimeout(() => {
        botJumpTimerRef.current = null;
        setJumpBotTurnId(null);
      }, 240);
    },
    [setActiveBotTurnId, setBotRailAnnouncement, setJumpBotTurnId, t],
  );
  const botTurnRailNode =
    selectedView === "bot" && activeBot ? (
      <TurnJumpRail
        conversationKey={`${activeBot.botId}:${activeBotConversationId ?? ""}`}
        items={railItems}
        activeId={activeBotTurnId}
        jumpId={jumpBotTurnId}
        hasMoreBefore={Boolean(hasOlderMessages)}
        loadingEarlier={Boolean(loadingOlderMessages)}
        scrollElement={botScrollEl}
        contentElement={botContentEl}
        onJump={handleRailJump}
        announcement={botRailAnnouncement}
      />
    ) : null;
  const roomTurnRailNode =
    selectedView === "room" && activeRoom ? (
      <TurnJumpRail
        conversationKey={`room:${activeRoom.roomId}`}
        items={railItems}
        activeId={activeBotTurnId}
        jumpId={jumpBotTurnId}
        scrollElement={botScrollEl}
        contentElement={botContentEl}
        onJump={handleRailJump}
        announcement={botRailAnnouncement}
      />
    ) : null;

  if (renderBotChrome) {
    const threadNode =
      selectedView === "empty" ? (
        emptySectionNode
      ) : selectedView === "bot" && activeBot ? (
        <div
          ref={botThreadContentRef}
          className="mx-auto flex min-h-full w-full max-w-[var(--sz-composer-max-width)] shrink-0 flex-col gap-[var(--s3_5u)]"
        >
          {botThreadBeforeForm}
          {botThreadAfterForm}
        </div>
      ) : selectedView === "room" && activeRoom ? (
        roomSectionNode
      ) : null;
    return (
      <div data-testid="bot-workspace" className="flex min-h-0 flex-1 flex-col overflow-clip bg-bg">
        {pauseDialog}
        {selectedView === "bot" && activeBot ? (
          <section
            data-testid="bot-thread-view"
            className="flex min-h-0 flex-1 flex-col overflow-clip"
          >
            {renderBotChrome({
              header: botHeaderTitleNode,
              headerSearch: botHeaderSearchNode,
              botMenuItems: botMenuItemsNode,
              botSearchOpen,
              thread: threadNode,
              rail: botTurnRailNode,
              composer: botRunFormNode,
              inspector: botInspectorNode,
              inspectorOpen: Boolean(inspectorOpen && activeBot),
            })}
          </section>
        ) : (
          renderBotChrome({
            header: null,
            headerSearch: null,
            botMenuItems: null,
            thread: threadNode,
            rail: selectedView === "room" && activeRoom ? roomTurnRailNode : null,
            composer: null,
            inspector: null,
            inspectorOpen: false,
          })
        )}
        {messageMenuNode}
      </div>
    );
  }

  return (
    <div
      data-testid="bot-workspace"
      className={
        selectedView === "room"
          ? "grid min-h-full shrink-0 grid-cols-1 lg:grid-cols-12"
          : "grid min-h-full shrink-0 grid-cols-1 bg-bg lg:grid-cols-12"
      }
    >
      {pauseDialog}
      <div
        className={`flex min-h-full min-w-0 flex-col gap-[var(--s3_5u)] ${selectedView === "room" ? "" : "py-[var(--s2u)]"} ${inspectorOpen && activeBot ? "lg:col-span-8 lg:pr-[var(--s4u)]" : "lg:col-span-12"}`}
      >
        {emptySectionNode}
        {selectedView === "bot" && activeBot ? (
          <section
            data-testid="bot-thread-view"
            className="flex min-h-full flex-1 flex-col gap-[var(--s3u)]"
          >
            <div className="flex flex-col gap-[var(--s2u)] border-b border-line pb-[var(--s3u)]">
              <div className="flex flex-wrap items-center justify-between gap-[var(--s3u)]">
                {botHeaderRow}
              </div>
            </div>
            <div className="relative flex min-h-0 flex-1 flex-col">
              <div
                ref={botThreadContentRef}
                className="mx-auto flex w-full max-w-[var(--sz-composer-max-width)] flex-1 flex-col gap-[var(--s3_5u)]"
              >
                {botThreadBeforeForm}
                {botRunFormNode}
                {botThreadAfterForm}
              </div>
              {botTurnRailNode}
            </div>
          </section>
        ) : null}
        {roomSectionNode && (
          <div className="relative flex min-h-0 flex-1 flex-col">
            {roomSectionNode}
            {roomTurnRailNode}
          </div>
        )}
      </div>
      {botInspectorNode}
      {messageMenuNode}
    </div>
  );
}

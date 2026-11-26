import type {
  SlashCommand,
  StopReason,
  VerifiedScopeReceipt,
  WorkBoardSnapshot,
  WorkBoardStreamMessage,
} from "@codeden/contracts";
import {
  type FormEvent,
  type KeyboardEvent,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  ANTI_LOOP_CONDITIONS,
  BOT_COMPUTER_STATES,
  type BotComputerState,
  ROOM_STATES,
  type RoomState,
} from "@/components/ui/fsm";
import { type CodeDenClient, serverOrigin, useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import {
  orderSuggestions,
  type Suggestion,
  SuggestionMenu,
  suggestionOptionId,
  suggestionStatus,
} from "../composer/suggestion-menu";
import { applyTrigger, detectTrigger, rankCommands } from "../composer/trigger";
import {
  applyWorkBoardSnapshot,
  applyWorkBoardStreamMessage,
  createEmptyWorkBoardProjection,
} from "./bot-board-projection.hot";
import { type BotCardItem, BotCardView, type CardTicketDispatch } from "./bot-cards";
import { BotCharacter, deriveBotCharacterState } from "./bot-character";
import {
  AF_BTN_ACTION,
  AF_BTN_DANGER,
  AF_BTN_SECONDARY,
  AF_INPUT_CLASS,
  AF_SURFACE_LIST,
  AF_SURFACE_WELL,
  StatusGlyph,
  type StatusGlyphKind,
  TONE_VARS,
  ToneBadge,
  type ToneKey,
  tonePillStyle,
  toneSurfaceStyle,
} from "./bot-design-tokens";
import { resolveLocalizedPackCopy } from "./bot-pack-copy";
import { BotRoutingPanel } from "./bot-routing-panel";
import { fetchWorkBoardSnapshot } from "./bot-templates-api";
import type { BotRunSummaryRow } from "./bots-api";
import { DiagnosticsDrawer } from "./diagnostics-drawer";
import { ReviewAlphaCard } from "./review-alpha-card";
import { RoutineEditor } from "./routine-editor";
import { StopReasonBanner } from "./stop-reason-banner";
import { WorkBoardPanel } from "./work-board-panel";

export type BotInspectorTab = "overview" | "permissions" | "history";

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
  botId: string;
  name: string;
  role: string;
  originTemplateId?: string | null;
  isPrimary: boolean;
  status: "idle" | "thinking" | "browsing" | "waiting" | "delegating" | "paused";
  autonomyLevel: 0 | 1 | 2 | 3;
  soulSha256: string;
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
    provenance: "owner" | "bot_proposed" | "external";
    status: "active" | "pending" | "quarantined";
    expiresAt?: string;
  }>;
  guards: Array<{ actionClass: string; mode: string }>;
  capabilities: Array<{ capability: string; granted: boolean }>;
  routines: Array<{
    routineId: string;
    name: string;
    triggerKind: string;
    precheckStatus: "ok" | "quiet" | "failed" | "paused";
    lastTickResult: string;
    promptMd?: string;
    scheduleMode?: "daily" | "weekly" | "interval" | "off" | "first_chat";
    timeOfDay?: string;
    daysOfWeek?: readonly string[];
    cron?: string | null;
  }>;
  deliverables: Array<{
    artifactId: string;
    filename: string;
    receiptStatus: "sealed" | "pending_signoff" | "failed";
  }>;
  vaultCredentialRefs: Array<{ refId: string; label: string; scopeHost: string }>;
  usageSummary: {
    tokens24h: number;
    costUsd24h: number;
    detectorAlert?: string | null;
  };
  skills?: ReadonlyArray<{
    skillId: string;
    name: string;
    description?: string;
    argumentHint?: string;
  }>;
}

export interface BotRoomSummary {
  roomId: string;
  name: string;
  memberCount: number;
  activeChainStatus: "idle" | "running" | "halted_loop";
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
  onTakeControl?: (botId: string) => void;
  onHandBackControl?: (botId: string) => void;
  onAutonomyChange?: (botId: string, level: 0 | 1 | 2 | 3) => void;
  onSubscribeComputerFrames?: (botId: string) => () => void;
  selectedBotId?: string;
  onSelectBot?: (botId: string) => void;
  liveComputerFrame?: LiveComputerFrame | null;
  liveComputerConnected?: boolean;
  onToggleBotState?: (botId: string, nextState: "active" | "paused") => void;
  onDeleteBot?: (botId: string) => void;
  readonly focusBotTrigger?: number;
  readonly botRuns?: readonly BotRunSummaryRow[];
  readonly runBusy?: boolean;
  readonly estopActive?: boolean;
  readonly onRunBot?: (botId: string, prompt: string, projectId?: string) => unknown;
  readonly onToggleRoutine?: (botId: string, routineId: string, paused: boolean) => void;
  readonly onOpenCreateBot?: () => void;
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
}

const INSPECTOR_TABS: ReadonlyArray<{ id: BotInspectorTab; label: string }> = [
  { id: "overview", label: "Overview" },
  { id: "permissions", label: "Permissions" },
  { id: "history", label: "History" },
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

function mapComputerStateToFsm(state: BotRosterItem["computerState"]): BotComputerState {
  if (state === "bot_control") return "AUTONOMOUS";
  if (state === "wall_wait") return "WAITING_HUMAN_WALL";
  if (state === "human_control") return "HUMAN_CONTROL";
  return "HANDBACK_VERIFIED";
}

function mapRoomStatusToFsm(status: BotRoomSummary["activeChainStatus"]): RoomState {
  if (status === "running") return "TURN_ACTIVE";
  if (status === "halted_loop") return "HALTED_LOOP";
  return "IDLE";
}

const WORK_RECENT_CAP = 5;

interface BotSlashEntry {
  readonly name: string;
  readonly description: string;
  readonly kind: "command" | "skill";
  readonly argumentHint?: string;
}

const BOT_WORKSPACE_COMMANDS: ReadonlyArray<BotSlashEntry> = [
  {
    name: "status",
    description: "봇의 현재 상태와 최근 실행 요약을 확인합니다",
    kind: "command",
  },
  {
    name: "pause",
    description: "이 봇의 자동 실행을 일시 중지합니다",
    kind: "command",
  },
  {
    name: "resume",
    description: "일시 중지된 봇을 다시 활성화합니다",
    kind: "command",
  },
  {
    name: "skills",
    description: "현재 봇에서 사용할 수 있는 스킬 목록을 확인합니다",
    kind: "command",
  },
];

const HARNESS_TO_PROVIDER_ID: Record<string, string> = {
  "claude-code": "claude",
  claude_cli: "claude",
  claude: "claude",
  codex: "codex",
  codex_cli: "codex",
  grok: "grok",
  cursor: "cursor",
  agy: "agy",
  opencode: "opencode",
  acp: "generic-acp",
  "generic-acp": "generic-acp",
};

function normalizeBotSlashProvider(harnessLabel?: string): string {
  const normalized = harnessLabel?.trim().toLowerCase() ?? "";
  if (!normalized || normalized.startsWith("tier-")) {
    return "claude";
  }
  const mapped = HARNESS_TO_PROVIDER_ID[normalized];
  if (mapped) return mapped;
  return /^[a-z][a-z0-9-]{0,39}$/.test(normalized) ? normalized : "claude";
}

function isPausedAllowedLocalCommand(prompt: string): boolean {
  const token = prompt.trim().split(/\s+/, 1)[0]?.toLowerCase() ?? "";
  return token === "/resume" || token === "/status" || token === "/skills";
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

const AUTONOMY_TONES: Record<0 | 1 | 2 | 3, ToneKey> = {
  0: "needs",
  1: "idle",
  2: "running",
  3: "sealed",
};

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
    title: "항상 물어보기",
    short: "확인 필요",
    badge: "항상 확인",
    description: "실행하기 전에 매번 승인을 요청합니다.",
  },
  1: {
    level: 1,
    title: "초안만 작성 (추천)",
    short: "초안",
    badge: "초안만 작성",
    description:
      "질문 답변·조사·초안 작성은 바로 실행하고, 외부 발송·코드 수정은 승인 후 진행합니다.",
  },
  2: {
    level: 2,
    title: "허용 범위 자동",
    short: "자동",
    badge: "범위 자동",
    description: "미리 허용한 작업은 자동으로 실행하고, 위험한 작업만 물어봅니다.",
  },
  3: {
    level: 3,
    title: "팀 위임 실행",
    short: "팀 위임",
    badge: "팀 위임",
    description: "외부 발송·게시와 코딩 위임까지 묻지 않고 실행합니다. 결제·삭제만 확인합니다.",
  },
};

const AUTONOMY_MODES: ReadonlyArray<AutonomyModeMeta> = [
  AUTONOMY_MODE_MAP[0],
  AUTONOMY_MODE_MAP[1],
  AUTONOMY_MODE_MAP[2],
  AUTONOMY_MODE_MAP[3],
];

const COMPUTER_STATE_META: Record<
  BotRosterItem["computerState"],
  { tone: ToneKey; label: string; owner: "bot" | "human" | "system" | "none" }
> = {
  idle: { tone: "idle", label: "IDLE", owner: "none" },
  bot_control: { tone: "running", label: "AUTONOMOUS", owner: "bot" },
  wall_wait: { tone: "needs", label: "WAITING_HUMAN_WALL", owner: "none" },
  human_control: { tone: "human", label: "HUMAN_CONTROL", owner: "human" },
};

const ARBITER_OWNERS: ReadonlyArray<{
  readonly id: "bot" | "human" | "system" | "none";
  readonly tone: ToneKey;
  readonly note: string;
}> = [
  { id: "bot", tone: "running", note: "도구·프레임 열림" },
  { id: "human", tone: "human", note: "봇 관측 차단" },
  { id: "system", tone: "refusal", note: "민감 정보 입력 보호" },
  { id: "none", tone: "failed", note: "fail-closed · 벽" },
];

const WALL_STAGES: ReadonlyArray<{ readonly code: string; readonly label: string }> = [
  { code: "W0", label: "즉시 입력 잠금" },
  { code: "W1", label: "15초 대기" },
  { code: "W2", label: "30초 안내" },
  { code: "W3", label: "등록 커넥터" },
  { code: "W4", label: "사람에게 넘김 알림 1건" },
  { code: "W5", label: "30분 → blocked" },
];

const ROOM_CHAIN_META: Record<
  BotRoomSummary["activeChainStatus"],
  { tone: ToneKey; label: string; glyph: "idle" | "working" | "blocked" }
> = {
  idle: { tone: "idle", label: "IDLE", glyph: "idle" },
  running: { tone: "running", label: "TURN_ACTIVE", glyph: "working" },
  halted_loop: { tone: "taint", label: "HALTED_LOOP", glyph: "blocked" },
};

function mapRunStateTone(state: string): { tone: ToneKey; glyph: StatusGlyphKind } {
  const normalized = state.toLowerCase();
  if (normalized === "done" || normalized === "completed" || normalized === "succeeded") {
    return { tone: "done", glyph: "done" };
  }
  if (normalized === "failed" || normalized === "error") {
    return { tone: "failed", glyph: "alert" };
  }
  if (normalized === "cancelled" || normalized === "aborted" || normalized === "estopped") {
    return { tone: "failed", glyph: "cancelled" };
  }
  if (normalized === "paused") {
    return { tone: "refusal", glyph: "paused" };
  }
  if (normalized === "waiting" || normalized === "needs_you" || normalized === "wall_wait") {
    return { tone: "needs", glyph: "needs" };
  }
  if (normalized === "running" || normalized === "executing" || normalized === "thinking") {
    return { tone: "running", glyph: "working" };
  }
  if (normalized === "queued" || normalized === "pending") {
    return { tone: "idle", glyph: "queued" };
  }
  return { tone: "idle", glyph: "idle" };
}

export function BotWorkspace({
  bots,
  rooms,
  needsYouCards,
  studios,
  afProjects,
  onDispatchTicket,
  onTakeControl,
  onHandBackControl,
  onAutonomyChange,
  onSubscribeComputerFrames,
  selectedBotId: controlledBotId,
  onSelectBot,
  liveComputerFrame,
  liveComputerConnected,
  onToggleBotState,
  onDeleteBot,
  focusBotTrigger,
  botRuns = [],
  runBusy = false,
  estopActive = false,
  onRunBot,
  onToggleRoutine,
  onOpenCreateBot,
  boardSnapshot,
  boardStreamMessage = null,
  onSubscribeBoardStream,
  guaranteeGrade = null,
  estopEpoch = 0,
  activeStopReason = null,
  reviewReceipt = null,
  onAcceptFirstChatProposal,
  onRefreshWorkspace,
  listProjectSlashCommands,
}: BotWorkspaceProps) {
  const orderedBots = useMemo(() => {
    return [...bots].sort((a, b) => Number(b.isPrimary) - Number(a.isPrimary));
  }, [bots]);

  const { lang, t } = useI18n();
  const client = useClient();
  const slashListId = useId();
  const runPromptRef = useRef<HTMLTextAreaElement>(null);
  const selectionRafRef = useRef<number | null>(null);
  const [selectedView, setSelectedView] = useState<"needs_you" | "bot" | "room">("needs_you");
  const [internalSelectedBotId, setInternalSelectedBotId] = useState<string>(
    orderedBots[0]?.botId ?? "",
  );
  const [selectedRoomId, setSelectedRoomId] = useState<string>(rooms[0]?.roomId ?? "");
  const [workExpanded, setWorkExpanded] = useState(false);
  const [workSearch, setWorkSearch] = useState("");
  const [expandedEphemeralBotId, setExpandedEphemeralBotId] = useState<string | null>(null);
  const [inspectorOpen, setInspectorOpen] = useState(true);
  const [inspectorTab, setInspectorTab] = useState<BotInspectorTab>("overview");
  const [routinesDisclosureOpen, setRoutinesDisclosureOpen] = useState(false);
  const [liveComputerOpen, setLiveComputerOpen] = useState(false);
  const [runPrompt, setRunPrompt] = useState("");
  const [runPromptCaret, setRunPromptCaret] = useState(0);
  const [slashDismissedAt, setSlashDismissedAt] = useState<number | null>(null);
  const [slashActive, setSlashActive] = useState(0);
  const [botCatalogSkills, setBotCatalogSkills] = useState<BotSlashEntry[]>([]);
  const [projectSkills, setProjectSkills] = useState<SlashCommand[]>([]);
  const [localCommandView, setLocalCommandView] = useState<{
    readonly kind: "status" | "skills";
    readonly botId: string;
  } | null>(null);
  const [runProjectId, setRunProjectId] = useState("");
  const [loadedBoardSnapshot, setLoadedBoardSnapshot] = useState<WorkBoardSnapshot | null>(null);
  const [boardProjection, setBoardProjection] = useState(() =>
    boardSnapshot
      ? applyWorkBoardSnapshot(createEmptyWorkBoardProjection(), boardSnapshot)
      : createEmptyWorkBoardProjection(),
  );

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
        if (active) return;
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

  const handleBoardLoadMore = (cursor: string) => {
    fetchWorkBoardSnapshot({ cursor })
      .then((nextSnap) => {
        setBoardProjection((prev) => ({
          ...applyWorkBoardSnapshot(prev, nextSnap),
          rows: [
            ...prev.rows,
            ...nextSnap.rows.filter((r) => !prev.rows.some((ex) => ex.rowId === r.rowId)),
          ],
        }));
      })
      .catch(() => undefined);
  };

  useEffect(() => {
    if (focusBotTrigger && focusBotTrigger > 0) {
      setSelectedView("bot");
      setInspectorOpen(true);
    }
  }, [focusBotTrigger]);

  const effectiveRunProjectId =
    runProjectId && afProjects.some((p) => p.id === runProjectId) ? runProjectId : "";

  const effectiveBotId = controlledBotId ?? internalSelectedBotId;

  const activeBot = useMemo(
    () => orderedBots.find((b) => b.botId === effectiveBotId) ?? orderedBots[0] ?? null,
    [orderedBots, effectiveBotId],
  );
  const activeBotId = activeBot?.botId ?? null;
  const activeBotPackCopy = useMemo(
    () => (activeBot ? resolveLocalizedPackCopy(activeBot, lang) : null),
    [activeBot, lang],
  );
  const firstStarter = activeBotPackCopy?.starters[0] ?? null;
  const autoFilledPromptRef = useRef<{ botId: string; value: string } | null>(null);
  const promptDirtyBotIdRef = useRef<string | null>(null);
  const prevStarterBotIdRef = useRef<string | null>(null);

  useEffect(() => {
    if (!activeBotId) {
      prevStarterBotIdRef.current = null;
      return;
    }
    if (prevStarterBotIdRef.current !== activeBotId) {
      prevStarterBotIdRef.current = activeBotId;
      promptDirtyBotIdRef.current = null;
    }
    const matchesUntouchedAutoFill =
      autoFilledPromptRef.current?.botId === activeBotId &&
      runPrompt === autoFilledPromptRef.current.value;
    const isPreviousAutoFillOnBotSwitch =
      autoFilledPromptRef.current !== null &&
      autoFilledPromptRef.current.botId !== activeBotId &&
      runPrompt === autoFilledPromptRef.current.value;
    const canAutoFill =
      !estopActive &&
      activeBot?.status !== "paused" &&
      botRuns.length === 0 &&
      Boolean(firstStarter);

    if (!canAutoFill) {
      if (matchesUntouchedAutoFill || isPreviousAutoFillOnBotSwitch) {
        setRunPrompt("");
        setRunPromptCaret(0);
        autoFilledPromptRef.current = null;
      }
      return;
    }

    if (promptDirtyBotIdRef.current === activeBotId) {
      return;
    }

    if (
      firstStarter &&
      (runPrompt.length === 0 || matchesUntouchedAutoFill || isPreviousAutoFillOnBotSwitch)
    ) {
      if (runPrompt !== firstStarter) {
        setRunPrompt(firstStarter);
        setRunPromptCaret(firstStarter.length);
      }
      autoFilledPromptRef.current = { botId: activeBotId, value: firstStarter };
    }
  }, [activeBotId, activeBot?.status, estopActive, botRuns.length, firstStarter, runPrompt]);

  const activeRoom = useMemo(
    () => rooms.find((r) => r.roomId === selectedRoomId) ?? rooms[0] ?? null,
    [rooms, selectedRoomId],
  );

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

  const visibleStudios = useMemo(() => {
    const q = workSearch.trim().toLowerCase();
    return q
      ? studios.filter(
          (item) =>
            item.name.toLowerCase().includes(q) || item.categoryLabel.toLowerCase().includes(q),
        )
      : studios.slice(0, WORK_RECENT_CAP);
  }, [studios, workSearch]);

  const visibleProjects = useMemo(() => {
    const q = workSearch.trim().toLowerCase();
    return q
      ? afProjects.filter(
          (item) =>
            item.name.toLowerCase().includes(q) || item.categoryLabel.toLowerCase().includes(q),
        )
      : afProjects.slice(0, WORK_RECENT_CAP);
  }, [afProjects, workSearch]);

  const activeBotCards = useMemo(() => {
    if (!activeBot) return [];
    return needsYouCards.filter((card) => card.botId === activeBot.botId);
  }, [needsYouCards, activeBot]);

  const selectBot = (botId: string) => {
    setInternalSelectedBotId(botId);
    onSelectBot?.(botId);
    setSelectedView("bot");
    setLiveComputerOpen(false);
    setRoutinesDisclosureOpen(false);
  };

  const activeComputerMeta = activeBot ? COMPUTER_STATE_META[activeBot.computerState] : null;
  const activeArbiterOwner =
    liveComputerFrame?.botId === activeBot?.botId && liveComputerFrame?.arbiterOwner
      ? liveComputerFrame.arbiterOwner
      : (activeComputerMeta?.owner ?? "none");

  const runPromptInputDisabled = estopActive || runBusy;
  const runPromptDisabled = estopActive || activeBot?.status === "paused" || runBusy;
  const runProjectProvider = normalizeBotSlashProvider(activeBot?.harnessLabel);
  const fetchProjectCommands = listProjectSlashCommands ?? client.listProjectSlashCommands;

  useEffect(() => {
    if (selectedView !== "bot" || !activeBotId) {
      setBotCatalogSkills([]);
      return;
    }
    const controller = new AbortController();
    fetch(`${serverOrigin}/api/bots/${encodeURIComponent(activeBotId)}/skills`, {
      credentials: "include",
      signal: controller.signal,
    })
      .then((res) => (res.ok ? res.json() : null))
      .then(
        (
          payload: {
            skills?: Array<{
              skillId?: string;
              name?: string;
              description?: string;
              argumentHint?: string;
            }>;
          } | null,
        ) => {
          if (controller.signal.aborted) return;
          const rows = Array.isArray(payload?.skills) ? payload.skills : [];
          setBotCatalogSkills(
            rows
              .filter(
                (
                  r,
                ): r is {
                  name: string;
                  skillId?: string;
                  description?: string;
                  argumentHint?: string;
                } => typeof r?.name === "string" && r.name.trim().length > 0,
              )
              .map((r) => ({
                name: r.name.trim(),
                description: typeof r.description === "string" ? r.description : "",
                argumentHint: typeof r.argumentHint === "string" ? r.argumentHint : undefined,
                kind: "skill" as const,
              })),
          );
        },
      )
      .catch(() => {
        if (!controller.signal.aborted) {
          setBotCatalogSkills([]);
        }
      });
    return () => {
      controller.abort();
    };
  }, [selectedView, activeBotId]);

  useEffect(() => {
    if (!effectiveRunProjectId) {
      setProjectSkills([]);
      return;
    }
    let active = true;
    fetchProjectCommands(effectiveRunProjectId, runProjectProvider)
      .then((commands) => {
        if (!active) return;
        setProjectSkills(commands.filter((cmd) => cmd.kind === "skill"));
      })
      .catch(() => {
        if (active) setProjectSkills([]);
      });
    return () => {
      active = false;
    };
  }, [effectiveRunProjectId, fetchProjectCommands, runProjectProvider]);

  const slashTrigger = useMemo(() => {
    const detected = detectTrigger(runPrompt, runPromptCaret);
    return detected?.kind === "command" ? detected : null;
  }, [runPrompt, runPromptCaret]);

  const slashTriggerQuery = slashTrigger?.query ?? "";
  const slashResetKey = `${slashTriggerQuery}\0${activeBotId ?? ""}\0${effectiveRunProjectId}`;
  const prevSlashResetKeyRef = useRef(slashResetKey);
  useEffect(() => {
    if (prevSlashResetKeyRef.current !== slashResetKey) {
      prevSlashResetKeyRef.current = slashResetKey;
      setSlashActive(0);
    }
  }, [slashResetKey]);

  const availableBotSkills = useMemo<BotSlashEntry[]>(() => {
    const skillMap = new Map<string, BotSlashEntry>();
    for (const skill of activeBot?.skills ?? []) {
      const name = (skill.name || skill.skillId).trim();
      if (!name) continue;
      skillMap.set(name, {
        name,
        description: skill.description ?? "",
        argumentHint: skill.argumentHint,
        kind: "skill",
      });
    }
    for (const skill of botCatalogSkills) {
      if (!skillMap.has(skill.name)) {
        skillMap.set(skill.name, skill);
      }
    }
    for (const skill of projectSkills) {
      if (!skillMap.has(skill.name)) {
        skillMap.set(skill.name, {
          name: skill.name,
          description: skill.description,
          argumentHint: skill.argumentHint,
          kind: "skill",
        });
      }
    }
    for (const skill of BOT_BUILTIN_SKILLS) {
      if (!skillMap.has(skill.name)) {
        skillMap.set(skill.name, skill);
      }
    }
    return [...skillMap.values()];
  }, [activeBot?.skills, botCatalogSkills, projectSkills]);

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
        id: entry.name,
        label,
        description: entry.description,
        argumentHint: entry.argumentHint ?? (isSkill ? "arguments" : undefined),
        group: isSkill ? "skill" : "command",
        icon: isSkill ? "skill" : "command",
        insert: label,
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

  useEffect(() => {
    return () => {
      if (selectionRafRef.current !== null) {
        cancelAnimationFrame(selectionRafRef.current);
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
      if (!el || el.value !== expectedText) return;
      el.focus();
      el.setSelectionRange(caret, caret);
    });
  };

  const handlePickSlashSuggestion = (suggestion: Suggestion) => {
    if (!slashTrigger) return;
    promptDirtyBotIdRef.current = activeBotId;
    autoFilledPromptRef.current = null;
    const next = applyTrigger(runPrompt, runPromptCaret, slashTrigger, suggestion.insert);
    setRunPrompt(next.text);
    setRunPromptCaret(next.caret);
    setSlashDismissedAt(null);
    schedulePromptSelection(next.text, next.caret);
  };

  const handleOpenSlashMenu = () => {
    if (runPromptInputDisabled) return;
    promptDirtyBotIdRef.current = activeBotId;
    autoFilledPromptRef.current = null;
    let nextText: string;
    let nextCaret: number;
    if (runPrompt.trim() === "") {
      nextText = "/";
      nextCaret = 1;
    } else if (runPrompt.startsWith("/")) {
      nextText = runPrompt;
      nextCaret = !/\s/.test(runPrompt) ? runPrompt.length : 1;
    } else {
      nextText = `/${runPrompt.trimStart()}`;
      nextCaret = 1;
    }
    setRunPrompt(nextText);
    setRunPromptCaret(nextCaret);
    setSlashDismissedAt(null);
    setSlashActive(0);
    schedulePromptSelection(nextText, nextCaret);
  };

  const handleRunPromptKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (!slashMenuOpen) return;
    const unmodified = !event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey;
    if (event.key === "ArrowDown" && slashSuggestions.length > 0) {
      event.preventDefault();
      setSlashActive((clampedSlashActive + 1) % slashSuggestions.length);
      return;
    }
    if (event.key === "ArrowUp" && slashSuggestions.length > 0) {
      event.preventDefault();
      setSlashActive((clampedSlashActive - 1 + slashSuggestions.length) % slashSuggestions.length);
      return;
    }
    if (
      (event.key === "Enter" || event.key === "Tab") &&
      unmodified &&
      slashSuggestions.length > 0
    ) {
      event.preventDefault();
      const picked = slashSuggestions[clampedSlashActive];
      if (picked) {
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
  };

  const clearRunPromptInput = () => {
    promptDirtyBotIdRef.current = activeBotId;
    autoFilledPromptRef.current = null;
    setRunPrompt("");
    setRunPromptCaret(0);
    setSlashDismissedAt(null);
  };

  const handlePickStarterPrompt = (starter: string) => {
    if (runPromptInputDisabled) return;
    promptDirtyBotIdRef.current = activeBotId;
    autoFilledPromptRef.current = null;
    setRunPrompt(starter);
    setRunPromptCaret(starter.length);
    setSlashDismissedAt(null);
    schedulePromptSelection(starter, starter.length);
  };

  const handleDirectRunSubmit = (event: FormEvent) => {
    event.preventDefault();
    if (!activeBot || estopActive || runBusy) {
      return;
    }
    const trimmed = runPrompt.trim();
    if (!trimmed) {
      return;
    }
    const commandToken = trimmed.split(/\s+/, 1)[0]?.toLowerCase() ?? "";
    if (commandToken === "/pause") {
      onToggleBotState?.(activeBot.botId, "paused");
      clearRunPromptInput();
      return;
    }
    if (commandToken === "/resume") {
      onToggleBotState?.(activeBot.botId, "active");
      clearRunPromptInput();
      return;
    }
    if (commandToken === "/status") {
      setInspectorOpen(true);
      setInspectorTab("overview");
      setLocalCommandView({ kind: "status", botId: activeBot.botId });
      clearRunPromptInput();
      return;
    }
    if (commandToken === "/skills") {
      setLocalCommandView({ kind: "skills", botId: activeBot.botId });
      clearRunPromptInput();
      return;
    }
    if (activeBot.status === "paused" || !onRunBot) {
      return;
    }
    const result = onRunBot(activeBot.botId, trimmed, effectiveRunProjectId || undefined);
    if (result && typeof (result as PromiseLike<unknown>).then === "function") {
      void (result as PromiseLike<unknown>).then((ok) => {
        if (ok !== false) {
          clearRunPromptInput();
        }
      });
    } else if (result !== false) {
      clearRunPromptInput();
    }
  };

  return (
    <div
      data-testid="bot-workspace"
      className="grid shrink-0 grid-cols-1 overflow-hidden rounded-[16px] border border-[var(--line,var(--border))] bg-[var(--bg,var(--background))] shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),0_1px_2px_oklch(0_0_0/26%)] lg:grid-cols-12"
    >
      <aside
        aria-label="Bot workspace sidebar"
        className="flex flex-col gap-3.5 border-b border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3 lg:col-span-3 lg:border-r lg:border-b-0"
      >
        <section data-testid="sidebar-group-needs-you">
          <button
            type="button"
            onClick={() => setSelectedView("needs_you")}
            aria-current={selectedView === "needs_you" ? "true" : undefined}
            className="flex w-full items-center justify-between gap-2 rounded-[9px] px-2.5 py-2 text-left text-[12.5px] font-semibold transition-colors"
            style={
              selectedView === "needs_you"
                ? {
                    background: "var(--s2, var(--secondary))",
                    color: "var(--fg, var(--foreground))",
                    boxShadow:
                      "inset 0 1px 0 var(--hl, oklch(1 0 0 / 7%)), inset 0 0 0 1px var(--line, var(--border))",
                  }
                : undefined
            }
          >
            <span className="flex items-center gap-2">
              <span style={{ color: TONE_VARS.needs }}>
                <StatusGlyph kind="needs" className="size-4" />
              </span>
              <span>Needs you</span>
            </span>
            <span
              data-testid="needs-you-count"
              style={tonePillStyle(needsYouCards.length > 0 ? "needs" : "idle")}
              className="rounded-full px-2 py-0.5 font-mono text-[10.5px] font-bold tabular-nums"
            >
              {needsYouCards.length}
            </span>
          </button>
        </section>

        <section data-testid="sidebar-group-bots" className="flex flex-col gap-1">
          <div className="flex items-center justify-between px-2 pt-1">
            <span className="text-[10px] font-bold tracking-[0.1em] text-muted-foreground uppercase">
              Bots ({orderedBots.length})
            </span>
            {onOpenCreateBot ? (
              <button
                type="button"
                data-testid="sidebar-create-bot-btn"
                aria-label="새 봇 만들기"
                title="새 봇 만들기"
                disabled={estopActive}
                onClick={onOpenCreateBot}
                className="flex size-5 items-center justify-center rounded-[5px] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] text-xs font-semibold text-foreground transition-colors hover:bg-[var(--s3,var(--accent))] disabled:opacity-50"
              >
                +
              </button>
            ) : null}
          </div>
          {orderedBots.map((bot) => {
            const showEphemeral = expandedEphemeralBotId === bot.botId;
            const isSelected = selectedView === "bot" && activeBot?.botId === bot.botId;
            const botCharState = deriveBotCharacterState(bot.status, bot.computerState);
            const autonomyMeta = AUTONOMY_MODE_MAP[bot.autonomyLevel];
            const boardBot = boardProjection.bots.find((b) => b.botId === bot.botId);
            const isWorkingRing =
              Boolean(boardBot?.activeRing) ||
              bot.status === "thinking" ||
              bot.status === "browsing" ||
              bot.status === "delegating";
            return (
              <div key={bot.botId} className="flex flex-col">
                <div
                  className={`flex items-center justify-between gap-1 rounded-[9px] px-2 py-1.5 transition-colors ${
                    isSelected
                      ? "bg-[var(--s2,var(--secondary))] text-foreground shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line,var(--border))]"
                      : "text-muted-foreground hover:bg-[var(--s2,var(--secondary))]/60 hover:text-foreground"
                  } ${isWorkingRing ? "ring-1 ring-[var(--accent)]/60" : ""}`}
                >
                  <button
                    type="button"
                    onClick={() => selectBot(bot.botId)}
                    aria-current={isSelected ? "true" : undefined}
                    className="flex min-w-0 flex-1 items-center gap-2 text-left text-[12.5px]"
                  >
                    <BotCharacter
                      seed={`${bot.botId}:${bot.name}`}
                      state={botCharState}
                      size={20}
                      ground="var(--sunk, var(--panel))"
                      testId={`sidebar-bot-avatar-${bot.botId}`}
                    />
                    <span className="min-w-0 flex-1 truncate font-medium text-foreground">
                      {bot.isPrimary ? "★ " : ""}
                      {bot.name}
                    </span>
                    {boardBot && boardBot.workingCount > 0 ? (
                      <span
                        data-testid={`sidebar-bot-working-${bot.botId}`}
                        style={tonePillStyle("running")}
                        className="shrink-0 rounded-full px-1.5 py-0.5 font-mono text-[10px] font-semibold"
                      >
                        {boardBot.workingCount}
                      </span>
                    ) : null}
                    <span
                      style={tonePillStyle(AUTONOMY_TONES[bot.autonomyLevel])}
                      className="shrink-0 rounded-full px-1.5 py-0.5 text-[10px] font-semibold"
                    >
                      {autonomyMeta.short}
                    </span>
                  </button>
                  {bot.ephemeralSessions.length > 0 ? (
                    <button
                      type="button"
                      aria-expanded={showEphemeral}
                      onClick={() => setExpandedEphemeralBotId(showEphemeral ? null : bot.botId)}
                      className="rounded-[5px] px-1.5 py-0.5 font-mono text-[10px] text-muted-foreground hover:bg-[var(--s3,var(--accent))] hover:text-foreground"
                    >
                      +{bot.ephemeralSessions.length}
                    </button>
                  ) : null}
                </div>
                {showEphemeral ? (
                  <ul className="mt-0.5 flex flex-col gap-0.5 pl-7 text-[11px] text-muted-foreground">
                    {bot.ephemeralSessions.map((sess) => (
                      <li key={sess.sessionId} className="truncate py-0.5">
                        ↳ {sess.title}
                      </li>
                    ))}
                  </ul>
                ) : null}
              </div>
            );
          })}
        </section>

        <section data-testid="sidebar-group-rooms" className="flex flex-col gap-1">
          <div className="px-2 pt-1 text-[10px] font-bold tracking-[0.1em] text-muted-foreground uppercase">
            Rooms ({rooms.length})
          </div>
          {rooms.map((room) => {
            const isSelected = selectedView === "room" && activeRoom?.roomId === room.roomId;
            const chainMeta = ROOM_CHAIN_META[room.activeChainStatus];
            return (
              <button
                key={room.roomId}
                type="button"
                aria-current={isSelected ? "true" : undefined}
                onClick={() => {
                  setSelectedRoomId(room.roomId);
                  setSelectedView("room");
                }}
                className={`flex items-center justify-between gap-2 rounded-[9px] px-2 py-1.5 text-left text-[12.5px] transition-colors ${
                  isSelected
                    ? "bg-[var(--s2,var(--secondary))] font-semibold text-foreground shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line,var(--border))]"
                    : "text-muted-foreground hover:bg-[var(--s2,var(--secondary))]/60 hover:text-foreground"
                }`}
              >
                <span className="flex min-w-0 items-center gap-1.5">
                  <span
                    className="size-2 shrink-0 rounded-full"
                    style={{ background: TONE_VARS[chainMeta.tone] }}
                  />
                  <span className="truncate">{room.name}</span>
                </span>
                <span className="font-mono text-[10.5px] text-muted-foreground tabular-nums">
                  {room.memberCount}
                </span>
              </button>
            );
          })}
        </section>

        <section data-testid="sidebar-group-work" className="flex flex-col gap-1">
          <button
            type="button"
            aria-expanded={workExpanded}
            onClick={() => setWorkExpanded((prev) => !prev)}
            className="px-2 py-1 text-left text-[10px] font-bold tracking-[0.1em] text-muted-foreground uppercase hover:text-foreground"
          >
            Work {workExpanded ? "▾" : "▸"}
          </button>
          {workExpanded ? (
            <div data-testid="work-expanded-panel" className="flex flex-col gap-2 pl-2">
              <input
                type="search"
                aria-label="Work 공간 검색"
                placeholder="스튜디오·프로젝트 검색"
                value={workSearch}
                onChange={(event) => setWorkSearch(event.target.value)}
                className={AF_INPUT_CLASS}
              />
              <div>
                <div className="text-[10.5px] font-semibold text-muted-foreground">
                  Studios ({studios.length})
                </div>
                <ul data-testid="work-studios-list" className="mt-1 flex flex-col gap-0.5 text-xs">
                  {visibleStudios.map((studio) => (
                    <li
                      key={studio.id}
                      className="truncate rounded-[7px] px-1.5 py-0.5 text-foreground/90"
                    >
                      {studio.name}
                    </li>
                  ))}
                </ul>
              </div>
              <div>
                <div className="text-[10.5px] font-semibold text-muted-foreground">
                  Projects ({afProjects.length})
                </div>
                <ul data-testid="work-projects-list" className="mt-1 flex flex-col gap-0.5 text-xs">
                  {visibleProjects.map((project) => (
                    <li
                      key={project.id}
                      className="truncate rounded-[7px] px-1.5 py-0.5 text-foreground/90"
                    >
                      {project.name}
                    </li>
                  ))}
                </ul>
              </div>
            </div>
          ) : null}
        </section>
      </aside>

      <main
        className={`flex flex-col gap-3.5 p-4 ${inspectorOpen && activeBot ? "lg:col-span-5" : "lg:col-span-9"}`}
      >
        <div className="flex items-center justify-between gap-2 border-b border-[var(--line,var(--border))] pb-2.5">
          <div className="font-mono text-[10.5px] text-muted-foreground uppercase tracking-[0.08em]">
            {selectedView === "needs_you"
              ? "사람 승인 · 승인·질문 대기함"
              : selectedView === "room"
                ? `룸 · ${activeRoom?.name ?? ""}`
                : `봇 스레드 · ${activeBot?.name ?? ""}`}
          </div>
          <button
            type="button"
            data-testid="toggle-inspector-btn"
            onClick={() => setInspectorOpen((prev) => !prev)}
            className={`${AF_BTN_SECONDARY} px-2.5 py-1 text-[11px]`}
          >
            {inspectorOpen ? "Inspector 닫기" : "Inspector 열기"}
          </button>
        </div>

        {selectedView === "needs_you" ? (
          <section data-testid="needs-you-feed" className="flex flex-col gap-3">
            <div className="flex items-center justify-between gap-2">
              <h2 className="text-[15.5px] font-semibold tracking-tight text-foreground">
                Needs you ({needsYouCards.length})
              </h2>
              <ToneBadge tone={needsYouCards.length > 0 ? "needs" : "done"} glyph="needs">
                {needsYouCards.length > 0 ? "사람 승인" : "모두 처리됨"}
              </ToneBadge>
            </div>
            {needsYouCards.length === 0 ? (
              <div
                className={`${AF_SURFACE_WELL} flex flex-col items-center gap-2 px-4 py-8 text-center`}
              >
                <span style={{ color: TONE_VARS.done }}>
                  <StatusGlyph kind="done" className="size-5" />
                </span>
                <p className="text-xs font-medium text-foreground">
                  대기 중인 승인·질문·제어 요청 카드가 없습니다.
                </p>
              </div>
            ) : (
              needsYouCards.map((card) => (
                <BotCardView key={card.cardId} card={card} onDispatchTicket={onDispatchTicket} />
              ))
            )}
            <WorkBoardPanel
              projection={boardProjection}
              onLoadMore={handleBoardLoadMore}
              onSelectBot={selectBot}
            />
          </section>
        ) : null}

        {selectedView === "bot" && activeBot ? (
          <section data-testid="bot-thread-view" className="flex flex-col gap-3">
            <div className="flex flex-col gap-2 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3.5 py-3 shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <div className="flex min-w-0 items-center gap-3">
                  <BotCharacter
                    seed={`${activeBot.botId}:${activeBot.name}`}
                    state={deriveBotCharacterState(activeBot.status, activeBot.computerState)}
                    size={34}
                    ground="var(--s1, var(--card))"
                  />
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-2">
                      <h2 className="truncate text-[15.5px] font-semibold text-foreground">
                        {activeBot.name}
                      </h2>
                      {activeBotPackCopy?.packId && activeBotPackCopy.title !== activeBot.name ? (
                        <span
                          data-testid="bot-thread-localized-title"
                          className="truncate text-[11.5px] font-medium text-muted-foreground"
                        >
                          {activeBotPackCopy.title}
                        </span>
                      ) : null}
                    </div>
                    <p className="truncate text-xs text-muted-foreground">{activeBot.role}</p>
                  </div>
                </div>
                <div className="flex flex-wrap items-center gap-1.5">
                  <span data-testid="m4-guarantee-grade">
                    <ToneBadge tone="idle" glyph="shield">
                      {activeBot.guaranteeGrade?.labelKo ??
                        guaranteeGrade?.labelKo ??
                        "Grade D · 격리 수준 미확인"}
                    </ToneBadge>
                  </span>
                  <ToneBadge
                    tone={AUTONOMY_TONES[activeBot.autonomyLevel]}
                    glyph={activeBot.status === "paused" ? "paused" : "working"}
                  >
                    {AUTONOMY_MODE_MAP[activeBot.autonomyLevel].short} · {activeBot.status}
                  </ToneBadge>
                </div>
              </div>
              {activeBotPackCopy?.summary ? (
                <p
                  data-testid="bot-thread-description"
                  className="break-keep border-t border-[var(--line,var(--border))] pt-2 text-xs leading-[1.55] text-muted-foreground"
                >
                  {activeBotPackCopy.summary}
                </p>
              ) : null}
            </div>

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
                  style={toneSurfaceStyle("idle")}
                  className="flex flex-wrap items-center justify-between gap-2 rounded-[12px] px-3.5 py-2.5 text-xs"
                >
                  <div className="min-w-0 flex-1">
                    <div className="font-semibold text-foreground">
                      첫 대화 제안: {proposal.title}
                    </div>
                    <p className="mt-0.5 text-[11px] text-muted-foreground">{proposal.summaryKo}</p>
                  </div>
                  <button
                    type="button"
                    data-testid="first-chat-accept-btn"
                    disabled={estopActive}
                    onClick={() =>
                      onAcceptFirstChatProposal?.(activeBot.botId, proposal.templateId)
                    }
                    className={AF_BTN_ACTION}
                  >
                    일시 정지 루틴 추가
                  </button>
                </div>
              );
            })()}

            {activeBot.autonomyLevel === 0 ||
            activeBot.status === "paused" ||
            activeBot.routines.some((r) => r.precheckStatus === "paused") ? (
              <div
                data-testid="bot-setup-guidance"
                style={toneSurfaceStyle("needs")}
                className="flex flex-wrap items-center justify-between gap-2 rounded-[12px] px-3 py-2 text-xs"
              >
                <div className="flex min-w-0 items-center gap-2">
                  <span style={{ color: TONE_VARS.needs }} className="shrink-0">
                    <StatusGlyph kind="needs" className="size-4" />
                  </span>
                  <span className="font-semibold text-foreground">
                    {activeBot.autonomyLevel === 0
                      ? "항상 물어보기 모드로 시작했습니다"
                      : activeBot.status === "paused"
                        ? "봇이 일시 중지 상태입니다"
                        : "일시 중지된 루틴이 있습니다"}
                  </span>
                  {activeBot.autonomyLevel === 0 ? (
                    <span className="font-mono text-[10.5px] text-muted-foreground">
                      (안전 모드 추가)
                    </span>
                  ) : null}
                </div>
                <div className="flex flex-wrap items-center gap-1.5">
                  {activeBot.autonomyLevel === 0 && onAutonomyChange ? (
                    <button
                      type="button"
                      data-testid="bot-quick-enable-draft-btn"
                      disabled={estopActive}
                      onClick={() => onAutonomyChange(activeBot.botId, 1)}
                      className={AF_BTN_ACTION}
                    >
                      바로 질문·초안 실행 켜기
                    </button>
                  ) : null}
                  <button
                    type="button"
                    data-testid="bot-guidance-permissions-btn"
                    onClick={() => {
                      setInspectorOpen(true);
                      setInspectorTab("permissions");
                    }}
                    className={AF_BTN_SECONDARY}
                  >
                    권한 설정
                  </button>
                  {activeBot.routines.length > 0 ? (
                    <button
                      type="button"
                      data-testid="bot-guidance-routines-btn"
                      onClick={() => {
                        setInspectorOpen(true);
                        setInspectorTab("overview");
                        setRoutinesDisclosureOpen(true);
                      }}
                      className={AF_BTN_SECONDARY}
                    >
                      루틴 확인
                    </button>
                  ) : null}
                  {onToggleBotState ? (
                    <button
                      type="button"
                      data-testid="bot-guidance-toggle-state-btn"
                      onClick={() =>
                        onToggleBotState(
                          activeBot.botId,
                          activeBot.status === "paused" ? "active" : "paused",
                        )
                      }
                      className={AF_BTN_SECONDARY}
                    >
                      {activeBot.status === "paused" ? "Resume Bot" : "Pause Bot"}
                    </button>
                  ) : null}
                </div>
              </div>
            ) : null}

            {botHoldsScreen ? (
              <div
                data-testid="live-computer-banner"
                style={toneSurfaceStyle(activeComputerMeta?.tone ?? "running")}
                className="flex flex-col gap-3 rounded-[12px] p-3 text-xs"
              >
                <div className="flex flex-wrap items-center justify-between gap-2.5">
                  <div className="flex min-w-0 items-center gap-2.5">
                    <BotCharacter
                      seed={`${activeBot.botId}:${activeBot.name}`}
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
                          : `Live Computer · ${BOT_COMPUTER_STATES[mapComputerStateToFsm(activeBot.computerState)].labelKo}`}
                      </div>
                      <p className="mt-0.5 text-[11px] text-muted-foreground">
                        {activeBot.computerState === "human_control"
                          ? "프레임·DOM·키 입력·네트워크 본문 전송이 전면 차단됩니다."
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
                        ? "STREAM LIVE"
                        : mapComputerStateToFsm(activeBot.computerState)}
                    </ToneBadge>
                    <button
                      type="button"
                      data-testid="live-computer-toggle-btn"
                      aria-expanded={showLiveComputerPanel}
                      onClick={() => setLiveComputerOpen((prev) => !prev)}
                      className={AF_BTN_SECONDARY}
                    >
                      {showLiveComputerPanel ? "Live Computer 닫기" : "Live Computer"}
                    </button>
                  </div>
                </div>

                {showLiveComputerPanel ? (
                  <div
                    data-testid="live-computer-panel"
                    className="flex flex-col gap-3 border-t border-[var(--line,var(--border))] pt-3"
                  >
                    <div
                      style={toneSurfaceStyle(activeComputerMeta?.tone ?? "idle")}
                      className="flex flex-wrap items-center gap-3 rounded-[12px] p-3"
                    >
                      <BotCharacter
                        seed={`${activeBot.botId}:${activeBot.name}`}
                        state={deriveBotCharacterState(activeBot.status, activeBot.computerState)}
                        size={38}
                        ground="var(--s1, var(--card))"
                        testId="live-computer-bot-avatar"
                      />
                      <div className="min-w-0 flex-1">
                        <div
                          className="text-[12.5px] font-semibold"
                          style={{ color: TONE_VARS[activeComputerMeta?.tone ?? "idle"] }}
                        >
                          {activeBot.computerState === "human_control"
                            ? "입력 소유자: 사람 — 봇 관측 완전 차단"
                            : `제어 상태: ${activeBot.computerState}`}
                        </div>
                        <p className="mt-0.5 text-[11px] text-muted-foreground">
                          {activeBot.computerState === "human_control"
                            ? "프레임·DOM·키 입력·네트워크 본문 전송이 모두 차단됩니다. 캐릭터 눈가림으로 차단 상태를 표시합니다."
                            : "인계는 데스크톱 로컬 전용 · SafeEgressGuard 프록시 작동"}
                        </p>
                      </div>
                      <div className="flex flex-wrap gap-1.5">
                        <button
                          type="button"
                          onClick={() => onTakeControl?.(activeBot.botId)}
                          className={AF_BTN_ACTION}
                        >
                          Take control
                        </button>
                        <button
                          type="button"
                          onClick={() => onHandBackControl?.(activeBot.botId)}
                          className={AF_BTN_SECONDARY}
                        >
                          Hand back
                        </button>
                      </div>
                    </div>

                    <div
                      data-testid="live-computer-fsm-states"
                      className="flex flex-wrap items-center gap-1.5"
                    >
                      {BOT_COMPUTER_STATE_ORDER.map((fsmState) => {
                        const meta = BOT_COMPUTER_STATES[fsmState];
                        const isCurrent =
                          mapComputerStateToFsm(activeBot.computerState) === fsmState;
                        return (
                          <span
                            key={fsmState}
                            data-active={isCurrent ? "true" : "false"}
                            style={isCurrent ? tonePillStyle(meta.tone) : undefined}
                            className={`inline-flex items-center gap-1.5 rounded-full border px-2 py-0.5 font-mono text-[10px] ${
                              isCurrent
                                ? "border-transparent font-bold"
                                : "border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] text-muted-foreground"
                            }`}
                            title={meta.labelKo}
                          >
                            <span
                              className="size-1.5 rounded-full"
                              style={{ background: TONE_VARS[meta.tone] }}
                            />
                            <span>{fsmState}</span>
                          </span>
                        );
                      })}
                    </div>

                    {liveComputerFrame && liveComputerFrame.botId === activeBot.botId ? (
                      <div
                        data-testid="live-computer-frame-panel"
                        className="overflow-hidden rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))]"
                      >
                        <div className="flex items-center justify-between gap-2 border-b border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-3 py-2 font-mono text-[11px] text-muted-foreground">
                          <span className="flex min-w-0 items-center gap-1.5">
                            <StatusGlyph kind="lock" className="size-3.5 shrink-0" />
                            <span className="truncate text-foreground">
                              {liveComputerFrame.url ?? "about:blank"}
                            </span>
                          </span>
                          <span className="shrink-0 rounded-full border border-[var(--line-2,var(--border))] bg-[var(--sunk,var(--panel))] px-2 py-0.5 text-[10px]">
                            {liveComputerFrame.arbiterOwner
                              ? `owner:${liveComputerFrame.arbiterOwner}`
                              : "frame"}
                          </span>
                        </div>
                        <div className="p-2.5">
                          {liveComputerFrame.previewUrl ? (
                            <img
                              src={liveComputerFrame.previewUrl}
                              alt={`Live computer frame for ${activeBot.name}`}
                              className="max-h-48 w-full rounded-[8px] border border-[var(--line,var(--border))] object-contain"
                            />
                          ) : (
                            <div className="rounded-[8px] border border-dashed border-[var(--line-2,var(--border))] px-3 py-5 text-center font-mono text-[11px] text-muted-foreground">
                              {liveComputerFrame.redacted
                                ? "HUMAN CONTROL / REDACTED FRAME"
                                : `Frame #${liveComputerFrame.seq ?? 0}`}
                            </div>
                          )}
                        </div>
                      </div>
                    ) : null}

                    <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                      <div className={`${AF_SURFACE_WELL} p-2.5`}>
                        <p className="mb-1.5 text-[10px] font-bold tracking-[0.08em] text-muted-foreground uppercase">
                          제어권 상태
                        </p>
                        <div className="flex flex-col gap-1">
                          {ARBITER_OWNERS.map((item) => {
                            const isCurrent = activeArbiterOwner === item.id;
                            return (
                              <div key={item.id} className="flex items-center gap-2 text-[11px]">
                                <span
                                  className="size-2 shrink-0 rounded-full"
                                  style={{
                                    background: TONE_VARS[item.tone],
                                    opacity: isCurrent ? 1 : 0.3,
                                  }}
                                />
                                <span
                                  className={`font-mono ${isCurrent ? "font-bold text-foreground" : "text-muted-foreground"}`}
                                >
                                  {item.id}
                                </span>
                                <span className="truncate text-[10px] text-muted-foreground">
                                  {item.note}
                                </span>
                              </div>
                            );
                          })}
                        </div>
                      </div>

                      <div className={`${AF_SURFACE_WELL} p-2.5`}>
                        <p className="mb-1.5 text-[10px] font-bold tracking-[0.08em] text-muted-foreground uppercase">
                          차단 대응 단계 (W0–W5)
                        </p>
                        <div className="flex flex-col gap-1">
                          {WALL_STAGES.map((stage) => {
                            const highlight =
                              activeBot.computerState === "wall_wait" && stage.code === "W4";
                            return (
                              <div
                                key={stage.code}
                                className="flex items-center gap-1.5 text-[11px]"
                              >
                                <span className="rounded-[5px] border border-[var(--line-2,var(--border))] bg-[var(--s2,var(--secondary))] px-1 py-px font-mono text-[9.5px] text-muted-foreground">
                                  {stage.code}
                                </span>
                                <span
                                  className={
                                    highlight
                                      ? "font-semibold text-foreground"
                                      : "text-muted-foreground"
                                  }
                                >
                                  {stage.label}
                                </span>
                              </div>
                            );
                          })}
                        </div>
                      </div>
                    </div>
                  </div>
                ) : null}
              </div>
            ) : null}

            <div
              data-testid="bot-runs-list"
              className="flex flex-col gap-2 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3.5 shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]"
            >
              <div className="flex items-center justify-between gap-2">
                <h3 className="text-xs font-semibold text-foreground">대화 · 실행 기록</h3>
                <span className="font-mono text-[10.5px] text-muted-foreground tabular-nums">
                  {botRuns.length}
                </span>
              </div>
              {botRuns.length === 0 ? (
                <p
                  className={`${AF_SURFACE_WELL} px-3 py-4 text-center text-xs text-muted-foreground`}
                >
                  아직 실행 기록이 없습니다.
                </p>
              ) : (
                <ul className={`${AF_SURFACE_WELL} divide-y divide-[var(--line,var(--border))]`}>
                  {botRuns.map((run) => {
                    const meta = mapRunStateTone(run.state);
                    return (
                      <li
                        key={run.runId}
                        data-testid={`bot-run-item-${run.runId}`}
                        className="flex flex-col gap-1.5 p-3 text-xs"
                      >
                        <div className="flex items-start justify-between gap-2">
                          <span className="min-w-0 flex-1 font-medium break-words text-foreground">
                            {run.prompt}
                          </span>
                          <ToneBadge tone={meta.tone} glyph={meta.glyph}>
                            {run.state}
                          </ToneBadge>
                        </div>
                        {run.summary ? (
                          <p className="text-[11.5px] break-words text-muted-foreground">
                            {run.summary}
                          </p>
                        ) : null}
                      </li>
                    );
                  })}
                </ul>
              )}
            </div>

            <form
              data-testid="bot-run-form"
              onSubmit={handleDirectRunSubmit}
              className="flex flex-col rounded-[16px] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] shadow-[var(--lift-2,inset_0_1px_0_oklch(1_0_0/9%),0_4px_12px_-2px_oklch(0_0_0/36%))] transition-[border-color,box-shadow] focus-within:border-[color-mix(in_oklch,var(--fg,var(--foreground))_28%,transparent)] focus-within:shadow-[0_0_0_3px_color-mix(in_oklch,var(--ring)_22%,transparent),var(--lift-2,inset_0_1px_0_oklch(1_0_0/9%),0_4px_12px_-2px_oklch(0_0_0/36%))]"
            >
              <div className="flex items-center justify-between gap-2 px-3.5 pt-3 pb-2">
                <div className="flex items-center gap-2">
                  <p className="text-xs font-semibold text-foreground">메시지 · 작업 요청</p>
                  <button
                    type="button"
                    data-testid="bot-run-slash-trigger-btn"
                    disabled={runPromptInputDisabled}
                    onClick={handleOpenSlashMenu}
                    className="inline-flex items-center gap-1 rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2 py-0.5 font-mono text-[10.5px] font-medium text-muted-foreground transition-colors hover:text-foreground disabled:opacity-50"
                  >
                    / 스킬
                  </button>
                  {runPrompt.length > 0 ? (
                    <button
                      type="button"
                      data-testid="bot-run-clear-btn"
                      disabled={runPromptInputDisabled}
                      onClick={() => {
                        clearRunPromptInput();
                        schedulePromptSelection("", 0);
                      }}
                      className="inline-flex items-center rounded-full border border-[var(--line,var(--border))] bg-transparent px-2 py-0.5 text-[10.5px] font-medium text-muted-foreground transition-colors hover:text-foreground disabled:opacity-50"
                    >
                      {t("bots.workspace.clearPrompt")}
                    </button>
                  ) : null}
                </div>
                {estopActive ? (
                  <ToneBadge tone="failed" glyph="lock">
                    E-STOP 활성
                  </ToneBadge>
                ) : activeBot.status === "paused" ? (
                  <ToneBadge tone="refusal" glyph="paused">
                    일시 중지됨
                  </ToneBadge>
                ) : null}
              </div>
              {botRuns.length === 0 &&
              activeBotPackCopy &&
              activeBotPackCopy.starters.length > 0 ? (
                <div
                  data-testid="bot-starter-chips"
                  className="flex flex-col gap-1.5 px-3.5 pb-2.5"
                >
                  <p className="text-[10.5px] font-medium text-muted-foreground">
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
                          className={`break-keep rounded-full border px-2.5 py-1 text-left text-[11px] transition-colors disabled:opacity-45 ${
                            isActiveStarter
                              ? "border-[var(--line-2,var(--ring))] bg-[var(--s3,var(--accent))] font-medium text-foreground"
                              : "border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] text-foreground/90 hover:border-[var(--line-2,var(--border))] hover:bg-[var(--s3,var(--accent))]"
                          }`}
                        >
                          {starter}
                        </button>
                      );
                    })}
                  </div>
                </div>
              ) : null}
              <div className="px-3.5">
                <div className="relative w-full">
                  {slashMenuOpen && (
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
                  <span role="status" className="sr-only">
                    {suggestionStatus(slashMenuOpen, false, slashSuggestions.length, slashTrigger)}
                  </span>
                  <textarea
                    ref={runPromptRef}
                    aria-label="봇 실행 프롬프트"
                    data-testid="bot-run-prompt-input"
                    role="combobox"
                    aria-autocomplete="list"
                    aria-expanded={slashMenuOpen}
                    aria-controls={slashMenuOpen ? slashListId : undefined}
                    aria-activedescendant={
                      slashMenuOpen && activeSlashItem
                        ? suggestionOptionId(slashListId, activeSlashItem)
                        : undefined
                    }
                    rows={4}
                    value={runPrompt}
                    onChange={(event) => {
                      if (selectionRafRef.current !== null) {
                        cancelAnimationFrame(selectionRafRef.current);
                        selectionRafRef.current = null;
                      }
                      promptDirtyBotIdRef.current = activeBotId;
                      autoFilledPromptRef.current = null;
                      const nextValue = event.target.value;
                      setRunPrompt(nextValue);
                      setRunPromptCaret(event.target.selectionStart ?? nextValue.length);
                      if (!nextValue.startsWith("/") || (nextValue === "/" && runPrompt !== "/")) {
                        setSlashDismissedAt(null);
                      }
                    }}
                    onSelect={(event) =>
                      setRunPromptCaret(event.currentTarget.selectionStart ?? runPrompt.length)
                    }
                    onKeyDown={handleRunPromptKeyDown}
                    disabled={runPromptInputDisabled}
                    placeholder={
                      activeBot.status === "paused"
                        ? "봇이 일시 중지되었습니다. /resume 으로 다시 활성화할 수 있습니다."
                        : "봇에게 지시할 작업이나 질문을 입력하세요... (/ 로 명령·스킬 호출)"
                    }
                    className="block min-h-[104px] max-h-64 w-full resize-y rounded-[11px] border border-[var(--line-2,var(--input))] bg-[var(--sunk,var(--panel))] px-3.5 py-2.5 text-[13.5px] leading-relaxed text-foreground placeholder:text-muted-foreground/70 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--ring)] disabled:opacity-45"
                  />
                </div>
              </div>
              <div className="mt-2.5 flex flex-wrap items-center justify-end gap-2 rounded-b-[15px] border-t border-[var(--line,var(--border))] bg-[var(--sunk,var(--muted))]/35 px-3.5 py-2.5">
                {afProjects.length > 0 ? (
                  <select
                    aria-label="실행 연결 af 프로젝트 (선택)"
                    data-testid="bot-run-project-select"
                    value={effectiveRunProjectId}
                    onChange={(event) => setRunProjectId(event.target.value)}
                    disabled={runPromptDisabled}
                    className={`${AF_INPUT_CLASS} min-w-0 flex-1`}
                  >
                    <option value="">프로젝트 선택 안 함 (봇 단독 실행)</option>
                    {afProjects.map((project) => (
                      <option key={project.id} value={project.id}>
                        {project.name}
                      </option>
                    ))}
                  </select>
                ) : null}
                <button
                  type="submit"
                  data-testid="bot-run-submit-btn"
                  disabled={
                    estopActive ||
                    runBusy ||
                    !runPrompt.trim() ||
                    (activeBot.status === "paused" && !isPausedAllowedLocalCommand(runPrompt))
                  }
                  className={AF_BTN_ACTION}
                >
                  {runBusy ? "실행 중..." : "실행 요청"}
                </button>
              </div>
            </form>

            {localCommandView?.botId === activeBot.botId && localCommandView.kind === "status" ? (
              <div
                data-testid="bot-status-summary-panel"
                className="flex flex-col gap-2 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3 text-xs"
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="font-semibold text-foreground">
                    봇 상태 요약 · {activeBot.name}
                  </span>
                  <button
                    type="button"
                    onClick={() => setLocalCommandView(null)}
                    className={AF_BTN_SECONDARY}
                  >
                    닫기
                  </button>
                </div>
                <div className="flex flex-wrap gap-3 text-[11px] text-muted-foreground">
                  <span>상태: {activeBot.status}</span>
                  <span>실행 권한: {AUTONOMY_MODE_MAP[activeBot.autonomyLevel].title}</span>
                  <span>최근 실행: {botRuns.length}건</span>
                  {botRuns[0]?.summary ? <span>최근 요약: {botRuns[0].summary}</span> : null}
                </div>
              </div>
            ) : null}

            {localCommandView?.botId === activeBot.botId && localCommandView.kind === "skills" ? (
              <div
                data-testid="bot-skills-panel"
                className="flex flex-col gap-2 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3 text-xs"
              >
                <div className="flex items-center justify-between gap-2">
                  <span className="font-semibold text-foreground">
                    사용 가능한 스킬 ({availableBotSkills.length})
                  </span>
                  <button
                    type="button"
                    onClick={() => setLocalCommandView(null)}
                    className={AF_BTN_SECONDARY}
                  >
                    닫기
                  </button>
                </div>
                <ul className="flex flex-col gap-1.5">
                  {availableBotSkills.map((skill) => {
                    const insertPrefix = skill.name.startsWith("skill:")
                      ? `/${skill.name} `
                      : `/skill:${skill.name} `;
                    return (
                      <li
                        key={skill.name}
                        className="flex items-center justify-between gap-2 rounded-[8px] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2.5 py-1.5"
                      >
                        <div className="min-w-0 flex-1">
                          <div className="font-mono text-[11.5px] font-semibold text-foreground">
                            {insertPrefix.trim()}
                          </div>
                          {skill.description ? (
                            <p className="truncate text-[11px] text-muted-foreground">
                              {skill.description}
                            </p>
                          ) : null}
                        </div>
                        <button
                          type="button"
                          disabled={runPromptInputDisabled}
                          onClick={() => {
                            setRunPrompt(insertPrefix);
                            setRunPromptCaret(insertPrefix.length);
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

            {activeBotCards.length > 0
              ? activeBotCards.map((card) => (
                  <BotCardView key={card.cardId} card={card} onDispatchTicket={onDispatchTicket} />
                ))
              : null}
          </section>
        ) : null}

        {selectedView === "room" && activeRoom ? (
          <section data-testid="room-thread-view" className="flex flex-col gap-3">
            <header className="flex flex-wrap items-center justify-between gap-2 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3.5 shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]">
              <div>
                <h2 className="text-[15.5px] font-semibold text-foreground">{activeRoom.name}</h2>
                <p className="mt-0.5 font-mono text-[11px] text-muted-foreground">
                  참여 봇 {activeRoom.memberCount}명 · 체인 상태: {activeRoom.activeChainStatus}
                </p>
              </div>
              <div className="flex flex-wrap items-center gap-1.5">
                <ToneBadge
                  tone={ROOM_CHAIN_META[activeRoom.activeChainStatus].tone}
                  glyph={ROOM_CHAIN_META[activeRoom.activeChainStatus].glyph}
                >
                  {ROOM_CHAIN_META[activeRoom.activeChainStatus].label}
                </ToneBadge>
                <ToneBadge tone="taint" glyph="alert" testId="room-taint-indicator">
                  {activeRoom.activeChainStatus === "halted_loop"
                    ? "외부 입력 감지 · 확인 필수"
                    : "단조 오염 추적 · 직접 실행 가능"}
                </ToneBadge>
              </div>
            </header>

            <div
              data-testid="room-fsm-states"
              className="flex flex-wrap items-center gap-1.5 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2"
            >
              {ROOM_STATE_ORDER.map((roomState) => {
                const meta = ROOM_STATES[roomState];
                const isCurrent = mapRoomStatusToFsm(activeRoom.activeChainStatus) === roomState;
                return (
                  <span
                    key={roomState}
                    data-active={isCurrent ? "true" : "false"}
                    style={isCurrent ? tonePillStyle(meta.tone) : undefined}
                    className={`inline-flex items-center gap-1.5 rounded-full border px-2 py-0.5 font-mono text-[10px] ${
                      isCurrent
                        ? "border-transparent font-bold"
                        : "border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] text-muted-foreground"
                    }`}
                    title={meta.labelKo}
                  >
                    <span
                      className="size-1.5 rounded-full"
                      style={{ background: TONE_VARS[meta.tone] }}
                    />
                    <span>{roomState}</span>
                  </span>
                );
              })}
            </div>

            {activeRoom.activeChainStatus === "halted_loop" ? (
              <div style={toneSurfaceStyle("taint")} className="rounded-[12px] p-3.5 text-xs">
                <p
                  className="flex items-center gap-1.5 font-semibold"
                  style={{ color: TONE_VARS.taint }}
                >
                  <StatusGlyph kind="alert" className="size-4" />
                  <span>taint=1 전파 · 승인 상한 제한됨</span>
                </p>
                <p className="mt-1 text-foreground/80">
                  외부 입력 또는 루프 한계 감지로 체인이 중단되었습니다. 모든 외부 발송과 코딩
                  위임은 실행 전 반드시 사람에게 묻습니다.
                </p>
              </div>
            ) : null}

            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <div
                data-testid="room-anti-loop-banner"
                className="rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3"
              >
                <p className="mb-2 text-[10px] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                  무한 반복 방지 ({ANTI_LOOP_CONDITIONS.length}대 조건)
                </p>
                <dl className="kv text-[11px]">
                  {ANTI_LOOP_CONDITIONS.map((cond) => (
                    <div key={cond.id} className="contents">
                      <dt className="text-muted-foreground" title={cond.descriptionKo}>
                        {cond.label}
                      </dt>
                      <dd className="font-mono text-foreground">
                        {cond.id === "duplicate_edge" &&
                        activeRoom.activeChainStatus === "halted_loop"
                          ? "HALTED"
                          : cond.limit}
                      </dd>
                    </div>
                  ))}
                </dl>
              </div>

              <div className="rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-3">
                <p className="mb-2 text-[10px] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                  보안 실행 기록
                </p>
                <dl className="kv text-[11px]">
                  <dt className="text-muted-foreground">room_id</dt>
                  <dd className="truncate font-mono text-foreground">{activeRoom.roomId}</dd>
                  <dt className="text-muted-foreground">root_principal</dt>
                  <dd className="font-mono text-foreground">owner</dd>
                  <dt className="text-muted-foreground">taint</dt>
                  <dd className="font-mono text-foreground">단조 증가</dd>
                  <dt className="text-muted-foreground">유효 권한</dt>
                  <dd className="font-mono text-foreground">min(bot.L, ceiling)</dd>
                  <dt className="text-muted-foreground">status</dt>
                  <dd className="font-mono text-foreground">{activeRoom.activeChainStatus}</dd>
                </dl>
              </div>
            </div>

            {afProjects.length > 0 ? (
              <div
                data-testid="room-af-delegation-link"
                className="flex flex-wrap items-center justify-between gap-2 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-3.5 py-2.5 text-xs"
              >
                <div className="min-w-0 flex-1">
                  <div className="font-semibold text-foreground">
                    연결된 af 코딩 위임 · {afProjects[0]?.name}
                  </div>
                  <p className="mt-0.5 font-mono text-[10.5px] text-muted-foreground">
                    여기에는 승인·머지 실행 버튼이 없습니다.
                  </p>
                </div>
                <a
                  href={`/projects/${encodeURIComponent(afProjects[0]?.id ?? "")}`}
                  className="inline-flex shrink-0 items-center gap-1 text-xs font-semibold underline underline-offset-2"
                  style={{ color: TONE_VARS.human }}
                >
                  af 워크플로에서 열기
                </a>
              </div>
            ) : null}

            <div
              className={`${AF_SURFACE_WELL} px-3 py-2 font-mono text-[10.5px] text-muted-foreground`}
            >
              수신 봇은 송신 봇의 capability를 상속하지 않습니다 · 순차 handoff 전용 · 오너 메시지
              도착 시 현재 턴 안전 반납
            </div>
          </section>
        ) : null}
      </main>

      {inspectorOpen && activeBot ? (
        <section
          aria-label="Bot Inspector"
          data-testid="bot-inspector"
          className="flex flex-col gap-3 border-t border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-4 lg:col-span-4 lg:border-t-0 lg:border-l"
        >
          <div
            role="tablist"
            aria-label="Inspector tabs"
            className="grid grid-cols-3 items-center gap-1 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-1"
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
                  className={`rounded-[8px] px-2.5 py-1.5 text-[11.5px] font-semibold transition-colors ${
                    active
                      ? "bg-[var(--s2,var(--secondary))] text-foreground shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line,var(--border))]"
                      : "text-muted-foreground hover:text-foreground"
                  }`}
                >
                  {tab.label}
                </button>
              );
            })}
          </div>

          <div
            data-testid={`inspector-panel-${inspectorTab}`}
            className="flex flex-col gap-3 text-xs text-foreground"
          >
            {inspectorTab === "overview" ? (
              <div className="flex flex-col gap-2.5">
                <div className="flex items-center gap-3 rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] p-3 shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]">
                  <BotCharacter
                    seed={`${activeBot.botId}:${activeBot.name}`}
                    state={deriveBotCharacterState(activeBot.status, activeBot.computerState)}
                    size={38}
                    ground="var(--s2, var(--secondary))"
                    testId="inspector-bot-avatar"
                  />
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-[13.5px] font-semibold text-foreground">
                      {activeBot.name}
                    </div>
                    {activeBotPackCopy?.packId && activeBotPackCopy.title !== activeBot.name ? (
                      <div
                        data-testid="inspector-bot-localized-title"
                        className="truncate text-[11px] font-medium text-muted-foreground"
                      >
                        {activeBotPackCopy.title}
                      </div>
                    ) : null}
                    <div className="truncate text-[11.5px] text-muted-foreground">
                      역할: {activeBot.role}
                    </div>
                  </div>
                </div>

                {activeBotPackCopy?.summary ? (
                  <div
                    data-testid="inspector-bot-description"
                    className="rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3"
                  >
                    <p className="mb-1 text-[10px] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                      {t("bots.workspace.descriptionLabel")}
                    </p>
                    <p className="break-keep text-[11.5px] leading-[1.55] text-foreground/90">
                      {activeBotPackCopy.summary}
                    </p>
                  </div>
                ) : null}

                <div className="rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] p-3">
                  <p className="mb-2 flex items-center gap-1.5 text-[10px] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                    <StatusGlyph kind="shield" className="size-3.5" />
                    <span>요약</span>
                  </p>
                  <dl className="kv text-[11px]">
                    <dt className="font-semibold text-muted-foreground">상태</dt>
                    <dd className="font-mono text-foreground">{activeBot.status}</dd>
                    <dt className="font-semibold text-muted-foreground">실행 권한</dt>
                    <dd className="text-foreground">
                      {AUTONOMY_MODE_MAP[activeBot.autonomyLevel].title}
                    </dd>
                    <dt className="font-semibold text-muted-foreground">모델/하네스</dt>
                    <dd className="font-mono break-all text-foreground">
                      {activeBot.modelLabel} · {activeBot.harnessLabel}
                    </dd>
                  </dl>
                </div>

                <details
                  open={routinesDisclosureOpen}
                  onToggle={(event) => setRoutinesDisclosureOpen(event.currentTarget.open)}
                  data-testid="inspector-disclosure-routines"
                  className="rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2"
                >
                  <summary className="flex cursor-pointer list-none items-center justify-between gap-2 text-[11.5px] font-semibold text-foreground">
                    <span>Routines</span>
                    <span className="font-mono text-[10.5px] text-muted-foreground tabular-nums">
                      {activeBot.routines.length}
                    </span>
                  </summary>
                  <div data-testid="inspector-panel-routines" className="mt-2.5">
                    <RoutineEditor
                      botId={activeBot.botId}
                      routines={activeBot.routines}
                      estopActive={estopActive}
                      onToggleRoutine={(routineId, paused) =>
                        onToggleRoutine?.(activeBot.botId, routineId, paused)
                      }
                      onRoutineSaved={onRefreshWorkspace}
                    />
                  </div>
                </details>

                <details
                  data-testid="inspector-disclosure-memory"
                  className="rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2"
                >
                  <summary className="flex cursor-pointer list-none items-center justify-between gap-2 text-[11.5px] font-semibold text-foreground">
                    <span>Memory Notes</span>
                    <span className="font-mono text-[10.5px] text-muted-foreground tabular-nums">
                      {activeBot.memoryNotes.length}
                    </span>
                  </summary>
                  <ul
                    className={`${AF_SURFACE_LIST} mt-2.5 divide-y divide-[var(--line,var(--border))]`}
                  >
                    {activeBot.memoryNotes.length === 0 ? (
                      <li className="p-3 text-center text-muted-foreground">
                        저장된 메모리 노트가 없습니다.
                      </li>
                    ) : (
                      activeBot.memoryNotes.map((note) => {
                        const statusTone: ToneKey =
                          note.status === "quarantined"
                            ? "taint"
                            : note.status === "pending"
                              ? "needs"
                              : "done";
                        return (
                          <li key={note.noteId} className="flex flex-col gap-1 p-3">
                            <div className="flex items-center justify-between gap-2">
                              <span className="font-semibold text-foreground">{note.title}</span>
                              <ToneBadge tone={statusTone}>{note.status}</ToneBadge>
                            </div>
                            <div className="font-mono text-[10.5px] text-muted-foreground">
                              출처: {note.provenance} · 상태: {note.status}
                              {note.expiresAt ? ` · 만료: ${note.expiresAt}` : ""}
                            </div>
                          </li>
                        );
                      })
                    )}
                  </ul>
                </details>

                <details
                  data-testid="inspector-disclosure-library"
                  className="rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2"
                >
                  <summary className="flex cursor-pointer list-none items-center justify-between gap-2 text-[11.5px] font-semibold text-foreground">
                    <span>Library / Vault</span>
                    <span className="font-mono text-[10.5px] text-muted-foreground tabular-nums">
                      {activeBot.deliverables.length + activeBot.vaultCredentialRefs.length}
                    </span>
                  </summary>
                  <div className="mt-2.5 flex flex-col gap-2.5">
                    <div className={`${AF_SURFACE_WELL} p-2.5`}>
                      <p className="mb-1.5 text-[10px] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                        Deliverables
                      </p>
                      {activeBot.deliverables.length === 0 ? (
                        <p className="text-[11px] text-muted-foreground">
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
                                <span className="truncate font-mono text-[11px] text-foreground">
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
                        <span className="text-[10px] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                          Vault 자격 증명 참조 (평문 비노출)
                        </span>
                        <ToneBadge tone="refusal" glyph="lock">
                          참조 전용
                        </ToneBadge>
                      </div>
                      {activeBot.vaultCredentialRefs.length === 0 ? (
                        <p className="text-[11px] text-muted-foreground">
                          연결된 자격 증명 참조가 없습니다.
                        </p>
                      ) : (
                        <ul className="flex flex-col gap-1 font-mono text-[11px]">
                          {activeBot.vaultCredentialRefs.map((ref) => (
                            <li key={ref.refId} className="truncate text-foreground/90">
                              {ref.label} · {ref.scopeHost} ({ref.refId})
                            </li>
                          ))}
                        </ul>
                      )}
                    </div>
                  </div>
                </details>

                <details
                  data-testid="inspector-disclosure-usage"
                  className="rounded-[12px] border border-[var(--line,var(--border))] bg-[var(--sunk,var(--panel))] px-3 py-2"
                >
                  <summary className="flex cursor-pointer list-none items-center justify-between gap-2 text-[11.5px] font-semibold text-foreground">
                    <span>Usage</span>
                    <span className="font-mono text-[10.5px] text-muted-foreground tabular-nums">
                      ${activeBot.usageSummary.costUsd24h.toFixed(2)}
                    </span>
                  </summary>
                  <div className="mt-2.5 flex flex-col gap-2.5">
                    <div className="grid grid-cols-2 gap-2">
                      <div className={`${AF_SURFACE_WELL} p-2.5`}>
                        <div className="text-[10px] font-semibold tracking-[0.07em] text-muted-foreground uppercase">
                          24시간 토큰
                        </div>
                        <div className="mt-1 font-mono text-[18px] font-bold tracking-tight text-foreground tabular-nums">
                          {activeBot.usageSummary.tokens24h}
                        </div>
                      </div>
                      <div className={`${AF_SURFACE_WELL} p-2.5`}>
                        <div className="text-[10px] font-semibold tracking-[0.07em] text-muted-foreground uppercase">
                          24시간 추정 비용
                        </div>
                        <div className="mt-1 font-mono text-[18px] font-bold tracking-tight text-foreground tabular-nums">
                          ${activeBot.usageSummary.costUsd24h.toFixed(2)}
                        </div>
                      </div>
                    </div>
                    {activeBot.usageSummary.detectorAlert ? (
                      <div
                        style={toneSurfaceStyle("needs")}
                        className="rounded-[10px] p-2.5 text-xs font-medium"
                      >
                        <span style={{ color: TONE_VARS.needs }}>
                          {activeBot.usageSummary.detectorAlert}
                        </span>
                      </div>
                    ) : null}
                  </div>
                </details>

                <BotRoutingPanel
                  key={activeBot.botId}
                  botId={activeBot.botId}
                  estopActive={estopActive}
                />

                <DiagnosticsDrawer bot={activeBot} />

                {onToggleBotState || onDeleteBot ? (
                  <div className="flex flex-wrap gap-2 pt-0.5">
                    {onToggleBotState ? (
                      <button
                        type="button"
                        data-testid="inspector-toggle-bot-state"
                        onClick={() =>
                          onToggleBotState(
                            activeBot.botId,
                            activeBot.status === "paused" ? "active" : "paused",
                          )
                        }
                        className={AF_BTN_SECONDARY}
                      >
                        {activeBot.status === "paused" ? "Resume Bot" : "Pause Bot"}
                      </button>
                    ) : null}
                    {onDeleteBot ? (
                      <button
                        type="button"
                        data-testid="inspector-archive-bot"
                        onClick={() => onDeleteBot(activeBot.botId)}
                        className={AF_BTN_DANGER}
                      >
                        Archive Bot
                      </button>
                    ) : null}
                  </div>
                ) : null}
              </div>
            ) : null}

            {inspectorTab === "permissions" ? (
              <div className="flex flex-col gap-3">
                <div className={`${AF_SURFACE_WELL} flex flex-col gap-2.5 p-3`}>
                  <div>
                    <p className="text-[13px] font-semibold text-foreground">
                      {AUTONOMY_MODE_MAP[activeBot.autonomyLevel].title}
                    </p>
                    <p className="mt-0.5 text-[11px] text-muted-foreground">
                      {AUTONOMY_MODE_MAP[activeBot.autonomyLevel].description}
                    </p>
                  </div>
                  <div
                    data-testid="autonomy-level-bar"
                    className="grid grid-cols-4 gap-1 rounded-[10px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-1"
                  >
                    {AUTONOMY_MODES.map((mode) => {
                      const active = activeBot.autonomyLevel === mode.level;
                      return (
                        <button
                          key={mode.level}
                          type="button"
                          disabled={estopActive}
                          aria-pressed={active}
                          onClick={() => onAutonomyChange?.(activeBot.botId, mode.level)}
                          className={`rounded-[7px] px-1.5 py-1 text-center text-[10.5px] font-semibold transition-colors ${
                            active
                              ? "bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))]"
                              : "text-muted-foreground hover:text-foreground"
                          }`}
                        >
                          {mode.short}
                        </button>
                      );
                    })}
                  </div>
                  <label className="flex flex-col gap-2">
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-[11px] font-semibold text-muted-foreground">
                        권한 수준
                      </span>
                      <span className="font-mono text-[10.5px] text-muted-foreground">
                        {AUTONOMY_MODE_MAP[activeBot.autonomyLevel].badge}
                      </span>
                    </div>
                    <input
                      type="range"
                      min={0}
                      max={3}
                      step={1}
                      aria-label="Autonomy level"
                      value={activeBot.autonomyLevel}
                      onChange={(event) => {
                        const next = Number(event.target.value) as 0 | 1 | 2 | 3;
                        onAutonomyChange?.(activeBot.botId, next);
                      }}
                      className="w-full accent-[var(--action,var(--foreground))]"
                    />
                  </label>
                  <div className="grid grid-cols-1 gap-1.5">
                    {AUTONOMY_MODES.map((mode) => {
                      const selected = activeBot.autonomyLevel === mode.level;
                      return (
                        <button
                          key={mode.level}
                          type="button"
                          data-testid={`autonomy-mode-btn-${mode.level}`}
                          disabled={estopActive}
                          onClick={() => onAutonomyChange?.(activeBot.botId, mode.level)}
                          className={`flex flex-col gap-0.5 rounded-[10px] border px-2.5 py-2 text-left transition-colors ${
                            selected
                              ? "border-[var(--action,var(--foreground))] bg-[var(--s2,var(--secondary))] text-foreground"
                              : "border-[var(--line,var(--border))] bg-transparent text-muted-foreground hover:text-foreground"
                          }`}
                        >
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-[11.5px] font-semibold text-foreground">
                              {mode.title}
                            </span>
                            <span className="font-mono text-[10px] text-muted-foreground">
                              {mode.badge}
                            </span>
                          </div>
                          <span className="text-[10.5px] leading-[1.4] text-muted-foreground">
                            {mode.description}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </div>

                {activeBot.guards.length > 0 ? (
                  <div className={`${AF_SURFACE_WELL} p-3`}>
                    <p className="mb-2 text-[10px] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                      Action Guards
                    </p>
                    <ul className="flex flex-col gap-1.5">
                      {activeBot.guards.map((g) => (
                        <li
                          key={g.actionClass}
                          className="flex items-center justify-between font-mono text-[11px]"
                        >
                          <span className="text-foreground">{g.actionClass}</span>
                          <span className="rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2 py-0.5 text-[10px] text-muted-foreground">
                            {g.mode}
                          </span>
                        </li>
                      ))}
                    </ul>
                  </div>
                ) : null}

                {activeBot.capabilities.length > 0 ? (
                  <div className={`${AF_SURFACE_WELL} p-3`}>
                    <p className="mb-2 text-[10px] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                      Capabilities
                    </p>
                    <ul className="flex flex-col gap-1.5">
                      {activeBot.capabilities.map((cap) => (
                        <li
                          key={cap.capability}
                          className="flex items-center justify-between font-mono text-[11px]"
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

                <p className="px-1 text-[10.5px] text-muted-foreground">
                  권한 변경은 데스크톱 로컬 전용이며 코딩 중단은 af abort로만 수행합니다.
                </p>
              </div>
            ) : null}

            {inspectorTab === "history" ? (
              <div className="flex flex-col gap-3">
                <div className={`${AF_SURFACE_WELL} p-3`}>
                  <div className="mb-2 flex items-center justify-between gap-2">
                    <span className="text-[10px] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                      최근 실행 ({botRuns.length})
                    </span>
                  </div>
                  {botRuns.length === 0 ? (
                    <p className="py-2 text-center text-[11px] text-muted-foreground">
                      아직 실행 기록이 없습니다.
                    </p>
                  ) : (
                    <ul className="flex flex-col gap-2">
                      {botRuns.map((run) => {
                        const meta = mapRunStateTone(run.state);
                        return (
                          <li
                            key={run.runId}
                            className="flex flex-col gap-1 rounded-[9px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-2.5"
                          >
                            <div className="flex items-center justify-between gap-2">
                              <span className="truncate font-medium text-foreground">
                                {run.prompt}
                              </span>
                              <ToneBadge tone={meta.tone} glyph={meta.glyph}>
                                {run.state}
                              </ToneBadge>
                            </div>
                            {run.summary ? (
                              <p className="text-[11px] text-muted-foreground">{run.summary}</p>
                            ) : null}
                          </li>
                        );
                      })}
                    </ul>
                  )}
                </div>

                {activeBot.routines.length > 0 ? (
                  <div className={`${AF_SURFACE_WELL} p-3`}>
                    <p className="mb-2 text-[10px] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                      루틴 틱 기록 ({activeBot.routines.length})
                    </p>
                    <ul className="flex flex-col gap-1.5">
                      {activeBot.routines.map((rt) => {
                        const skipTone: ToneKey =
                          rt.precheckStatus === "quiet" || rt.precheckStatus === "paused"
                            ? "refusal"
                            : rt.precheckStatus === "failed"
                              ? "failed"
                              : "done";
                        return (
                          <li
                            key={rt.routineId}
                            className="flex items-center justify-between gap-2 rounded-[8px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-2.5 py-2"
                          >
                            <div className="min-w-0 flex-1">
                              <div className="truncate font-medium text-foreground">{rt.name}</div>
                              <div className="truncate font-mono text-[10.5px] text-muted-foreground">
                                {rt.triggerKind} · {rt.lastTickResult}
                              </div>
                            </div>
                            <ToneBadge tone={skipTone}>{rt.precheckStatus}</ToneBadge>
                          </li>
                        );
                      })}
                    </ul>
                  </div>
                ) : null}

                {activeBotCards.length > 0 ? (
                  <div className={`${AF_SURFACE_WELL} p-3`}>
                    <p className="mb-2 text-[10px] font-bold tracking-[0.1em] text-muted-foreground uppercase">
                      대기 중인 확인 카드 ({activeBotCards.length})
                    </p>
                    <ul className="flex flex-col gap-1.5 text-[11px]">
                      {activeBotCards.map((card) => (
                        <li
                          key={card.cardId}
                          className="flex items-center justify-between gap-2 rounded-[8px] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-2.5 py-1.5"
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
      ) : null}
    </div>
  );
}

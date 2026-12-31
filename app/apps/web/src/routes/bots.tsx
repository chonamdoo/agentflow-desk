import {
  type BotChatMessageEvent,
  type BotRealtimeEvent,
  isBotEnvelope,
  isFinalBotMessagePhase,
  parseBotMessagePhase,
} from "@codeden/contracts";
import type {
  BotLibraryEntry,
  ImportBundleFile,
  PackInstallPreview,
  ScenarioPackV1,
} from "@codeden/contracts/bots";
import { useQueryClient } from "@tanstack/react-query";
import { useRouter } from "@tanstack/react-router";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { sendChannelName, sendFailureText } from "@/components/bots/approval-send-preview-card";
import type { BotCardItem, CardTicketDispatch } from "@/components/bots/bot-cards";
import {
  applyLatestBotMessagesPage,
  applyOlderBotMessagesPage,
  type BotChatStreamState,
  type BotLatestMessagesRequest,
  type BotTranscriptState,
  beginOlderBotMessagesRequest,
  createEmptyBotTranscript,
  failOlderBotMessagesRequest,
  hasOlderBotMessages,
  isLoadingOlderBotMessages,
  resetBotTranscriptOnReconnect,
  shouldReleaseBotStream,
  switchBotTranscript,
  upsertLocalBotMessages,
} from "@/components/bots/bot-chat-state";
import { BotCreateModal, type CreateBotFormValues } from "@/components/bots/bot-create-modal";
import { BotListOverview, BotsOverviewFooter } from "@/components/bots/bot-list-overview";
import { syncRemoteBotMemory } from "@/components/bots/bot-memory-panel";
import type { FindBotMessage } from "@/components/bots/bot-original-message";
import { resolveBotDisplayName, resolveLocalizedPackCopy } from "@/components/bots/bot-pack-copy";
import { BotPackGallery } from "@/components/bots/bot-pack-gallery";
import { useBotStateConfirmations } from "@/components/bots/bot-pause-dialog";
import {
  acceptFirstChatOnboarding,
  type BotTemplatesResponse,
  fetchBotTemplates,
} from "@/components/bots/bot-templates-api";
import {
  type BotRoomSummary,
  type BotRosterItem,
  BotWorkspace,
  type LiveComputerFrame,
  type WorkspaceLinkItem,
} from "@/components/bots/bot-workspace";
import { readEffectiveWriteScope } from "@/components/bots/bot-write-scope";
import {
  approveAndCommitPackInstall,
  type BotChatMessageRow,
  type BotGenUiBlockRow,
  type BotModelSelection,
  type BotRoomChange,
  type BotRunSummaryRow,
  type BotsStatusPayload,
  type BotUpload,
  type BotWriteMode,
  deleteBot,
  dispatchCardTicket,
  fetchBotGenUiBlocks,
  fetchBotMessages,
  fetchBotRoomDetail,
  fetchBotRuns,
  fetchBotScopedData,
  fetchBotsInitialHydration,
  fetchRoomReplyProgress,
  mapApiBotToRosterItem,
  mergeBotDetailIntoRosterItem,
  normalizeBotComputerState,
  normalizeBotWriteMode,
  patchBot,
  patchBotRoom,
  patchBotRoutine,
  postBotMessage,
  postBotRun,
  postControlHandoff,
  postCreateBot,
  postCreateBotRoom,
  postEndBotRoom,
  postStopBotConversation,
  postStopBotRoom,
  postToggleEstop,
  previewPackInstall,
  submitBotGenUiForm,
  subscribeBotComputerStream,
} from "@/components/bots/bots-api";
import { BotsUnifiedHeader } from "@/components/bots/bots-unified-header";
import { BotLibraryPanel } from "@/components/bots/p45-pages/BotLibraryPanel";
import { BotPackInstallerModal } from "@/components/bots/p45-pages/BotPackInstallerModal";
import { BotPagesViewer, PreviewBlobLru } from "@/components/bots/p45-pages/BotPagesViewer";
import { StoredPageNotice } from "@/components/bots/p45-pages/StoredPageNotice";
import { usePagePreview } from "@/components/bots/p45-pages/use-page-preview";
import {
  CollapsibleWorkBoard,
  getWorkBoardSummaryCounts,
  useWorkBoardSnapshot,
  WorkBoardPanel,
} from "@/components/bots/work-board-panel";
import { SIDEBAR_BOTS_QUERY_KEY } from "@/components/shell/sidebar/sidebar-bots";
import { ActionSheetDialog, Button, Textarea } from "@/components/ui/design-system";
import { useI18n } from "@/lib/i18n";
import {
  onBotChatMessageEvent,
  onBotEvent,
  onLiveEvent,
  onRoomProgressEvent,
} from "@/lib/realtime";
import { cn } from "@/lib/utils";
import { isViewOnlyReason } from "@/lib/view-only";
import { useViewport } from "@/lib/viewport";
import { subscribeBotConversationAuthAndScope } from "@/stores/bot-conversation-scope";
import { useBotConversationSendStore } from "@/stores/bot-conversation-send";
import { useBotConversationStopStore } from "@/stores/bot-conversation-stop";
import { useBotDraftSendError } from "@/stores/bot-drafts";
import {
  getComposerDraftAuthEpoch,
  sameDraftScope,
  useComposerDraftAuthEpoch,
} from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { deriveProfileId, useTurnBookmarksStore } from "@/stores/turn-bookmarks";

const FIND_MESSAGE_PAGES = 10;
const LIVE_BOT_EVENT_DEDUP_MS = 1_000;
const MAX_RECENT_BOT_EVENTS = 64;
const botErrorScope = (botId: string) => `bot:${botId}`;
const roomErrorScope = (roomId: string) => `room:${roomId}`;

function mapRealtimeBotState(
  state: string,
  fallback: BotRosterItem["status"],
): BotRosterItem["status"] {
  const normalized = state.toLowerCase();
  if (
    normalized === "paused" ||
    normalized === "archived" ||
    normalized === "estopped" ||
    normalized === "cancelled"
  ) {
    return "paused";
  }
  if (
    normalized === "needs_you" ||
    normalized === "waiting_human_wall" ||
    normalized === "waiting"
  ) {
    return "waiting";
  }
  if (normalized === "running" || normalized === "executing" || normalized === "thinking") {
    return "thinking";
  }
  if (normalized === "browsing" || normalized === "delegating") {
    return normalized;
  }
  if (normalized === "active" || normalized === "done" || normalized === "idle") {
    return "idle";
  }
  return fallback;
}

export interface BotsPageProps {
  readonly routeBotId?: string;
  readonly routeRoomId?: string;
  readonly initialOpenCreate?: boolean;
  readonly initialOpenSettings?: boolean;
  readonly initialBots?: BotRosterItem[];
  readonly initialRooms?: BotRoomSummary[];
  readonly initialNeedsYouCards?: BotCardItem[];
  readonly initialStudios?: WorkspaceLinkItem[];
  readonly initialAfProjects?: WorkspaceLinkItem[];
  readonly initialPacks?: ScenarioPackV1[];
  readonly initialLibrary?: readonly BotLibraryEntry[];
  readonly initialInstallPreview?: PackInstallPreview | null;
  readonly onTicketDispatched?: (ticket: CardTicketDispatch) => void;
}

export async function dispatchBotMessageOrFallback(
  botId: string,
  prompt: string,
  opts: {
    readonly conversationId?: string;
    readonly clientMessageId: string;
    readonly attachments?: BotUpload["attachments"];
    readonly projectId?: string;
    readonly materialRef?: import("@codeden/contracts").MaterialRef;
    readonly modelSelection?: BotModelSelection | null;
  },
): Promise<
  | {
      readonly kind: "chat";
      readonly result: Extract<Awaited<ReturnType<typeof postBotMessage>>, { readonly ok: true }>;
    }
  | {
      readonly kind: "run";
      readonly result: Extract<Awaited<ReturnType<typeof postBotRun>>, { readonly ok: true }>;
    }
  | {
      readonly kind: "error";
      readonly error: string;
      readonly code?: string;
      readonly statusCode?: number;
    }
> {
  const chatResult = await postBotMessage(botId, {
    content: prompt,
    conversationId: opts.conversationId,
    clientMessageId: opts.clientMessageId,
    ...(opts.attachments?.length ? { attachments: opts.attachments } : {}),
    ...(opts.projectId ? { projectId: opts.projectId } : {}),
    ...(opts.materialRef ? { materialRef: opts.materialRef } : {}),
    ...(opts.modelSelection ? { modelSelection: opts.modelSelection } : {}),
  });
  if (chatResult.ok) {
    return { kind: "chat", result: chatResult };
  }
  if (
    !chatResult.fallbackToRuns ||
    opts.materialRef ||
    opts.attachments?.length ||
    opts.modelSelection
  ) {
    return {
      kind: "error",
      error: chatResult.error,
      code: chatResult.fallbackToRuns ? "route_unsupported" : chatResult.code,
      statusCode: chatResult.fallbackToRuns
        ? (chatResult.statusCode ?? 501)
        : chatResult.statusCode,
    };
  }
  const runResult = await postBotRun(botId, {
    prompt,
    ...(opts.projectId ? { projectId: opts.projectId } : {}),
  });
  if (!runResult.ok) {
    return {
      kind: "error",
      error: runResult.error,
      statusCode: runResult.statusCode,
    };
  }
  return { kind: "run", result: runResult };
}

export function BotsPage(props: BotsPageProps = {}) {
  const epoch = useComposerDraftAuthEpoch();
  return <ScopedBotsPage key={epoch} {...props} />;
}

function ScopedBotsPage({
  routeBotId,
  routeRoomId,
  initialOpenCreate = false,
  initialOpenSettings = false,
  initialBots = [],
  initialRooms = [],
  initialNeedsYouCards = [],
  initialStudios = [],
  initialAfProjects = [],
  initialPacks = [],
  initialLibrary = [],
  initialInstallPreview = null,
  onTicketDispatched,
}: BotsPageProps) {
  const { lang, t } = useI18n();
  const queryClient = useQueryClient();
  const [bots, setBots] = useState<BotRosterItem[]>(initialBots);
  const hasInitialHydrationData =
    initialBots.length > 0 || initialRooms.length > 0 || initialNeedsYouCards.length > 0;
  const [hydrationPhase, setHydrationPhase] = useState<"loading" | "ready" | "error">(
    hasInitialHydrationData ? "ready" : "loading",
  );
  const [hydrationError, setHydrationError] = useState<string | null>(null);
  const [retryingHydration, setRetryingHydration] = useState(false);
  const retryingHydrationRef = useRef(false);
  const [boardSheetOpen, setBoardSheetOpen] = useState(false);
  const librarySectionRef = useRef<HTMLDivElement>(null);
  const [selectedBotId, setSelectedBotId] = useState<string>(routeBotId ?? "");
  const [selectedRoomId, setSelectedRoomId] = useState<string | null>(routeRoomId ?? null);
  const [rooms, setRooms] = useState<BotRoomSummary[]>(initialRooms);
  const [roomsListEpoch, setRoomsListEpoch] = useState(0);
  const [roomDetailsById, setRoomDetailsById] = useState<
    Record<string, { readonly detail: BotRoomSummary; readonly epoch: number }>
  >({});
  const [needsYouCards, setNeedsYouCards] = useState<BotCardItem[]>(initialNeedsYouCards);
  const [studios, setStudios] = useState<WorkspaceLinkItem[]>(initialStudios);
  const [afProjects, setAfProjects] = useState<WorkspaceLinkItem[]>(initialAfProjects);
  const [packs, setPacks] = useState<ScenarioPackV1[]>(initialPacks);
  const initialSelectedBotId = routeBotId ?? "";
  const [scopedLibraryByBotId, setScopedLibraryByBotId] = useState<
    Record<string, readonly BotLibraryEntry[]>
  >(() =>
    initialSelectedBotId && initialLibrary.length > 0
      ? {
          [initialSelectedBotId]: initialLibrary.filter(
            (entry) => entry.botId === initialSelectedBotId,
          ),
        }
      : {},
  );
  const [unscopedLibrary, setUnscopedLibrary] =
    useState<readonly BotLibraryEntry[]>(initialLibrary);
  const [status, setStatus] = useState<BotsStatusPayload | null>(null);
  const [installPreview, setInstallPreview] = useState<PackInstallPreview | null>(
    initialInstallPreview,
  );
  const [pendingPreviewPack, setPendingPreviewPack] = useState<ScenarioPackV1 | null>(null);
  const [pendingPackFiles, setPendingPackFiles] = useState<ImportBundleFile[] | null>(null);
  const [installingPackId, setInstallingPackId] = useState<string | null>(null);
  const [lastDispatchedTicket, setLastDispatchedTicket] = useState<string | null>(null);
  const [dispatchErrorByScope, setDispatchErrorByScope] = useState<Record<string, string>>({});
  const [globalDispatchError, setGlobalDispatchError] = useState<string | null>(null);
  const setDispatchError = useCallback((message: string | null, scope: string | null = null) => {
    if (scope === null) {
      setGlobalDispatchError(message);
      return;
    }
    setDispatchErrorByScope((prev) => {
      if (message === null) {
        if (!(scope in prev)) return prev;
        const next = { ...prev };
        delete next[scope];
        return next;
      }
      return { ...prev, [scope]: message };
    });
  }, []);
  const dispatchErrorRef = useRef<HTMLDivElement | null>(null);
  const [dispatchErrorOverflow, setDispatchErrorOverflow] = useState(false);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const [wasViewOnly, setWasViewOnly] = useState(viewOnly);
  if (wasViewOnly !== viewOnly) {
    setWasViewOnly(viewOnly);
    if (!viewOnly) {
      if (isViewOnlyReason(globalDispatchError)) setGlobalDispatchError(null);
      setDispatchErrorByScope((prev) => {
        let changed = false;
        const next: Record<string, string> = {};
        for (const [key, msg] of Object.entries(prev)) {
          if (isViewOnlyReason(msg)) {
            changed = true;
          } else {
            next[key] = msg;
          }
        }
        return changed ? next : prev;
      });
    }
  }
  const [dispatchErrorOpen, setDispatchErrorOpen] = useState(false);
  const [createModalOpen, setCreateModalOpen] = useState(initialOpenCreate);
  const [createInitialDraft, setCreateInitialDraft] = useState<{
    readonly displayName: string;
    readonly role: string;
    readonly instructionsMd?: string;
    readonly originTemplateId?: string;
  } | null>(null);
  const [createNonce, setCreateNonce] = useState(0);
  const [templatesModalOpen, setTemplatesModalOpen] = useState(false);
  const [galleryTemplatesData, setGalleryTemplatesData] = useState<BotTemplatesResponse | null>(
    null,
  );
  const [createBusy, setCreateBusy] = useState(false);
  const [createError, setCreateError] = useState<string | null>(null);
  const [estopBusy, setEstopBusy] = useState(false);
  const [liveComputerFrame, setLiveComputerFrame] = useState<LiveComputerFrame | null>(null);
  const [liveComputerConnected, setLiveComputerConnected] = useState(false);
  const [botFocusNonce, setBotFocusNonce] = useState(0);
  const [botRunsByBotId, setBotRunsByBotId] = useState<Record<string, BotRunSummaryRow[]>>({});
  const [botTranscriptsByBotId, setBotTranscriptsByBotId] = useState<
    Record<string, BotTranscriptState>
  >({});
  const botTranscriptsRef = useRef<Record<string, BotTranscriptState>>(botTranscriptsByBotId);
  const [streamingMessageByBotId, setStreamingMessageByBotId] = useState<
    Record<string, BotChatStreamState | null>
  >({});
  const [genUiBlocksByBotId, setGenUiBlocksByBotId] = useState<Record<string, BotGenUiBlockRow[]>>(
    {},
  );
  const [runBusyByBotId, setRunBusyByBotId] = useState<Record<string, boolean>>({});
  const runBusyByBotIdRef = useRef<Record<string, boolean>>({});
  const botMessagesByBotId = useMemo<Record<string, readonly BotChatMessageRow[]>>(() => {
    const out: Record<string, readonly BotChatMessageRow[]> = {};
    for (const [id, transcript] of Object.entries(botTranscriptsByBotId)) {
      out[id] = transcript.rows;
    }
    return out;
  }, [botTranscriptsByBotId]);
  const [pendingPackPolicyEpoch, setPendingPackPolicyEpoch] = useState<number | null>(null);
  const workBoard = useWorkBoardSnapshot();
  const { refresh: refreshWorkBoard, stop: stopWorkBoard } = workBoard;
  const [roomCreateOpen, setRoomCreateOpen] = useState(false);
  const [roomCreateName, setRoomCreateName] = useState("");
  const [roomCreateMembers, setRoomCreateMembers] = useState<string[]>([]);
  const [roomCreateBusy, setRoomCreateBusy] = useState(false);
  const [roomCreateError, setRoomCreateError] = useState<string | null>(null);
  const socketState = useConnectionStore((s) => s.socket);
  const prevSocketStateRef = useRef(socketState);

  const loadRoomDetailRef = useRef<(roomId: string, signal?: AbortSignal) => Promise<void>>(
    async () => undefined,
  );
  const loadBotScopeRef = useRef<(botId: string, signal?: AbortSignal) => Promise<void>>(
    async () => undefined,
  );

  useEffect(() => {
    if (routeBotId) {
      setSelectedBotId(routeBotId);
      setSelectedRoomId(null);
    } else if (routerRef.current) {
      setSelectedBotId("");
    }
  }, [routeBotId]);

  useEffect(() => {
    setSelectedRoomId(routeRoomId ?? null);
    if (routeRoomId) {
      void loadRoomDetailRef.current(routeRoomId);
    }
  }, [routeRoomId]);

  useEffect(() => {
    if (initialOpenCreate) {
      setCreateError(null);
      setCreateNonce((n) => n + 1);
      setCreateModalOpen(true);
    }
  }, [initialOpenCreate]);

  const router = useRouter({ warn: false });
  const routerRef = useRef(router);
  routerRef.current = router;
  const viewport = useViewport();
  const pageScrollRef = useRef<HTMLDivElement>(null);
  const frameBlobLru = useMemo(() => new PreviewBlobLru({ maxEntries: 4 }), []);
  const mountedRef = useRef(true);
  const roomSyncEpochRef = useRef(0);
  const roomDetailSeqRef = useRef(new Map<string, number>());
  const roomDetailAbortRef = useRef(new Map<string, AbortController>());
  const checkReplyChain = useRef<{ roomId: string; chainId?: string | null } | null>(null);
  const clearRoomReplies = useCallback((roomId: string) => {
    setRoomDetailsById((prev) => {
      const old = prev[roomId];
      if (!old?.detail.replyProgress) return prev;
      return { ...prev, [roomId]: { ...old, detail: { ...old.detail, replyProgress: undefined } } };
    });
  }, []);
  useLayoutEffect(() => {
    if (!selectedRoomId) return;
    const clear = () => {
      roomDetailAbortRef.current.get(selectedRoomId)?.abort();
      clearRoomReplies(selectedRoomId);
    };
    const unsubscribe = useConnectionStore.subscribe((current, previous) => {
      if (
        (current.auth === "unauthorized" && previous.auth !== "unauthorized") ||
        (current.disconnected && !previous.disconnected) ||
        (current.checkingDrafts && !previous.checkingDrafts) ||
        current.hostInstanceId !== previous.hostInstanceId ||
        current.accountScope !== previous.accountScope ||
        (previous.draftScope &&
          (!current.draftScope || !sameDraftScope(previous.draftScope, current.draftScope)))
      )
        clear();
    });
    return () => {
      unsubscribe();
      clear();
      if (checkReplyChain.current?.roomId === selectedRoomId) checkReplyChain.current = null;
    };
  }, [selectedRoomId, clearRoomReplies]);
  const loadRoomDetail = useCallback(
    async (roomId: string, signal?: AbortSignal) => {
      const seq = (roomDetailSeqRef.current.get(roomId) ?? 0) + 1;
      roomDetailSeqRef.current.set(roomId, seq);
      roomDetailAbortRef.current.get(roomId)?.abort();
      const localController = new AbortController();
      roomDetailAbortRef.current.set(roomId, localController);
      const forwardAbort = () => localController.abort();
      if (signal) {
        if (signal.aborted) {
          localController.abort();
        } else {
          signal.addEventListener("abort", forwardAbort, { once: true });
        }
      }
      try {
        const valid = () =>
          mountedRef.current &&
          !localController.signal.aborted &&
          roomDetailSeqRef.current.get(roomId) === seq &&
          selectedRoomIdRef.current === roomId;
        const detail = await fetchBotRoomDetail(roomId, localController.signal);
        if (!valid()) return;
        if (!detail) {
          clearRoomReplies(roomId);
          return;
        }
        const check = checkReplyChain.current;
        if (
          check?.roomId === roomId &&
          detail.replyProgress &&
          (!check.chainId || check.chainId === detail.replyProgress.chainId)
        ) {
          clearRoomReplies(roomId);
          detail.replyProgress = await fetchRoomReplyProgress(
            roomId,
            detail.replyProgress.chainId,
            localController.signal,
          );
          if (!valid()) return;
        }
        if (checkReplyChain.current?.roomId === roomId) checkReplyChain.current = null;
        const connection = useConnectionStore.getState();
        if (
          connection.auth === "unauthorized" ||
          connection.disconnected ||
          connection.checkingDrafts
        )
          detail.replyProgress = undefined;
        const epoch = ++roomSyncEpochRef.current;
        setRoomDetailsById((prev) => ({ ...prev, [roomId]: { detail, epoch } }));
      } finally {
        signal?.removeEventListener("abort", forwardAbort);
        if (roomDetailAbortRef.current.get(roomId) === localController) {
          roomDetailAbortRef.current.delete(roomId);
        }
      }
    },
    [clearRoomReplies],
  );
  loadRoomDetailRef.current = loadRoomDetail;
  const handleSelectRoom = useCallback(
    (roomId: string | null) => {
      setSelectedRoomId(roomId);
      if (roomId) {
        void loadRoomDetail(roomId);
      }
    },
    [loadRoomDetail],
  );
  const mergedRooms = useMemo(() => {
    return rooms.map((room) => {
      const entry = roomDetailsById[room.roomId];
      if (!entry) return room;
      const { detail, epoch } = entry;
      if (roomsListEpoch > epoch) {
        return {
          ...detail,
          ...room,
          replyProgress: undefined,
          members: room.members ?? detail.members,
          messages: room.messages ?? detail.messages,
          ownerCards: room.ownerCards ?? detail.ownerCards,
          workspacePath: room.workspacePath ?? detail.workspacePath,
          workspaceLabel: room.workspaceLabel ?? detail.workspaceLabel,
        };
      }
      return {
        ...room,
        ...detail,
        members: detail.members ?? room.members,
        messages: detail.messages ?? room.messages,
        ownerCards: detail.ownerCards ?? room.ownerCards,
        workspacePath: detail.workspacePath ?? room.workspacePath,
        workspaceLabel: detail.workspaceLabel ?? room.workspaceLabel,
      };
    });
  }, [rooms, roomsListEpoch, roomDetailsById]);
  const selectedRoomIdRef = useRef<string | null>(selectedRoomId);
  selectedRoomIdRef.current = selectedRoomId;
  const needsYouCardsRef = useRef(needsYouCards);
  needsYouCardsRef.current = needsYouCards;
  const settlingSendsRef = useRef(new Set<string>());
  const [settlingApprovalIds, setSettlingApprovalIds] = useState<string[]>([]);
  const effectiveSelectedBotId = selectedBotId;
  const activeBotSendError = useBotDraftSendError(selectedRoomId ? null : effectiveSelectedBotId);
  const activeErrorScope = selectedRoomId
    ? roomErrorScope(selectedRoomId)
    : effectiveSelectedBotId
      ? botErrorScope(effectiveSelectedBotId)
      : null;
  const scopedDispatchError = activeErrorScope
    ? (dispatchErrorByScope[activeErrorScope] ?? null)
    : null;
  const displayedDispatchError = scopedDispatchError ?? globalDispatchError ?? activeBotSendError;
  const libraryEntries = effectiveSelectedBotId
    ? (scopedLibraryByBotId[effectiveSelectedBotId] ?? [])
    : unscopedLibrary;
  const {
    bundle: activeBundle,
    loading: pageLoading,
    error: pageError,
    blocked: pageBlocked,
    retry: retryPage,
    open: openPage,
    close: closePage,
    changed: pageChanged,
  } = usePagePreview(selectedRoomId ? `room:${selectedRoomId}` : `bot:${effectiveSelectedBotId}`);
  const effectiveSelectedBotIdRef = useRef(effectiveSelectedBotId);
  effectiveSelectedBotIdRef.current = effectiveSelectedBotId;
  const recentBotEventsRef = useRef(new Map<string, number>());
  const liveRefreshQueuedRef = useRef(false);
  const hydrationSeqRef = useRef(0);
  const writeModeSeqRef = useRef(new Map<string, number>());
  const hydrationAbortRef = useRef<AbortController | null>(null);
  const botScopeSeqRef = useRef(0);
  const prevSelectedBotIdRef = useRef(effectiveSelectedBotId);
  const openCreateRoomTriggerRef = useRef<HTMLButtonElement>(null);
  const ambientActionsTriggerRef = useRef<HTMLButtonElement>(null);
  const headerOpeningDialogRef = useRef(false);
  const headerAfterCloseFocusRef = useRef<(() => void) | null>(null);
  const roomCreateAttempt = useRef(0);
  const releaseRoomCreate = useRef<(() => void) | null>(null);
  const closeRoomCreate = useCallback(() => {
    releaseRoomCreate.current?.();
    releaseRoomCreate.current = null;
    roomCreateAttempt.current++;
    setRoomCreateBusy(false);
    setRoomCreateError(null);
    setRoomCreateOpen(false);
  }, []);

  const openRoomCreate = () => {
    releaseRoomCreate.current?.();
    setRoomCreateError(null);
    setRoomCreateName("");
    setRoomCreateMembers(bots.slice(0, 2).map((b) => b.botId));
    setRoomCreateOpen(true);
    const unsubscribeRoute = router?.history.subscribe(closeRoomCreate);
    const unsubscribeScope = useConnectionStore.subscribe((current, previous) => {
      if (
        current.auth === "unauthorized" ||
        previous.hostInstanceId !== current.hostInstanceId ||
        previous.accountScope !== current.accountScope ||
        (previous.draftScope &&
          (!current.draftScope || !sameDraftScope(previous.draftScope, current.draftScope)))
      ) {
        closeRoomCreate();
      }
    });
    releaseRoomCreate.current = () => {
      unsubscribeRoute?.();
      unsubscribeScope();
    };
  };
  const commitTranscript = useCallback((botId: string, next: BotTranscriptState) => {
    const updated = { ...botTranscriptsRef.current, [botId]: next };
    botTranscriptsRef.current = updated;
    setBotTranscriptsByBotId(updated);
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    let reloadAfterPurge = false;
    const reloadPurgedBot = () => {
      const conn = useConnectionStore.getState();
      const currentBotId = effectiveSelectedBotIdRef.current;
      if (
        !reloadAfterPurge ||
        !mountedRef.current ||
        !currentBotId ||
        conn.auth !== "ok" ||
        conn.disconnected ||
        conn.checkingDrafts
      ) {
        return;
      }
      reloadAfterPurge = false;
      void loadBotScopeRef.current(currentBotId);
    };
    const unsubscribeScope = subscribeBotConversationAuthAndScope({
      purgeAll: () => {
        botScopeSeqRef.current += 1;
        botTranscriptsRef.current = {};
        setBotTranscriptsByBotId({});
        setScopedLibraryByBotId({});
        setBotRunsByBotId({});
        setGenUiBlocksByBotId({});
        setStreamingMessageByBotId({});
        reloadAfterPurge = true;
        queueMicrotask(reloadPurgedBot);
      },
    });
    const unsubscribeReload = useConnectionStore.subscribe(() => queueMicrotask(reloadPurgedBot));
    return () => {
      mountedRef.current = false;
      unsubscribeScope();
      unsubscribeReload();
      stopWorkBoard();
      releaseRoomCreate.current?.();
      releaseRoomCreate.current = null;
      hydrationAbortRef.current?.abort();
      hydrationAbortRef.current = null;
      for (const controller of roomDetailAbortRef.current.values()) {
        controller.abort();
      }
      roomDetailAbortRef.current.clear();
      frameBlobLru.clear();
    };
  }, [frameBlobLru, stopWorkBoard]);

  const loadHydration = useCallback(
    async (signal?: AbortSignal) => {
      const seq = ++hydrationSeqRef.current;
      const roomIdAtStart = selectedRoomIdRef.current;
      hydrationAbortRef.current?.abort();
      const localController = new AbortController();
      hydrationAbortRef.current = localController;
      const forwardAbort = () => localController.abort();
      if (signal) {
        if (signal.aborted) {
          localController.abort();
        } else {
          signal.addEventListener("abort", forwardAbort, { once: true });
        }
      }
      try {
        const hydrated = await fetchBotsInitialHydration(localController.signal);
        if (
          signal?.aborted ||
          localController.signal.aborted ||
          !mountedRef.current ||
          seq !== hydrationSeqRef.current
        ) {
          return;
        }
        if (hydrated.botsError) {
          setHydrationError(hydrated.botsError);
          setHydrationPhase("error");
        } else {
          setHydrationError(null);
          setHydrationPhase("ready");
        }
        if (hydrated.status) {
          setStatus(hydrated.status);
        }
        if (hydrated.bots !== null && (hydrated.bots.length > 0 || initialBots.length === 0)) {
          const mapped = hydrated.bots.map(mapApiBotToRosterItem);
          setBots((prev) => {
            const prevById = new Map(prev.map((item) => [item.botId, item]));
            return mapped.map((nextItem) => {
              const existing = prevById.get(nextItem.botId);
              return existing
                ? {
                    ...existing,
                    name: nextItem.name,
                    avatarSeed:
                      nextItem.avatarSeed === undefined ? existing.avatarSeed : nextItem.avatarSeed,
                    role: nextItem.role,
                    originTemplateId:
                      nextItem.originTemplateId ?? existing.originTemplateId ?? null,
                    isPrimary: nextItem.isPrimary,
                    roomEligible: nextItem.roomEligible,
                    status: nextItem.status,
                    autonomyLevel: nextItem.autonomyLevel,
                    writeMode: nextItem.writeMode ?? existing.writeMode ?? "read_only",
                    effectiveWriteScope: nextItem.effectiveWriteScope,
                    answer: nextItem.answer,
                    modelLabel: nextItem.answer ? nextItem.modelLabel : existing.modelLabel,
                    soulSha256: nextItem.soulSha256 || existing.soulSha256,
                  }
                : nextItem;
            });
          });
          setSelectedBotId((prev) => (prev && mapped.some((b) => b.botId === prev) ? prev : ""));
        }
        if (hydrated.needsYouCards !== null) {
          setNeedsYouCards((prev) =>
            hydrated.needsYouCards && hydrated.needsYouCards.length > 0
              ? hydrated.needsYouCards
              : prev.length > 0 && initialNeedsYouCards.length > 0
                ? prev
                : [],
          );
        }
        if (hydrated.packs && hydrated.packs.length > 0) {
          setPacks(hydrated.packs);
        }
        if (hydrated.rooms !== null) {
          const nextRooms = hydrated.rooms;
          const nextEpoch = ++roomSyncEpochRef.current;
          setRooms(nextRooms);
          setRoomsListEpoch(nextEpoch);
          const activeRoomId = selectedRoomIdRef.current;
          if (
            activeRoomId &&
            activeRoomId === roomIdAtStart &&
            !nextRooms.some((room) => room.roomId === activeRoomId)
          ) {
            setSelectedRoomId(null);
            selectedRoomIdRef.current = null;
            void routerRef.current?.navigate({ to: "/bots", replace: true });
          } else if (activeRoomId && nextRooms.some((room) => room.roomId === activeRoomId)) {
            void loadRoomDetail(activeRoomId, localController.signal);
          }
        }
        if (hydrated.studios && hydrated.studios.length > 0) {
          setStudios(hydrated.studios);
        }
        if (hydrated.afProjects && hydrated.afProjects.length > 0) {
          setAfProjects(hydrated.afProjects);
        }
        if (hydrated.library !== null) {
          setUnscopedLibrary(hydrated.library);
        }
      } finally {
        signal?.removeEventListener("abort", forwardAbort);
        if (hydrationAbortRef.current === localController) {
          hydrationAbortRef.current = null;
        }
        if (mountedRef.current && seq === hydrationSeqRef.current) {
          retryingHydrationRef.current = false;
          setRetryingHydration(false);
        }
      }
    },
    [initialBots.length, initialNeedsYouCards.length, loadRoomDetail],
  );

  const loadLatestBotMessages = useCallback(
    async (botId: string, signal?: AbortSignal) => {
      const current = botTranscriptsRef.current[botId] ?? createEmptyBotTranscript(botId);
      const req: BotLatestMessagesRequest = {
        botId,
        conversationId: current.conversationId,
        generation: current.olderLoadGeneration,
      };
      const messagesRes = await fetchBotMessages(botId, signal, {
        ...(req.conversationId ? { conversationId: req.conversationId } : {}),
      });
      if (signal?.aborted || !mountedRef.current || messagesRes === null) return;
      const latest = botTranscriptsRef.current[botId] ?? createEmptyBotTranscript(botId);
      const result = applyLatestBotMessagesPage(latest, req, messagesRes);
      if (!result.applied) return;
      commitTranscript(botId, result.state);
      setStreamingMessageByBotId((prev) => {
        const stream = prev[botId] ?? null;
        if (!stream || !shouldReleaseBotStream(stream, result.state.rows, null)) {
          return prev;
        }
        return { ...prev, [botId]: null };
      });
    },
    [commitTranscript],
  );

  const loadBotScope = useCallback(
    async (botId: string, signal?: AbortSignal) => {
      const seq = ++botScopeSeqRef.current;
      const current = botTranscriptsRef.current[botId] ?? createEmptyBotTranscript(botId);
      const messagesReq: BotLatestMessagesRequest = {
        botId,
        conversationId: current.conversationId,
        generation: current.olderLoadGeneration,
      };
      const [scoped, runs, messagesRes, genUiBlocks] = await Promise.all([
        fetchBotScopedData(botId, signal),
        fetchBotRuns(botId, signal),
        fetchBotMessages(botId, signal),
        fetchBotGenUiBlocks(botId, signal),
      ]);
      if (
        signal?.aborted ||
        !mountedRef.current ||
        seq !== botScopeSeqRef.current ||
        botId !== effectiveSelectedBotIdRef.current
      ) {
        return;
      }
      if (scoped.detail) {
        const detail = scoped.detail;
        setBots((prev) => {
          const exists = prev.some((item) => item.botId === detail.bot.botId);
          if (!exists) {
            return [
              ...prev,
              mergeBotDetailIntoRosterItem(mapApiBotToRosterItem(detail.bot), detail),
            ];
          }
          return prev.map((item) =>
            item.botId === detail.bot.botId ? mergeBotDetailIntoRosterItem(item, detail) : item,
          );
        });
      }
      if (scoped.library !== null) {
        const entries = scoped.library.filter((entry) => entry.botId === botId);
        setScopedLibraryByBotId((prev) => ({ ...prev, [botId]: entries }));
      }
      if (runs !== null) {
        setBotRunsByBotId((prev) => ({ ...prev, [botId]: runs }));
      }
      if (messagesRes !== null) {
        const latest = botTranscriptsRef.current[botId] ?? createEmptyBotTranscript(botId);
        const respConversationId = messagesRes.conversationId?.trim() || null;
        const canSwitchConversation =
          latest.botId === messagesReq.botId &&
          latest.olderLoadGeneration === messagesReq.generation &&
          latest.conversationId === messagesReq.conversationId &&
          latest.conversationId !== null &&
          respConversationId !== null &&
          respConversationId !== latest.conversationId;
        const targetState = canSwitchConversation
          ? switchBotTranscript(latest, botId, respConversationId)
          : latest;
        const targetReq: BotLatestMessagesRequest = canSwitchConversation
          ? {
              botId,
              conversationId: respConversationId,
              generation: targetState.olderLoadGeneration,
            }
          : messagesReq;
        const result = applyLatestBotMessagesPage(targetState, targetReq, messagesRes);
        if (result.applied) {
          commitTranscript(botId, result.state);
          setStreamingMessageByBotId((prev) => {
            const stream = prev[botId] ?? null;
            if (
              !stream ||
              (stream.conversationId === result.state.conversationId &&
                !shouldReleaseBotStream(stream, result.state.rows, null))
            ) {
              return prev;
            }
            return { ...prev, [botId]: null };
          });
        }
      }
      if (genUiBlocks !== null) {
        setGenUiBlocksByBotId((prev) => ({ ...prev, [botId]: genUiBlocks }));
      }
    },
    [commitTranscript],
  );
  loadBotScopeRef.current = loadBotScope;

  const handleLoadOlderMessages = useCallback(async () => {
    const botId = effectiveSelectedBotIdRef.current;
    if (!botId) return;
    const current = botTranscriptsRef.current[botId] ?? createEmptyBotTranscript(botId);
    const { state: started, request } = beginOlderBotMessagesRequest(current);
    if (!request) return;
    commitTranscript(botId, started);
    const response = await fetchBotMessages(botId, undefined, {
      conversationId: request.conversationId,
      beforeSeq: request.beforeSeq,
    });
    if (!mountedRef.current) return;
    const latest = botTranscriptsRef.current[botId] ?? createEmptyBotTranscript(botId);
    if (!response) {
      commitTranscript(botId, failOlderBotMessagesRequest(latest, request));
      return;
    }
    const applied = applyOlderBotMessagesPage(latest, request, response);
    if (applied.state !== latest) {
      commitTranscript(botId, applied.state);
    }
  }, [commitTranscript]);

  const olderLoadsRef = useRef(new Map<string, Promise<void>>());
  const loadOlderOnce = useCallback(async () => {
    const botId = effectiveSelectedBotIdRef.current;
    if (!botId) return;
    const loads = olderLoadsRef.current;
    const transcript = botTranscriptsRef.current[botId];
    const running = transcript && isLoadingOlderBotMessages(transcript) && loads.get(botId);
    if (running) return running;
    const load = handleLoadOlderMessages();
    loads.set(botId, load);
    try {
      await load;
    } finally {
      if (loads.get(botId) === load) loads.delete(botId);
    }
  }, [handleLoadOlderMessages]);

  const handleFindBotMessage = useCallback<FindBotMessage>(
    async (messageId, signal) => {
      const botId = effectiveSelectedBotIdRef.current;
      if (!botId) return "failed";
      for (let page = 0; ; page += 1) {
        const before = botTranscriptsRef.current[botId] ?? createEmptyBotTranscript(botId);
        if (before.rows.some((row) => row.messageId === messageId)) return "found";
        if (!hasOlderBotMessages(before)) return "missing";
        if (page === FIND_MESSAGE_PAGES) return "unfinished";
        await loadOlderOnce();
        const after = botTranscriptsRef.current[botId];
        if (
          signal.aborted ||
          !mountedRef.current ||
          effectiveSelectedBotIdRef.current !== botId ||
          after?.olderCursor === before.olderCursor
        ) {
          return "failed";
        }
      }
    },
    [loadOlderOnce],
  );

  const triggerRefresh = useCallback(() => {
    void loadHydration();
    void refreshWorkBoard();
    const currentBotId = effectiveSelectedBotIdRef.current;
    if (currentBotId) {
      void loadBotScope(currentBotId);
    }
    const currentRoomId = selectedRoomIdRef.current;
    if (currentRoomId) {
      void loadRoomDetail(currentRoomId);
    }
  }, [loadHydration, loadBotScope, loadRoomDetail, refreshWorkBoard]);

  const handleRetryHydration = useCallback(() => {
    if (retryingHydrationRef.current) return;
    retryingHydrationRef.current = true;
    setRetryingHydration(true);
    setHydrationError(null);
    if (bots.length === 0) {
      setHydrationPhase("loading");
    }
    triggerRefresh();
  }, [bots.length, triggerRefresh]);

  const scheduleLiveRefresh = useCallback(() => {
    if (liveRefreshQueuedRef.current) return;
    liveRefreshQueuedRef.current = true;
    queueMicrotask(() => {
      liveRefreshQueuedRef.current = false;
      if (!mountedRef.current) return;
      triggerRefresh();
    });
  }, [triggerRefresh]);

  const handleLiveBotEvent = useCallback(
    (event: BotRealtimeEvent) => {
      const now = Date.now();
      const dedupKey = `${event.type}:${JSON.stringify(event.payload)}`;
      const seenAt = recentBotEventsRef.current.get(dedupKey);
      if (seenAt !== undefined && now - seenAt < LIVE_BOT_EVENT_DEDUP_MS) {
        return;
      }
      recentBotEventsRef.current.set(dedupKey, now);
      if (recentBotEventsRef.current.size > MAX_RECENT_BOT_EVENTS) {
        const oldestKey = recentBotEventsRef.current.keys().next().value;
        if (oldestKey !== undefined) {
          recentBotEventsRef.current.delete(oldestKey);
        }
      }

      switch (event.type) {
        case "bot.estop_changed":
          setStatus((prev) => ({
            estop: event.payload.active,
            estopEpoch: event.payload.estopEpoch,
            guaranteeGrade: prev?.guaranteeGrade,
            runDriverRunning: prev?.runDriverRunning ?? false,
            classBEnabled: prev?.classBEnabled ?? false,
            arbiterOwner: prev?.arbiterOwner ?? null,
            takeoverState: prev?.takeoverState ?? null,
            activeBrokerGrants: prev?.activeBrokerGrants,
            afBridgeReady: prev?.afBridgeReady,
          }));
          break;
        case "bot.updated":
          if (
            event.payload.action === "archived" ||
            event.payload.action === "deleted" ||
            event.payload.state === "archived"
          ) {
            setBots((prev) => prev.filter((item) => item.botId !== event.payload.botId));
          } else if (event.payload.displayName || event.payload.state) {
            setBots((prev) =>
              prev.map((item) =>
                item.botId === event.payload.botId
                  ? {
                      ...item,
                      name: event.payload.displayName ?? item.name,
                      status: event.payload.state
                        ? mapRealtimeBotState(event.payload.state, item.status)
                        : item.status,
                    }
                  : item,
              ),
            );
          }
          break;
        case "bot.status_changed":
          setBots((prev) =>
            prev.map((item) =>
              item.botId === event.payload.botId
                ? {
                    ...item,
                    status: mapRealtimeBotState(event.payload.state, item.status),
                    computerState:
                      event.payload.computerState != null
                        ? normalizeBotComputerState(event.payload.computerState)
                        : item.computerState,
                    currentRunId:
                      event.payload.runId !== undefined ? event.payload.runId : item.currentRunId,
                  }
                : item,
            ),
          );
          break;
        case "bot.approval_resolved":
          settlingSendsRef.current.delete(event.payload.approvalId);
          setSettlingApprovalIds((prev) =>
            prev.includes(event.payload.approvalId)
              ? prev.filter((id) => id !== event.payload.approvalId)
              : prev,
          );
          setNeedsYouCards((prev) =>
            prev.filter((card) => card.approvalId !== event.payload.approvalId),
          );
          break;
        case "bot.memory.changed":
        case "bot.memory.forgotten":
        case "bot.memory.expired": {
          const { botId } = event.payload;
          const removed = new Set(
            event.type === "bot.memory.forgotten"
              ? [event.payload.noteId]
              : event.type === "bot.memory.expired"
                ? event.payload.expiredNoteIds
                : [],
          );
          void syncRemoteBotMemory(queryClient, botId, removed);
          if (removed.size > 0) {
            setBots((prev) =>
              prev.map((item) =>
                item.botId === botId
                  ? {
                      ...item,
                      memoryNotes: item.memoryNotes.filter((note) => !removed.has(note.noteId)),
                    }
                  : item,
              ),
            );
          }
          if (botId === effectiveSelectedBotIdRef.current) {
            void loadBotScope(botId);
          }
          return;
        }
        case "bot.page_updated":
          pageChanged(
            event.payload,
            event.payload.action === "revoked" || event.payload.action === "deleted",
          );
          break;
        case "bot.chat.delta": {
          const { botId, conversationId, messageId, seq, delta } = event.payload;
          if (!conversationId) return;
          const currentTranscript =
            botTranscriptsRef.current[botId] ?? createEmptyBotTranscript(botId);
          if (
            currentTranscript.conversationId !== null &&
            currentTranscript.conversationId !== conversationId
          ) {
            return;
          }
          setStreamingMessageByBotId((prev) => {
            const current = prev[botId];
            if (current && current.messageId === messageId) {
              if (seq <= current.seq) return prev;
              return {
                ...prev,
                [botId]: {
                  messageId,
                  conversationId,
                  content: `${current.content}${delta}`,
                  seq,
                  startedAt: current.startedAt,
                },
              };
            }
            return {
              ...prev,
              [botId]: {
                messageId,
                conversationId,
                content: delta,
                seq,
                startedAt: Date.now(),
              },
            };
          });
          return;
        }
        case "bot.chat.done": {
          const p = event.payload;
          if (!p.conversationId) return;
          const currentTranscript =
            botTranscriptsRef.current[p.botId] ?? createEmptyBotTranscript(p.botId);
          if (
            currentTranscript.conversationId !== null &&
            currentTranscript.conversationId !== p.conversationId
          ) {
            return;
          }
          const nextMsg: BotChatMessageRow = {
            messageId: p.messageId,
            conversationId: p.conversationId,
            botId: p.botId,
            seq: p.seq,
            role: p.role,
            content: p.content,
            phase: "done",
            isFinal: true,
            linkedRunId: p.linkedRunId ?? null,
            linkedApprovalId: p.linkedApprovalId ?? null,
            linkedProjectId: p.linkedProjectId ?? null,
            statusCode: p.statusCode ?? null,
            reasonCode: p.reasonCode ?? null,
            toolEvents: p.toolEvents ?? [],
            createdAt: Date.parse(event.ts) || Date.now(),
          };
          const nextTranscript = upsertLocalBotMessages(currentTranscript, p.conversationId, [
            nextMsg,
          ]);
          commitTranscript(p.botId, nextTranscript);
          setStreamingMessageByBotId((prev) => {
            const stream = prev[p.botId] ?? null;
            if (
              !stream ||
              !shouldReleaseBotStream(stream, nextTranscript.rows, {
                messageId: p.messageId,
                conversationId: p.conversationId,
                phase: "done",
              })
            ) {
              return prev;
            }
            return { ...prev, [p.botId]: null };
          });
          break;
        }
        case "bot.dashboard.previewed":
        case "bot.dashboard.confirmed":
        case "bot.dashboard.deleted":
        case "bot.dashboard.restored":
        case "bot.dashboard.revoked":
        case "bot.skill.pinned":
        case "bot.skill.unpinned":
        case "bot.skill.installed":
        case "bot.skill.activated":
          return;
        case "bot.approval_created":
        case "bot.deliverable_sealed":
        case "bot.browser.step":
        case "bot.browser.screenshot":
        case "bot.browser.wall":
        case "bot.routine.created":
        case "bot.routine.updated":
        case "bot.routine.deleted":
        case "bot.routine.wake_claimed":
          break;
      }

      scheduleLiveRefresh();
    },
    [commitTranscript, loadBotScope, pageChanged, queryClient, scheduleLiveRefresh],
  );

  const handleBotChatMessageEvent = useCallback(
    (event: BotChatMessageEvent) => {
      const { botId, conversationId, messageId, phase } = event.payload;
      if (!botId || !conversationId) return;
      if (botId !== effectiveSelectedBotIdRef.current) return;
      const current = botTranscriptsRef.current[botId] ?? createEmptyBotTranscript(botId);
      if (current.conversationId !== null && current.conversationId !== conversationId) {
        return;
      }
      const parsedPhase = parseBotMessagePhase(phase);
      if (isFinalBotMessagePhase(parsedPhase)) {
        const terminal = { messageId, conversationId, phase: parsedPhase };
        setStreamingMessageByBotId((prev) => {
          const stream = prev[botId] ?? null;
          if (!stream || !shouldReleaseBotStream(stream, current.rows, terminal)) {
            return prev;
          }
          return { ...prev, [botId]: null };
        });
      }
      void loadLatestBotMessages(botId);
    },
    [loadLatestBotMessages],
  );

  useEffect(() => {
    const offBot = onBotEvent(handleLiveBotEvent);
    const offBotChatMessage = onBotChatMessageEvent(handleBotChatMessageEvent);
    const offRoomProgress = onRoomProgressEvent((event) => {
      if (event.payload.roomId === selectedRoomIdRef.current && !event.payload.heartbeat) {
        void loadRoomDetail(event.payload.roomId);
      }
    });
    const offLive = onLiveEvent((env) => {
      if (
        env.type === "room.updated" ||
        env.type === "room.completed" ||
        env.type === "room.chain_completed" ||
        env.type === "room.message" ||
        env.type === "room.halted" ||
        env.type === "room.halted_budget" ||
        env.type === "room.halted_loop"
      ) {
        if (
          env.payload.roomId === selectedRoomIdRef.current &&
          env.type !== "room.updated" &&
          env.type !== "room.message"
        ) {
          checkReplyChain.current = {
            roomId: env.payload.roomId,
            chainId: "chainId" in env.payload ? env.payload.chainId : undefined,
          };
        }
        scheduleLiveRefresh();
        return;
      }
      if (env.type === "schedule.updated") {
        if (env.payload.botId || env.payload.routineId || env.payload.estop != null) {
          scheduleLiveRefresh();
        }
        return;
      }
      if ((env as { type?: string }).type === "bot.genui_block") {
        scheduleLiveRefresh();
        return;
      }
      if (!isBotEnvelope(env)) return;
      handleLiveBotEvent({
        type: env.type,
        payload: env.payload,
        ts: env.ts,
      } as BotRealtimeEvent);
    });
    const handleFocus = () => {
      if (mountedRef.current) {
        scheduleLiveRefresh();
      }
    };
    const handleVisibility = () => {
      if (document.visibilityState === "visible" && mountedRef.current) {
        scheduleLiveRefresh();
      }
    };
    window.addEventListener("focus", handleFocus);
    document.addEventListener("visibilitychange", handleVisibility);
    return () => {
      offBot();
      offBotChatMessage();
      offRoomProgress();
      offLive();
      window.removeEventListener("focus", handleFocus);
      document.removeEventListener("visibilitychange", handleVisibility);
    };
  }, [handleBotChatMessageEvent, handleLiveBotEvent, loadRoomDetail, scheduleLiveRefresh]);

  useEffect(() => {
    const prev = prevSocketStateRef.current;
    prevSocketStateRef.current = socketState;
    if (prev !== "open" && socketState === "open") {
      const roomId = selectedRoomIdRef.current;
      if (roomId) checkReplyChain.current = { roomId };
      setStreamingMessageByBotId({});
      const currentMap = botTranscriptsRef.current;
      const nextMap: Record<string, BotTranscriptState> = {};
      for (const [id, transcript] of Object.entries(currentMap)) {
        nextMap[id] = resetBotTranscriptOnReconnect(transcript);
      }
      botTranscriptsRef.current = nextMap;
      setBotTranscriptsByBotId(nextMap);
      triggerRefresh();
    }
  }, [socketState, triggerRefresh]);

  useEffect(() => {
    const controller = new AbortController();
    void loadHydration(controller.signal);
    void refreshWorkBoard();
    return () => controller.abort();
  }, [loadHydration, refreshWorkBoard]);

  useEffect(() => {
    const prevBotId = prevSelectedBotIdRef.current;
    prevSelectedBotIdRef.current = effectiveSelectedBotId;
    if (prevBotId && prevBotId !== effectiveSelectedBotId) {
      botScopeSeqRef.current += 1;
      closePage();
      setLiveComputerFrame(null);
      setLiveComputerConnected(false);
      setDispatchErrorOpen(false);
      const leaving = botTranscriptsRef.current[prevBotId];
      if (leaving) {
        commitTranscript(prevBotId, resetBotTranscriptOnReconnect(leaving));
      }
      if (effectiveSelectedBotId) {
        const entering = botTranscriptsRef.current[effectiveSelectedBotId];
        if (entering) {
          commitTranscript(effectiveSelectedBotId, resetBotTranscriptOnReconnect(entering));
        }
      }
    }
    if (!effectiveSelectedBotId) return;
    const controller = new AbortController();
    void loadBotScope(effectiveSelectedBotId, controller.signal);
    return () => controller.abort();
  }, [closePage, commitTranscript, effectiveSelectedBotId, loadBotScope]);

  const handleDispatchTicket = useCallback(
    (ticket: CardTicketDispatch) => {
      const sourceCard = needsYouCardsRef.current.find((c) => c.cardId === ticket.cardId);
      const preview = sourceCard?.sendPreview;
      const tracksFlight = Boolean(preview || sourceCard?.skillScript);
      if (tracksFlight && settlingSendsRef.current.has(ticket.approvalId)) return;
      if (tracksFlight) {
        settlingSendsRef.current.add(ticket.approvalId);
        setSettlingApprovalIds((prev) =>
          prev.includes(ticket.approvalId) ? prev : [...prev, ticket.approvalId],
        );
      }
      setDispatchError(null, activeErrorScope);
      void dispatchCardTicket(ticket, sourceCard).then((result) => {
        if (result.ok) {
          if (sourceCard?.skillScript) {
            settlingSendsRef.current.delete(ticket.approvalId);
            setSettlingApprovalIds((prev) => prev.filter((id) => id !== ticket.approvalId));
            setNeedsYouCards((prev) =>
              prev.filter((card) => card.approvalId !== ticket.approvalId),
            );
          }
          if (preview && ticket.action === "approve") {
            toast.success(
              t("bots.send.sent", {
                channel: sendChannelName(preview),
                target: preview.recipientsOrTarget.join(", "),
              }),
            );
          }
          setLastDispatchedTicket(`${ticket.cardId}:${ticket.action}`);
          onTicketDispatched?.(ticket);
          void queryClient.invalidateQueries({ queryKey: SIDEBAR_BOTS_QUERY_KEY });
          triggerRefresh();
          return;
        }
        settlingSendsRef.current.delete(ticket.approvalId);
        setSettlingApprovalIds((prev) => prev.filter((id) => id !== ticket.approvalId));
        setDispatchError(sendFailureText(t, preview, result), activeErrorScope);
        void queryClient.invalidateQueries({ queryKey: SIDEBAR_BOTS_QUERY_KEY });
        triggerRefresh();
      });
    },
    [activeErrorScope, onTicketDispatched, queryClient, setDispatchError, t, triggerRefresh],
  );

  const handleTakeControl = useCallback(
    (botId: string) => {
      const scope = botErrorScope(botId);
      setDispatchError(null, scope);
      void postControlHandoff("take_control").then((result) => {
        if (!result.ok) {
          setDispatchError(result.error, scope);
          return;
        }
        setBots((prev) =>
          prev.map((b) => (b.botId === botId ? { ...b, computerState: "human_control" } : b)),
        );
        setLastDispatchedTicket(`${botId}:take_control`);
        triggerRefresh();
      });
    },
    [setDispatchError, triggerRefresh],
  );

  const handleHandBackControl = useCallback(
    (botId: string) => {
      const scope = botErrorScope(botId);
      setDispatchError(null, scope);
      void postControlHandoff("hand_back").then((result) => {
        if (!result.ok) {
          setDispatchError(result.error, scope);
          return;
        }
        setBots((prev) =>
          prev.map((b) => (b.botId === botId ? { ...b, computerState: "bot_control" } : b)),
        );
        setLastDispatchedTicket(`${botId}:hand_back`);
        triggerRefresh();
      });
    },
    [setDispatchError, triggerRefresh],
  );

  const handleAutonomyChange = useCallback(
    (botId: string, level: 0 | 1 | 2 | 3) => {
      const scope = botErrorScope(botId);
      setDispatchError(null, scope);
      setBots((prev) => prev.map((b) => (b.botId === botId ? { ...b, autonomyLevel: level } : b)));
      void patchBot(botId, { autonomyLevel: level }).then((result) => {
        if (!result.ok) {
          setDispatchError(result.error, scope);
          triggerRefresh();
        }
      });
    },
    [setDispatchError, triggerRefresh],
  );

  const handleWriteModeChange = useCallback(
    (botId: string, writeMode: BotWriteMode) => {
      const scope = botErrorScope(botId);
      setDispatchError(null, scope);
      const seq = (writeModeSeqRef.current.get(botId) ?? 0) + 1;
      writeModeSeqRef.current.set(botId, seq);
      setBots((prev) => prev.map((b) => (b.botId === botId ? { ...b, writeMode } : b)));
      void patchBot(botId, { writeMode }).then((result) => {
        if (!mountedRef.current || writeModeSeqRef.current.get(botId) !== seq) return;
        if (!result.ok) {
          setDispatchError(result.error, scope);
          triggerRefresh();
          return;
        }
        const updated = result.bot;
        if (!updated) {
          triggerRefresh();
          return;
        }
        const confirmed = normalizeBotWriteMode(updated.writeMode);
        const effectiveWriteScope = readEffectiveWriteScope(updated.effectiveWriteScope, confirmed);
        setBots((prev) =>
          prev.map((b) =>
            b.botId === botId ? { ...b, writeMode: confirmed, effectiveWriteScope } : b,
          ),
        );
        triggerRefresh();
      });
    },
    [setDispatchError, triggerRefresh],
  );

  const handleToggleBotState = useCallback(
    (botId: string, nextState: "active" | "paused") => {
      const scope = botErrorScope(botId);
      setDispatchError(null, scope);
      void patchBot(botId, { state: nextState }).then((result) => {
        if (!result.ok) {
          setDispatchError(result.error, scope);
          return;
        }
        setBots((prev) =>
          prev.map((b) =>
            b.botId === botId ? { ...b, status: nextState === "paused" ? "paused" : "idle" } : b,
          ),
        );
        void queryClient.invalidateQueries({ queryKey: SIDEBAR_BOTS_QUERY_KEY });
        triggerRefresh();
      });
    },
    [queryClient, setDispatchError, triggerRefresh],
  );

  const pageAuthEpochRef = useRef(getComposerDraftAuthEpoch());
  const handleStopBotConversation = useCallback(
    async (botId: string, conversationId: string): Promise<boolean> => {
      const authEpoch = pageAuthEpochRef.current;
      if (authEpoch !== getComposerDraftAuthEpoch()) return false;
      const trimmedBotId = botId.trim();
      const trimmedConversationId = conversationId.trim();
      if (!trimmedBotId || !trimmedConversationId) return false;
      const scope = botErrorScope(trimmedBotId);
      const isSameScope = () => {
        if (
          selectedRoomIdRef.current !== null ||
          effectiveSelectedBotIdRef.current !== trimmedBotId
        ) {
          return false;
        }
        const currentConversationId =
          botTranscriptsRef.current[trimmedBotId]?.conversationId?.trim() ?? null;
        return !currentConversationId || currentConversationId === trimmedConversationId;
      };
      if (mountedRef.current && isSameScope()) {
        setDispatchError(null, scope);
      }
      const result = await postStopBotConversation(trimmedBotId, trimmedConversationId);
      if (authEpoch !== getComposerDraftAuthEpoch()) return false;
      if (!result.ok) {
        if (result.statusCode === 401) {
          useConnectionStore.getState().setAuth("unauthorized");
          return false;
        }
        if (mountedRef.current && isSameScope()) {
          setDispatchError(result.error, scope);
        }
        return false;
      }
      if (mountedRef.current && isSameScope()) {
        triggerRefresh();
      }
      return true;
    },
    [setDispatchError, triggerRefresh],
  );

  const showWrittenRoom = useCallback(
    (roomId: string, written: BotRoomSummary | null) => {
      if (written) {
        const epoch = ++roomSyncEpochRef.current;
        setRoomDetailsById((prev) => {
          const existing = prev[roomId]?.detail;
          return {
            ...prev,
            [roomId]: {
              detail: existing
                ? {
                    ...existing,
                    ...written,
                    replyProgress:
                      written.state === "TURN_ACTIVE" ? existing.replyProgress : undefined,
                    members: written.members ?? existing.members,
                    messages: written.messages ?? existing.messages,
                    ownerCards: written.ownerCards ?? existing.ownerCards,
                    workspacePath: written.workspacePath ?? existing.workspacePath,
                    workspaceLabel: written.workspaceLabel ?? existing.workspaceLabel,
                  }
                : written,
              epoch,
            },
          };
        });
      }
      void loadRoomDetail(roomId);
      triggerRefresh();
    },
    [loadRoomDetail, triggerRefresh],
  );

  const handleStopRoom = useCallback(
    (roomId: string, turnSeq?: number) => {
      const scope = roomErrorScope(roomId);
      setDispatchError(null, scope);
      void postStopBotRoom(roomId, turnSeq).then((result) => {
        if (!mountedRef.current) return;
        if (!result.ok) {
          setDispatchError(result.error, scope);
          return;
        }
        showWrittenRoom(roomId, result.room);
      });
    },
    [setDispatchError, showWrittenRoom],
  );

  const handleChangeRoom = useCallback(
    async (roomId: string, change: BotRoomChange) => {
      const result = await patchBotRoom(roomId, change);
      if (mountedRef.current) showWrittenRoom(roomId, result.ok ? result.room : null);
      return result;
    },
    [showWrittenRoom],
  );

  const handleEndRoom = useCallback(
    async (roomId: string) => {
      const conn = useConnectionStore.getState();
      const targetProfileId = deriveProfileId(conn.draftScope, conn.auth === "ok");
      const result = await postEndBotRoom(roomId);
      if (!result.ok) return result;
      useTurnBookmarksStore.getState().deleteRoom(roomId, targetProfileId);
      if (!mountedRef.current) return result;
      setRooms((prev) => prev.filter((room) => room.roomId !== roomId));
      if (selectedRoomIdRef.current === roomId) {
        selectedRoomIdRef.current = null;
        setSelectedRoomId(null);
        void routerRef.current?.navigate({ to: "/bots", replace: true });
      }
      triggerRefresh();
      return result;
    },
    [triggerRefresh],
  );

  const handleDeleteBot = useCallback(
    (botId: string) => {
      const scope = botErrorScope(botId);
      setDispatchError(null, scope);
      void deleteBot(botId).then((result) => {
        if (!mountedRef.current) return;
        if (!result.ok) {
          setDispatchError(result.error, scope);
          return;
        }
        setBots((prev) => prev.filter((b) => b.botId !== botId));
        useTurnBookmarksStore.getState().deleteBot(botId);
        if (effectiveSelectedBotIdRef.current === botId) {
          effectiveSelectedBotIdRef.current = "";
          setSelectedBotId("");
          void routerRef.current?.navigate({ to: "/bots", replace: true });
        }
        void queryClient.invalidateQueries({ queryKey: SIDEBAR_BOTS_QUERY_KEY });
        triggerRefresh();
      });
    },
    [queryClient, setDispatchError, triggerRefresh],
  );

  const listMenuTriggerRef = useRef<HTMLElement | null>(null);
  const {
    requestPause: requestListPause,
    requestArchive: requestListArchive,
    confirmDialog: listConfirmDialog,
  } = useBotStateConfirmations(
    (id) => bots.find((item) => item.botId === id)?.name,
    {
      pause: (id) => handleToggleBotState(id, "paused"),
      archive: (id) => handleDeleteBot(id),
    },
    { returnFocusTo: listMenuTriggerRef },
  );

  const genUiSubmitsRef = useRef(new Set<string>());
  const handleSubmitGenUiForm = useCallback(
    async (botId: string, blockId: string, values: Record<string, string>) => {
      const submitKey = `${botId}:${blockId}`;
      if (genUiSubmitsRef.current.has(submitKey)) return;
      const scope = botErrorScope(botId);
      genUiSubmitsRef.current.add(submitKey);
      setDispatchError(null, scope);
      const result = await submitBotGenUiForm(botId, blockId, values);
      genUiSubmitsRef.current.delete(submitKey);
      if (!mountedRef.current) return;
      if (!result.ok) {
        setDispatchError(result.error, scope);
        return;
      }
      setGenUiBlocksByBotId((prev) => ({
        ...prev,
        [botId]: (prev[botId] ?? []).filter((b) => b.blockId !== blockId),
      }));
      triggerRefresh();
    },
    [setDispatchError, triggerRefresh],
  );

  const setBotRunBusy = useCallback((botId: string, busy: boolean) => {
    if (busy) {
      runBusyByBotIdRef.current = { ...runBusyByBotIdRef.current, [botId]: true };
    } else {
      const next = { ...runBusyByBotIdRef.current };
      delete next[botId];
      runBusyByBotIdRef.current = next;
    }
    setRunBusyByBotId(runBusyByBotIdRef.current);
  }, []);

  const handleRunBot = useCallback(
    async (
      botId: string,
      prompt: string,
      projectId?: string,
      materialRef?: import("@codeden/contracts").MaterialRef,
      upload?: BotUpload,
      modelSelection?: BotModelSelection | null,
    ): Promise<true | false | { ok: false; error: string; code?: string; statusCode?: number }> => {
      const trimmed = prompt.trim();
      if ((!trimmed && !upload?.attachments.length) || runBusyByBotIdRef.current[botId])
        return false;
      setBotRunBusy(botId, true);
      setDispatchError(null);
      setDispatchError(null, botErrorScope(botId));
      const authEpoch = getComposerDraftAuthEpoch();
      const clientMessageId =
        upload?.clientMessageId ??
        useBotConversationSendStore.getState().pending.find((send) => send.botId === botId)
          ?.clientMessageId ??
        (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
          ? `web-${crypto.randomUUID()}`
          : `web-${Date.now()}-${Math.random().toString(36).slice(2, 10)}`);
      const stopSendToken = useBotConversationStopStore.getState().beginSend(botId);
      let ownAnswer: BotChatMessageRow | null = null;
      try {
        const currentConversationId = botTranscriptsRef.current[botId]?.conversationId ?? undefined;
        const outcome = await dispatchBotMessageOrFallback(botId, trimmed, {
          conversationId: currentConversationId,
          clientMessageId,
          attachments: upload?.attachments,
          projectId,
          materialRef,
          ...(modelSelection ? { modelSelection } : {}),
        });
        if (outcome.kind === "chat") {
          const chatResult = outcome.result;
          ownAnswer = chatResult.assistantMessage;
          if (mountedRef.current) {
            const currentTranscript =
              botTranscriptsRef.current[botId] ?? createEmptyBotTranscript(botId);
            const nextTranscript = upsertLocalBotMessages(
              currentTranscript,
              chatResult.conversationId,
              [chatResult.userMessage, chatResult.assistantMessage],
            );
            commitTranscript(botId, nextTranscript);
            setStreamingMessageByBotId((prev) => {
              const stream = prev[botId] ?? null;
              if (!stream || !shouldReleaseBotStream(stream, nextTranscript.rows, null)) {
                return prev;
              }
              return { ...prev, [botId]: null };
            });
            triggerRefresh();
          }
          return true;
        }
        if (outcome.kind === "error" && outcome.statusCode === 401) {
          if (authEpoch === getComposerDraftAuthEpoch()) {
            useConnectionStore.getState().setAuth("unauthorized");
          }
          return false;
        }
        if (outcome.kind === "error") {
          return {
            ok: false,
            error: outcome.error,
            code: outcome.code,
            statusCode: outcome.statusCode,
          };
        }
        const result = outcome.result;
        if (mountedRef.current) {
          setBotRunsByBotId((prev) => {
            const existing = prev[botId] ?? [];
            const deduped = existing.filter((r) => r.runId !== result.run.runId);
            return { ...prev, [botId]: [result.run, ...deduped] };
          });
          triggerRefresh();
        }
        return true;
      } finally {
        useBotConversationStopStore
          .getState()
          .endSend(stopSendToken, authEpoch === getComposerDraftAuthEpoch() ? ownAnswer : null);
        if (mountedRef.current) {
          setBotRunBusy(botId, false);
        } else {
          const next = { ...runBusyByBotIdRef.current };
          delete next[botId];
          runBusyByBotIdRef.current = next;
        }
      }
    },
    [commitTranscript, setBotRunBusy, setDispatchError, triggerRefresh],
  );

  const handleToggleRoutine = useCallback(
    async (botId: string, routineId: string, paused: boolean): Promise<string | null> => {
      const scope = botErrorScope(botId);
      setDispatchError(null, scope);
      const result = await patchBotRoutine(botId, routineId, paused);
      if (!mountedRef.current) return null;
      if (!result.ok) {
        setDispatchError(result.error, scope);
        return result.error;
      }
      setBots((prev) =>
        prev.map((b) =>
          b.botId === botId
            ? {
                ...b,
                routines: b.routines.map((rt) =>
                  rt.routineId === routineId
                    ? {
                        ...rt,
                        paused: result.paused,
                      }
                    : rt,
                ),
              }
            : b,
        ),
      );
      triggerRefresh();
      return null;
    },
    [setDispatchError, triggerRefresh],
  );

  const handleSubscribeComputerFrames = useCallback(
    (botId: string) => {
      return subscribeBotComputerStream({
        botId,
        onConnected: (connected) => {
          if (effectiveSelectedBotIdRef.current === botId) {
            setLiveComputerConnected(connected);
          }
        },
        onStatus: (evt) => {
          const nextComputerState = normalizeBotComputerState(evt.computerState, evt.takeoverState);
          const redacted =
            nextComputerState === "human_control" || evt.takeoverState === "user_takeover";
          setBots((prev) =>
            prev.map((b) =>
              b.botId === evt.botId ? { ...b, computerState: nextComputerState } : b,
            ),
          );
          if (effectiveSelectedBotIdRef.current !== evt.botId) return;
          setStatus((prev) =>
            prev
              ? {
                  ...prev,
                  arbiterOwner: evt.arbiterOwner ?? prev.arbiterOwner ?? null,
                  takeoverState: evt.takeoverState ?? prev.takeoverState ?? null,
                }
              : prev,
          );
          setLiveComputerFrame((prev) => ({
            botId: evt.botId,
            timestamp: evt.at ?? Date.now(),
            seq: prev?.seq,
            url: redacted ? null : (prev?.url ?? null),
            previewUrl: !redacted && prev?.botId === evt.botId ? prev.previewUrl : null,
            redacted,
            arbiterOwner: evt.arbiterOwner,
          }));
        },
        onFrame: (frame, blob) => {
          if (effectiveSelectedBotIdRef.current !== frame.botId) return;
          let previewUrl: string | null = null;
          if (blob) {
            previewUrl = frameBlobLru.put(`${frame.botId}:${frame.seq ?? frame.timestamp}`, blob);
          }
          setLiveComputerFrame({
            ...frame,
            previewUrl,
          });
        },
      });
    },
    [frameBlobLru],
  );

  const restoreStatusFocus = useRef<"toggle" | "menu" | null>(null);
  useLayoutEffect(() => {
    restoreStatusFocus.current = null;
  });
  const stopButtonRef = useCallback((button: HTMLButtonElement | null) => {
    if (!button) return;
    if (restoreStatusFocus.current === "toggle" && document.activeElement === document.body) {
      const menu = button.closest("details");
      const target = menu && !menu.open ? menu.querySelector("summary") : button;
      target?.focus();
    }
    return () => {
      if (button === document.activeElement) restoreStatusFocus.current = "toggle";
    };
  }, []);
  const statusMenuRef = useCallback((menu: HTMLElement | null) => {
    if (!menu) return;
    const target = menu instanceof HTMLDetailsElement ? menu.querySelector("summary") : menu;
    if (
      (restoreStatusFocus.current === "menu" || restoreStatusFocus.current === "toggle") &&
      document.activeElement === document.body
    ) {
      target?.focus();
    }
    return () => {
      if (target && target === document.activeElement) restoreStatusFocus.current = "menu";
    };
  }, []);

  useLayoutEffect(() => {
    const el = dispatchErrorRef.current;
    if (!displayedDispatchError || !el) {
      setDispatchErrorOverflow(false);
      setDispatchErrorOpen(false);
      return;
    }
    const measure = () => setDispatchErrorOverflow(el.scrollHeight > el.clientHeight + 1);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [displayedDispatchError]);

  const estopBusyRef = useRef(false);
  const handleToggleEstop = useCallback(
    (button: HTMLButtonElement) => {
      if (estopBusyRef.current || !status?.estop) return;
      estopBusyRef.current = true;
      button.focus({ preventScroll: true });
      setEstopBusy(true);
      setDispatchError(null);
      void postToggleEstop(false, "owner_ui_estop_release").then((result) => {
        estopBusyRef.current = false;
        setEstopBusy(false);
        if (!result.ok) {
          setDispatchError(result.error);
          return;
        }
        setStatus((prev) => ({
          estop: result.estop,
          estopEpoch: result.estopEpoch ?? prev?.estopEpoch,
          runDriverRunning: prev?.runDriverRunning ?? false,
          classBEnabled: prev?.classBEnabled ?? false,
          arbiterOwner: prev?.arbiterOwner ?? null,
          takeoverState: prev?.takeoverState ?? null,
        }));
        if (!result.estop) {
          requestAnimationFrame(() => {
            if (!mountedRef.current) return;
            const candidate =
              ambientActionsTriggerRef.current ??
              document.querySelector<HTMLElement>(
                '[data-testid="toggle-inspector-btn"], [data-testid="open-create-bot-btn"], [data-testid="ambient-palette-trigger"]',
              );
            candidate?.focus({ preventScroll: true });
          });
        }
        triggerRefresh();
      });
    },
    [setDispatchError, status?.estop, triggerRefresh],
  );

  const handleInitialSettingsConsumed = useCallback(() => {
    const botId = routeBotId || effectiveSelectedBotIdRef.current;
    if (!botId || !routerRef.current) return;
    void routerRef.current.navigate({
      to: "/bots/$botId",
      params: { botId },
      search: {},
      replace: true,
    });
  }, [routeBotId]);

  const handleCreateBot = useCallback(
    (values: CreateBotFormValues) => {
      setCreateBusy(true);
      setCreateError(null);
      void postCreateBot(values).then((result) => {
        setCreateBusy(false);
        if (!result.ok) {
          setCreateError(result.error);
          return;
        }
        hydrationSeqRef.current += 1;
        hydrationAbortRef.current?.abort();
        const createdItem = mapApiBotToRosterItem(result.bot);
        botScopeSeqRef.current += 1;
        setScopedLibraryByBotId({});
        closePage();
        setBots((prev) => [...prev, createdItem]);
        setSelectedBotId(createdItem.botId);
        effectiveSelectedBotIdRef.current = createdItem.botId;
        setBotFocusNonce((n) => n + 1);
        setCreateModalOpen(false);
        pageScrollRef.current?.scrollTo?.({ top: 0, behavior: "smooth" });
        if (routerRef.current) {
          void routerRef.current.navigate({
            to: "/bots/$botId",
            params: { botId: createdItem.botId },
          });
        }
        triggerRefresh();
      });
    },
    [closePage, triggerRefresh],
  );

  const handlePreviewPack = useCallback(
    (pack: ScenarioPackV1) => {
      setDispatchError(null);
      setInstallingPackId(pack.packId);
      void previewPackInstall(pack).then((result) => {
        setInstallingPackId(null);
        if (!result.ok) {
          setDispatchError(result.error);
          return;
        }
        setPendingPackFiles(result.files);
        setPendingPackPolicyEpoch(result.policyEpoch);
        setPendingPreviewPack(pack);
        setInstallPreview(result.preview);
      });
    },
    [setDispatchError],
  );

  const handleConfirmPackInstall = useCallback(
    (intentId: string) => {
      if (!installPreview || !pendingPackFiles) {
        setInstallPreview(null);
        setPendingPreviewPack(null);
        return;
      }
      setDispatchError(null);
      const resolvedPolicyEpoch =
        pendingPackPolicyEpoch ?? status?.policyEpoch ?? status?.estopEpoch;
      void approveAndCommitPackInstall({
        intentId,
        previewSha256: installPreview.previewSha256,
        files: pendingPackFiles,
        ...(typeof resolvedPolicyEpoch === "number" ? { policyEpoch: resolvedPolicyEpoch } : {}),
      }).then((result) => {
        if (!result.ok) {
          setDispatchError(result.error);
          return;
        }
        hydrationSeqRef.current += 1;
        hydrationAbortRef.current?.abort();
        setInstallPreview(null);
        setPendingPreviewPack(null);
        setPendingPackFiles(null);
        setPendingPackPolicyEpoch(null);
        if (result.botId) {
          if (result.botId !== effectiveSelectedBotIdRef.current) {
            botScopeSeqRef.current += 1;
            setScopedLibraryByBotId({});
            closePage();
          }
          setSelectedBotId(result.botId);
          effectiveSelectedBotIdRef.current = result.botId;
          if (routerRef.current) {
            void routerRef.current.navigate({
              to: "/bots/$botId",
              params: { botId: result.botId },
            });
          }
        }
        setBotFocusNonce((n) => n + 1);
        pageScrollRef.current?.scrollTo?.({ top: 0, behavior: "smooth" });
        triggerRefresh();
      });
    },
    [
      closePage,
      installPreview,
      pendingPackFiles,
      pendingPackPolicyEpoch,
      setDispatchError,
      status?.estopEpoch,
      status?.policyEpoch,
      triggerRefresh,
    ],
  );

  const handleSelectLibraryEntry = useCallback(
    (entry: BotLibraryEntry) => {
      const currentBotId = effectiveSelectedBotIdRef.current;
      if (currentBotId && entry.botId !== currentBotId) return;
      if (entry.category === "pages") openPage(entry.botId, entry.id);
    },
    [openPage],
  );

  const handleCreateRoom = useCallback(async () => {
    const trimmedName = roomCreateName.trim();
    if (!trimmedName || roomCreateMembers.length < 2 || roomCreateBusy) return;
    const attempt = ++roomCreateAttempt.current;
    const location = routerRef.current?.history.location;
    const epoch = getComposerDraftAuthEpoch();
    const start = useConnectionStore.getState();
    setRoomCreateBusy(true);
    setRoomCreateError(null);
    try {
      const result = await postCreateBotRoom({
        name: trimmedName,
        memberBotIds: roomCreateMembers,
        mode: "pipeline",
        autoRun: false,
      });
      const current = useConnectionStore.getState();
      if (
        !mountedRef.current ||
        epoch !== getComposerDraftAuthEpoch() ||
        current.auth === "unauthorized" ||
        current.hostInstanceId !== start.hostInstanceId ||
        current.accountScope !== start.accountScope ||
        (start.draftScope &&
          (!current.draftScope || !sameDraftScope(start.draftScope, current.draftScope)))
      )
        return;
      if (
        attempt !== roomCreateAttempt.current ||
        location !== routerRef.current?.history.location
      ) {
        if (result.ok) void loadHydration();
        return;
      }
      if (!result.ok) {
        setRoomCreateError(result.error);
        return;
      }
      closeRoomCreate();
      setRoomCreateName("");
      setRoomCreateMembers([]);
      setRooms((prev) => [
        result.room,
        ...prev.filter((item) => item.roomId !== result.room.roomId),
      ]);
      selectedRoomIdRef.current = result.room.roomId;
      setSelectedRoomId(result.room.roomId);
      if (routerRef.current) {
        void routerRef.current.navigate({
          to: "/bots",
          search: { room: result.room.roomId },
          replace: true,
        });
      } else {
        void loadRoomDetailRef.current(result.room.roomId);
      }
      triggerRefresh();
    } finally {
      if (attempt === roomCreateAttempt.current && mountedRef.current) setRoomCreateBusy(false);
    }
  }, [
    closeRoomCreate,
    loadHydration,
    roomCreateBusy,
    roomCreateMembers,
    roomCreateName,
    triggerRefresh,
  ]);

  const estopButton = status?.estop ? (
    <Button
      type="button"
      size="sm"
      variant="outline"
      className="max-md:h-[var(--sz-control-lg)]"
      ref={stopButtonRef}
      data-testid="estop-toggle-btn"
      disabled={viewOnly}
      aria-disabled={viewOnly || estopBusy}
      pending={estopBusy}
      onKeyDown={(event) => {
        if (event.repeat && (event.key === "Enter" || event.key === " ")) event.preventDefault();
      }}
      onClick={(event) => handleToggleEstop(event.currentTarget)}
    >
      전체 봇 다시 켜기
    </Button>
  ) : null;

  const activeView: "list" | "bot" | "room" = selectedRoomId
    ? "room"
    : effectiveSelectedBotId
      ? "bot"
      : "list";
  const activeBotItem = effectiveSelectedBotId
    ? (bots.find((item) => item.botId === effectiveSelectedBotId) ?? null)
    : null;
  const activeRoomItem = selectedRoomId
    ? (mergedRooms.find((item) => item.roomId === selectedRoomId) ?? null)
    : null;

  const openCreateBotModal = useCallback(() => {
    setCreateError(null);
    setCreateInitialDraft(null);
    setCreateNonce((n) => n + 1);
    setCreateModalOpen(true);
  }, []);

  const openBotDetail = useCallback(
    (id: string) => {
      if (id !== effectiveSelectedBotIdRef.current) {
        botScopeSeqRef.current += 1;
        closePage();
      }
      effectiveSelectedBotIdRef.current = id;
      setSelectedBotId(id);
      setSelectedRoomId(null);
      if (routerRef.current) {
        void routerRef.current.navigate({ to: "/bots/$botId", params: { botId: id } });
      }
    },
    [closePage],
  );

  const handleBackToList = useCallback(() => {
    botScopeSeqRef.current += 1;
    closePage();
    effectiveSelectedBotIdRef.current = "";
    setSelectedBotId("");
    setSelectedRoomId(null);
    if (routerRef.current) {
      void routerRef.current.navigate({ to: "/bots" });
    }
  }, [closePage]);

  const overviewPackGallery = (
    <BotPackGallery
      packs={packs}
      selectedBotId={effectiveSelectedBotId}
      bots={bots}
      botRunsByBotId={botRunsByBotId}
      botMessagesByBotId={botMessagesByBotId}
      installingPackId={installingPackId}
      estopActive={status?.estop === true}
      templatesOpen={templatesModalOpen}
      onTemplatesOpenChange={setTemplatesModalOpen}
      externalTemplatesData={galleryTemplatesData}
      onPreviewPack={handlePreviewPack}
      onOpenCreateBot={openCreateBotModal}
      onSelectExistingBot={openBotDetail}
      onDuplicateBot={(bot) => {
        setCreateError(null);
        setCreateInitialDraft({
          displayName: `${bot.name} 사본`,
          role: bot.role,
          ...(bot.instructionsMd ? { instructionsMd: bot.instructionsMd } : {}),
          ...(bot.originTemplateId ? { originTemplateId: bot.originTemplateId } : {}),
        });
        setCreateNonce((n) => n + 1);
        setCreateModalOpen(true);
      }}
      onTemplateCommitted={(botId) => {
        if (botId) {
          if (botId !== effectiveSelectedBotIdRef.current) {
            setScopedLibraryByBotId({});
          }
          openBotDetail(botId);
        }
        triggerRefresh();
      }}
    />
  );

  const dispatchErrorBanner = displayedDispatchError ? (
    <div
      data-keep-focus
      className="flex shrink-0 items-start gap-[var(--s2u)] px-[var(--s4u)] py-[var(--s1u)]"
    >
      <div
        ref={dispatchErrorRef}
        role="alert"
        tabIndex={-1}
        data-testid="bots-dispatch-error"
        className="line-clamp-2 min-w-0 flex-1 wrap-anywhere text-[length:var(--t-2xs)] font-medium text-failed"
      >
        {displayedDispatchError}
      </div>
      {dispatchErrorOverflow ? (
        <Button
          type="button"
          size="sm"
          variant="outline"
          className="shrink-0 max-md:min-h-[var(--sz-control-lg)]"
          data-testid="bots-dispatch-error-more"
          onClick={() => setDispatchErrorOpen(true)}
        >
          오류 전체 보기
        </Button>
      ) : null}
    </div>
  ) : null;

  const botWorkspaceProps = {
    bots,
    rooms: mergedRooms,
    needsYouCards,
    studios,
    afProjects,
    selectedBotId: effectiveSelectedBotId,
    onSelectBot: openBotDetail,
    selectedRoomId,
    onSelectRoom: handleSelectRoom,
    onStopRoom: handleStopRoom,
    onChangeRoom: handleChangeRoom,
    onEndRoom: handleEndRoom,
    onRefreshRoom: (roomId: string) => {
      void loadRoomDetail(roomId);
    },
    onOpenCreateBot: openCreateBotModal,
    onDispatchTicket: handleDispatchTicket,
    settlingApprovalIds,
    onTakeControl: handleTakeControl,
    onHandBackControl: handleHandBackControl,
    onAutonomyChange: handleAutonomyChange,
    onWriteModeChange: handleWriteModeChange,
    onSubscribeComputerFrames: handleSubscribeComputerFrames,
    liveComputerFrame,
    liveComputerConnected,
    onToggleBotState: handleToggleBotState,
    onStopBotConversation: handleStopBotConversation,
    onDeleteBot: handleDeleteBot,
    focusBotTrigger: botFocusNonce,
    initialOpenSettings,
    onInitialSettingsConsumed: handleInitialSettingsConsumed,
    botRuns: effectiveSelectedBotId ? (botRunsByBotId[effectiveSelectedBotId] ?? []) : [],
    botMessages: effectiveSelectedBotId ? (botMessagesByBotId[effectiveSelectedBotId] ?? []) : [],
    hasOlderMessages: effectiveSelectedBotId
      ? hasOlderBotMessages(
          botTranscriptsByBotId[effectiveSelectedBotId] ??
            createEmptyBotTranscript(effectiveSelectedBotId),
        )
      : false,
    loadingOlderMessages: effectiveSelectedBotId
      ? isLoadingOlderBotMessages(
          botTranscriptsByBotId[effectiveSelectedBotId] ??
            createEmptyBotTranscript(effectiveSelectedBotId),
        )
      : false,
    onLoadOlderMessages: () => {
      void loadOlderOnce();
    },
    onFindBotMessage: handleFindBotMessage,
    streamingChatMessage: effectiveSelectedBotId
      ? (streamingMessageByBotId[effectiveSelectedBotId] ?? null)
      : null,
    genUiBlocks: effectiveSelectedBotId ? (genUiBlocksByBotId[effectiveSelectedBotId] ?? []) : [],
    activeConversationId: effectiveSelectedBotId
      ? (botTranscriptsByBotId[effectiveSelectedBotId]?.conversationId ?? null)
      : null,
    onSubmitGenUiForm: handleSubmitGenUiForm,
    runBusy: Boolean(effectiveSelectedBotId && runBusyByBotId[effectiveSelectedBotId]),
    estopActive: status?.estop === true,
    onRunBot: handleRunBot,
    onToggleRoutine: handleToggleRoutine,
    boardSnapshot: workBoard.snapshot,
    boardCount: (() => {
      const counts = getWorkBoardSummaryCounts(
        workBoard.projection,
        workBoard.filter,
        workBoard.filterReady,
      );
      return counts.workingCount + counts.needsYouCount;
    })(),
    onOpenBoard: () => setBoardSheetOpen(true),
    guaranteeGrade: status?.guaranteeGrade ?? null,
    estopEpoch: status?.estopEpoch ?? 0,
    loading: hydrationPhase === "loading",
    loadError: bots.length === 0 ? hydrationError : null,
    retrying: retryingHydration,
    onRetryLoad: handleRetryHydration,
    onAcceptFirstChatProposal: (botId: string, templateId: string) => {
      void acceptFirstChatOnboarding(botId, templateId)
        .then(() => {
          triggerRefresh();
        })
        .catch((err) => {
          setDispatchError(
            err instanceof Error ? err.message : "첫 대화 예약 추가에 실패했습니다.",
            botErrorScope(botId),
          );
        });
    },
    onRefreshWorkspace: triggerRefresh,
  };

  const botBoardCounts = getWorkBoardSummaryCounts(
    workBoard.projection,
    workBoard.filter,
    workBoard.filterReady,
  );
  const botBoardHasActivity =
    botBoardCounts.workingCount > 0 || botBoardCounts.needsYouCount > 0 || workBoard.error !== null;
  const collapsibleWorkBoard =
    activeView === "bot" && !botBoardHasActivity ? null : (
      <div
        className={cn(
          "shrink-0 border-b border-line px-[var(--s4u)] py-[var(--s2u)] short-viewport:border-b-0 short-viewport:py-0",
          activeView === "room" && "max-md:hidden short-viewport:hidden",
        )}
      >
        <CollapsibleWorkBoard
          projection={workBoard.projection}
          filter={workBoard.filter}
          filterReady={workBoard.filterReady}
          onFilterChange={workBoard.setFilter}
          loading={workBoard.loading}
          error={workBoard.error}
          onRetry={() => void workBoard.retry()}
          onLoadMore={() => void workBoard.loadMore()}
          onSelectBot={openBotDetail}
        />
      </div>
    );

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-clip bg-bg" data-testid="bots-page">
      {activeView === "bot" ? (
        <BotWorkspace
          {...botWorkspaceProps}
          onBeforeOpenOverlay={(afterClose) => {
            headerOpeningDialogRef.current = true;
            headerAfterCloseFocusRef.current = afterClose ?? null;
          }}
          searchReturnFocusRef={ambientActionsTriggerRef}
          renderBotChrome={({
            header,
            headerSearch,
            botMenuItems,
            botSearchOpen,
            thread,
            rail,
            composer,
            inspector,
            inspectorOpen,
          }) => (
            <>
              <BotsUnifiedHeader
                view="bot"
                botsCount={bots.length}
                activeBot={activeBotItem}
                activeRoom={activeRoomItem}
                botHeaderContent={header}
                botHeaderSearch={headerSearch}
                botMenuItems={botMenuItems}
                botSearchOpen={botSearchOpen}
                status={status}
                viewOnly={viewOnly}
                lastDispatchedTicket={lastDispatchedTicket}
                estopButton={estopButton}
                statusMenuRef={statusMenuRef}
                openCreateRoomTriggerRef={openCreateRoomTriggerRef}
                actionsTriggerRef={ambientActionsTriggerRef}
                openingDialogRef={headerOpeningDialogRef}
                afterMenuCloseFocusRef={headerAfterCloseFocusRef}
                onOpenCreateRoom={openRoomCreate}
                onOpenCreateBot={openCreateBotModal}
                onBackToList={handleBackToList}
              />
              {dispatchErrorBanner}
              {collapsibleWorkBoard}
              <div
                className={
                  inspectorOpen && inspector
                    ? "grid min-h-0 flex-1 grid-cols-1 grid-rows-[minmax(0,1fr)] overflow-hidden lg:grid-cols-12 lg:grid-rows-[minmax(0,1fr)_auto] lg:overflow-x-clip lg:overflow-y-auto lg:overscroll-contain lg:scroll-thin"
                    : "grid min-h-0 flex-1 grid-cols-1 grid-rows-[minmax(calc(var(--s8u)*2),1fr)_auto] overflow-x-clip overflow-y-auto overscroll-contain scroll-thin lg:grid-cols-12 lg:grid-rows-[minmax(0,1fr)_auto]"
                }
              >
                <div
                  className={`relative flex min-h-0 flex-col lg:col-start-1 lg:row-start-1 ${inspectorOpen && inspector ? "max-lg:invisible max-lg:pointer-events-none max-lg:col-start-1 max-lg:row-start-1 lg:col-span-8" : "lg:col-span-12"}`}
                >
                  <div
                    ref={pageScrollRef}
                    className="flex min-h-0 flex-1 flex-col gap-[var(--s4u)] overflow-y-auto overscroll-contain scroll-pb-[var(--s6u)] scroll-thin px-[var(--s4u)] pt-[var(--s4u)] pb-[var(--s4u)]"
                    data-testid="bots-content-scroll"
                  >
                    {thread}
                    {libraryEntries.length > 0 ? (
                      <div
                        ref={librarySectionRef}
                        className="mx-auto w-full max-w-[var(--sz-composer-max-width)] shrink-0"
                      >
                        <BotLibraryPanel
                          key={effectiveSelectedBotId || "all"}
                          entries={libraryEntries}
                          onSelectEntry={handleSelectLibraryEntry}
                        />
                      </div>
                    ) : null}
                  </div>
                  {rail}
                </div>
                {inspectorOpen && inspector ? inspector : null}
                {composer ? (
                  <div
                    className={`shrink-0 bg-bg px-[var(--s4u)] pt-[var(--s2u)] pb-[var(--s3u)] lg:col-start-1 lg:row-start-2 ${inspectorOpen && inspector ? "max-lg:hidden lg:col-span-8" : "lg:col-span-12"}`}
                  >
                    {composer}
                  </div>
                ) : null}
              </div>
            </>
          )}
        />
      ) : activeView === "room" ? (
        <BotWorkspace
          {...botWorkspaceProps}
          renderBotChrome={({ thread, rail }) => (
            <>
              <BotsUnifiedHeader
                view="room"
                botsCount={bots.length}
                activeBot={activeBotItem}
                activeRoom={activeRoomItem}
                status={status}
                viewOnly={viewOnly}
                lastDispatchedTicket={lastDispatchedTicket}
                estopButton={estopButton}
                statusMenuRef={statusMenuRef}
                openCreateRoomTriggerRef={openCreateRoomTriggerRef}
                actionsTriggerRef={ambientActionsTriggerRef}
                openingDialogRef={headerOpeningDialogRef}
                onOpenCreateRoom={openRoomCreate}
                onOpenCreateBot={openCreateBotModal}
                onBackToList={handleBackToList}
              />
              {dispatchErrorBanner}
              {collapsibleWorkBoard}
              <div className="relative flex min-h-0 flex-1 flex-col">
                <div
                  ref={pageScrollRef}
                  className="flex min-h-0 flex-1 flex-col gap-[var(--s5u)] overflow-y-auto scroll-pb-[calc(var(--s8u)+var(--s2u))] scroll-thin *:shrink-0 px-[var(--s3_5u)] pt-[var(--s3_5u)] pb-[var(--s3u)] md:pb-0"
                  data-testid="bots-content-scroll"
                >
                  {thread}
                </div>
                {rail}
              </div>
            </>
          )}
        />
      ) : (
        <>
          <BotsUnifiedHeader
            view={activeView}
            botsCount={bots.length}
            activeBot={activeBotItem}
            activeRoom={activeRoomItem}
            status={status}
            viewOnly={viewOnly}
            lastDispatchedTicket={lastDispatchedTicket}
            estopButton={estopButton}
            statusMenuRef={statusMenuRef}
            openCreateRoomTriggerRef={openCreateRoomTriggerRef}
            actionsTriggerRef={ambientActionsTriggerRef}
            openingDialogRef={headerOpeningDialogRef}
            onOpenCreateRoom={openRoomCreate}
            onOpenCreateBot={openCreateBotModal}
            onBackToList={handleBackToList}
          />
          {dispatchErrorBanner}
          {collapsibleWorkBoard}
          <div
            ref={pageScrollRef}
            className={`flex min-h-0 flex-1 flex-col gap-[var(--s5u)] overflow-y-auto scroll-pb-[calc(var(--s8u)+var(--s2u))] scroll-thin *:shrink-0 ${selectedRoomId ? "px-[var(--s3_5u)] pt-[var(--s3_5u)] pb-[var(--s3u)] md:pb-0" : "p-[var(--s4u)] pb-[calc(var(--s8u)+var(--s2u))]"}`}
            data-testid="bots-content-scroll"
          >
            {activeView === "list" ? (
              <>
                <BotListOverview
                  isPhone={viewport.phone}
                  bots={bots}
                  rooms={mergedRooms}
                  needsYouCards={needsYouCards}
                  loading={hydrationPhase === "loading"}
                  loadError={hydrationError}
                  retrying={retryingHydration}
                  estopActive={status?.estop === true}
                  viewOnly={viewOnly}
                  selectedBotId={effectiveSelectedBotId}
                  onRetry={handleRetryHydration}
                  onSelectBot={openBotDetail}
                  onSelectRoom={(roomId) => handleSelectRoom(roomId)}
                  onOpenCreateBot={openCreateBotModal}
                  onOpenBotSettings={(id) => {
                    if (routerRef.current) {
                      void routerRef.current.navigate({
                        to: "/bots/$botId",
                        params: { botId: id },
                        search: { settings: true },
                      });
                    } else {
                      openBotDetail(id);
                    }
                  }}
                  onAutonomyChange={handleAutonomyChange}
                  onToggleBotState={handleToggleBotState}
                  onRequestPauseBot={requestListPause}
                  onRequestArchiveBot={requestListArchive}
                  onMenuTriggerChange={(el) => {
                    listMenuTriggerRef.current = el;
                  }}
                />
                {listConfirmDialog}
                <BotsOverviewFooter
                  boardSnapshot={workBoard.snapshot}
                  libraryCount={libraryEntries.length}
                  onOpenBoard={() => setBoardSheetOpen(true)}
                  onScrollToLibrary={
                    libraryEntries.length > 0
                      ? () =>
                          librarySectionRef.current?.scrollIntoView?.({
                            behavior: "smooth",
                            block: "start",
                          })
                      : undefined
                  }
                >
                  {overviewPackGallery}
                  {libraryEntries.length > 0 ? (
                    <div ref={librarySectionRef}>
                      <BotLibraryPanel
                        key={effectiveSelectedBotId || "all"}
                        entries={libraryEntries}
                        onSelectEntry={handleSelectLibraryEntry}
                      />
                    </div>
                  ) : null}
                </BotsOverviewFooter>
              </>
            ) : (
              <BotWorkspace {...botWorkspaceProps} />
            )}
          </div>
        </>
      )}

      {!activeBundle && (pageBlocked || pageError || pageLoading) ? (
        <StoredPageNotice
          state={pageBlocked ?? (pageError ? "error" : "loading")}
          error={pageError}
          onClose={closePage}
          onRetry={retryPage}
        />
      ) : null}
      {activeBundle ? (
        <BotPagesViewer
          key={`${activeBundle.botId}:${activeBundle.pageId}:${activeBundle.version}`}
          bundle={activeBundle}
          onClose={closePage}
        />
      ) : null}

      {installPreview
        ? (() => {
            const pendingPackCopy = pendingPreviewPack
              ? resolveLocalizedPackCopy(pendingPreviewPack, lang)
              : null;
            return (
              <BotPackInstallerModal
                preview={installPreview}
                displayPackName={pendingPackCopy?.title}
                packSummary={pendingPackCopy?.summary}
                isBuiltinCatalog={Boolean(pendingPackCopy?.packId)}
                onConfirmInstall={handleConfirmPackInstall}
                onCancel={() => {
                  setInstallPreview(null);
                  setPendingPreviewPack(null);
                  setPendingPackFiles(null);
                }}
              />
            );
          })()
        : null}

      <BotCreateModal
        key={createNonce}
        open={createModalOpen}
        busy={createBusy}
        error={createError}
        initialDraft={createInitialDraft}
        packs={packs}
        installingPackId={installingPackId}
        onPreviewPack={(pack) => {
          setCreateInitialDraft(null);
          setCreateModalOpen(false);
          handlePreviewPack(pack);
        }}
        onOpenTemplates={
          activeView === "list"
            ? () => {
                setCreateInitialDraft(null);
                setCreateModalOpen(false);
                void fetchBotTemplates(effectiveSelectedBotId || undefined)
                  .then((loaded) => {
                    setGalleryTemplatesData(loaded);
                    setTemplatesModalOpen(true);
                  })
                  .catch((err) => {
                    setDispatchError(
                      err instanceof Error ? err.message : "템플릿 목록을 불러오지 못했습니다.",
                    );
                  });
              }
            : undefined
        }
        onSubmit={handleCreateBot}
        onCancel={() => {
          setCreateInitialDraft(null);
          setCreateModalOpen(false);
        }}
      />

      <ActionSheetDialog
        open={roomCreateOpen}
        onOpenChange={(nextOpen) => {
          if (!nextOpen) closeRoomCreate();
        }}
        returnFocusTo={viewport.phone ? ambientActionsTriggerRef : openCreateRoomTriggerRef}
        testId="room-create-modal"
        title="새 그룹 대화"
        description="두 명 이상 선택하세요. 참여한 봇은 그룹의 모든 메시지를 볼 수 있어요."
        footer={
          <>
            <Button
              type="button"
              variant="secondary"
              size="sm"
              data-testid="room-create-cancel-btn"
              onClick={closeRoomCreate}
            >
              취소
            </Button>
            <Button
              type="submit"
              variant="default"
              size="sm"
              form="room-create-sheet-form"
              data-testid="room-create-submit-btn"
              disabled={roomCreateBusy || !roomCreateName.trim() || roomCreateMembers.length < 2}
            >
              {roomCreateBusy ? "만드는 중..." : "그룹 만들기"}
            </Button>
          </>
        }
      >
        <form
          id="room-create-sheet-form"
          className="flex flex-col gap-[var(--s4u)]"
          onSubmit={(event) => {
            event.preventDefault();
            void handleCreateRoom();
          }}
        >
          {roomCreateError ? (
            <div
              role="alert"
              data-testid="room-create-error"
              className="rounded-[var(--r-md)] border border-destructive/40 bg-destructive/10 px-[var(--s3u)] py-[var(--s2u)] text-xs text-destructive"
            >
              {roomCreateError}
            </div>
          ) : null}
          <label className="flex flex-col gap-[var(--s1u)] text-xs">
            <span className="font-semibold text-muted-foreground">그룹 이름</span>
            <input
              type="text"
              aria-label="그룹 이름"
              data-testid="room-create-name-input"
              maxLength={60}
              value={roomCreateName}
              onChange={(event) => setRoomCreateName(event.target.value)}
              placeholder="예시 · 배포 점검"
              className="h-10 rounded-[var(--r-md)] border border-[var(--line-2)] bg-[var(--sunk)] px-[var(--s3u)] text-sm text-foreground outline-none focus:border-[var(--fg3)] focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))]"
            />
          </label>
          <div className="flex flex-col gap-[var(--s2u)] text-xs">
            <div className="flex items-center justify-between gap-[var(--s2u)]">
              <span className="font-semibold text-muted-foreground">참여할 봇</span>
              <span
                role="status"
                data-testid="room-create-member-count"
                className="text-[var(--t-3xs)] text-muted-foreground"
              >
                {roomCreateMembers.length}명 선택
              </span>
            </div>
            <div className="flex max-h-48 flex-col gap-[var(--s1u)] overflow-y-auto rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)] p-[var(--s2u)]">
              {bots.map((bot) => {
                const checked = roomCreateMembers.includes(bot.botId);
                return (
                  <label
                    key={bot.botId}
                    data-testid={`room-member-option-${bot.botId}`}
                    data-touch-target="true"
                    className="flex cursor-pointer items-center gap-[var(--s2u)] rounded-[var(--r-sm)] px-[var(--s2u)] py-[var(--s1u)] hover:bg-[var(--hov)]"
                  >
                    <input
                      type="checkbox"
                      checked={checked}
                      onChange={(event) => {
                        setRoomCreateMembers((prev) =>
                          event.target.checked
                            ? [...prev, bot.botId]
                            : prev.filter((id) => id !== bot.botId),
                        );
                      }}
                    />
                    <span className="min-w-0 flex-1 truncate font-medium text-foreground">
                      {resolveBotDisplayName(bot, lang)}
                    </span>
                  </label>
                );
              })}
            </div>
          </div>
        </form>
      </ActionSheetDialog>
      <ActionSheetDialog
        open={boardSheetOpen}
        onOpenChange={setBoardSheetOpen}
        testId="bots-board-dialog"
        title="봇 작업판"
        description="진행 중이거나 확인이 필요한 봇 작업을 모아 봐요."
        returnFocusTo={activeView === "bot" ? ambientActionsTriggerRef : undefined}
      >
        <WorkBoardPanel
          projection={workBoard.projection}
          filter={workBoard.filter}
          filterReady={workBoard.filterReady}
          onFilterChange={workBoard.setFilter}
          loading={workBoard.loading}
          error={workBoard.error}
          onRetry={() => void workBoard.retry()}
          onLoadMore={() => void workBoard.loadMore()}
          onSelectBot={(botId) => {
            setBoardSheetOpen(false);
            openBotDetail(botId);
          }}
        />
      </ActionSheetDialog>
      <ActionSheetDialog
        open={dispatchErrorOpen && displayedDispatchError !== null}
        onOpenChange={setDispatchErrorOpen}
        testId="bots-dispatch-error-dialog"
        title="운영 오류"
        returnFocusTo={dispatchErrorOverflow ? undefined : dispatchErrorRef}
      >
        <Textarea
          readOnly
          aria-label="운영 오류 전체 내용"
          data-testid="bots-dispatch-error-text"
          value={displayedDispatchError ?? ""}
          className="h-[50dvh] resize-none field-sizing-fixed text-xs wrap-anywhere"
        />
      </ActionSheetDialog>
    </div>
  );
}

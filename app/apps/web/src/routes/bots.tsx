import {
  type BotRealtimeEvent,
  isBotEnvelope,
  type WorkBoardSnapshot,
  type WorkBoardStreamMessage,
} from "@codeden/contracts";
import type {
  BotLibraryEntry,
  CompiledPageBundle,
  ImportBundleFile,
  PackInstallPreview,
  ScenarioPackV1,
  WalkthroughGraph,
  WorktreeCockpitSnapshot,
} from "@codeden/contracts/bots";
import { useRouter } from "@tanstack/react-router";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { BotCardItem, CardTicketDispatch } from "@/components/bots/bot-cards";
import { BotCreateModal, type CreateBotFormValues } from "@/components/bots/bot-create-modal";
import { BotPackGallery } from "@/components/bots/bot-pack-gallery";
import {
  acceptFirstChatOnboarding,
  fetchWorkBoardSnapshot,
} from "@/components/bots/bot-templates-api";
import {
  type BotRoomSummary,
  type BotRosterItem,
  BotWorkspace,
  type LiveComputerFrame,
  type WorkspaceLinkItem,
} from "@/components/bots/bot-workspace";
import {
  approveAndCommitPackInstall,
  type BotRunSummaryRow,
  type BotsStatusPayload,
  deleteBot,
  dispatchCardTicket,
  fetchBotPageBundle,
  fetchBotRuns,
  fetchBotScopedData,
  fetchBotsInitialHydration,
  mapApiBotToRosterItem,
  mergeBotDetailIntoRosterItem,
  patchBot,
  patchBotRoutine,
  postBotRun,
  postControlHandoff,
  postCreateBot,
  postToggleEstop,
  previewPackInstall,
  readApiErrorMessage,
  SERVER_UNREACHABLE_MESSAGE,
  subscribeBotComputerStream,
} from "@/components/bots/bots-api";
import { BotLibraryPanel } from "@/components/bots/p45-pages/BotLibraryPanel";
import { BotPackInstallerModal } from "@/components/bots/p45-pages/BotPackInstallerModal";
import { BotPagesViewer, PreviewBlobLru } from "@/components/bots/p45-pages/BotPagesViewer";
import { WalkthroughSvgGraph } from "@/components/bots/p45-worktrees/WalkthroughSvgGraph";
import { WorktreeCockpitPanel } from "@/components/bots/p45-worktrees/WorktreeCockpitPanel";
import { MobileNavButton } from "@/components/shell/mobile-nav";
import { serverOrigin } from "@/lib/api";
import { onBotEvent, onLiveEvent } from "@/lib/realtime";
import { useConnectionStore } from "@/stores/connection";

const LIVE_BOT_EVENT_DEDUP_MS = 1_000;
const MAX_RECENT_BOT_EVENTS = 64;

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
  readonly initialBots?: BotRosterItem[];
  readonly initialRooms?: BotRoomSummary[];
  readonly initialNeedsYouCards?: BotCardItem[];
  readonly initialStudios?: WorkspaceLinkItem[];
  readonly initialAfProjects?: WorkspaceLinkItem[];
  readonly initialPacks?: ScenarioPackV1[];
  readonly initialLibrary?: readonly BotLibraryEntry[];
  readonly initialPageBundle?: CompiledPageBundle | null;
  readonly initialWorktree?: WorktreeCockpitSnapshot | null;
  readonly initialWalkthrough?: WalkthroughGraph | null;
  readonly initialInstallPreview?: PackInstallPreview | null;
  readonly onTicketDispatched?: (ticket: CardTicketDispatch) => void;
  readonly onHumanSteer?: (sessionId: string, message: string) => void;
  readonly onOpenProjectNewSession?: (projectId: string) => void;
}

export function BotsPage({
  initialBots = [],
  initialRooms = [],
  initialNeedsYouCards = [],
  initialStudios = [],
  initialAfProjects = [],
  initialPacks = [],
  initialLibrary = [],
  initialPageBundle = null,
  initialWorktree = null,
  initialWalkthrough = null,
  initialInstallPreview = null,
  onTicketDispatched,
  onHumanSteer,
  onOpenProjectNewSession,
}: BotsPageProps = {}) {
  const [bots, setBots] = useState<BotRosterItem[]>(initialBots);
  const [selectedBotId, setSelectedBotId] = useState<string>(initialBots[0]?.botId ?? "");
  const [rooms, setRooms] = useState<BotRoomSummary[]>(initialRooms);
  const [needsYouCards, setNeedsYouCards] = useState<BotCardItem[]>(initialNeedsYouCards);
  const [studios, setStudios] = useState<WorkspaceLinkItem[]>(initialStudios);
  const [afProjects, setAfProjects] = useState<WorkspaceLinkItem[]>(initialAfProjects);
  const [packs, setPacks] = useState<ScenarioPackV1[]>(initialPacks);
  const [libraryEntries, setLibraryEntries] = useState<readonly BotLibraryEntry[]>(initialLibrary);
  const [status, setStatus] = useState<BotsStatusPayload | null>(null);
  const [selectedNodeId, setSelectedNodeId] = useState<string | null>(null);
  const [installPreview, setInstallPreview] = useState<PackInstallPreview | null>(
    initialInstallPreview,
  );
  const [pendingPackFiles, setPendingPackFiles] = useState<ImportBundleFile[] | null>(null);
  const [installingPackId, setInstallingPackId] = useState<string | null>(null);
  const [activeBundle, setActiveBundle] = useState<CompiledPageBundle | null>(initialPageBundle);
  const [activeWorktree, setActiveWorktree] = useState<WorktreeCockpitSnapshot | null>(
    initialWorktree,
  );
  const [activeWalkthrough, setActiveWalkthrough] = useState<WalkthroughGraph | null>(
    initialWalkthrough,
  );
  const [lastDispatchedTicket, setLastDispatchedTicket] = useState<string | null>(null);
  const [dispatchError, setDispatchError] = useState<string | null>(null);
  const [createModalOpen, setCreateModalOpen] = useState(false);
  const [createNonce, setCreateNonce] = useState(0);
  const [createBusy, setCreateBusy] = useState(false);
  const [createError, setCreateError] = useState<string | null>(null);
  const [estopBusy, setEstopBusy] = useState(false);
  const [liveComputerFrame, setLiveComputerFrame] = useState<LiveComputerFrame | null>(null);
  const [liveComputerConnected, setLiveComputerConnected] = useState(false);
  const [botFocusNonce, setBotFocusNonce] = useState(0);
  const [botRunsByBotId, setBotRunsByBotId] = useState<Record<string, BotRunSummaryRow[]>>({});
  const [runBusy, setRunBusy] = useState(false);
  const [pendingPackPolicyEpoch, setPendingPackPolicyEpoch] = useState<number | null>(null);
  const [boardSnapshot, setBoardSnapshot] = useState<WorkBoardSnapshot | null>(null);
  const [boardStreamMessage, setBoardStreamMessage] = useState<WorkBoardStreamMessage | null>(null);
  const boardEpochRef = useRef(1);
  const boardDeltaSeqRef = useRef(0);
  const socketState = useConnectionStore((s) => s.socket);
  const prevSocketStateRef = useRef(socketState);

  const router = useRouter({ warn: false }) as ReturnType<typeof useRouter> | undefined;
  const pageScrollRef = useRef<HTMLDivElement>(null);
  const frameBlobLru = useMemo(() => new PreviewBlobLru({ maxEntries: 4 }), []);
  const mountedRef = useRef(true);
  const needsYouCardsRef = useRef(needsYouCards);
  needsYouCardsRef.current = needsYouCards;
  const activeBundleRef = useRef(activeBundle);
  activeBundleRef.current = activeBundle;
  const effectiveSelectedBotId = selectedBotId || bots[0]?.botId || "";
  const effectiveSelectedBotIdRef = useRef(effectiveSelectedBotId);
  effectiveSelectedBotIdRef.current = effectiveSelectedBotId;
  const recentBotEventsRef = useRef(new Map<string, number>());
  const liveRefreshQueuedRef = useRef(false);
  const hydrationSeqRef = useRef(0);
  const hydrationAbortRef = useRef<AbortController | null>(null);
  const botScopeSeqRef = useRef(0);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      hydrationAbortRef.current?.abort();
      hydrationAbortRef.current = null;
      frameBlobLru.clear();
    };
  }, [frameBlobLru]);

  const loadHydration = useCallback(
    async (signal?: AbortSignal) => {
      const seq = ++hydrationSeqRef.current;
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
                    role: nextItem.role,
                    isPrimary: nextItem.isPrimary,
                    status: nextItem.status,
                    autonomyLevel: nextItem.autonomyLevel,
                    soulSha256: nextItem.soulSha256 || existing.soulSha256,
                  }
                : nextItem;
            });
          });
          setSelectedBotId((prev) =>
            prev && mapped.some((b) => b.botId === prev) ? prev : (mapped[0]?.botId ?? ""),
          );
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
        if (hydrated.rooms !== null && (hydrated.rooms.length > 0 || initialRooms.length === 0)) {
          setRooms(hydrated.rooms);
        }
        if (hydrated.studios && hydrated.studios.length > 0) {
          setStudios(hydrated.studios);
        }
        if (hydrated.afProjects && hydrated.afProjects.length > 0) {
          setAfProjects(hydrated.afProjects);
        }
        if (
          hydrated.library !== null &&
          (hydrated.library.length > 0 || initialLibrary.length === 0)
        ) {
          setLibraryEntries(hydrated.library);
        }
      } finally {
        signal?.removeEventListener("abort", forwardAbort);
        if (hydrationAbortRef.current === localController) {
          hydrationAbortRef.current = null;
        }
      }
    },
    [initialBots.length, initialLibrary.length, initialNeedsYouCards.length, initialRooms.length],
  );

  const loadBotScope = useCallback(
    async (botId: string, signal?: AbortSignal) => {
      const seq = ++botScopeSeqRef.current;
      const [scoped, runs] = await Promise.all([
        fetchBotScopedData(botId, signal),
        fetchBotRuns(botId, signal),
      ]);
      if (signal?.aborted || !mountedRef.current || seq !== botScopeSeqRef.current) return;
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
      if (scoped.library !== null && (scoped.library.length > 0 || initialLibrary.length === 0)) {
        setLibraryEntries(scoped.library);
      }
      if (scoped.worktreeSnapshot) {
        setActiveWorktree(scoped.worktreeSnapshot);
      }
      if (scoped.walkthrough) {
        setActiveWalkthrough(scoped.walkthrough);
      }
      if (runs !== null) {
        setBotRunsByBotId((prev) => ({ ...prev, [botId]: runs }));
      }
    },
    [initialLibrary.length],
  );

  const triggerRefresh = useCallback(() => {
    void loadHydration();
    void fetchWorkBoardSnapshot()
      .then((snap) => {
        if (
          mountedRef.current &&
          snap &&
          typeof snap.epoch === "number" &&
          Array.isArray(snap.rows)
        ) {
          if (snap.epoch > boardEpochRef.current) {
            boardEpochRef.current = snap.epoch;
            boardDeltaSeqRef.current = snap.seq;
          } else if (snap.epoch === boardEpochRef.current && snap.seq > boardDeltaSeqRef.current) {
            boardDeltaSeqRef.current = snap.seq;
          }
          setBoardSnapshot(snap);
        }
      })
      .catch(() => undefined);
    const currentBotId = effectiveSelectedBotIdRef.current;
    if (currentBotId) {
      void loadBotScope(currentBotId);
    }
  }, [loadHydration, loadBotScope]);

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
          {
            const nextEpoch = Math.max(boardEpochRef.current, event.payload.estopEpoch, 1);
            if (nextEpoch > boardEpochRef.current) {
              boardEpochRef.current = nextEpoch;
              boardDeltaSeqRef.current = 0;
            }
          }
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
          if (event.payload.action === "archived" || event.payload.action === "deleted") {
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
                    computerState: event.payload.computerState ?? item.computerState,
                    currentRunId:
                      event.payload.runId !== undefined ? event.payload.runId : item.currentRunId,
                  }
                : item,
            ),
          );
          if (event.payload.runId) {
            const nextSeq = ++boardDeltaSeqRef.current;
            const parsedTs = Date.parse(event.ts);
            const tsMs = Number.isFinite(parsedTs) ? parsedTs : Date.now();
            const upper = event.payload.state.toUpperCase();
            const bucket =
              upper === "NEEDS_YOU" || upper === "WAITING_APPROVAL"
                ? "needs_you"
                : upper === "RUNNING" || upper === "PRECHECK" || upper === "VERIFYING"
                  ? "in_progress"
                  : upper === "QUEUED"
                    ? "planned"
                    : "closed";
            setBoardStreamMessage({
              kind: "delta",
              epoch: boardEpochRef.current,
              seq: nextSeq,
              asOf: tsMs,
              upsertedRows: [
                {
                  truth: "bot",
                  rowId: `bot:${event.payload.runId}`,
                  bucket,
                  botId: event.payload.botId,
                  runId: event.payload.runId,
                  botRunState: event.payload.state,
                  deliverableSealed: false,
                  title: event.payload.reason ?? event.payload.runId,
                  unread: bucket === "needs_you",
                  updatedAt: tsMs,
                  stopReason: null,
                },
              ],
              removedRowIds: [],
            });
          }
          break;
        case "bot.approval_resolved":
          setNeedsYouCards((prev) =>
            prev.filter((card) => card.approvalId !== event.payload.approvalId),
          );
          break;
        case "bot.page_updated":
          if (activeBundleRef.current?.pageId === event.payload.pageId) {
            if (event.payload.action === "revoked" || event.payload.action === "deleted") {
              setActiveBundle(null);
            } else {
              void fetchBotPageBundle(event.payload.botId, event.payload.pageId).then((res) => {
                if (!mountedRef.current) return;
                if (res.ok) {
                  setActiveBundle(res.bundle);
                } else {
                  setActiveBundle(null);
                }
              });
            }
          }
          break;
        case "bot.approval_created":
        case "bot.deliverable_sealed":
        case "bot.workflow_updated":
          break;
      }

      scheduleLiveRefresh();
    },
    [scheduleLiveRefresh],
  );

  useEffect(() => {
    const offBot = onBotEvent(handleLiveBotEvent);
    const offLive = onLiveEvent((env) => {
      if (!isBotEnvelope(env)) return;
      handleLiveBotEvent({
        type: env.type,
        payload: env.payload,
        ts: env.ts,
      } as BotRealtimeEvent);
    });
    return () => {
      offBot();
      offLive();
    };
  }, [handleLiveBotEvent]);

  useEffect(() => {
    const prev = prevSocketStateRef.current;
    prevSocketStateRef.current = socketState;
    if (prev !== "open" && socketState === "open") {
      triggerRefresh();
    }
  }, [socketState, triggerRefresh]);

  useEffect(() => {
    const controller = new AbortController();
    void loadHydration(controller.signal);
    void fetchWorkBoardSnapshot()
      .then((snap) => {
        if (
          mountedRef.current &&
          !controller.signal.aborted &&
          snap &&
          typeof snap.epoch === "number" &&
          Array.isArray(snap.rows)
        ) {
          if (snap.epoch > boardEpochRef.current) {
            boardEpochRef.current = snap.epoch;
            boardDeltaSeqRef.current = snap.seq;
          } else if (snap.epoch === boardEpochRef.current && snap.seq > boardDeltaSeqRef.current) {
            boardDeltaSeqRef.current = snap.seq;
          }
          setBoardSnapshot(snap);
        }
      })
      .catch(() => undefined);
    return () => controller.abort();
  }, [loadHydration]);

  useEffect(() => {
    if (!effectiveSelectedBotId) return;
    const controller = new AbortController();
    void loadBotScope(effectiveSelectedBotId, controller.signal);
    return () => controller.abort();
  }, [effectiveSelectedBotId, loadBotScope]);

  const handleDispatchTicket = useCallback(
    (ticket: CardTicketDispatch) => {
      setDispatchError(null);
      const sourceCard = needsYouCardsRef.current.find((c) => c.cardId === ticket.cardId);
      void dispatchCardTicket(ticket, sourceCard).then((result) => {
        if (result.ok) {
          setLastDispatchedTicket(`${ticket.cardId}:${ticket.action}`);
          onTicketDispatched?.(ticket);
          triggerRefresh();
          return;
        }
        setDispatchError(result.error);
      });
    },
    [onTicketDispatched, triggerRefresh],
  );

  const handleTakeControl = useCallback(
    (botId: string) => {
      setDispatchError(null);
      void postControlHandoff("take_control").then((result) => {
        if (!result.ok) {
          setDispatchError(result.error);
          return;
        }
        setBots((prev) =>
          prev.map((b) => (b.botId === botId ? { ...b, computerState: "human_control" } : b)),
        );
        setLastDispatchedTicket(`${botId}:take_control`);
        triggerRefresh();
      });
    },
    [triggerRefresh],
  );

  const handleHandBackControl = useCallback(
    (botId: string) => {
      setDispatchError(null);
      void postControlHandoff("hand_back").then((result) => {
        if (!result.ok) {
          setDispatchError(result.error);
          return;
        }
        setBots((prev) =>
          prev.map((b) => (b.botId === botId ? { ...b, computerState: "bot_control" } : b)),
        );
        setLastDispatchedTicket(`${botId}:hand_back`);
        triggerRefresh();
      });
    },
    [triggerRefresh],
  );

  const handleAutonomyChange = useCallback(
    (botId: string, level: 0 | 1 | 2 | 3) => {
      setDispatchError(null);
      setBots((prev) => prev.map((b) => (b.botId === botId ? { ...b, autonomyLevel: level } : b)));
      void patchBot(botId, { autonomyLevel: level }).then((result) => {
        if (!result.ok) {
          setDispatchError(result.error);
          triggerRefresh();
        }
      });
    },
    [triggerRefresh],
  );

  const handleToggleBotState = useCallback(
    (botId: string, nextState: "active" | "paused") => {
      setDispatchError(null);
      void patchBot(botId, { state: nextState }).then((result) => {
        if (!result.ok) {
          setDispatchError(result.error);
          return;
        }
        setBots((prev) =>
          prev.map((b) =>
            b.botId === botId ? { ...b, status: nextState === "paused" ? "paused" : "idle" } : b,
          ),
        );
        triggerRefresh();
      });
    },
    [triggerRefresh],
  );

  const handleDeleteBot = useCallback(
    (botId: string) => {
      setDispatchError(null);
      void deleteBot(botId).then((result) => {
        if (!result.ok) {
          setDispatchError(result.error);
          return;
        }
        setBots((prev) => prev.filter((b) => b.botId !== botId));
        triggerRefresh();
      });
    },
    [triggerRefresh],
  );

  const handleRunBot = useCallback(
    async (botId: string, prompt: string, projectId?: string): Promise<boolean> => {
      const trimmed = prompt.trim();
      if (!trimmed || runBusy) return false;
      setRunBusy(true);
      setDispatchError(null);
      const result = await postBotRun(botId, {
        prompt: trimmed,
        ...(projectId ? { projectId } : {}),
      });
      if (!mountedRef.current) return false;
      setRunBusy(false);
      if (!result.ok) {
        setDispatchError(result.error);
        return false;
      }
      setBotRunsByBotId((prev) => {
        const existing = prev[botId] ?? [];
        const deduped = existing.filter((r) => r.runId !== result.run.runId);
        return { ...prev, [botId]: [result.run, ...deduped] };
      });
      triggerRefresh();
      return true;
    },
    [runBusy, triggerRefresh],
  );

  const handleToggleRoutine = useCallback(
    (botId: string, routineId: string, paused: boolean) => {
      setDispatchError(null);
      void patchBotRoutine(botId, routineId, paused).then((result) => {
        if (!mountedRef.current) return;
        if (!result.ok) {
          setDispatchError(result.error);
          return;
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
                          precheckStatus: result.paused ? "paused" : "ok",
                          lastTickResult: result.state,
                        }
                      : rt,
                  ),
                }
              : b,
          ),
        );
        triggerRefresh();
      });
    },
    [triggerRefresh],
  );

  const handleSubscribeComputerFrames = useCallback(
    (botId: string) => {
      return subscribeBotComputerStream({
        botId,
        onConnected: setLiveComputerConnected,
        onStatus: (evt) => {
          setBots((prev) =>
            prev.map((b) =>
              b.botId === evt.botId ? { ...b, computerState: evt.computerState } : b,
            ),
          );
          setLiveComputerFrame((prev) => ({
            botId: evt.botId,
            timestamp: evt.at,
            seq: prev?.seq,
            url: prev?.url ?? null,
            previewUrl: prev?.botId === evt.botId ? prev.previewUrl : null,
            redacted: evt.computerState === "human_control",
            arbiterOwner: evt.arbiterOwner,
          }));
        },
        onFrame: (frame, blob) => {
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

  const handleToggleEstop = useCallback(() => {
    if (estopBusy) return;
    const nextActive = !(status?.estop ?? false);
    setEstopBusy(true);
    setDispatchError(null);
    void postToggleEstop(
      nextActive,
      nextActive ? "owner_ui_estop_engage" : "owner_ui_estop_release",
    ).then((result) => {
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
      triggerRefresh();
    });
  }, [estopBusy, status?.estop, triggerRefresh]);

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
        setBots((prev) => [...prev, createdItem]);
        setSelectedBotId(createdItem.botId);
        effectiveSelectedBotIdRef.current = createdItem.botId;
        setBotFocusNonce((n) => n + 1);
        setCreateModalOpen(false);
        pageScrollRef.current?.scrollTo?.({ top: 0, behavior: "smooth" });
        triggerRefresh();
      });
    },
    [triggerRefresh],
  );

  const handlePreviewPack = useCallback((pack: ScenarioPackV1) => {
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
      setInstallPreview(result.preview);
    });
  }, []);

  const handleConfirmPackInstall = useCallback(
    (intentId: string) => {
      if (!installPreview || !pendingPackFiles) {
        setInstallPreview(null);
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
        setPendingPackFiles(null);
        setPendingPackPolicyEpoch(null);
        if (result.botId) {
          setSelectedBotId(result.botId);
          effectiveSelectedBotIdRef.current = result.botId;
        }
        setBotFocusNonce((n) => n + 1);
        pageScrollRef.current?.scrollTo?.({ top: 0, behavior: "smooth" });
        triggerRefresh();
      });
    },
    [
      installPreview,
      pendingPackFiles,
      pendingPackPolicyEpoch,
      status?.estopEpoch,
      status?.policyEpoch,
      triggerRefresh,
    ],
  );

  const handleStartCodingSession = useCallback(
    (projectId: string) => {
      if (onOpenProjectNewSession) {
        onOpenProjectNewSession(projectId);
        return;
      }
      if (router?.navigate) {
        void router.navigate({ to: "/projects/$projectId/new", params: { projectId } });
        return;
      }
      window.history.pushState(null, "", `/projects/${encodeURIComponent(projectId)}/new`);
    },
    [onOpenProjectNewSession, router],
  );

  const handleSelectLibraryEntry = useCallback((entry: BotLibraryEntry) => {
    if (entry.category !== "pages") return;
    setDispatchError(null);
    void fetchBotPageBundle(entry.botId, entry.id).then((result) => {
      if (!result.ok) {
        setDispatchError(result.error);
        return;
      }
      setActiveBundle(result.bundle);
    });
  }, []);

  const handleHumanSteer = (message: string) => {
    const sessionId = activeWorktree?.activeCodingSessionId;
    const trimmed = message.trim();
    if (!sessionId || !trimmed) return;
    setDispatchError(null);
    void fetch(`${serverOrigin}/api/sessions/${encodeURIComponent(sessionId)}/messages`, {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        input: { text: trimmed },
        whenBusy: "steer",
      }),
    })
      .then(async (res) => {
        if (res.ok) {
          onHumanSteer?.(sessionId, trimmed);
          return;
        }
        setDispatchError(await readApiErrorMessage(res, "Steer failed"));
      })
      .catch(() => {
        setDispatchError(SERVER_UNREACHABLE_MESSAGE);
      });
  };

  return (
    <div ref={pageScrollRef} className="h-full overflow-y-auto" data-testid="bots-page">
      <div className="flex flex-col gap-4 p-4">
        <header className="sticky top-0 z-20 flex flex-wrap items-center gap-2.5 rounded-xl border border-border bg-card/90 px-4 py-2.5 backdrop-blur">
          <MobileNavButton />
          <div className="mr-auto flex items-center gap-2">
            <h1 className="text-sm font-semibold text-foreground">Bot Workspace</h1>
            <span className="rounded-full border border-border bg-surface px-2 py-0.5 font-mono text-[11px] text-muted-foreground">
              {bots.length} bots
            </span>
          </div>
          <button
            type="button"
            data-testid="open-create-bot-btn"
            disabled={status?.estop === true}
            onClick={() => {
              setCreateError(null);
              setCreateNonce((n) => n + 1);
              setCreateModalOpen(true);
            }}
            className="rounded-md border border-border bg-surface px-3 py-1 text-xs font-medium text-foreground transition-colors hover:bg-accent disabled:opacity-50"
          >
            + New Bot
          </button>
          <button
            type="button"
            data-testid="estop-toggle-btn"
            disabled={estopBusy}
            onClick={handleToggleEstop}
            className={`rounded-md border px-3 py-1 text-xs font-semibold transition-colors disabled:opacity-50 ${
              status?.estop
                ? "border-status-done/40 bg-status-done/15 text-status-done hover:bg-status-done/25"
                : "border-destructive/50 bg-destructive/15 text-destructive hover:bg-destructive hover:text-white"
            }`}
          >
            {status?.estop ? "Release E-STOP" : "Engage E-STOP"}
          </button>
        </header>

        {status ? (
          <div
            className={`flex flex-wrap items-center gap-3 rounded-lg border px-3 py-2 text-xs ${
              status.estop
                ? "border-destructive/50 bg-destructive/10 text-destructive"
                : "border-border bg-surface text-muted-foreground"
            }`}
            data-testid="bots-status-bar"
          >
            <span className="font-semibold">E-STOP: {status.estop ? "ACTIVE" : "OFF"}</span>
            {status.estop ? (
              <>
                <span>모든 봇 실행이 긴급 정지되었습니다.</span>
                <details
                  data-diagnostics-drawer="true"
                  className="text-[11px] text-muted-foreground"
                >
                  <summary className="cursor-pointer select-none font-medium">진단 정보</summary>
                  <div className="mt-1 flex flex-wrap gap-3 font-mono">
                    <span>Driver: {status.runDriverRunning ? "RUNNING" : "STOPPED"}</span>
                    <span>Class B: {status.classBEnabled ? "ON" : "OFF"}</span>
                    {status.arbiterOwner ? <span>Arbiter: {status.arbiterOwner}</span> : null}
                    {lastDispatchedTicket ? <span>Last Ticket: {lastDispatchedTicket}</span> : null}
                  </div>
                </details>
              </>
            ) : null}
            {dispatchError ? (
              <span data-testid="bots-dispatch-error" className="font-medium text-destructive">
                {dispatchError}
              </span>
            ) : null}
          </div>
        ) : dispatchError ? (
          <div
            data-testid="bots-dispatch-error"
            className="rounded-lg border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive"
          >
            {dispatchError}
          </div>
        ) : null}

        <BotWorkspace
          bots={bots}
          rooms={rooms}
          needsYouCards={needsYouCards}
          studios={studios}
          afProjects={afProjects}
          selectedBotId={effectiveSelectedBotId}
          onSelectBot={setSelectedBotId}
          onOpenCreateBot={() => {
            setCreateError(null);
            setCreateNonce((n) => n + 1);
            setCreateModalOpen(true);
          }}
          onDispatchTicket={handleDispatchTicket}
          onTakeControl={handleTakeControl}
          onHandBackControl={handleHandBackControl}
          onAutonomyChange={handleAutonomyChange}
          onSubscribeComputerFrames={handleSubscribeComputerFrames}
          liveComputerFrame={liveComputerFrame}
          liveComputerConnected={liveComputerConnected}
          onToggleBotState={handleToggleBotState}
          onDeleteBot={handleDeleteBot}
          focusBotTrigger={botFocusNonce}
          onStartCodingSession={handleStartCodingSession}
          botRuns={effectiveSelectedBotId ? (botRunsByBotId[effectiveSelectedBotId] ?? []) : []}
          runBusy={runBusy}
          estopActive={status?.estop === true}
          onRunBot={handleRunBot}
          onToggleRoutine={handleToggleRoutine}
          boardSnapshot={boardSnapshot}
          boardStreamMessage={boardStreamMessage}
          guaranteeGrade={status?.guaranteeGrade ?? null}
          estopEpoch={status?.estopEpoch ?? 0}
          onAcceptFirstChatProposal={(botId, templateId) => {
            void acceptFirstChatOnboarding(botId, templateId)
              .then(() => {
                triggerRefresh();
              })
              .catch((err) => {
                setDispatchError(
                  err instanceof Error ? err.message : "첫 대화 루틴 추가에 실패했습니다.",
                );
              });
          }}
          onRefreshWorkspace={triggerRefresh}
        />

        <BotPackGallery
          packs={packs}
          selectedBotId={effectiveSelectedBotId}
          installingPackId={installingPackId}
          estopActive={status?.estop === true}
          onPreviewPack={handlePreviewPack}
          onOpenCreateBot={() => {
            setCreateError(null);
            setCreateNonce((n) => n + 1);
            setCreateModalOpen(true);
          }}
          onTemplateCommitted={(botId) => {
            if (botId) {
              setSelectedBotId(botId);
              effectiveSelectedBotIdRef.current = botId;
            }
            triggerRefresh();
          }}
        />

        {libraryEntries.length > 0 ? (
          <BotLibraryPanel entries={libraryEntries} onSelectEntry={handleSelectLibraryEntry} />
        ) : null}

        {activeBundle ? (
          <div className="flex flex-col gap-2">
            <div className="flex justify-end">
              <button
                type="button"
                data-testid="close-page-viewer-btn"
                onClick={() => setActiveBundle(null)}
                className="rounded-md border border-border bg-surface px-2.5 py-1 text-xs font-medium text-foreground hover:bg-accent"
              >
                Close Page Viewer
              </button>
            </div>
            <BotPagesViewer bundle={activeBundle} />
          </div>
        ) : null}

        {activeWorktree ? (
          <WorktreeCockpitPanel snapshot={activeWorktree} onHumanSteer={handleHumanSteer} />
        ) : null}

        {activeWalkthrough && !activeWorktree ? (
          <WalkthroughSvgGraph
            graph={activeWalkthrough}
            selectedNodeId={selectedNodeId}
            onSelectNode={setSelectedNodeId}
          />
        ) : null}

        {installPreview ? (
          <BotPackInstallerModal
            preview={installPreview}
            onConfirmInstall={handleConfirmPackInstall}
            onCancel={() => {
              setInstallPreview(null);
              setPendingPackFiles(null);
            }}
          />
        ) : null}

        <BotCreateModal
          key={createNonce}
          open={createModalOpen}
          busy={createBusy}
          error={createError}
          onSubmit={handleCreateBot}
          onCancel={() => setCreateModalOpen(false)}
        />
      </div>
    </div>
  );
}

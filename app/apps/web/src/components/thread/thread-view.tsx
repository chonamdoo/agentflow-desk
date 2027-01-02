import {
  type ItemOf,
  isSideChatSession,
  type MaterialRef,
  type RuntimeResponse,
  type Session,
  type UserInputInit,
} from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { Sparkles } from "lucide-react";
import { useCallback, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { EmptyState } from "@/components/common/bits";
import { reportAccountUnavailable } from "@/components/composer/account-unavailable";
import { SessionComposer } from "@/components/composer/composer";
import { useLiveSurfaceSession } from "@/components/live-surface/live-surface-mirror";
import {
  AgentsSheet,
  beginQuestionOutcomeCheck,
  beginQuestionSubmission,
  CompactionStatusBar,
  classifyRespondError,
  clearQuestionExpressRetryId,
  clearQuestionOutcome,
  decisionBlockKey,
  endQuestionOutcomeCheck,
  endQuestionSubmission,
  formatA2UiMessagesReply,
  formatQuestionSideChatPrompt,
  fromUserQuestionItem,
  getQuestionExpressRetryId,
  initialSelectionsFromA2Ui,
  isUncertainQuestionOutcomeError,
  LiveActivityPill,
  markQuestionOutcomeUncertain,
  matchesA2UiExpressReply,
  NaraQuestionClosedNotice,
  NaraQuestionDock,
  parseA2UiExpressQuestionCard,
  patchInboxRequestStatus,
  QUESTION_STILL_OPEN_NOTICE,
  type QuestionCheckFirstState,
  type QuestionDockPayload,
  questionOutcomeKey,
  recheckExpressQuestionOutcome,
  recheckRespondQuestionOutcome,
  setQuestionExpressRetryId,
  updateQuestionOutcomeEntry,
  useQuestionOutcomeEntry,
  useQuestionSubmissionPending,
} from "@/components/nara";
import type { HomeProjectInterceptDecision } from "@/components/orchestration/home-project-request-controller";
import { ArchivedRoleNotice, isArchivedRole } from "@/components/orchestration/start-fresh";
import { WorktreeConflictNotice } from "@/components/thread/worktree-conflict-notice";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { resolveProviderDisplayName } from "@/components/usage/format";
import { useClient } from "@/lib/api";
import { isCapabilityAvailable, useCapabilities } from "@/lib/capabilities";
import {
  createClientMessageId,
  shouldPreserveClientMessageIdOnError,
} from "@/lib/client-message-id";
import { useCompactSession } from "@/lib/compact-session";
import { subagentState } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import {
  createOfflineApiError,
  isClientDisconnected,
  isDuplicateHostReauthError,
  offlineActionErrorMessage,
  useClientDisconnected,
} from "@/lib/offline-guard";
import { isWorkTaskSession } from "@/lib/pm-work-tasks";
import {
  snapshotKey,
  useCachedProviders,
  useEarlierTurns,
  useProjectArchived,
  useSessionLookup,
  useSnapshotData,
  useTranscript,
} from "@/lib/queries";
import { isShowingSideChatParent, useOpenSideChat, useSideChatEntry } from "@/lib/side-chat";
import { measureElementBounds } from "@/lib/toast-placement";
import { checksRunning } from "@/lib/transcript/checks";
import { activeTurn, hasLoadedRootTurn } from "@/lib/transcript/reducer";
import { latestFollowups } from "@/lib/transcript/timeline";
import { useReadOnlyReason } from "@/lib/view-only";
import { useViewport } from "@/lib/viewport";
import {
  isCompactionRetryAllowed,
  resolveEffectiveCompactionStatus,
  useCompactionStatusStore,
} from "@/stores/compaction-status";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { useFailoverNoticesStore } from "@/stores/failover-notices";
import { useLayoutStore } from "@/stores/layout";
import { useLiveSurfaceStore } from "@/stores/live-surface";
import { useNewSessionStore } from "@/stores/new-session";
import { useTranscriptsStore } from "@/stores/transcripts";
import { useUiStore } from "@/stores/ui";
import {
  ContextHandoffLine,
  deriveSessionHandoffSteps,
  parseContextHandoffNoticeData,
} from "./context-handoff-line";
import { FailoverTimelineLine } from "./failover-timeline-line";
import { FirstMessage } from "./first-message";
import { McpNotice } from "./mcp-notice";
import { QueuedMessages } from "./queued-messages";
import { RestartResume } from "./restart-resume";
import { SessionSecretRequests } from "./session-secret-requests";
import { SessionToolApprovalsList } from "./session-tool-approvals";
import { ThreadHeader } from "./thread-header";
import { Transcript } from "./transcript";
import { useSessionFailover } from "./use-session-failover";

function QuestionFollowUpComposer({
  session,
  payload,
  activeStepIndex,
  running,
  checking,
  archived,
  sessionArchived,
  extraOptions,
  beforeSend,
  onSendSuccess,
  onSendError,
  materialRef,
  checkInterceptSend,
  onInterceptBlocked,
  onInterceptSend,
  interceptSending,
  deferClearOnIntercept,
  pinnedBanner,
}: {
  session: Session;
  payload: QuestionDockPayload;
  activeStepIndex: number;
  running: boolean;
  checking: boolean;
  archived: boolean;
  sessionArchived: boolean;
  extraOptions?: React.ReactNode;
  beforeSend?: (input: UserInputInit) => Promise<boolean>;
  onSendSuccess?: (projectId: string | null) => void;
  onSendError?: (error: unknown) => void;
  materialRef?: MaterialRef | null;
  checkInterceptSend?: (input: UserInputInit) => HomeProjectInterceptDecision;
  onInterceptBlocked?: (targetLabel: string, content: string, message: string) => void;
  onInterceptSend?: (input: UserInputInit) => Promise<unknown>;
  interceptSending?: boolean;
  deferClearOnIntercept?: boolean;
  pinnedBanner?: React.ReactNode;
}) {
  const client = useClient();
  const { lang, t } = useI18n();
  const sideChatCapable = isCapabilityAvailable(useCapabilities(), "sessions.side_chat");
  const sideChatEntry = useSideChatEntry(session);
  const openSideChat = useOpenSideChat();
  const [sendingSideChat, setSendingSideChat] = useState(false);

  const blockedReason = () => {
    if (archived || sessionArchived) {
      return "보관한 대화에서는 추가 질문을 보낼 수 없어요. 작성 중인 글은 그대로 남겼어요.";
    }
    if (isSideChatSession(session)) {
      return t("composer.sideChatNested");
    }
    if (!sideChatCapable) {
      return "현재 연결된 서버에서 읽기 전용 보조 대화를 지원하지 않아 추가 질문을 보낼 수 없어요. 작성 중인 글은 그대로 남겼어요.";
    }
    if (sideChatEntry.reason) {
      return `${sideChatEntry.reason} 작성 중인 글은 그대로 남겼어요.`;
    }
    if (!sideChatEntry.available) {
      return "지금 상태에서는 읽기 전용 보조 대화로 추가 질문을 보낼 수 없어요. 작성 중인 글은 그대로 남겼어요.";
    }
    return null;
  };

  return (
    <div data-testid="question-dual-composer" className="mt-2">
      <SessionComposer
        session={session}
        questionFollowUp
        running={running}
        checking={checking}
        extraOptions={extraOptions}
        beforeSend={beforeSend}
        onSendSuccess={onSendSuccess}
        onSendError={onSendError}
        materialRef={materialRef}
        interceptSending={Boolean(interceptSending || sendingSideChat)}
        deferClearOnIntercept={deferClearOnIntercept ?? true}
        checkInterceptSend={(input) => {
          const callerDecision = checkInterceptSend?.(input);
          if (callerDecision && callerDecision.kind !== "none") {
            return callerDecision;
          }
          if (input.attachments && input.attachments.length > 0) {
            return {
              kind: "blocked",
              targetLabel: "추가 질문",
              content: input.text ?? "",
              message: t("composer.sideChatNoAttachments"),
            };
          }
          if (isClientDisconnected()) {
            return {
              kind: "blocked",
              targetLabel: "추가 질문",
              content: input.text ?? "",
              message: offlineActionErrorMessage(lang),
            };
          }
          const reason = blockedReason();
          if (reason) {
            return {
              kind: "blocked",
              targetLabel: "추가 질문",
              content: input.text ?? "",
              message: reason,
            };
          }
          return {
            kind: "send",
            targetLabel: "추가 질문",
            content: input.text ?? "",
          };
        }}
        onInterceptBlocked={(targetLabel, content, message) => {
          if (onInterceptBlocked) {
            onInterceptBlocked(targetLabel, content, message);
            return;
          }
          toast.error(message);
        }}
        onInterceptSend={async (input) => {
          const callerDecision = checkInterceptSend?.(input);
          if (callerDecision?.kind === "send" && onInterceptSend) {
            return onInterceptSend(input);
          }
          const text = (input.text ?? "").trim();
          if (!text) return;
          const epoch = getComposerDraftAuthEpoch();
          const askedFrom = window.location.pathname;
          const prompt = formatQuestionSideChatPrompt(payload, activeStepIndex, text);
          setSendingSideChat(true);
          try {
            const res = await client.startSideChat(session.id, { question: prompt });
            if (epoch !== getComposerDraftAuthEpoch()) return;
            if (window.location.pathname !== askedFrom) return;
            if (!isShowingSideChatParent(session.id)(useLayoutStore.getState())) return;
            openSideChat(session.id, res.sessionId);
            toast.success("원래 질문과 실행을 유지한 채 보조 대화에서 추가 질문에 답해요.");
          } finally {
            setSendingSideChat(false);
          }
        }}
        pinnedBanner={pinnedBanner}
      />
    </div>
  );
}

function SessionCompactionStatusDock({
  session,
  phase,
  error,
  focus,
  offline,
  viewOnly,
  readOnlyReason,
}: {
  session: Session;
  phase: ReturnType<typeof resolveEffectiveCompactionStatus>["phase"];
  error: string | null;
  focus: string | null;
  offline: boolean;
  viewOnly: boolean;
  readOnlyReason: string | null;
}) {
  const { lang } = useI18n();
  const compactAction = useCompactSession(session);
  const canRetry = isCompactionRetryAllowed({
    phase,
    offline,
    viewOnly,
    blockedReason: compactAction.blocked,
    supported: compactAction.supported,
  });
  return (
    <CompactionStatusBar
      phase={phase}
      error={error}
      canRetry={canRetry}
      retryBlockedReason={
        offline ? offlineActionErrorMessage(lang) : (readOnlyReason ?? compactAction.blocked)
      }
      onRetry={() => compactAction.compact(focus)}
    />
  );
}

function useFollowupSender({
  sessionId,
  accountId,
  onSent,
}: {
  sessionId: string;
  accountId: string | null | undefined;
  onSent?: () => void;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { lang, t } = useI18n();
  const sendInFlightRef = useRef(false);
  const failedIdsRef = useRef<Map<string, string>>(new Map());
  const send = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      prompt,
      clientMessageId,
    }: {
      prompt: string;
      key: string;
      clientMessageId: string;
    }) => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return client.sendMessage(sessionId, { text: prompt }, "send", { clientMessageId });
    },
    onSuccess: (_data, { key }) => {
      failedIdsRef.current.delete(key);
      useUiStore.getState().setAccountBlocked(sessionId, undefined);
    },
    onError: (e, { key, clientMessageId }) => {
      if (shouldPreserveClientMessageIdOnError(e)) {
        failedIdsRef.current.set(key, clientMessageId);
      } else {
        failedIdsRef.current.delete(key);
      }
      if (reportAccountUnavailable(queryClient, sessionId, accountId, e)) return;
      if (isDuplicateHostReauthError(e)) return;
      toast.error(t("role.sendError"), { description: e.message });
    },
    onSettled: () => {
      sendInFlightRef.current = false;
    },
  });
  return {
    busy: send.isPending,
    sendPrompt: (prompt: string) => {
      if (sendInFlightRef.current || send.isPending) return;
      if (isClientDisconnected()) {
        if (!isDuplicateHostReauthError()) {
          toast.error(t("role.sendError"), { description: offlineActionErrorMessage(lang) });
        }
        return;
      }
      const key = `${sessionId}\0${prompt}`;
      const clientMessageId = failedIdsRef.current.get(key) ?? createClientMessageId();
      failedIdsRef.current.delete(key);
      sendInFlightRef.current = true;
      onSent?.();
      send.mutate({ prompt, key, clientMessageId });
    },
  };
}

function TranscriptSkeleton() {
  return (
    <div className="mx-auto w-full max-w-[46rem] space-y-5 px-6 pt-8">
      <Skeleton className="ml-auto h-10 w-2/3 rounded-2xl" />
      <Skeleton className="h-4 w-1/2" />
      <Skeleton className="h-4 w-5/6" />
      <Skeleton className="h-24 w-full rounded-xl" />
    </div>
  );
}

/**
 * The centre column for a session: header, transcript, follow-ups and composer.
 * `focusItemId` opens the transcript at that item instead of the end.
 */
export function ThreadView({
  sessionId,
  hideProjectMenu,
  headerEnd,
  empty,
  focusItemId,
  aboveComposer,
  belowHeader,
  composerExtraOptions,
  pinnedBanner,
  beforeSend,
  onSendSuccess,
  onSendError,
  materialRef,
  checkInterceptSend,
  onInterceptBlocked,
  onInterceptSend,
  interceptSending,
  deferClearOnIntercept,
  suppressFollowups = false,
  composerReadOnlyNotice,
  composerPlaceholder,
}: {
  sessionId: string;
  hideProjectMenu?: boolean;
  headerEnd?: React.ReactNode;
  empty?: React.ReactNode;
  focusItemId?: string;
  aboveComposer?: React.ReactNode;
  belowHeader?: React.ReactNode;
  composerExtraOptions?: React.ReactNode;
  pinnedBanner?: React.ReactNode;
  beforeSend?: (input: UserInputInit) => Promise<boolean>;
  onSendSuccess?: (projectId: string | null) => void;
  onSendError?: (error: unknown) => void;
  materialRef?: MaterialRef | null;
  checkInterceptSend?: (input: UserInputInit) => HomeProjectInterceptDecision;
  onInterceptBlocked?: (targetLabel: string, content: string, message: string) => void;
  onInterceptSend?: (input: UserInputInit) => Promise<unknown>;
  interceptSending?: boolean;
  deferClearOnIntercept?: boolean;
  suppressFollowups?: boolean;
  composerReadOnlyNotice?: string | null;
  composerPlaceholder?: string;
}) {
  const navigate = useNavigate();
  // An older archived session isn't in the snapshot: it is fetched by id.
  const { session, loading, lookupFailed } = useSessionLookup(sessionId);
  const { lang, t } = useI18n();
  // The latest turns, reaching back to the item it opens at; earlier ones load on scroll.
  const { transcript, focusedTranscript, isLoading, error } = useTranscript(sessionId, {
    item: focusItemId,
  });
  const history =
    focusItemId && !hasLoadedRootTurn(transcript, focusItemId) ? focusedTranscript : undefined;
  const visibleTranscript = history ?? transcript;
  const earlier = useEarlierTurns(sessionId);
  const retainedTranscriptCount = useTranscriptsStore((s) => Object.keys(s.byId).length);
  const threadId = transcript?.rootThreadId ?? session?.rootThreadId ?? null;
  const running = Boolean(transcript && threadId && activeTurn(transcript, threadId));
  const checking = Boolean(transcript && threadId && checksRunning(transcript, threadId));
  const followupsEnabled = useSnapshotData((s) => s.settings.followups.enabled, false);
  const followupsSendOnClick = useSnapshotData((s) => s.settings.followups.sendOnClick, false);
  const followups = useMemo(
    () =>
      followupsEnabled && transcript && threadId ? latestFollowups(transcript, threadId) : null,
    [followupsEnabled, transcript, threadId],
  );
  const client = useClient();
  const queryClient = useQueryClient();
  const offline = useClientDisconnected();
  const readOnlyReason = useReadOnlyReason();
  const viewport = useViewport();
  const liveMirrorOpen = useLiveSurfaceStore((s) => s.open);
  const liveMirrorExpanded = useLiveSurfaceStore((s) => s.expanded);
  const liveMirrorSessionId = useLiveSurfaceStore((s) => s.sessionId);
  const desktopMirrorExpanded =
    !viewport.phone && liveMirrorOpen && liveMirrorExpanded && liveMirrorSessionId === sessionId;
  const {
    pendingQuestion,
    hasPendingApproval,
    runningSubagents,
    allSubagents,
    subagentStartedAtById,
    latestExpressQuestion,
    answeredExpressByMessage,
  } = useMemo(() => {
    if (!transcript || !threadId) {
      return {
        pendingQuestion: null as ItemOf<"user_question"> | null,
        hasPendingApproval: false,
        runningSubagents: [] as ItemOf<"subagent">[],
        allSubagents: [] as ItemOf<"subagent">[],
        subagentStartedAtById: {} as Record<string, string>,
        latestExpressQuestion: null as {
          readonly messageId: string;
          readonly blockId: string;
          readonly dockKey: string;
          readonly payload: QuestionDockPayload;
          readonly initialSelections: Record<string, string[]>;
        } | null,
        answeredExpressByMessage: new Map<string, Set<string>>(),
      };
    }
    const ids = transcript.threads[threadId]?.itemIds ?? [];
    let latestQuestion: ItemOf<"user_question"> | null = null;
    let approvalWaiting = false;
    const subagents: ItemOf<"subagent">[] = [];
    const recentSubagents: ItemOf<"subagent">[] = [];
    const startedById: Record<string, string> = {};
    let lastUserMessageIdx = -1;
    const userMessages: Array<{ idx: number; text: string }> = [];
    for (let i = 0; i < ids.length; i += 1) {
      const entry = transcript.items[ids[i] ?? ""];
      const item = entry?.item;
      if (!item) continue;
      if (item.kind === "user_message") {
        lastUserMessageIdx = i;
        if (item.input.text) userMessages.push({ idx: i, text: item.input.text });
      }
      if (item.kind === "subagent") {
        if (entry.createdAt) startedById[item.id] = entry.createdAt;
        const parentTurn = transcript.turns[entry.turnId];
        const parentTurnActive = !parentTurn || parentTurn.status === "running";
        if (parentTurnActive && subagentState(item) === "in_progress") subagents.push(item);
        else recentSubagents.push(item);
        continue;
      }
      if (item.status !== "in_progress") continue;
      if (item.kind === "user_question" && item.questions.length > 0) latestQuestion = item;
      else if (item.kind === "approval_request") approvalWaiting = true;
    }
    const answeredByMsg = new Map<string, Set<string>>();
    if (userMessages.length > 0) {
      const candidates: Array<{
        idx: number;
        messageId: string;
        blockId: string;
        payload: QuestionDockPayload;
        matched: boolean;
      }> = [];
      for (let i = 0; i < lastUserMessageIdx; i += 1) {
        const item = transcript.items[ids[i] ?? ""]?.item;
        if (item?.kind !== "assistant_message" || !item.genuiBlocks) continue;
        for (const entry of item.genuiBlocks) {
          const parsed = parseA2UiExpressQuestionCard(entry.a2ui);
          if (parsed) {
            candidates.push({
              idx: i,
              messageId: item.id,
              blockId: entry.blockId,
              payload: parsed,
              matched: false,
            });
          }
        }
      }
      const orderedCandidates = [...candidates].sort((a, b) => b.idx - a.idx);
      for (const userMsg of userMessages) {
        for (const candidate of orderedCandidates) {
          if (candidate.matched || candidate.idx >= userMsg.idx) continue;
          if (matchesA2UiExpressReply(candidate.payload, userMsg.text)) {
            candidate.matched = true;
            const set = answeredByMsg.get(candidate.messageId) ?? new Set<string>();
            set.add(candidate.blockId);
            answeredByMsg.set(candidate.messageId, set);
            break;
          }
        }
      }
    }
    let expressQuestion: {
      readonly messageId: string;
      readonly blockId: string;
      readonly dockKey: string;
      readonly payload: QuestionDockPayload;
      readonly initialSelections: Record<string, string[]>;
    } | null = null;
    if (!latestQuestion && !running) {
      let lastAssistantIdx = -1;
      for (let i = ids.length - 1; i >= 0; i -= 1) {
        const item = transcript.items[ids[i] ?? ""]?.item;
        if (!item) continue;
        if (item.kind === "user_message") break;
        if (item.kind === "assistant_message" && item.status === "completed") {
          lastAssistantIdx = i;
          break;
        }
      }
      if (lastAssistantIdx >= 0) {
        const lastItem = transcript.items[ids[lastAssistantIdx] ?? ""]?.item;
        if (lastItem?.kind === "assistant_message" && lastItem.genuiBlocks) {
          for (const entry of lastItem.genuiBlocks) {
            const parsed = parseA2UiExpressQuestionCard(entry.a2ui);
            if (parsed) {
              expressQuestion = {
                messageId: lastItem.id,
                blockId: entry.blockId,
                dockKey: decisionBlockKey(lastItem.id, entry.blockId),
                payload: parsed,
                initialSelections: initialSelectionsFromA2Ui(entry.a2ui, parsed),
              };
              break;
            }
          }
        }
      }
    }
    return {
      pendingQuestion: latestQuestion,
      hasPendingApproval: approvalWaiting,
      runningSubagents: subagents,
      allSubagents: [...subagents, ...recentSubagents.reverse()],
      subagentStartedAtById: startedById,
      latestExpressQuestion: expressQuestion,
      answeredExpressByMessage: answeredByMsg,
    };
  }, [transcript, threadId, running]);
  const [agentsSheetOpen, setAgentsSheetOpen] = useState(false);
  const [prevSessionIdForSheet, setPrevSessionIdForSheet] = useState(sessionId);
  if (prevSessionIdForSheet !== sessionId) {
    setPrevSessionIdForSheet(sessionId);
    if (agentsSheetOpen) setAgentsSheetOpen(false);
  }
  const [awayState, setAwayState] = useState<{
    readonly sessionId: string;
    readonly away: boolean;
  }>({ sessionId, away: false });
  const awayFromEnd = awayState.sessionId === sessionId && awayState.away;
  const [newResponseState, setNewResponseState] = useState<{
    readonly sessionId: string;
    readonly hasNew: boolean;
  }>({ sessionId, hasNew: false });
  const hasNewResponse = newResponseState.sessionId === sessionId && newResponseState.hasNew;
  const scrollToEndRef = useRef<(() => void) | null>(null);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const compactEntry = useCompactionStatusStore((s) => s.bySession[sessionId]);
  const compactionStatus = useMemo(
    () =>
      resolveEffectiveCompactionStatus(
        compactEntry,
        visibleTranscript ?? undefined,
        threadId,
        offline,
      ),
    [compactEntry, offline, threadId, visibleTranscript],
  );
  const liveSurfaces = useLiveSurfaceSession(sessionId);
  const [syncedSessionId, setSyncedSessionId] = useState(sessionId);
  const [closedRequestIds, setClosedRequestIds] = useState<ReadonlySet<string>>(new Set());
  const [submittedExpressEntries, setSubmittedExpressEntries] = useState<
    ReadonlyMap<string, { readonly messageId: string; readonly blockId: string }>
  >(() => new Map());
  const [collapsedDockKey, setCollapsedDockKey] = useState<string | null>(null);
  const [activeQuestionStep, setActiveQuestionStep] = useState<{
    readonly key: string;
    readonly index: number;
  } | null>(null);
  const [questionError, setQuestionError] = useState<{
    readonly scopeKey: string;
    readonly message: string;
  } | null>(null);
  const [checkedOpenNotice, setCheckedOpenNotice] = useState<{
    readonly scopeKey: string;
    readonly message: string;
  } | null>(null);
  const currentSessionIdRef = useRef(sessionId);
  currentSessionIdRef.current = sessionId;

  if (syncedSessionId !== sessionId) {
    setSyncedSessionId(sessionId);
    setClosedRequestIds(new Set());
    setSubmittedExpressEntries(new Map());
    setCollapsedDockKey(null);
    setQuestionError(null);
    setCheckedOpenNotice(null);
  }
  const [scrollSignal, setScrollSignal] = useState(0);
  const followupSender = useFollowupSender({
    sessionId,
    accountId: session?.accountId,
    onSent: () => setScrollSignal((n) => n + 1),
  });
  const hasItems = Boolean(
    visibleTranscript && threadId && (visibleTranscript.threads[threadId]?.itemIds.length ?? 0) > 0,
  );
  const firstMessage = useNewSessionStore((s) => s.firstMessages[sessionId]);
  const archived = useProjectArchived(session?.projectId);
  const sessionArchived = Boolean(session?.archivedAt);
  const failover = useSessionFailover(sessionId, sessionArchived || session === undefined);
  const allSessions = useSnapshotData((s) => s.sessions, []);
  const cachedProviders = useCachedProviders();
  const handoffSteps = useMemo(
    () => (session ? deriveSessionHandoffSteps(session, allSessions, cachedProviders) : []),
    [session, allSessions, cachedProviders],
  );
  const failedHandoff = useFailoverNoticesStore((s) => s.failedHandoffs[sessionId] ?? null);
  const retryFailedHandoff = useMutation({
    mutationFn: (req: import("@codeden/contracts").HandoffSessionRequest) =>
      client.handoffSession(sessionId, req),
    onMutate: () => ({ toastId: toast.loading("Writing the handoff brief…") }),
    onSuccess: ({ sessionId: nextSessionId }, req, context) => {
      useFailoverNoticesStore.getState().clearFailedHandoff(sessionId);
      const name = cachedProviders?.find((p) => p.id === req.provider)?.displayName ?? req.provider;
      toast.success(`Continued in a new ${name} session`, {
        id: context?.toastId,
        description:
          "It has this session's code and a brief of the work. This session is unchanged.",
      });
      void navigate({ to: "/sessions/$sessionId", params: { sessionId: nextSessionId } });
    },
    onError: (err, req, context) => {
      const errMsg = err instanceof Error ? err.message : String(err);
      useFailoverNoticesStore.getState().setFailedHandoff(sessionId, req, errMsg);
      toast.error(errMsg, { id: context?.toastId });
    },
  });
  const hasInlineContextHandoff = useMemo(() => {
    const targetSeq = session?.contextHandoff?.seqIndex;
    if (!targetSeq || !visibleTranscript || !threadId) return false;
    const ids = visibleTranscript.threads[threadId]?.itemIds ?? [];
    for (const id of ids) {
      const item = visibleTranscript.items[id]?.item;
      if (item?.kind !== "notice") continue;
      const parsed = parseContextHandoffNoticeData(item);
      if (parsed && parsed.seqIndex === targetSeq) return true;
    }
    return false;
  }, [session?.contextHandoff?.seqIndex, visibleTranscript, threadId]);

  const activeRespondQuestion =
    pendingQuestion && !closedRequestIds.has(pendingQuestion.requestId) ? pendingQuestion : null;
  const activeRespondPayload = useMemo(
    () => (activeRespondQuestion ? fromUserQuestionItem(activeRespondQuestion) : null),
    [activeRespondQuestion],
  );
  const activeExpressQuestion =
    !activeRespondQuestion &&
    !isWorkTaskSession(session) &&
    !archived &&
    !sessionArchived &&
    latestExpressQuestion &&
    !submittedExpressEntries.has(latestExpressQuestion.dockKey)
      ? latestExpressQuestion
      : null;
  const dockedPayload = composerReadOnlyNotice
    ? null
    : (activeRespondPayload ?? activeExpressQuestion?.payload ?? null);
  const activeDockKey = activeRespondQuestion
    ? `respond:${activeRespondQuestion.requestId}`
    : activeExpressQuestion
      ? `messages:${activeExpressQuestion.dockKey}`
      : null;
  const activeRespondRequestId = activeRespondQuestion?.requestId;
  const bindQuestionFootRef = useCallback(
    (node: HTMLDivElement | null) => {
      if (!node) return;
      const { setQuestionBounds, setVisibleQuestion } = useUiStore.getState();
      const target = activeRespondRequestId
        ? { sessionId, requestId: activeRespondRequestId }
        : null;
      if (target) setVisibleQuestion(target);
      const publish = () => setQuestionBounds(measureElementBounds(node));
      publish();
      const observer = typeof ResizeObserver !== "undefined" ? new ResizeObserver(publish) : null;
      if (observer) {
        for (let el: Element | null = node; el; el = el.parentElement) observer.observe(el);
      }
      window.addEventListener("resize", publish);
      return () => {
        observer?.disconnect();
        window.removeEventListener("resize", publish);
        setQuestionBounds(null);
        if (target) {
          const current = useUiStore.getState().visibleQuestion;
          if (current?.sessionId === target.sessionId && current.requestId === target.requestId) {
            setVisibleQuestion(null);
          }
        }
      };
    },
    [activeRespondRequestId, sessionId],
  );
  const activeScopeKey = activeDockKey ? questionOutcomeKey(sessionId, activeDockKey) : null;
  const currentScopeKeyRef = useRef(activeScopeKey);
  currentScopeKeyRef.current = activeScopeKey;
  const activeOutcomeEntry = useQuestionOutcomeEntry(activeScopeKey);
  const activeSubmissionPending = useQuestionSubmissionPending(activeScopeKey);
  const questionExpanded = activeDockKey !== null && collapsedDockKey !== activeDockKey;
  const hiddenDecisionBlocksByMessage = useMemo(() => {
    const map = new Map<string, Set<string>>();
    const hide = (messageId: string, blockId: string) => {
      const set = map.get(messageId) ?? new Set<string>();
      set.add(blockId);
      map.set(messageId, set);
    };
    for (const [messageId, blocks] of answeredExpressByMessage) {
      for (const blockId of blocks) hide(messageId, blockId);
    }
    for (const { messageId, blockId } of submittedExpressEntries.values()) {
      hide(messageId, blockId);
    }
    if (activeExpressQuestion) {
      hide(activeExpressQuestion.messageId, activeExpressQuestion.blockId);
    }
    return map.size > 0 ? map : undefined;
  }, [answeredExpressByMessage, submittedExpressEntries, activeExpressQuestion]);
  const pendingQuestionInTimeline = Boolean(
    pendingQuestion &&
      visibleTranscript &&
      threadId &&
      visibleTranscript.threads[threadId]?.itemIds.some(
        (id) => visibleTranscript.items[id]?.item.id === pendingQuestion.id,
      ),
  );
  const showClosedNotice =
    Boolean(pendingQuestion && closedRequestIds.has(pendingQuestion.requestId)) &&
    !dockedPayload &&
    !pendingQuestionInTimeline;

  const isDockUncertain = activeOutcomeEntry !== null;
  const activeCheckFirstState: QuestionCheckFirstState = activeOutcomeEntry?.state ?? "idle";
  const activeCheckFirstMessage = isDockUncertain
    ? activeOutcomeEntry.message
    : activeScopeKey !== null && checkedOpenNotice?.scopeKey === activeScopeKey
      ? checkedOpenNotice.message
      : null;
  const activeQuestionError =
    !isDockUncertain && activeScopeKey !== null && questionError?.scopeKey === activeScopeKey
      ? questionError.message
      : null;

  const respondMutation = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      targetSessionId,
      requestId,
      response,
    }: {
      targetSessionId: string;
      targetScopeKey: string;
      requestId: string;
      response: RuntimeResponse;
    }) => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return client.respond(targetSessionId, requestId, response);
    },
    onMutate: ({ targetScopeKey }) => {
      setQuestionError((prev) => (prev?.scopeKey === targetScopeKey ? null : prev));
      setCheckedOpenNotice((prev) => (prev?.scopeKey === targetScopeKey ? null : prev));
    },
    onSuccess: (_data, { targetSessionId, targetScopeKey, requestId }) => {
      clearQuestionOutcome(targetScopeKey);
      patchInboxRequestStatus(queryClient, targetSessionId, requestId, "resolved");
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.invalidateQueries({ queryKey: ["session", targetSessionId] });
      if (currentSessionIdRef.current === targetSessionId) {
        setScrollSignal((n) => n + 1);
      }
    },
    onError: (e, { targetSessionId, targetScopeKey, requestId }) => {
      void queryClient.invalidateQueries({ queryKey: snapshotKey });
      void queryClient.invalidateQueries({ queryKey: ["session", targetSessionId] });
      const kind = classifyRespondError(e);
      if (kind === "already_settled" || kind === "turn_not_active") {
        clearQuestionOutcome(targetScopeKey);
        if (currentSessionIdRef.current === targetSessionId) {
          setClosedRequestIds((prev) => new Set(prev).add(requestId));
        }
        return;
      }
      if (isUncertainQuestionOutcomeError(e)) {
        markQuestionOutcomeUncertain(targetScopeKey);
        setQuestionError((prev) => (prev?.scopeKey === targetScopeKey ? null : prev));
        return;
      }
      if (currentScopeKeyRef.current === targetScopeKey) {
        setQuestionError({ scopeKey: targetScopeKey, message: e.message });
      }
      if (isDuplicateHostReauthError(e)) return;
      toast.error("Couldn't send your answer", { description: e.message });
    },
    onSettled: (_data, _error, { targetScopeKey }) => {
      endQuestionSubmission(targetScopeKey);
    },
  });

  const expressReplyMutation = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      targetSessionId,
      text,
      clientMessageId,
    }: {
      targetSessionId: string;
      targetScopeKey: string;
      dockKey: string;
      messageId: string;
      blockId: string;
      text: string;
      clientMessageId: string;
    }) => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return client.sendMessage(targetSessionId, { text }, "send", { clientMessageId });
    },
    onMutate: ({ targetScopeKey }) => {
      setQuestionError((prev) => (prev?.scopeKey === targetScopeKey ? null : prev));
      setCheckedOpenNotice((prev) => (prev?.scopeKey === targetScopeKey ? null : prev));
    },
    onSuccess: (_data, { targetSessionId, targetScopeKey, dockKey, messageId, blockId }) => {
      clearQuestionExpressRetryId(targetScopeKey);
      clearQuestionOutcome(targetScopeKey);
      useUiStore.getState().setAccountBlocked(targetSessionId, undefined);
      if (currentSessionIdRef.current === targetSessionId) {
        setSubmittedExpressEntries((prev) => {
          const next = new Map(prev);
          next.set(dockKey, { messageId, blockId });
          return next;
        });
        setScrollSignal((n) => n + 1);
      }
    },
    onError: (e, { targetSessionId, targetScopeKey, text, clientMessageId }) => {
      if (shouldPreserveClientMessageIdOnError(e)) {
        setQuestionExpressRetryId(targetScopeKey, { text, clientMessageId });
      } else {
        clearQuestionExpressRetryId(targetScopeKey);
      }
      if (
        reportAccountUnavailable(
          queryClient,
          targetSessionId,
          currentSessionIdRef.current === targetSessionId ? (session?.accountId ?? null) : null,
          e,
        )
      ) {
        return;
      }
      void queryClient.invalidateQueries({ queryKey: ["session", targetSessionId] });
      if (isUncertainQuestionOutcomeError(e)) {
        markQuestionOutcomeUncertain(targetScopeKey);
        setQuestionError((prev) => (prev?.scopeKey === targetScopeKey ? null : prev));
        return;
      }
      if (currentScopeKeyRef.current === targetScopeKey) {
        setQuestionError({ scopeKey: targetScopeKey, message: e.message });
      }
      if (isDuplicateHostReauthError(e)) return;
      toast.error(t("role.sendError"), { description: e.message });
    },
    onSettled: (_data, _error, { targetScopeKey }) => {
      endQuestionSubmission(targetScopeKey);
    },
  });

  const handleCheckFirstQuestion = async () => {
    if (!activeDockKey || !activeScopeKey) return;
    const targetSessionId = sessionId;
    const targetScopeKey = activeScopeKey;
    const respondTarget = activeRespondQuestion;
    const expressTarget = activeExpressQuestion;
    const generation = beginQuestionOutcomeCheck(targetScopeKey);
    if (generation === null) return;
    try {
      if (respondTarget) {
        const result = await recheckRespondQuestionOutcome({
          client,
          queryClient,
          sessionId: targetSessionId,
          itemId: respondTarget.id,
          requestId: respondTarget.requestId,
          lang,
        });
        if (result.kind === "settled") {
          clearQuestionOutcome(targetScopeKey, generation);
          return;
        }
        if (result.kind === "missing") {
          const cleared = clearQuestionOutcome(targetScopeKey, generation);
          if (cleared && currentSessionIdRef.current === targetSessionId) {
            setClosedRequestIds((prev) => new Set(prev).add(respondTarget.requestId));
          }
          return;
        }
        if (result.kind === "open") {
          const cleared = clearQuestionOutcome(targetScopeKey, generation);
          if (cleared && currentScopeKeyRef.current === targetScopeKey) {
            setCheckedOpenNotice({ scopeKey: targetScopeKey, message: QUESTION_STILL_OPEN_NOTICE });
          }
          return;
        }
        updateQuestionOutcomeEntry(targetScopeKey, generation, {
          state: "error",
          message: result.message,
        });
        return;
      }
      if (expressTarget) {
        const result = await recheckExpressQuestionOutcome({
          client,
          queryClient,
          sessionId: targetSessionId,
          messageId: expressTarget.messageId,
          payload: expressTarget.payload,
          lang,
        });
        if (result.kind === "settled") {
          clearQuestionExpressRetryId(targetScopeKey);
          const cleared = clearQuestionOutcome(targetScopeKey, generation);
          if (cleared && currentSessionIdRef.current === targetSessionId) {
            setSubmittedExpressEntries((prev) => {
              const next = new Map(prev);
              next.set(expressTarget.dockKey, {
                messageId: expressTarget.messageId,
                blockId: expressTarget.blockId,
              });
              return next;
            });
            setScrollSignal((n) => n + 1);
          }
          return;
        }
        if (result.kind === "missing") {
          updateQuestionOutcomeEntry(targetScopeKey, generation, {
            state: "error",
            message: "대화에서 원래 질문을 찾지 못했어요. 대화 내역을 확인해 주세요.",
          });
          return;
        }
        if (result.kind === "open") {
          const cleared = clearQuestionOutcome(targetScopeKey, generation);
          if (cleared && currentScopeKeyRef.current === targetScopeKey) {
            setCheckedOpenNotice({ scopeKey: targetScopeKey, message: QUESTION_STILL_OPEN_NOTICE });
          }
          return;
        }
        updateQuestionOutcomeEntry(targetScopeKey, generation, {
          state: "error",
          message: result.message,
        });
      }
    } finally {
      endQuestionOutcomeCheck(targetScopeKey);
    }
  };

  const stopMutation = useMutation({
    networkMode: "always",
    retry: false,
    mutationFn: ({
      targetSessionId,
      requestId,
    }: {
      targetSessionId: string;
      requestId: string;
    }) => {
      if (isClientDisconnected()) {
        return Promise.reject(createOfflineApiError(lang));
      }
      return client.interrupt(targetSessionId).then(() => ({ targetSessionId, requestId }));
    },
    onSuccess: ({ targetSessionId, requestId }) => {
      clearQuestionOutcome(questionOutcomeKey(targetSessionId, `respond:${requestId}`));
      if (currentSessionIdRef.current === targetSessionId) {
        setClosedRequestIds((prev) => new Set(prev).add(requestId));
      }
      void queryClient.invalidateQueries({ queryKey: ["session", targetSessionId] });
    },
    onError: (e) => {
      if (isDuplicateHostReauthError(e)) return;
      toast.error(t("composer.stopError"), { description: e.message });
    },
  });

  const showLatest = () => {
    const { childThread, rightTab } = useLayoutStore.getState();
    if (
      childThread?.sessionId === sessionId &&
      history?.threads[childThread.threadId] &&
      !transcript?.threads[childThread.threadId]
    ) {
      useLayoutStore.setState({
        childThread: null,
        ...(rightTab === "thread" ? { rightTab: "diff", rightSheetOpen: false } : {}),
      });
    }
    void navigate({ to: "/sessions/$sessionId", params: { sessionId }, search: {} });
  };

  if (!session) {
    if (firstMessage) {
      return (
        <div className="flex min-h-0 flex-1 flex-col">
          <div className="flex h-[calc(var(--sz-control-lg)+var(--s2u))] shrink-0 items-center border-b border-[var(--line)] bg-[var(--paper)] px-[var(--s4u)] max-md:h-[calc(var(--sz-control-lg)+var(--s3u))]">
            <Skeleton className="h-[var(--s4u)] w-40" />
          </div>
          <FirstMessage input={firstMessage} status="starting" />
        </div>
      );
    }
    if (loading) {
      return (
        <div className="flex min-h-0 flex-1 flex-col">
          <div className="flex h-[calc(var(--sz-control-lg)+var(--s2u))] shrink-0 items-center border-b border-[var(--line)] bg-[var(--paper)] px-[var(--s4u)] max-md:h-[calc(var(--sz-control-lg)+var(--s3u))]">
            <Skeleton className="h-[var(--s4u)] w-40" />
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto scroll-thin">
            <TranscriptSkeleton />
          </div>
        </div>
      );
    }
    return (
      <div className="flex min-h-0 flex-1 flex-col overflow-y-auto scroll-thin">
        <EmptyState
          icon={<Sparkles />}
          title={t(lookupFailed ? "thread.lookupFailed" : "thread.notFound")}
          className="my-auto shrink-0"
          action={
            <Button asChild size="lg">
              <Link to="/search" search={{}} replace>
                {t("search.title")}
              </Link>
            </Button>
          }
        >
          {t("thread.searchHint")}
        </EmptyState>
      </div>
    );
  }

  const requestCards = history ? undefined : (
    <>
      <SessionToolApprovalsList sessionId={sessionId} />
      <SessionSecretRequests key={sessionId} sessionId={sessionId} archived={sessionArchived} />
    </>
  );

  return (
    <div
      className="flex min-h-0 flex-1 flex-col overflow-y-auto scroll-thin overscroll-y-contain"
      data-composer-surface={session.role === "orchestrator" ? "home" : "session"}
      data-retained-transcripts={retainedTranscriptCount}
    >
      <ThreadHeader
        session={session}
        running={running}
        hideProjectMenu={hideProjectMenu}
        headerEnd={headerEnd}
      />
      <div
        data-testid="thread-body-below-header"
        inert={desktopMirrorExpanded || undefined}
        className="flex min-h-0 flex-1 flex-col"
      >
        {belowHeader}
        {handoffSteps.length >= 2 && !hasInlineContextHandoff && (
          <div className="mx-auto w-full max-w-[680px] shrink-0 px-6 pt-2 max-md:px-4">
            <ContextHandoffLine sources={handoffSteps} />
          </div>
        )}
        {failedHandoff && !history && (
          <div
            data-testid="direct-handoff-failed-notice"
            className="mx-auto w-full max-w-[680px] shrink-0 px-6 pt-2 max-md:px-4"
          >
            <ContextHandoffLine
              sources={[
                {
                  provider: session.provider,
                  label:
                    session.model?.trim() ||
                    resolveProviderDisplayName(session.provider, cachedProviders),
                  accountBadge:
                    session.accountId?.trim() && session.accountId.trim() !== "default"
                      ? session.accountId.trim()
                      : null,
                },
              ]}
              target={{
                provider: failedHandoff.req.provider,
                label:
                  failedHandoff.req.model?.trim() ||
                  resolveProviderDisplayName(failedHandoff.req.provider, cachedProviders),
                accountBadge: null,
              }}
              failed
              failureDetail={failedHandoff.errorMessage}
              onCancel={() => useFailoverNoticesStore.getState().clearFailedHandoff(sessionId)}
              onRetry={() => {
                if (!retryFailedHandoff.isPending) {
                  retryFailedHandoff.mutate(failedHandoff.req);
                }
              }}
            />
          </div>
        )}
        <McpNotice session={session} />
        <WorktreeConflictNotice
          projectId={session.projectId}
          sessionId={session.id}
          className="border-b border-[var(--line)]"
        />
        {history && (
          <div className="flex shrink-0 items-center justify-between gap-2 border-b border-border px-4 py-1 text-xs text-muted-foreground">
            <span>Earlier turn</span>
            <Button variant="ghost" size="sm" onClick={showLatest}>
              Back to latest
            </Button>
          </div>
        )}
        {error ? (
          <div className="flex min-h-0 flex-1 flex-col overflow-y-auto scroll-thin">
            <EmptyState
              icon={<Sparkles />}
              title="Couldn't load this session"
              className="my-auto shrink-0"
            >
              {error.message}
            </EmptyState>
          </div>
        ) : hasItems && visibleTranscript && threadId ? (
          <Transcript
            key={history ? focusItemId : "live"}
            transcript={visibleTranscript}
            threadId={threadId}
            sessionId={sessionId}
            focusItemId={focusItemId}
            inlineNotice={
              failover && !history
                ? {
                    afterItemId: failover.afterItemId,
                    node: (
                      <FailoverTimelineLine
                        payload={failover.payload}
                        history={failover.history}
                        onCancel={failover.payload.to === null ? failover.dismiss : undefined}
                        onRetry={
                          failover.payload.to === null
                            ? () => useUiStore.getState().setHandoff({ sessionId, provider: null })
                            : undefined
                        }
                      />
                    ),
                  }
                : undefined
            }
            earlier={history ? undefined : earlier}
            hideTurnRail={Boolean(history)}
            preserveScroll={!history && (session.role === "pm" || isWorkTaskSession(session))}
            showTimestamps={session.role === "pm" || session.role === "orchestrator"}
            scrollToBottomSignal={history ? undefined : scrollSignal}
            hideScrollToEnd={
              !history &&
              !isArchivedRole(session) &&
              Boolean((dockedPayload && questionExpanded) || suppressFollowups)
            }
            onAwayFromEndChange={
              !history && !isArchivedRole(session)
                ? (away) =>
                    setAwayState((prev) =>
                      prev.sessionId === sessionId && prev.away === away
                        ? prev
                        : { sessionId, away },
                    )
                : undefined
            }
            onHasNewResponseChange={
              !history && !isArchivedRole(session)
                ? (hasNew) =>
                    setNewResponseState((prev) =>
                      prev.sessionId === sessionId && prev.hasNew === hasNew
                        ? prev
                        : { sessionId, hasNew },
                    )
                : undefined
            }
            scrollToEndRef={!history && !isArchivedRole(session) ? scrollToEndRef : undefined}
            dockedQuestionRequestId={activeRespondQuestion?.requestId ?? null}
            closedQuestionRequestIds={closedRequestIds}
            hiddenDecisionBlocksByMessage={hiddenDecisionBlocksByMessage}
            footer={requestCards}
          />
        ) : firstMessage ? (
          <div className="flex min-h-0 flex-1 flex-col overflow-y-auto scroll-thin">
            <FirstMessage input={firstMessage} status={session.status} />
            {requestCards && (
              <div className="mx-auto w-full max-w-[680px] px-6 pb-6 max-md:px-4">
                {requestCards}
              </div>
            )}
          </div>
        ) : isLoading || !transcript || !threadId ? (
          <div className="min-h-0 flex-1 overflow-y-auto scroll-thin">
            <TranscriptSkeleton />
          </div>
        ) : (
          <div
            data-thread-empty-scroll="true"
            className="flex min-h-28 flex-1 flex-col overflow-y-auto scroll-pb-[calc(var(--s7u)+var(--s2u))] scroll-thin"
          >
            {empty}
            {requestCards && (
              <div className="mx-auto w-full max-w-[680px] px-6 pb-6 max-md:px-4">
                {requestCards}
              </div>
            )}
          </div>
        )}
        {!history &&
          (isArchivedRole(session) ? (
            <>
              <QueuedMessages session={session} running={running} onlyWhenHeld />
              <ArchivedRoleNotice session={session} />
            </>
          ) : (
            <>
              <QueuedMessages session={session} running={running} />
              <div className="nara-foot-wrap shrink-0 pt-4 pb-2">
                {aboveComposer}
                {!archived && !sessionArchived && (
                  <RestartResume session={session} running={running} />
                )}
                <LiveActivityPill
                  devicesCount={liveSurfaces.surfaces.length}
                  activeDeviceName={liveSurfaces.chipSurface?.displayName}
                  activeDeviceKind={liveSurfaces.chipSurface?.kind}
                  activeDeviceState={liveSurfaces.chipSurface?.state}
                  activeAgentsCount={runningSubagents.length}
                  totalAgentsCount={allSubagents.length}
                  onOpenDevices={liveSurfaces.openDefault}
                  onOpenAgents={() => setAgentsSheetOpen(true)}
                  showScrollToBottom={Boolean(
                    !error &&
                      hasItems &&
                      visibleTranscript &&
                      threadId &&
                      awayFromEnd &&
                      !suppressFollowups,
                  )}
                  hasNewResponse={hasNewResponse}
                  onScrollToBottom={() => scrollToEndRef.current?.()}
                  hidden={Boolean(dockedPayload && questionExpanded)}
                />
                {!(dockedPayload && questionExpanded) && (
                  <SessionCompactionStatusDock
                    session={session}
                    phase={compactionStatus.phase}
                    error={compactionStatus.error}
                    focus={compactionStatus.focus}
                    offline={offline}
                    viewOnly={viewOnly}
                    readOnlyReason={readOnlyReason}
                  />
                )}
                <AgentsSheet
                  open={agentsSheetOpen}
                  sessionId={sessionId}
                  subagents={allSubagents}
                  startedAtById={subagentStartedAtById}
                  providerLabel={session.provider}
                  onSelectSubagent={(childThreadId) =>
                    useLayoutStore.getState().openChildThread(sessionId, childThreadId)
                  }
                  onClose={() => setAgentsSheetOpen(false)}
                />
                {showClosedNotice && (
                  <div className="mx-auto w-full max-w-[var(--sz-composer-max-width)] px-6 pb-2 max-[599.98px]:px-3">
                    <NaraQuestionClosedNotice />
                  </div>
                )}
                {dockedPayload ? (
                  <>
                    <div ref={bindQuestionFootRef} className="nara-question-foot">
                      <NaraQuestionDock
                        key={activeScopeKey ?? `${dockedPayload.via}:${dockedPayload.id}`}
                        payload={dockedPayload}
                        initialSelections={activeExpressQuestion?.initialSelections}
                        pending={
                          activeSubmissionPending ||
                          (stopMutation.isPending &&
                            stopMutation.variables?.targetSessionId === sessionId &&
                            stopMutation.variables?.requestId === activeRespondQuestion?.requestId)
                        }
                        offline={offline}
                        disabledReason={readOnlyReason}
                        errorText={activeQuestionError}
                        unknownOutcome={isDockUncertain}
                        checkFirstState={activeCheckFirstState}
                        checkFirstMessage={activeCheckFirstMessage}
                        onCheckFirst={() => void handleCheckFirstQuestion()}
                        onExpandedChange={(expanded) =>
                          setCollapsedDockKey(expanded ? null : activeDockKey)
                        }
                        onStepChange={(index) =>
                          setActiveQuestionStep({
                            key: activeScopeKey ?? `${dockedPayload.via}:${dockedPayload.id}`,
                            index,
                          })
                        }
                        onCancel={
                          activeRespondQuestion?.mcpServer && activeScopeKey
                            ? () => {
                                if (isDockUncertain || !beginQuestionSubmission(activeScopeKey)) {
                                  return;
                                }
                                respondMutation.mutate({
                                  targetSessionId: sessionId,
                                  targetScopeKey: activeScopeKey,
                                  requestId: activeRespondQuestion.requestId,
                                  response: { kind: "cancel" },
                                });
                              }
                            : undefined
                        }
                        onStop={
                          activeRespondQuestion
                            ? () => {
                                if (isDockUncertain) return;
                                stopMutation.mutate({
                                  targetSessionId: sessionId,
                                  requestId: activeRespondQuestion.requestId,
                                });
                              }
                            : undefined
                        }
                        onSubmit={(answers) => {
                          if (!activeScopeKey || isDockUncertain) return;
                          if (activeRespondQuestion) {
                            if (!beginQuestionSubmission(activeScopeKey)) return;
                            respondMutation.mutate({
                              targetSessionId: sessionId,
                              targetScopeKey: activeScopeKey,
                              requestId: activeRespondQuestion.requestId,
                              response: { kind: "answer", answers },
                            });
                            return;
                          }
                          if (activeExpressQuestion) {
                            const text = formatA2UiMessagesReply(
                              activeExpressQuestion.payload,
                              answers,
                            );
                            if (!text.trim()) return;
                            if (!beginQuestionSubmission(activeScopeKey)) return;
                            const prev = getQuestionExpressRetryId(activeScopeKey);
                            const clientMessageId =
                              prev && prev.text === text
                                ? prev.clientMessageId
                                : createClientMessageId();
                            setQuestionExpressRetryId(activeScopeKey, { text, clientMessageId });
                            expressReplyMutation.mutate({
                              targetSessionId: sessionId,
                              targetScopeKey: activeScopeKey,
                              dockKey: activeExpressQuestion.dockKey,
                              messageId: activeExpressQuestion.messageId,
                              blockId: activeExpressQuestion.blockId,
                              text,
                              clientMessageId,
                            });
                          }
                        }}
                      />
                    </div>
                    <QuestionFollowUpComposer
                      session={session}
                      payload={dockedPayload}
                      activeStepIndex={
                        activeQuestionStep?.key ===
                        (activeScopeKey ?? `${dockedPayload.via}:${dockedPayload.id}`)
                          ? activeQuestionStep.index
                          : 0
                      }
                      running={running}
                      checking={checking}
                      archived={archived}
                      sessionArchived={sessionArchived}
                      extraOptions={composerExtraOptions}
                      beforeSend={beforeSend}
                      onSendSuccess={onSendSuccess}
                      onSendError={onSendError}
                      materialRef={materialRef}
                      checkInterceptSend={checkInterceptSend}
                      onInterceptBlocked={onInterceptBlocked}
                      onInterceptSend={onInterceptSend}
                      interceptSending={interceptSending}
                      deferClearOnIntercept={deferClearOnIntercept}
                      pinnedBanner={pinnedBanner}
                    />
                  </>
                ) : (
                  <SessionComposer
                    session={session}
                    running={running}
                    checking={checking}
                    extraOptions={composerExtraOptions}
                    beforeSend={beforeSend}
                    onSendSuccess={onSendSuccess}
                    onSendError={onSendError}
                    materialRef={materialRef}
                    checkInterceptSend={checkInterceptSend}
                    onInterceptBlocked={onInterceptBlocked}
                    onInterceptSend={onInterceptSend}
                    interceptSending={interceptSending}
                    deferClearOnIntercept={deferClearOnIntercept}
                    readOnlyNotice={composerReadOnlyNotice}
                    placeholderOverride={composerPlaceholder}
                    onMessageSent={() => setScrollSignal((n) => n + 1)}
                    followup={
                      followups &&
                      !running &&
                      !archived &&
                      !sessionArchived &&
                      !hasPendingApproval &&
                      !suppressFollowups
                        ? {
                            suggestions: followups,
                            sendOnClick: followupsSendOnClick,
                            busy: followupSender.busy,
                            onSend: followupSender.sendPrompt,
                          }
                        : undefined
                    }
                    pinnedBanner={pinnedBanner}
                  />
                )}
              </div>
            </>
          ))}
      </div>
    </div>
  );
}

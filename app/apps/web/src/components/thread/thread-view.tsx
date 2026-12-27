import type { ItemOf, MaterialRef, UserInputInit } from "@codeden/contracts";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { MessageCircleQuestion, Sparkles, X } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { EmptyState } from "@/components/common/bits";
import { reportAccountUnavailable } from "@/components/composer/account-unavailable";
import { SessionComposer } from "@/components/composer/composer";
import { NaraRun } from "@/components/nara";
import type { HomeProjectInterceptDecision } from "@/components/orchestration/home-project-request-controller";
import { ArchivedRoleNotice, isArchivedRole } from "@/components/orchestration/start-fresh";
import { WorktreeConflictNotice } from "@/components/thread/worktree-conflict-notice";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { useClient } from "@/lib/api";
import {
  createClientMessageId,
  shouldPreserveClientMessageIdOnError,
} from "@/lib/client-message-id";
import { useI18n } from "@/lib/i18n";
import {
  createOfflineApiError,
  isClientDisconnected,
  offlineActionErrorMessage,
} from "@/lib/offline-guard";
import {
  useEarlierTurns,
  useProjectArchived,
  useSessionLookup,
  useSnapshotData,
  useTranscript,
} from "@/lib/queries";
import { checksRunning } from "@/lib/transcript/checks";
import { activeTurn, hasLoadedRootTurn } from "@/lib/transcript/reducer";
import { latestFollowups } from "@/lib/transcript/timeline";
import { cn } from "@/lib/utils";
import { useLayoutStore } from "@/stores/layout";
import { useNewSessionStore } from "@/stores/new-session";
import { useTranscriptsStore } from "@/stores/transcripts";
import { useUiStore } from "@/stores/ui";
import { FailoverTimelineLine } from "./failover-timeline-line";
import { FirstMessage } from "./first-message";
import { McpNotice } from "./mcp-notice";
import { QueuedMessages } from "./queued-messages";
import { SessionSecretRequests } from "./session-secret-requests";
import { SessionToolApprovalsList } from "./session-tool-approvals";
import { ThreadHeader } from "./thread-header";
import { Transcript } from "./transcript";
import { useSessionFailover } from "./use-session-failover";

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
        toast.error(t("role.sendError"), { description: offlineActionErrorMessage(lang) });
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
}: {
  sessionId: string;
  hideProjectMenu?: boolean;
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
  const { pendingQuestion, hasPendingApproval, runningSubagents } = useMemo(() => {
    if (!transcript || !threadId) {
      return {
        pendingQuestion: null as ItemOf<"user_question"> | null,
        hasPendingApproval: false,
        runningSubagents: [] as ItemOf<"subagent">[],
      };
    }
    const ids = transcript.threads[threadId]?.itemIds ?? [];
    let latestQuestion: ItemOf<"user_question"> | null = null;
    let approvalWaiting = false;
    const subagents: ItemOf<"subagent">[] = [];
    for (const id of ids) {
      const item = transcript.items[id]?.item;
      if (item?.status !== "in_progress") continue;
      if (item.kind === "user_question" && item.questions.length > 0) latestQuestion = item;
      else if (item.kind === "approval_request") approvalWaiting = true;
      else if (item.kind === "subagent") subagents.push(item);
    }
    return {
      pendingQuestion: latestQuestion,
      hasPendingApproval: approvalWaiting,
      runningSubagents: subagents,
    };
  }, [transcript, threadId]);
  const [dismissedRequestId, setDismissedRequestId] = useState<string | null>(null);
  const [scrollSignal, setScrollSignal] = useState(0);
  const followupSender = useFollowupSender({
    sessionId,
    accountId: session?.accountId,
    onSent: () => setScrollSignal((n) => n + 1),
  });
  const pinnedQuestion =
    pendingQuestion && pendingQuestion.requestId !== dismissedRequestId ? pendingQuestion : null;
  const hasItems = Boolean(
    visibleTranscript && threadId && (visibleTranscript.threads[threadId]?.itemIds.length ?? 0) > 0,
  );
  // Sent from the New session draft: shown until the transcript has the turn.
  const firstMessage = useNewSessionStore((s) => s.firstMessages[sessionId]);
  const archived = useProjectArchived(session?.projectId);
  const sessionArchived = Boolean(session?.archivedAt);
  const failover = useSessionFailover(sessionId, sessionArchived || session === undefined);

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
          <TranscriptSkeleton />
        </div>
      );
    }
    return (
      <EmptyState
        icon={<Sparkles />}
        title={t(lookupFailed ? "thread.lookupFailed" : "thread.notFound")}
        className="flex-1"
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
      className="flex min-h-0 flex-1 flex-col overflow-y-auto scroll-thin"
      data-composer-surface={session.role === "orchestrator" ? "home" : "session"}
      data-retained-transcripts={retainedTranscriptCount}
    >
      <ThreadHeader session={session} running={running} hideProjectMenu={hideProjectMenu} />
      {belowHeader}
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
        <EmptyState icon={<Sparkles />} title="Couldn't load this session" className="flex-1">
          {error.message}
        </EmptyState>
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
                  node: <FailoverTimelineLine payload={failover.payload} />,
                }
              : undefined
          }
          earlier={history ? undefined : earlier}
          showTimestamps={session.role === "pm" || session.role === "orchestrator"}
          scrollToBottomSignal={history ? undefined : scrollSignal}
          hideScrollToEnd={
            !history && !isArchivedRole(session) && Boolean(pinnedQuestion || suppressFollowups)
          }
          contentClassName="pb-12"
          footer={requestCards}
        />
      ) : firstMessage ? (
        <div className="flex min-h-0 flex-1 flex-col overflow-y-auto scroll-thin">
          <FirstMessage input={firstMessage} status={session.status} />
          {requestCards && (
            <div className="mx-auto w-full max-w-[808px] px-[var(--s6u)] pb-[var(--s6u)]">
              {requestCards}
            </div>
          )}
        </div>
      ) : isLoading || !transcript || !threadId ? (
        <div className="flex-1">
          <TranscriptSkeleton />
        </div>
      ) : (
        <div className="flex min-h-28 flex-1 flex-col overflow-y-auto scroll-pb-[calc(var(--s7u)+var(--s2u))] scroll-thin">
          {empty}
          {requestCards && (
            <div className="mx-auto w-full max-w-[808px] px-[var(--s6u)] pb-[var(--s6u)]">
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
            {runningSubagents.length > 0 && (
              <div
                className="mx-auto w-full max-w-[46rem] px-3 pb-2 sm:px-6"
                data-testid="subagent-wait-strip"
              >
                <div className="rounded-[var(--r-lg)] bg-[var(--card)] px-2.5 py-1 shadow-[var(--lift-1)]">
                  <NaraRun
                    state="running"
                    sentence={`${lang === "ko" ? "기다리는 중: " : "Waiting on "}${runningSubagents
                      .slice(0, 3)
                      .map(
                        (s) =>
                          s.description ||
                          s.agentType ||
                          (lang === "ko" ? "하위 작업" : "Subagent"),
                      )
                      .join(", ")}${
                      runningSubagents.length > 3 ? ` +${runningSubagents.length - 3}` : ""
                    }`}
                    timeLabel=""
                    subtasks={runningSubagents.map((s) => ({
                      id: s.id,
                      owner: s.agentType || (lang === "ko" ? "하위 작업" : "Subagent"),
                      summary: s.description || (lang === "ko" ? "실행 중" : "Running"),
                      state: "running",
                    }))}
                  />
                </div>
              </div>
            )}
            <QueuedMessages session={session} running={running} />
            <div className="shrink-0 pt-4 pb-2">
              {aboveComposer}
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
                pinnedBanner={
                  pinnedQuestion || pinnedBanner ? (
                    <>
                      {pinnedQuestion ? (
                        <div
                          data-part="ask"
                          data-state="waiting"
                          className={cn(
                            "flex items-center gap-[var(--s2u)] bg-[var(--card)] px-[var(--s3_5u)] py-[var(--s2u)] text-xs",
                            pinnedBanner && "border-b border-[var(--line)]",
                          )}
                          data-testid="pinned-question-strip"
                        >
                          <MessageCircleQuestion className="size-3.5 shrink-0 text-[var(--needs)]" />
                          <span className="shrink-0 font-semibold text-[var(--needs)]">
                            Replying to:
                          </span>
                          <span className="min-w-0 flex-1 truncate text-[var(--fg)]">
                            {pinnedQuestion.questions[0]?.question}
                          </span>
                          <button
                            type="button"
                            aria-label="Dismiss pinned question"
                            onClick={() => setDismissedRequestId(pinnedQuestion.requestId)}
                            className="nara-focus-inset inline-flex size-5 shrink-0 items-center justify-center rounded-[var(--r-sm)] text-[var(--fg3)] transition-colors hover:bg-[var(--hov)] hover:text-[var(--fg)]"
                          >
                            <X className="size-3" />
                          </button>
                        </div>
                      ) : null}
                      {pinnedBanner}
                    </>
                  ) : undefined
                }
              />
            </div>
          </>
        ))}
    </div>
  );
}

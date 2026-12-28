import { type ForkOrigin, isEverydaySession } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import {
  ArrowRightLeft,
  GitFork,
  MessageSquareDashed,
  MessageSquareText,
  ScanSearch,
} from "lucide-react";
import { useEffect } from "react";
import { EmptyState } from "@/components/common/bits";
import { LiveSurfaceSessionEntry } from "@/components/live-surface/live-surface-mirror";
import { PmWorkTasksPanel } from "@/components/orchestration/pm-work-tasks-panel";
import { RoleChat, useRoleSession } from "@/components/orchestration/role-chat";
import { ThreadView } from "@/components/thread/thread-view";
import { forkOriginText, isHandoff, isReview, isSideChat } from "@/lib/fork-origin";
import { useI18n } from "@/lib/i18n";
import { useFocusedTranscript, useSession } from "@/lib/queries";
import { useLayoutStore } from "@/stores/layout";
import { useTranscriptsStore } from "@/stores/transcripts";

/**
 * A new fork's empty transcript: where it came from and that the agent remembers it. A handoff
 * says its brief is on the way instead (§9).
 */
function ForkedEmpty({ origin }: { origin: ForkOrigin }) {
  const sourceId = origin.sessionId;
  const source = useSession(sourceId);
  // Forked from a turn ("Fork from here"): the conversation and code end with that turn.
  const { upTo } = forkOriginText(origin);
  if (isSideChat(origin)) {
    return (
      <EmptyState icon={<MessageSquareText />} title="Side chat" className="flex-1">
        Read-only side chat from{" "}
        <Link
          to="/sessions/$sessionId"
          params={{ sessionId: sourceId }}
          className="font-medium text-foreground underline-offset-2 hover:underline"
        >
          {source ? (source.title ?? source.purpose) : "another session"}
        </Link>
        . Ask a quick question without changing the original session or its workspace.
      </EmptyState>
    );
  }
  if (isReview(origin)) {
    return (
      <EmptyState icon={<ScanSearch />} title="Review session" className="flex-1">
        Reviews the changes of{" "}
        <Link
          to="/sessions/$sessionId"
          params={{ sessionId: sourceId }}
          className="font-medium text-foreground underline-offset-2 hover:underline"
        >
          {source ? (source.title ?? source.purpose) : "another session"}
        </Link>
        , read-only, in its own worktree with that session's code. Once the worktree is ready, Nara
        sends the agent a review brief as its first message. The original session is unchanged.
      </EmptyState>
    );
  }
  if (isHandoff(origin)) {
    return (
      <EmptyState icon={<ArrowRightLeft />} title="Handed-off session" className="flex-1">
        Continues{" "}
        <Link
          to="/sessions/$sessionId"
          params={{ sessionId: sourceId }}
          className="font-medium text-foreground underline-offset-2 hover:underline"
        >
          {source ? (source.title ?? source.purpose) : "another session"}
        </Link>{" "}
        with its code so far, in its own worktree and branch. Once the worktree is ready, Nara sends
        the agent a brief of the work as its first message. The original session is unchanged.
      </EmptyState>
    );
  }
  return (
    <EmptyState icon={<GitFork />} title="Forked session" className="flex-1">
      Forked from{" "}
      <Link
        to="/sessions/$sessionId"
        params={{ sessionId: sourceId }}
        className="font-medium text-foreground underline-offset-2 hover:underline"
      >
        {source ? (source.title ?? source.purpose) : "another session"}
      </Link>
      . The agent has the conversation and the code {upTo}, in its own worktree and branch. Send a
      message to continue; the original session is unchanged.
    </EmptyState>
  );
}

/**
 * Any agent or PM session; `focusItemId` opens the transcript at that item, and `focusThread`
 * (a search hit inside a subagent's thread) also opens that thread beside it at the item.
 */
export function SessionPage({
  sessionId,
  focusItemId,
  focusThread,
}: {
  sessionId: string;
  focusItemId?: string;
  focusThread?: { threadId: string; itemId: string };
}) {
  const { t } = useI18n();
  const session = useSession(sessionId);
  const forkedFrom = session?.forkedFrom;
  const everyday = session ? isEverydaySession(session) : false;
  const openChildThread = useLayoutStore((s) => s.openChildThread);
  const setActiveSession = useTranscriptsStore((s) => s.setActiveSession);
  const focused = useFocusedTranscript(sessionId, focusThread ? undefined : focusItemId);
  const liveChildThreadId = useTranscriptsStore((s) => {
    if (focusThread || !focusItemId) return undefined;
    const transcript = s.byId[sessionId];
    const threadId = transcript?.items[focusItemId]?.threadId;
    return threadId !== transcript?.rootThreadId ? threadId : undefined;
  });
  const focusedThreadId = focusItemId ? focused?.items[focusItemId]?.threadId : undefined;
  const childThreadId =
    focusThread?.threadId ??
    (focusedThreadId !== focused?.rootThreadId ? focusedThreadId : undefined) ??
    liveChildThreadId;
  const childItemId = focusThread?.itemId ?? focusItemId;
  useEffect(() => {
    setActiveSession(sessionId);
    if (childThreadId && childItemId) openChildThread(sessionId, childThreadId, childItemId);
  }, [sessionId, childThreadId, childItemId, openChildThread, setActiveSession]);
  const orchestrator = useRoleSession("orchestrator", null);
  const empty = forkedFrom ? (
    <ForkedEmpty origin={forkedFrom} />
  ) : (
    <EmptyState icon={<MessageSquareDashed />} title={t("session.empty.title")} className="flex-1">
      {t(everyday ? "session.empty.everyday" : "session.empty.agent")}
    </EmptyState>
  );
  if (session?.role === "orchestrator" && orchestrator?.id === sessionId) {
    return (
      <RoleChat
        key={sessionId}
        kind="orchestrator"
        projectId={null}
        focusItemId={focusItemId}
        empty={() => empty}
      />
    );
  }
  return (
    <ThreadView
      key={sessionId}
      sessionId={sessionId}
      focusItemId={focusItemId}
      belowHeader={session?.role === "pm" ? <PmWorkTasksPanel sessionId={sessionId} /> : undefined}
      aboveComposer={<LiveSurfaceSessionEntry sessionId={sessionId} />}
      empty={empty}
    />
  );
}

import { useMutation } from "@tanstack/react-query";
import { CircleSlash, OctagonX } from "lucide-react";
import { useMemo } from "react";
import { toast } from "sonner";
import { useTurnCostText } from "@/components/usage/session-cost";
import { useClient } from "@/lib/api";
import { duration, plural } from "@/lib/format";
import { checkRunOf } from "@/lib/transcript/checks";
import type { TranscriptState, TurnState } from "@/lib/transcript/reducer";
import type { TimelineRow as Row } from "@/lib/transcript/timeline";
import { ApprovalCard } from "./cards/approval-card";
import { CheckRunCard } from "./cards/check-run-card";
import { NoticeBatchCard, noticeBatchOf } from "./cards/notice-cards";
import { QuestionCard } from "./cards/question-card";
import { SharedArtifactCard, sharedArtifactOf } from "./cards/shared-artifact-card";
import { ErrorCard, NoticeCard, PlanCard, TodoCard } from "./cards/simple-cards";
import { SubagentCard } from "./cards/subagent-card";
import { ForkFromHere } from "./fork-from-here";
import { AssistantMessage, UserMessage } from "./messages";
import { WorkGroup } from "./work/work-group";
import { deriveWorkingTurn, WorkingCard } from "./working-card";

function Working({
  sessionId,
  turn,
  transcript,
  threadId,
}: {
  sessionId: string;
  turn: TurnState;
  transcript?: TranscriptState;
  threadId?: string;
}) {
  const client = useClient();
  const stop = useMutation({
    mutationFn: () => client.interrupt(sessionId),
    onError: (e) => toast.error("답변을 멈추지 못했습니다", { description: e.message }),
  });
  const derived = useMemo(
    () => deriveWorkingTurn(transcript, threadId, turn),
    [transcript, threadId, turn],
  );
  return (
    <WorkingCard
      stage={derived.stage}
      startedAt={turn.startedAt}
      lastActivityAt={derived.lastActivityAt}
      steps={derived.steps}
      details={derived.details}
      onStop={() => stop.mutate()}
      stopDisabled={stop.isPending}
      testId={`working-turn-${turn.id}`}
    />
  );
}

function TurnFooter({
  row,
  sessionId,
}: {
  row: Extract<Row, { type: "turn-end" }>;
  sessionId: string;
}) {
  const { turn } = row;
  const cost = useTurnCostText(sessionId, turn.id);
  const parts: string[] = [];
  if (row.durationMs !== null && row.durationMs > 0)
    parts.push(`Worked for ${duration(row.durationMs)}`);
  if (row.filesChanged > 0) parts.push(`${plural(row.filesChanged, "file")} changed`);
  if (cost) parts.push(cost);
  return (
    <div className="group relative flex items-center gap-3 py-1 text-3xs text-muted-foreground/70">
      <div className="h-px flex-1 bg-border/70" />
      {turn.status === "failed" ? (
        <span className="flex items-center gap-1 text-status-failed">
          <OctagonX className="size-3" />
          {turn.kind === "compact" ? "Compaction failed" : "Turn failed"}
          {turn.error ? ` · ${turn.error.message}` : ""}
        </span>
      ) : turn.status === "interrupted" ? (
        <span className="flex items-center gap-1">
          <CircleSlash className="size-3" /> Interrupted
        </span>
      ) : (
        <span>{parts.join(" · ") || "Done"}</span>
      )}
      <div className="h-px flex-1 bg-border/70" />
      <ForkFromHere sessionId={sessionId} row={row} />
    </div>
  );
}

/** Render one timeline row; `focusItemId` is the search hit it was opened for, if any. */
export function TimelineRowView({
  row,
  sessionId,
  focusItemId,
  showTimestamps = false,
  transcript,
  threadId,
}: {
  row: Row;
  sessionId: string;
  focusItemId?: string;
  showTimestamps?: boolean;
  transcript?: TranscriptState;
  threadId?: string;
}) {
  switch (row.type) {
    case "user":
      return <UserMessage item={row.item} timestamp={showTimestamps ? row.timestamp : undefined} />;
    case "assistant":
      return (
        <AssistantMessage
          item={row.item}
          streaming={row.streaming}
          timestamp={showTimestamps ? row.timestamp : undefined}
        />
      );
    case "work":
      return (
        <WorkGroup
          sessionId={sessionId}
          entries={row.entries}
          live={row.live}
          focusItemId={focusItemId}
        />
      );
    case "hook":
      return null;
    case "working":
      return (
        <Working
          sessionId={sessionId}
          turn={row.turn}
          transcript={transcript}
          threadId={threadId}
        />
      );
    case "turn-end":
      return <TurnFooter row={row} sessionId={sessionId} />;
    case "card": {
      const item = row.item;
      switch (item.kind) {
        case "approval_request":
          return <ApprovalCard item={item} sessionId={sessionId} />;
        case "user_question":
          return <QuestionCard item={item} sessionId={sessionId} />;
        case "subagent":
          return <SubagentCard item={item} sessionId={sessionId} />;
        case "plan":
          return <PlanCard item={item} />;
        case "todo_list":
          return <TodoCard item={item} />;
        case "notice": {
          const artifact = sharedArtifactOf(item);
          if (artifact) return <SharedArtifactCard item={item} artifact={artifact} />;
          const notices = noticeBatchOf(item);
          if (notices) return <NoticeBatchCard notices={notices} />;
          const checks = checkRunOf(item);
          if (checks) return <CheckRunCard item={item} data={checks} sessionId={sessionId} />;
          return <NoticeCard item={item} />;
        }
        case "error":
          return <ErrorCard item={item} sessionId={sessionId} />;
        default:
          return null;
      }
    }
  }
}

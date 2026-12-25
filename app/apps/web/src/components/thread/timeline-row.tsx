import { CircleSlash, OctagonX } from "lucide-react";
import { useMemo } from "react";
import { useChatAccountUnavailableForTurn } from "@/components/composer/account-unavailable";
import { useTurnCostText } from "@/components/usage/session-cost";
import { duration } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { checkRunOf } from "@/lib/transcript/checks";
import type { TranscriptState, TurnState } from "@/lib/transcript/reducer";
import type { TimelineRow as Row } from "@/lib/transcript/timeline";
import { useTurnHeardAt } from "@/lib/turn-progress";
import { ApprovalCard } from "./cards/approval-card";
import { CheckRunCard } from "./cards/check-run-card";
import { NoticeBatchCard, noticeBatchOf } from "./cards/notice-cards";
import { QuestionCard } from "./cards/question-card";
import { SharedArtifactCard, sharedArtifactOf } from "./cards/shared-artifact-card";
import { ErrorCard, isTodoListActive, NoticeCard, PlanCard, TodoCard } from "./cards/simple-cards";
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
  const derived = useMemo(
    () => deriveWorkingTurn(transcript, threadId, turn),
    [transcript, threadId, turn],
  );
  const heardAt = useTurnHeardAt(sessionId, turn.id);
  return (
    <WorkingCard
      stage={derived.stage}
      startedAt={turn.startedAt}
      lastActivityAt={Math.max(Date.parse(derived.lastActivityAt), heardAt ?? 0)}
      steps={derived.steps}
      details={derived.details}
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
  const { lang, t } = useI18n();
  const cost = useTurnCostText(sessionId, turn.id);
  const parts: string[] = [];
  if (row.durationMs !== null && row.durationMs > 0)
    parts.push(t("thread.turn.worked", { duration: duration(row.durationMs, lang) }));
  if (row.filesChanged > 0)
    parts.push(
      t(row.filesChanged === 1 ? "thread.turn.fileChanged" : "thread.turn.filesChanged", {
        count: row.filesChanged,
      }),
    );
  if (cost) parts.push(cost);
  const unknownKind = turn.kind === "unknown" ? t("thread.turn.unknownKind") : null;
  if (unknownKind) parts.push(unknownKind);
  const unknownSuffix = unknownKind ? ` · ${unknownKind}` : "";
  return (
    <div className="group relative flex items-center gap-3 py-1 text-3xs text-muted-foreground/70">
      <div className="h-px flex-1 bg-border/70" />
      {row.cardErrorCode && row.cardErrorCode === turn.error?.code ? (
        <span>{parts.join(" · ")}</span>
      ) : turn.status === "failed" ? (
        <span className="flex items-center gap-1 text-status-failed">
          <OctagonX className="size-3" />
          {t(turn.kind === "compact" ? "thread.turn.compactFailed" : "thread.turn.failed")}
          {turn.error ? ` · ${turn.error.message}` : ""}
          {unknownSuffix}
        </span>
      ) : turn.status === "interrupted" ? (
        <span className="flex items-center gap-1">
          <CircleSlash className="size-3" /> {t("details.status.interrupted")}
          {unknownSuffix}
        </span>
      ) : (
        <span>{parts.join(" · ") || t("details.status.completed")}</span>
      )}
      <div className="h-px flex-1 bg-border/70" />
      <ForkFromHere sessionId={sessionId} row={row} />
    </div>
  );
}

function AccountUnavailableTurnFooter({
  row,
  sessionId,
}: {
  row: Extract<Row, { type: "turn-end" }>;
  sessionId: string;
}) {
  const showOwnCard = useChatAccountUnavailableForTurn(sessionId, row.latest ? row.turn.id : null);
  return (
    <TurnFooter
      row={showOwnCard ? row : { ...row, cardErrorCode: undefined }}
      sessionId={sessionId}
    />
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
  currentAssistant = false,
}: {
  row: Row;
  sessionId: string;
  focusItemId?: string;
  showTimestamps?: boolean;
  transcript?: TranscriptState;
  threadId?: string;
  currentAssistant?: boolean;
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
          sessionId={sessionId}
          current={currentAssistant}
          menuTurnId={
            !transcript?.rootThreadId || transcript.rootThreadId === threadId
              ? row.turnId
              : undefined
          }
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
      return row.cardErrorCode === "account_unavailable" ? (
        <AccountUnavailableTurnFooter row={row} sessionId={sessionId} />
      ) : (
        <TurnFooter row={row} sessionId={sessionId} />
      );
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
          return <TodoCard item={item} active={isTodoListActive(item, transcript)} />;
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
          return (
            <ErrorCard
              key={item.id}
              item={item}
              sessionId={sessionId}
              retryTurnId={row.retryTurnId}
            />
          );
        default:
          return null;
      }
    }
  }
}

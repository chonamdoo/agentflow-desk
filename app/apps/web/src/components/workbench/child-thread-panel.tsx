import { useRouterState } from "@tanstack/react-router";
import { Bot, Loader2, Square } from "lucide-react";
import { useSubagentStop } from "@/components/thread/cards/use-subagent-stop";
import { Markdown } from "@/components/thread/markdown";
import { Transcript } from "@/components/thread/transcript";
import { subagentState } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useFocusedTranscript, useProjectArchived, useSession } from "@/lib/queries";
import { hasLoadedRootTurn } from "@/lib/transcript/reducer";
import { useTranscriptsStore } from "@/stores/transcripts";

/**
 * A subagent's child thread, shown beside its parent (§7.3); `focusItemId` (a search hit)
 * opens it at that item.
 */
export function ChildThreadPanel({
  sessionId,
  threadId,
  focusItemId,
}: {
  sessionId: string;
  threadId: string;
  focusItemId?: string;
}) {
  const { t } = useI18n();
  const session = useSession(sessionId);
  const projectArchived = useProjectArchived(session?.projectId);
  const live = useTranscriptsStore((s) => s.byId[sessionId]);
  const rootItem = useRouterState({ select: (s) => s.location.search.item });
  const item = typeof rootItem === "string" ? rootItem : undefined;
  const lookupItem = item ?? focusItemId;
  const focused = useFocusedTranscript(sessionId, lookupItem);
  const history = lookupItem && !hasLoadedRootTurn(live, lookupItem) ? focused : undefined;
  const transcript = history?.threads[threadId] ? history : live;
  const thread = transcript?.threads[threadId];
  const parentItem =
    !history && thread?.parentItemId ? transcript?.items[thread.parentItemId]?.item : undefined;
  const subagentItem = parentItem?.kind === "subagent" ? parentItem : undefined;
  const { canStop, stopPhase, requestStop } = useSubagentStop(sessionId, subagentItem);
  if (!transcript || !thread) return null;
  const stopTargetLabel = subagentItem?.description ?? thread.title ?? "하위 작업";
  const taskItem = thread.parentItemId ? transcript.items[thread.parentItemId]?.item : undefined;
  const hasText = thread.itemIds.some(
    (id) => transcript.items[id]?.item.kind === "assistant_message",
  );
  const brief =
    !hasText && taskItem?.kind === "subagent" ? (
      <div data-testid="child-thread-brief" className="space-y-3 pb-4">
        {taskItem.status === "in_progress" ? (
          <p className="text-2xs text-muted-foreground">{t("status.run.running")}</p>
        ) : (
          <>
            <p className="text-2xs text-muted-foreground">
              {t(`status.subagent.${subagentState(taskItem)}`)}
            </p>
            {taskItem.summary ? (
              <Markdown>{taskItem.summary}</Markdown>
            ) : (
              <p className="text-2xs text-muted-foreground">{t("childThread.noText")}</p>
            )}
          </>
        )}
      </div>
    ) : undefined;
  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center gap-2 border-b border-border px-4 py-2.5">
        <span className="flex size-6 items-center justify-center rounded-md bg-chart-4/12 text-chart-4">
          <Bot className="size-3.5" />
        </span>
        <div className="min-w-0 flex-1">
          <div className="truncate text-[length:var(--t-ui)] font-medium">
            {thread.title ?? "Subagent"}
          </div>
          {thread.agentType && (
            <div className="font-mono text-3xs text-muted-foreground">{thread.agentType}</div>
          )}
        </div>
        {canStop ? (
          <button
            type="button"
            data-testid="child-thread-stop-button"
            aria-label={`${stopTargetLabel} 멈추기`}
            onClick={() => void requestStop()}
            className="inline-flex shrink-0 items-center gap-1 rounded-md border border-destructive/30 bg-destructive/10 px-2.5 py-1 text-2xs font-medium text-destructive transition-colors hover:bg-destructive/15"
          >
            <Square className="size-2.5 fill-current" />
            <span>멈추기</span>
          </button>
        ) : stopPhase === "stopping" ? (
          <span
            data-testid="child-thread-stop-status"
            data-stop-phase="stopping"
            className="inline-flex shrink-0 items-center gap-1 rounded-md border border-border bg-muted px-2.5 py-1 text-2xs font-medium text-muted-foreground"
          >
            <Loader2 className="size-2.5 animate-spin" />
            <span>멈추는 중…</span>
          </span>
        ) : stopPhase === "requested" ? (
          <span
            data-testid="child-thread-stop-status"
            data-stop-phase="requested"
            className="inline-flex shrink-0 items-center rounded-md border border-border bg-muted px-2.5 py-1 text-2xs font-medium text-muted-foreground"
          >
            멈춤 요청됨
          </span>
        ) : stopPhase === "unknown" ? (
          <span
            data-testid="child-thread-stop-status"
            data-stop-phase="unknown"
            className="inline-flex shrink-0 items-center rounded-md border border-status-waiting/30 bg-status-waiting/10 px-2.5 py-1 text-2xs font-medium text-status-waiting"
          >
            결과 확인 필요
          </span>
        ) : null}
      </div>
      <Transcript
        transcript={transcript}
        threadId={threadId}
        sessionId={sessionId}
        focusItemId={focusItemId}
        contentClassName="max-w-none px-4 pt-4"
        footer={brief}
      />
      {!history && session && !session.archivedAt && !projectArchived && (
        <p className="shrink-0 border-t border-border px-4 py-2.5 text-2xs text-muted-foreground">
          {t("childThread.talkElsewhere")}
        </p>
      )}
    </div>
  );
}

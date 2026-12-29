import { Lock, MessageSquareText, X } from "lucide-react";
import { EmptyState } from "@/components/common/bits";
import { StatusDot } from "@/components/common/status-dot";
import { SessionComposer } from "@/components/composer/composer";
import { SessionSecretRequests } from "@/components/thread/session-secret-requests";
import { Transcript } from "@/components/thread/transcript";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { useI18n } from "@/lib/i18n";
import { useEarlierTurns, useSessionLookup, useTranscript } from "@/lib/queries";
import { useSideChatTitle } from "@/lib/side-chat";
import { activeTurn } from "@/lib/transcript/reducer";
import { useLayoutStore } from "@/stores/layout";
import { SideChatActions } from "./side-chat-actions";

function markOnScreen(node: HTMLDivElement | null) {
  if (!node) return;
  useLayoutStore.setState({ sideChatOnScreen: true });
  return () => {
    useLayoutStore.setState({ sideChatOnScreen: false });
  };
}

export function SideChatPanel({ sessionId, onClose }: { sessionId: string; onClose: () => void }) {
  const { t } = useI18n();
  const titleOf = useSideChatTitle();
  const { session, loading } = useSessionLookup(sessionId);
  const { transcript, isLoading, error } = useTranscript(sessionId);
  const earlier = useEarlierTurns(sessionId);
  const threadId = transcript?.rootThreadId ?? session?.rootThreadId ?? null;
  const running = Boolean(transcript && threadId && activeTurn(transcript, threadId));
  const hasItems = Boolean(
    transcript && threadId && (transcript.threads[threadId]?.itemIds.length ?? 0) > 0,
  );

  return (
    <div ref={markOnScreen} className="flex h-full flex-col" data-testid="side-chat-panel">
      <div className="flex items-center gap-2 border-b border-border px-3 py-2">
        <span className="flex size-6 shrink-0 items-center justify-center rounded-md bg-primary/12 text-primary">
          <MessageSquareText className="size-3.5" />
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5">
            {session && <StatusDot status={session.status} />}
            <span className="truncate text-[length:var(--t-ui)] font-medium">
              {titleOf(session)}
            </span>
          </div>
          <div className="flex items-center gap-1.5 text-3xs text-muted-foreground">
            <Lock className="size-2.5" />
            <span>{t("sideChat.readOnly")}</span>
            {session && <span>· {t(`details.status.${session.status}`)}</span>}
          </div>
        </div>
        <Button
          variant="ghost"
          size="icon-xs"
          className="shrink-0 text-muted-foreground"
          onClick={onClose}
          aria-label={t("sideChat.close")}
        >
          <X className="size-3.5" />
        </Button>
      </div>

      <div className="flex min-h-0 flex-1 flex-col">
        {error ? (
          <div className="flex min-h-0 flex-1 flex-col overflow-y-auto scroll-thin">
            <EmptyState
              icon={<MessageSquareText />}
              title={t("sideChat.loadError")}
              className="my-auto shrink-0"
            >
              {error.message}
            </EmptyState>
          </div>
        ) : hasItems && transcript && threadId ? (
          <Transcript
            transcript={transcript}
            threadId={threadId}
            sessionId={sessionId}
            earlier={earlier}
            disableDesktopFallback
            contentClassName="max-w-none px-4 pt-4"
            footer={
              <SessionSecretRequests
                key={sessionId}
                sessionId={sessionId}
                archived={Boolean(session?.archivedAt)}
              />
            }
          />
        ) : loading || isLoading ? (
          <div className="min-h-0 flex-1 space-y-3 overflow-y-auto p-4 scroll-thin">
            <Skeleton className="ml-auto h-8 w-2/3 rounded-xl" />
            <Skeleton className="h-4 w-3/4" />
            <Skeleton className="h-4 w-1/2" />
          </div>
        ) : (
          <div className="flex min-h-0 flex-1 flex-col overflow-y-auto scroll-thin">
            <EmptyState
              icon={<MessageSquareText />}
              title={t("sideChat.title")}
              className="my-auto shrink-0"
            >
              {t("sideChat.emptyBody")}
            </EmptyState>
          </div>
        )}
      </div>

      {session && (
        <div className="border-t border-border pt-2">
          <SideChatActions session={session} transcript={running ? undefined : transcript} />
          <SessionComposer session={session} running={running} allowSideChat={false} compact />
        </div>
      )}
    </div>
  );
}

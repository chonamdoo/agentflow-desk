import type { Session } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { ArrowUpRight, TextCursorInput } from "lucide-react";
import { useId } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { useProjectArchived, useSessionLookup } from "@/lib/queries";
import { lastFinishedAnswer } from "@/lib/tell-pm";
import type { TranscriptState } from "@/lib/transcript/reducer";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useLayoutStore } from "@/stores/layout";
import { SideChatTellPm } from "./side-chat-tell-pm";

function appendToDraft(sessionId: string, added: string): boolean {
  const composer = useComposerStore.getState();
  const kept = getDraft(composer, sessionId).text.trimEnd();
  const next = kept ? `${kept}\n\n${added}` : added;
  composer.setText(sessionId, next);
  return getDraft(useComposerStore.getState(), sessionId).text === next;
}

function SideChatToParent({ parentId, answer }: { parentId: string; answer: string }) {
  const { t } = useI18n();
  const reasonId = useId();
  const { session: parent, loading, lookupFailed } = useSessionLookup(parentId);
  const projectArchived = useProjectArchived(parent?.projectId);
  const reason = () => {
    if (loading) return null;
    if (lookupFailed) return t("sideChat.parentUnknown");
    if (!parent) return t("sideChat.parentGone");
    if (parent.archivedAt) return t("sideChat.parentArchived");
    return projectArchived ? t("sideChat.parentProjectArchived") : null;
  };
  const blocked = reason();
  const add = () => {
    if (!appendToDraft(parentId, answer)) return;
    useLayoutStore.setState({ rightSheetOpen: false });
    useComposerStore.getState().requestPendingFocus(parentId, "side_chat");
    toast.success(t("sideChat.addedToParent"));
  };

  return (
    <>
      <Button
        size="sm"
        disabled={loading || blocked !== null}
        aria-describedby={blocked ? reasonId : undefined}
        onClick={add}
      >
        <TextCursorInput aria-hidden="true" />
        {t("sideChat.addToParent")}
      </Button>
      {blocked && (
        <p id={reasonId} className="order-last w-full text-2xs text-muted-foreground">
          {blocked}
        </p>
      )}
    </>
  );
}

export function SideChatActions({
  session,
  transcript,
}: {
  session: Session;
  transcript: TranscriptState | undefined;
}) {
  const { t } = useI18n();
  const answer = lastFinishedAnswer(transcript);
  const parentId = session.forkedFrom?.sessionId;

  return (
    <div className="flex flex-wrap items-center gap-2 px-3">
      {transcript && answer && parentId && (
        <SideChatToParent parentId={parentId} answer={answer.text.trim()} />
      )}
      {transcript && <SideChatTellPm key={session.id} session={session} transcript={transcript} />}
      <Button asChild variant="ghost" size="sm">
        <Link to="/sessions/$sessionId" params={{ sessionId: session.id }}>
          {t("sideChat.openInMainView")}
          <ArrowUpRight aria-hidden="true" />
        </Link>
      </Button>
    </div>
  );
}

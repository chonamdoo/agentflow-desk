import { isSideChatSession, type Session } from "@codeden/contracts";
import { Braces, Copy, Ellipsis, FileText, Hash, ListPlus, TextQuote } from "lucide-react";
import { useRef } from "react";
import { PastSideChats, SideChatMenuItem } from "@/components/composer/side-chat-item";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { copyWithFeedback } from "@/lib/copy";
import { useI18n } from "@/lib/i18n";
import { useProjectArchived, useSession } from "@/lib/queries";
import { quoteText } from "@/lib/quote";
import { useSessionActions } from "@/lib/session-actions";
import { shellMetrics } from "@/lib/shell-metrics";
import { useSideChatEntry } from "@/lib/side-chat";
import { useTellPm } from "@/lib/tell-pm";
import { getDraft, useComposerStore } from "@/stores/composer";
import { useConnectionStore } from "@/stores/connection";
import { useTranscriptsStore } from "@/stores/transcripts";

const QUOTE_LIMIT = 2_000;

export function quoteAnswer(answer: string, draft: string): string {
  const trimmed = answer.trim();
  const kept =
    trimmed.length > QUOTE_LIMIT ? `${trimmed.slice(0, QUOTE_LIMIT).trimEnd()}…` : trimmed;
  return `${quoteText(kept)}\n\n${draft}`;
}

export function AnswerMenu({
  sessionId,
  turnId,
  text,
  shown,
}: {
  sessionId: string;
  turnId?: string;
  text: string;
  shown: string;
}) {
  const { t } = useI18n();
  const session = useSession(sessionId);
  const quoted = useRef(false);
  if (!session) return null;
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        aria-label={t("answer.menu")}
        title={t("answer.menu")}
        className="flex items-center justify-center opacity-0 transition-opacity group-hover:opacity-100 hover:text-foreground focus-visible:opacity-100 data-[state=open]:opacity-100 touch:opacity-100 pointer-coarse:px-[var(--s2u)]"
      >
        <Ellipsis className="size-3.5" aria-hidden="true" />
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="start"
        className="w-auto min-w-56 max-w-[min(20rem,var(--radix-dropdown-menu-content-available-width))]"
        collisionPadding={shellMetrics.subscriptions.viewportInset}
        onCloseAutoFocus={(event) => {
          if (!quoted.current) return;
          quoted.current = false;
          event.preventDefault();
          useComposerStore.getState().requestPendingFocus(sessionId, "answer_quote");
        }}
      >
        <AnswerMenuItems
          session={session}
          turnId={turnId}
          text={text}
          shown={shown}
          onQuote={() => {
            quoted.current = true;
          }}
        />
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function AnswerMenuItems({
  session,
  turnId,
  text,
  shown,
  onQuote,
}: {
  session: Session;
  turnId?: string;
  text: string;
  shown: string;
  onQuote: () => void;
}) {
  const { t } = useI18n();
  const actions = useSessionActions(session);
  const sideChat = useSideChatEntry(session);
  const pm = useTellPm(session);
  const delegable = pm.available && session.role === "agent" && !isSideChatSession(session);
  const projectArchived = useProjectArchived(session.projectId);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const active = !session.archivedAt && !projectArchived;
  const writable = active && !viewOnly;
  const pastSideChats = active && (session.role === "pm" || session.role === "orchestrator") && (
    <PastSideChats parentId={session.id} />
  );
  const composerOnScreen = useTranscriptsStore((s) =>
    Boolean(turnId && s.byId[session.id]?.turns[turnId]),
  );
  const quoteBlock = composerOnScreen
    ? shown.trim()
      ? null
      : t("answer.quoteEmpty")
    : t("answer.quoteNeedsLatest");
  const quote = () => {
    const composer = useComposerStore.getState();
    composer.setText(session.id, quoteAnswer(shown, getDraft(composer, session.id).text));
    onQuote();
  };
  return (
    <>
      {viewOnly && (
        <>
          <div role="status" className="px-2 py-1.5 text-2xs text-muted-foreground">
            {t("connection.viewOnlyReadonly")}
          </div>
          {pastSideChats}
          <DropdownMenuSeparator />
        </>
      )}
      {writable && (
        <>
          <DropdownMenuLabel>{t("answer.continue")}</DropdownMenuLabel>
          <DropdownMenuItem disabled={quoteBlock !== null} onSelect={quote}>
            <TextQuote aria-hidden="true" />
            <span className="flex min-w-0 flex-col">
              {t("answer.quote")}
              {quoteBlock ? (
                <span className="text-2xs text-muted-foreground">{quoteBlock}</span>
              ) : null}
            </span>
          </DropdownMenuItem>
          {sideChat.available && (
            <SideChatMenuItem entry={sideChat} turnId={turnId} label="sideChat.askAside" />
          )}
          {pastSideChats}
          {delegable && (
            <DropdownMenuItem
              disabled={pm.pending}
              onSelect={() => pm.tell({ kind: "task", about: session, answer: text })}
            >
              <ListPlus aria-hidden="true" />
              {t("tellPm.task")}
            </DropdownMenuItem>
          )}
          <DropdownMenuSeparator />
        </>
      )}
      <DropdownMenuLabel>{t("answer.copy")}</DropdownMenuLabel>
      <DropdownMenuItem onSelect={() => void copyWithFeedback(text, t("answer.copied"))}>
        <Copy aria-hidden="true" />
        {t("answer.copyThis")}
      </DropdownMenuItem>
      <DropdownMenuItem onSelect={actions.copyMarkdown}>
        <FileText aria-hidden="true" />
        {t("answer.copyMarkdown")}
      </DropdownMenuItem>
      <DropdownMenuItem onSelect={actions.copyJson}>
        <Braces aria-hidden="true" />
        {t("answer.copyJson")}
      </DropdownMenuItem>
      <DropdownMenuItem onSelect={() => void copyWithFeedback(session.id, t("answer.idCopied"))}>
        <Hash aria-hidden="true" />
        {t("answer.copyId")}
      </DropdownMenuItem>
    </>
  );
}

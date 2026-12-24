import { isSideChatSession, type Session } from "@codeden/contracts";
import { useIsMutating, useMutation } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { toast } from "sonner";
import { hasCompletedAssistantReply } from "@/components/composer/side-chat-command";
import { supportsReadOnly } from "@/components/thread/autonomy";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useLayoutStore } from "@/stores/layout";
import { useTranscriptsStore } from "@/stores/transcripts";
import { useClient } from "./api";
import { isCapabilityAvailable, useCapabilities } from "./capabilities";
import { useI18n } from "./i18n";
import { createOfflineApiError, isClientDisconnected } from "./offline-guard";
import { useProjectArchived, useSnapshotData } from "./queries";

function useSideChatBlock(session: Session): string | null {
  const { t } = useI18n();
  const provider = useSnapshotData(
    (s) => s.runner.providers.find((p) => p.id === session.provider),
    undefined,
  );
  const replied = useTranscriptsStore((s) => hasCompletedAssistantReply(s.byId[session.id]));
  if (!supportsReadOnly(provider)) return t("composer.sideChatReadOnly");
  return replied ? null : t("composer.sideChatNeedsReply");
}

const loadedTurns = (sessionId: string) => {
  const transcript = useTranscriptsStore.getState().byId[sessionId];
  return transcript && Object.keys(transcript.turns).length;
};

const isUnused = (sessionId: string) => loadedTurns(sessionId) === 0;

const UNTITLED = "Side chat";

export const wasAsked = (chat: Session) =>
  chat.title !== UNTITLED || chat.updatedAt !== chat.createdAt || Boolean(loadedTurns(chat.id));

export function useSideChats(parentId: string): Session[] {
  return useSnapshotData(
    (s) =>
      s.sessions
        .filter(
          (other) =>
            isSideChatSession(other) &&
            other.forkedFrom?.sessionId === parentId &&
            !other.archivedAt,
        )
        .sort((a, b) => b.createdAt.localeCompare(a.createdAt)),
    [],
  );
}

export function useSideChatTitle(
  untitled: "sideChat.title" | "sideChat.untitled" = "sideChat.title",
) {
  const { t } = useI18n();
  return (session: Session | undefined) =>
    session?.title && session.title !== UNTITLED ? session.title : t(untitled);
}

export function useOpenSideChat() {
  const navigate = useNavigate();
  return (parentId: string, sessionId: string) => {
    const { shellSessionId, openSideChat } = useLayoutStore.getState();
    openSideChat(parentId, sessionId);
    if (shellSessionId !== parentId)
      void navigate({ to: "/sessions/$sessionId", params: { sessionId: parentId } });
  };
}

export function useSideChatClosedNote() {
  const open = useOpenSideChat();
  const { t } = useI18n();
  return (parentId: string, chat: Session | undefined) => {
    if (!chat || !wasAsked(chat)) return;
    toast(t("sideChat.closed"), {
      description: t("sideChat.closedKept"),
      action: { label: t("sideChat.reopen"), onClick: () => open(parentId, chat.id) },
    });
  };
}

const isShowing = (sessionId: string) => (layout: ReturnType<typeof useLayoutStore.getState>) =>
  layout.activeRightSessionId === sessionId ||
  (layout.sideChat?.parentSessionId === sessionId &&
    layout.sideChat.sessionId === layout.activeRightSessionId);

export interface SideChatEntry {
  available: boolean;
  reason: string | null;
  pending: boolean;
  start: (turnId?: string) => void;
}

export function useSideChatEntry(session: Session): SideChatEntry {
  const client = useClient();
  const { lang, t } = useI18n();
  const capable = isCapabilityAvailable(useCapabilities(), "sessions.side_chat");
  const projectArchived = useProjectArchived(session.projectId);
  const onScreen = useLayoutStore(isShowing(session.id));
  const openSideChat = useLayoutStore((s) => s.openSideChat);
  const reason = useSideChatBlock(session);
  const siblings = useSideChats(session.id);
  const mutationKey = ["side-chat", session.id];
  const pending = useIsMutating({ mutationKey }) > 0;
  const start = useMutation({
    networkMode: "always",
    retry: false,
    mutationKey,
    mutationFn: async (turnId: string | undefined) => {
      if (isClientDisconnected()) throw createOfflineApiError(lang);
      const epoch = getComposerDraftAuthEpoch();
      const askedFrom = window.location.pathname;
      const unused = siblings.find(
        (other) => (other.forkedFrom?.turnId ?? undefined) === turnId && isUnused(other.id),
      );
      const sessionId =
        unused?.id ?? (await client.startSideChat(session.id, turnId ? { turnId } : {})).sessionId;
      if (epoch !== getComposerDraftAuthEpoch()) return;
      if (window.location.pathname !== askedFrom) return;
      if (isShowing(session.id)(useLayoutStore.getState())) openSideChat(session.id, sessionId);
    },
    onError: (error) =>
      toast.error(t("composer.sideChatStartError"), { description: error.message }),
  });
  return {
    available:
      capable && onScreen && !projectArchived && !session.archivedAt && !isSideChatSession(session),
    reason,
    pending,
    start: (turnId?: string) => start.mutate(turnId),
  };
}

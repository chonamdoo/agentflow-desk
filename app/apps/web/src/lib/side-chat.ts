import { isSideChatSession, type Session } from "@codeden/contracts";
import { useIsMutating, useMutation } from "@tanstack/react-query";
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

const isUnused = (session: Session) => {
  const transcript = useTranscriptsStore.getState().byId[session.id];
  return transcript !== undefined && Object.keys(transcript.turns).length === 0;
};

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
  const siblings = useSnapshotData(
    (s) =>
      s.sessions.filter(
        (other) =>
          isSideChatSession(other) &&
          other.forkedFrom?.sessionId === session.id &&
          !other.archivedAt,
      ),
    [],
  );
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
        (other) => (other.forkedFrom?.turnId ?? undefined) === turnId && isUnused(other),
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

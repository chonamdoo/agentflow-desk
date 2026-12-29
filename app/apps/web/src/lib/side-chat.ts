import { isSideChatSession, type Session, type SessionSnapshot } from "@codeden/contracts";
import { useIsMutating, useMutation, useQueries, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { toast } from "sonner";
import { hasCompletedAssistantReply } from "@/components/composer/side-chat-command";
import { supportsReadOnly } from "@/components/thread/autonomy";
import { useComposerStore } from "@/stores/composer";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { useTranscriptsStore } from "@/stores/transcripts";
import { useClient } from "./api";
import { ApiRequestError } from "./api/http";
import { isCapabilityAvailable, useCapabilities } from "./capabilities";
import { isSafelyFocusable } from "./focus-safety";
import { useI18n } from "./i18n";
import { createOfflineApiError, isClientDisconnected } from "./offline-guard";
import { useProjectArchived, useSessionLookup, useSnapshotData } from "./queries";

let parentAfterSheet: string | null = null;
let sheetOpener: HTMLElement | null = null;

export function returnToParentComposer(parentId: string, from: HTMLElement) {
  const inSheet = from.closest('[data-slot="sheet-content"]') !== null;
  parentAfterSheet = inSheet ? parentId : null;
  if (inSheet) {
    useLayoutStore.getState().toggleRight(false, parentId);
  } else {
    useLayoutStore.setState({ rightSheetOpen: false });
    useComposerStore.getState().requestPendingFocus(parentId, "side_chat");
  }
}

export function rememberSheetOpener(event?: Event) {
  const active =
    typeof document !== "undefined" && document.activeElement instanceof HTMLElement
      ? document.activeElement
      : null;
  const insideSheet =
    event?.currentTarget instanceof Element
      ? event.currentTarget.contains(active)
      : Boolean(active?.closest('[data-slot="sheet-content"]'));
  sheetOpener =
    active && active !== document.body && active !== document.documentElement && !insideSheet
      ? active
      : null;
}

export function focusParentAfterSheet(event: Event, fallbackParentId?: string) {
  const parentId = parentAfterSheet;
  const opener = sheetOpener;
  parentAfterSheet = null;
  sheetOpener = null;
  if (parentId) {
    event.preventDefault();
    useComposerStore.getState().requestPendingFocus(parentId, "side_chat");
    return;
  }
  if (!fallbackParentId || useLayoutStore.getState().activeRightSessionId !== fallbackParentId) {
    return;
  }
  event.preventDefault();
  if (isSafelyFocusable(opener)) {
    opener.focus({ preventScroll: true });
    return;
  }
  useComposerStore.getState().requestPendingFocus(fallbackParentId, "side_chat");
}

function useSideChatBlock(session: Session): string | null {
  const { t } = useI18n();
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const provider = useSnapshotData(
    (s) => s.runner.providers.find((p) => p.id === session.provider),
    undefined,
  );
  const replied = useTranscriptsStore((s) => hasCompletedAssistantReply(s.byId[session.id]));
  if (viewOnly) return t("connection.viewOnlyReadonly");
  if (!supportsReadOnly(provider)) return t("composer.sideChatReadOnly");
  return replied ? null : t("composer.sideChatNeedsReply");
}

const loadedTurns = (sessionId: string) => {
  const transcript = useTranscriptsStore.getState().byId[sessionId];
  return transcript && Object.keys(transcript.turns).length;
};

const isUnused = (sessionId: string) => loadedTurns(sessionId) === 0;

const UNTITLED = "Side chat";
const OPENED_EMPTY_PURPOSE = "Side chat: ";

const openedEmpty = (chat: Session) => chat.purpose.startsWith(OPENED_EMPTY_PURPOSE);
const changedSinceOpened = (chat: Session) => chat.updatedAt !== chat.createdAt;

function wasAsked(chat: Session) {
  if (!openedEmpty(chat)) return true;
  const turns = loadedTurns(chat.id);
  return turns === undefined ? changedSinceOpened(chat) : turns > 0;
}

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

export function useAskedSideChats(parentId: string): Session[] {
  const client = useClient();
  const queryClient = useQueryClient();
  const chats = useSideChats(parentId);
  const unread = chats.filter(
    (chat) => openedEmpty(chat) && changedSinceOpened(chat) && loadedTurns(chat.id) === undefined,
  );
  const reads = useQueries({
    queries: unread.map((chat) => ({
      queryKey: ["side-chat-asked", chat.id, chat.updatedAt],
      queryFn: () => client.getSessionSnapshot(chat.id, { turns: 1, countEarlier: false }),
      placeholderData: () =>
        queryClient
          .getQueriesData<SessionSnapshot>({ queryKey: ["side-chat-asked", chat.id] })
          .map(([, read]) => read)
          .find((read) => read && read.turns.length > 0),
      staleTime: Number.POSITIVE_INFINITY,
      retry: false,
      networkMode: "always" as const,
    })),
  });
  return chats.filter((chat) => {
    const read = reads[unread.indexOf(chat)];
    if (!read) return wasAsked(chat);
    return read.data ? read.data.turns.length > 0 : read.isError;
  });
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
      className: "pointer-events-auto",
    });
  };
}

export function keepOpenOnToast(event: { target: EventTarget | null; preventDefault: () => void }) {
  const target = event.target;
  if (target instanceof Element && target.closest("[data-sonner-toaster]")) event.preventDefault();
}

export function useToggleRightPanel() {
  const noteClosed = useSideChatClosedNote();
  const sideChatId = useLayoutStore((s) => s.sideChat?.sessionId);
  const { session: chat } = useSessionLookup(sideChatId);
  return (open?: boolean, sessionId?: string) => {
    const layout = useLayoutStore.getState();
    const closing = (layout.rightOpen || layout.rightSheetOpen) && !(open ?? !layout.rightOpen);
    const hidden = closing && layout.sideChatOnScreen ? layout.sideChat : null;
    layout.toggleRight(open, sessionId);
    if (hidden) noteClosed(hidden.parentSessionId, chat);
  };
}

export const isShowingSideChatParent = (sessionId: string) => (layout: ReturnType<typeof useLayoutStore.getState>) =>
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
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const onScreen = useLayoutStore(isShowingSideChatParent(session.id));
  const openSideChat = useOpenSideChat();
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
      if (useConnectionStore.getState().viewOnly) {
        throw new ApiRequestError(403, "readonly_forbidden", t("connection.viewOnlyReadonly"));
      }
      const epoch = getComposerDraftAuthEpoch();
      const askedFrom = window.location.pathname;
      const unused = siblings.find(
        (other) => (other.forkedFrom?.turnId ?? undefined) === turnId && isUnused(other.id),
      );
      const sessionId =
        unused?.id ?? (await client.startSideChat(session.id, turnId ? { turnId } : {})).sessionId;
      if (epoch !== getComposerDraftAuthEpoch()) return;
      if (window.location.pathname !== askedFrom) return;
      if (isShowingSideChatParent(session.id)(useLayoutStore.getState())) openSideChat(session.id, sessionId);
    },
    onError: (error) =>
      toast.error(t("composer.sideChatStartError"), { description: error.message }),
  });
  return {
    available:
      capable &&
      onScreen &&
      !projectArchived &&
      !session.archivedAt &&
      !isSideChatSession(session) &&
      !viewOnly,
    reason,
    pending,
    start: (turnId?: string) => start.mutate(turnId),
  };
}

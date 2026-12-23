import { useRouter } from "@tanstack/react-router";
import { useCallback } from "react";
import { getComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useLayoutStore } from "@/stores/layout";
import { useUiStore } from "@/stores/ui";

let sends = 0;

export function useOpenMovedSession() {
  const router = useRouter();
  return useCallback(
    (from: string, to: string) => {
      const { sideChat, openSideChat } = useLayoutStore.getState();
      if (sideChat?.sessionId === from) openSideChat(sideChat.parentSessionId, to);
      else void router.navigate({ to: "/sessions/$sessionId", params: { sessionId: to } });
    },
    [router],
  );
}

export function useFollowSession() {
  const router = useRouter();
  const openMoved = useOpenMovedSession();
  return useCallback(
    async (from: string, send: Promise<string | undefined>) => {
      const order = ++sends;
      const epoch = getComposerDraftAuthEpoch();
      const to = await send;
      if (epoch !== getComposerDraftAuthEpoch()) return to;
      useUiStore.getState().noteAnsweredSession(from, to, order);
      if (!to || useUiStore.getState().movedSessions[from]?.to !== to) return to;
      const onScreen =
        useLayoutStore.getState().sideChat?.sessionId === from ||
        router.state.location.pathname === `/sessions/${from}`;
      if (onScreen) openMoved(from, to);
      return to;
    },
    [router, openMoved],
  );
}

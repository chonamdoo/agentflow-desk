import {
  type InboxItem,
  isAgentEnvelope,
  isBotEnvelope,
  type Snapshot,
  type UiLanguage,
} from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { useNavigate, useRouter } from "@tanstack/react-router";
import { useEffect, useMemo, useRef } from "react";
import { toast } from "sonner";
import { useClient } from "@/lib/api";
import { providerAccountsKey } from "@/lib/api/provider-accounts-api";
import { attentionTarget, isBlockingKind } from "@/lib/attention/blocking";
import {
  createUpdateGrouper,
  describeUpdates,
  notifiesFor,
  UPDATE_TOAST_MS,
} from "@/lib/attention/updates";
import { type MessageKey, t } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { setupKey, snapshotKey, useSnapshot } from "@/lib/queries";
import { onBotEvent, onLiveEvent } from "@/lib/realtime";
import { isDeletingSessionLocally } from "@/lib/session-actions";
import { getSnapshotHost } from "@/lib/snapshot-inbox";
import { startReadAloud } from "@/lib/voice/read-aloud";
import { useConnectionStore } from "@/stores/connection";
import { useLayoutStore } from "@/stores/layout";
import { useLocaleStore } from "@/stores/locale";
import { resolveSessionReadScope, useSessionReadStore } from "@/stores/session-read";
import { getThemeRuntimeMeta, hydrateThemeFromServer, type ThemePreference } from "@/stores/theme";
import { SIDEBAR_BOTS_QUERY_KEY } from "./sidebar/sidebar-bots";
import { useAttention } from "./use-attention";

const ROOM_TURN_EVENTS = new Set<string>([
  "room.updated",
  "room.completed",
  "room.chain_completed",
  "room.halted",
  "room.halted_budget",
  "room.halted_loop",
]);
const blockingVerbKey: Partial<Record<InboxItem["kind"], MessageKey>> = {
  approval: "approval.needed",
  question: "attention.question",
};

/**
 * Side effects of live events: update toasts and desktop notifications for new inbox items
 * (`lib/attention/updates.ts`: only the categories switched on, a burst grouped into one), the
 * unread badge, the attention cues for items that block an agent (`useAttention`), and
 * read-aloud of the final message when a turn completes (§11.1, §11.3). A session that fails
 * raises a `run_failed` item, so the failure toasts once, through that item.
 */
export function LiveEffects() {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const router = useRouter({ warn: false });
  const { data } = useSnapshot();
  const activeSessionId = useLayoutStore((s) => s.activeRightSessionId);
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const draftScope = useConnectionStore((s) => s.draftScope);
  const accountScope = useConnectionStore((s) => s.accountScope);
  const auth = useConnectionStore((s) => s.auth);
  const checkingDrafts = useConnectionStore((s) => s.checkingDrafts);
  const syncSessionRead = useSessionReadStore((s) => s.syncSnapshot);
  const openCount = data?.inbox.filter((i) => i.status === "open").length ?? 0;
  const serverLanguage = data?.settings.appearance.language;
  const serverTheme = data?.settings.appearance.theme;
  const lastSyncedLanguageRef = useRef<UiLanguage | null>(null);
  const lastSyncedThemeRef = useRef<ThemePreference | null>(null);
  const grouper = useMemo(() => createUpdateGrouper(), []);

  useEffect(() => {
    if (data?.sessions) {
      const snapshotHost = getSnapshotHost(queryClient);
      const readScope = resolveSessionReadScope({
        draftScope,
        accountScope,
        identitySettled: auth === "ok" && !checkingDrafts,
      });
      if (readScope !== null && (snapshotHost === undefined || snapshotHost === hostInstanceId)) {
        syncSessionRead(data.sessions, activeSessionId ?? undefined, readScope);
      }
    }
    if (serverLanguage && lastSyncedLanguageRef.current !== serverLanguage) {
      lastSyncedLanguageRef.current = serverLanguage;
      if (useLocaleStore.getState().language !== serverLanguage) {
        useLocaleStore.getState().setLanguage(serverLanguage);
      }
    }
    if (serverTheme) {
      const meta = getThemeRuntimeMeta();
      if (
        lastSyncedThemeRef.current !== serverTheme ||
        meta.source === "default" ||
        meta.pendingUserPreference === serverTheme
      ) {
        hydrateThemeFromServer(serverTheme);
        if (getThemeRuntimeMeta().pendingUserPreference === null) {
          lastSyncedThemeRef.current = serverTheme;
        }
      }
    }
  }, [
    queryClient,
    data?.sessions,
    activeSessionId,
    hostInstanceId,
    draftScope,
    accountScope,
    auth,
    checkingDrafts,
    syncSessionRead,
    serverLanguage,
    serverTheme,
  ]);

  useEffect(() => platform.setBadge(openCount), [openCount]);
  // After the badge, so a flashing title is redrawn on top of it.
  useAttention();

  useEffect(() => {
    const refreshBots = () => {
      void queryClient.invalidateQueries({ queryKey: SIDEBAR_BOTS_QUERY_KEY });
    };
    const offBot = onBotEvent(refreshBots);
    const offLive = onLiveEvent((env) => {
      if (env.type === "session.deleted") {
        const pathname = router?.state.location.pathname;
        const { sessionId, projectId } = env.payload;
        if (isDeletingSessionLocally(sessionId)) return;
        if (
          pathname === `/sessions/${sessionId}` ||
          pathname === `/sessions/${encodeURIComponent(sessionId)}`
        ) {
          toast.info(t("sessionMenu.deletedElsewhere"));
          if (projectId) {
            void navigate({ to: "/projects/$projectId", params: { projectId }, replace: true });
          } else {
            void navigate({ to: "/", replace: true });
          }
        }
        return;
      }
      if (isBotEnvelope(env) || ROOM_TURN_EVENTS.has(env.type)) refreshBots();
      if (
        isAgentEnvelope(env) &&
        env.payload.type === "turn.failed" &&
        env.payload.error.code === "auth_required"
      ) {
        void queryClient.invalidateQueries({ queryKey: setupKey, exact: true });
        void queryClient.invalidateQueries({ queryKey: providerAccountsKey });
        return;
      }
      if (env.type === "provider.failover") {
        return;
      }
      if (env.type !== "inbox.created") return;
      const snap = queryClient.getQueryData<Snapshot>(snapshotKey);
      if (!snap) return;
      const item = env.payload.item;
      const settings = snap.settings.notifications;
      const background = settings.browser && !platform.isFocused();
      if (isBlockingKind(item)) {
        // The sticky toast comes from useAttention; this is its desktop notification.
        if (background) {
          const verbKey = blockingVerbKey[item.kind];
          platform.notify(verbKey ? t(verbKey) : "Nara", {
            body: item.title,
            tag: item.id,
            onClick: () => void navigate(attentionTarget(item)),
          });
        }
        return;
      }
      if (!notifiesFor(item, settings)) return;
      const batch = grouper.add(item);
      const view = describeUpdates(batch.items);
      const open = () => void navigate(view.target);
      if (settings.toasts) {
        const show = view.tone === "error" ? toast.error : toast;
        show(view.title, {
          id: batch.id,
          description: view.description,
          duration: UPDATE_TOAST_MS,
          action: { label: view.action, onClick: open },
        });
      }
      // Same tag for the whole batch, so a burst replaces one notification.
      if (background) {
        platform.notify(view.title, { body: view.description, tag: batch.id, onClick: open });
      }
    });
    return () => {
      offBot();
      offLive();
    };
  }, [queryClient, navigate, router, grouper]);

  // Read the final message aloud when any session's turn completes (§11.3).
  useEffect(() => startReadAloud(client, queryClient), [client, queryClient]);

  return null;
}

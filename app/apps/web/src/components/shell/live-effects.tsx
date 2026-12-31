import {
  type InboxItem,
  inboxAttempts,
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
import { isBlockingKind } from "@/lib/attention/blocking";
import { deliverNotificationChannel } from "@/lib/attention/delivery";
import {
  createUpdateGrouper,
  describeUpdates,
  notifiesFor,
  UPDATE_TOAST_MS,
} from "@/lib/attention/updates";
import { t } from "@/lib/i18n";
import { platform } from "@/lib/platform";
import { setupKey, snapshotKey, useSnapshot } from "@/lib/queries";
import { onBotEvent, onLiveEvent } from "@/lib/realtime";
import { isDeletingSessionLocally } from "@/lib/session-actions";
import { getSnapshotHost } from "@/lib/snapshot-inbox";
import { startReadAloud } from "@/lib/voice/read-aloud";
import { draftsLocked, useConnectionStore } from "@/stores/connection";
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

function createUpdateHistory(host: string | null, unauthorized: boolean) {
  let active: {
    key: string;
    seen: Map<string, number>;
    seeded: boolean;
    grouper: ReturnType<typeof createUpdateGrouper>;
  } | undefined;
  return () => {
    const state = useConnectionStore.getState();
    if (unauthorized || draftsLocked(state) || state.hostOriginExpired || state.hostInstanceId !== host) {
      return;
    }
    const scope = state.draftScope;
    const key = JSON.stringify([
      scope?.origin,
      scope?.hostEnvironmentId,
      scope?.accountScope ?? state.accountScope,
      scope?.deviceId,
    ]);
    if (active?.key !== key) {
      active = { key, seen: new Map(), seeded: false, grouper: createUpdateGrouper() };
    }
    return active;
  };
}

function rememberUpdate(seen: Map<string, number>, item: InboxItem): boolean {
  const attempts = inboxAttempts(item);
  if ((seen.get(item.id) ?? 0) >= attempts) return false;
  seen.delete(item.id);
  seen.set(item.id, attempts);
  if (seen.size > 2048) {
    const oldest = seen.keys().next().value;
    if (oldest !== undefined) seen.delete(oldest);
  }
  return true;
}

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
  const unauthorized = auth === "unauthorized";
  const updateHistory = useMemo(
    () => createUpdateHistory(hostInstanceId, unauthorized),
    [hostInstanceId, unauthorized],
  );

  useEffect(() => {
    const snapshotHost = getSnapshotHost(queryClient);
    const updates = updateHistory();
    if (updates && data?.inbox && (snapshotHost == null || snapshotHost === hostInstanceId)) {
      for (const entry of data.inbox) {
        if (!isBlockingKind(entry) && (!updates.seeded || entry.status !== "open")) {
          rememberUpdate(updates.seen, entry);
        }
      }
      updates.seeded = true;
    }
    if (data?.sessions) {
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
    data?.inbox,
    updateHistory,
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
      if (env.type !== "inbox.created" && env.type !== "inbox.updated") return;
      const item = env.payload.item;
      if (isBlockingKind(item) || (env.type === "inbox.updated" && item.status === "open")) return;
      const updates = updateHistory();
      if (!updates) return;
      const snap = queryClient.getQueryData<Snapshot>(snapshotKey);
      const host = getSnapshotHost(queryClient);
      if (!snap || (host != null && host !== hostInstanceId)) return;
      if (!rememberUpdate(updates.seen, item)) return;
      const itemAttempts = inboxAttempts(item);
      if (
        item.status !== "open" ||
        snap.inbox.some(
          (i) => i.id === item.id && inboxAttempts(i) >= itemAttempts && i.status !== "open",
        )
      ) {
        return;
      }
      const settings = snap.settings.notifications;
      if (!settings.toasts && !settings.browser) return;
      if (!notifiesFor(item, settings)) return;
      const batch = updates.grouper.add(item);
      const view = describeUpdates(batch.items);
      const open = () => void navigate(view.target);
      deliverNotificationChannel({
        focused: platform.isFocused(),
        toasts: settings.toasts,
        browser: settings.browser,
        sendSystem: () =>
          platform.notify(view.title, { body: view.description, tag: batch.id, onClick: open }),
        sendInApp: () => {
          const show = view.tone === "error" ? toast.error : toast;
          show(view.title, {
            id: batch.id,
            description: view.description,
            duration: UPDATE_TOAST_MS,
            action: { label: view.action, onClick: open },
          });
        },
      });
    });
    return () => {
      offBot();
      offLive();
    };
  }, [queryClient, navigate, router, hostInstanceId, updateHistory]);

  // Read the final message aloud when any session's turn completes (§11.3).
  useEffect(() => startReadAloud(client, queryClient), [client, queryClient]);

  return null;
}

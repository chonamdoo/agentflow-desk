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
import {
  getComposerDraftAuthEpoch,
  useComposerDraftAuthEpoch,
} from "@/stores/composer-draft-storage";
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

interface UpdateHistoryEntry {
  key: string;
  seen: Map<string, number>;
  seeded: boolean;
  grouper: ReturnType<typeof createUpdateGrouper>;
  pending: Map<string, number>;
}

const MAX_SEEN_UPDATES = 2048;
const MAX_PENDING_UPDATES = 256;

function recordAttempt(
  map: Map<string, number>,
  id: string,
  attempts: number,
  max: number,
): boolean {
  if ((map.get(id) ?? 0) >= attempts) return false;
  map.delete(id);
  map.set(id, attempts);
  if (map.size > max) {
    const oldest = map.keys().next().value;
    if (oldest !== undefined) map.delete(oldest);
  }
  return true;
}

function rememberUpdate(seen: Map<string, number>, item: InboxItem): boolean {
  return recordAttempt(seen, item.id, inboxAttempts(item), MAX_SEEN_UPDATES);
}

function seedUpdates(
  updates: UpdateHistoryEntry,
  inbox: readonly InboxItem[],
  except?: InboxItem,
): void {
  const exceptAttempts = except ? inboxAttempts(except) : undefined;
  for (const entry of inbox) {
    if (isBlockingKind(entry)) continue;
    if (
      except &&
      entry.status === "open" &&
      entry.id === except.id &&
      inboxAttempts(entry) === exceptAttempts
    ) {
      continue;
    }
    if (!updates.seeded || entry.status !== "open") {
      rememberUpdate(updates.seen, entry);
    }
  }
  updates.seeded = true;
}

function deliverInboxUpdate(
  item: InboxItem,
  snap: Snapshot,
  grouper: ReturnType<typeof createUpdateGrouper>,
  navigate: ReturnType<typeof useNavigate>,
): void {
  const settings = snap.settings.notifications;
  if (!settings.toasts && !settings.browser) return;
  if (!notifiesFor(item, settings)) return;
  const batch = grouper.add(item);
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
}

function flushPendingUpdates(
  updates: UpdateHistoryEntry,
  snap: Snapshot,
  navigate: ReturnType<typeof useNavigate>,
): void {
  if (updates.pending.size === 0) return;
  const queued = [...updates.pending.entries()];
  updates.pending.clear();
  for (const [id, attempts] of queued) {
    const entry = snap.inbox.find((i) => i.id === id);
    if (!entry || isBlockingKind(entry) || entry.status !== "open") continue;
    if (inboxAttempts(entry) !== attempts) continue;
    if (!rememberUpdate(updates.seen, entry)) continue;
    deliverInboxUpdate(entry, snap, updates.grouper, navigate);
  }
}

function createUpdateHistory(host: string | null, epoch: number) {
  let active: UpdateHistoryEntry | undefined;
  return (item?: InboxItem) => {
    const state = useConnectionStore.getState();
    if (
      state.auth === "unauthorized" ||
      state.hostOriginExpired ||
      state.hostInstanceId !== host ||
      getComposerDraftAuthEpoch() !== epoch
    ) {
      active = undefined;
      return;
    }
    if (state.checkingDrafts) {
      if (active && item && state.auth === "ok") {
        const attempts = inboxAttempts(item);
        if (item.status !== "open") {
          if ((active.pending.get(item.id) ?? 0) <= attempts) active.pending.delete(item.id);
        } else if ((active.seen.get(item.id) ?? 0) < attempts) {
          recordAttempt(active.pending, item.id, attempts, MAX_PENDING_UPDATES);
        }
      }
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
      active = {
        key,
        seen: new Map(),
        seeded: false,
        grouper: createUpdateGrouper(),
        pending: new Map(),
      };
    }
    return active;
  };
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
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const draftScope = useConnectionStore((s) => s.draftScope);
  const accountScope = useConnectionStore((s) => s.accountScope);
  const auth = useConnectionStore((s) => s.auth);
  const checkingDrafts = useConnectionStore((s) => s.checkingDrafts);
  const authEpoch = useComposerDraftAuthEpoch();
  const syncSessionRead = useSessionReadStore((s) => s.syncSnapshot);
  const openCount = data?.inbox.filter((i) => i.status === "open").length ?? 0;
  const serverLanguage = data?.settings.appearance.language;
  const serverTheme = data?.settings.appearance.theme;
  const lastSyncedLanguageRef = useRef<UiLanguage | null>(null);
  const lastSyncedThemeRef = useRef<ThemePreference | null>(null);
  const unauthorized = auth === "unauthorized";
  const updateHistory = useMemo(
    () =>
      unauthorized || hostOriginExpired
        ? () => undefined
        : createUpdateHistory(hostInstanceId, authEpoch),
    [hostInstanceId, unauthorized, hostOriginExpired, authEpoch],
  );

  useEffect(() => {
    const snapshotHost = getSnapshotHost(queryClient);
    const updates = updateHistory();
    const liveSnap = data?.inbox ? queryClient.getQueryData<Snapshot>(snapshotKey) : undefined;
    if (updates && liveSnap && (snapshotHost == null || snapshotHost === hostInstanceId)) {
      flushPendingUpdates(updates, liveSnap, navigate);
      seedUpdates(updates, liveSnap.inbox);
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
    navigate,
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
    const offLive = onLiveEvent((env, prevSnapshotSeq) => {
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
      const incoming = env.payload.item;
      if (
        isBlockingKind(incoming) ||
        (env.type === "inbox.updated" && incoming.status === "open")
      ) {
        return;
      }
      const snap = queryClient.getQueryData<Snapshot>(snapshotKey);
      const host = getSnapshotHost(queryClient);
      if (!snap || (host != null && host !== hostInstanceId)) return;
      const replay = prevSnapshotSeq !== undefined && env.seq <= prevSnapshotSeq;
      const item = replay ? snap.inbox.find((i) => i.id === incoming.id) : incoming;
      if (!item || isBlockingKind(item) || inboxAttempts(item) !== inboxAttempts(incoming)) return;
      const updates = updateHistory(item);
      if (!updates) return;
      flushPendingUpdates(updates, snap, navigate);
      if (!updates.seeded) {
        seedUpdates(updates, snap.inbox, replay ? undefined : item);
        if (replay) return;
      }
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
      deliverInboxUpdate(item, snap, updates.grouper, navigate);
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

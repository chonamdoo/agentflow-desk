import type { SessionToolApprovalRecord, Snapshot } from "@codeden/contracts";
import { skipToken, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate, useRouterState } from "@tanstack/react-router";
import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { type CodeDenClient, isMockMode, useClient } from "@/lib/api";
import { type Attention, createAttention } from "@/lib/attention/attention";
import { attentionTarget, nativeNotificationContent } from "@/lib/attention/blocking";
import { chime } from "@/lib/attention/chime";
import { createFaviconBadge } from "@/lib/attention/favicon";
import {
  canOfferNotifications,
  markNotificationOfferAnswered,
} from "@/lib/attention/notification-offer";
import { createTitleFlasher } from "@/lib/attention/title";
import { platform } from "@/lib/platform";
import { snapshotKey, useSnapshot } from "@/lib/queries";
import { onLiveEvent } from "@/lib/realtime";
import {
  attentionPendingToolApprovalsKey,
  fetchPendingToolApprovals,
  invalidatePendingToolApprovals,
} from "@/lib/tool-approvals";
import { useConnectionStore } from "@/stores/connection";
import { dismissAttentionToast, showAttentionToast } from "./attention-toast";

interface AttentionPendingApprovalsResult {
  approvals: SessionToolApprovalRecord[];
  fetchSeq: number;
  scopeKey: string;
}

const DISABLED_ATTENTION_APPROVALS_KEY = ["__attention_pending_approvals_disabled__"] as const;

type ConnectionSnapshot = ReturnType<typeof useConnectionStore.getState>;

function isAttentionScopeSuspended(state: ConnectionSnapshot): boolean {
  return state.auth === "unauthorized" || state.checkingDrafts;
}

function resolveAttentionAccount(state: ConnectionSnapshot): string | null {
  return state.draftScope?.accountScope ?? state.accountScope ?? null;
}

function formatAttentionScopeKey(generation: number, state: ConnectionSnapshot): string | null {
  if (isAttentionScopeSuspended(state)) return null;
  const account = resolveAttentionAccount(state);
  return account === null ? `${generation}:default` : `${generation}:acct:${account}`;
}

function createAttentionScopeTracker() {
  let generation = 0;
  let lastState = useConnectionStore.getState();
  let currentKey = formatAttentionScopeKey(generation, lastState);

  const sync = (next: ConnectionSnapshot): boolean => {
    if (next === lastState) return false;
    const prev = lastState;
    const prevSuspended = isAttentionScopeSuspended(prev);
    const nextSuspended = isAttentionScopeSuspended(next);
    const prevAccount = resolveAttentionAccount(prev);
    const nextAccount = resolveAttentionAccount(next);
    lastState = next;
    const authInvalidated =
      (next.auth === "unauthorized" && prev.auth !== "unauthorized") ||
      (prev.auth === "ok" && next.auth !== "ok");
    const scopeSuspended = !prevSuspended && nextSuspended;
    const accountChanged = !prevSuspended && !nextSuspended && prevAccount !== nextAccount;
    if (authInvalidated || scopeSuspended || accountChanged) {
      generation += 1;
    }
    const nextKey = formatAttentionScopeKey(generation, next);
    if (nextKey === currentKey) return false;
    currentKey = nextKey;
    return true;
  };

  return {
    read: (): string | null => {
      sync(useConnectionStore.getState());
      return currentKey;
    },
    subscribe: (notify: () => void) =>
      useConnectionStore.subscribe((next) => {
        if (sync(next)) notify();
      }),
  };
}

/** Whether the CodeDen tab is focused and visible, kept current. */
export function useWindowFocused(): boolean {
  const [focused, setFocused] = useState(() => platform.isFocused());
  useEffect(() => {
    const update = () => setFocused(platform.isFocused());
    window.addEventListener("focus", update);
    window.addEventListener("blur", update);
    document.addEventListener("visibilitychange", update);
    return () => {
      window.removeEventListener("focus", update);
      window.removeEventListener("blur", update);
      document.removeEventListener("visibilitychange", update);
    };
  }, []);
  return focused;
}

/** Ask for desktop notification permission and turn the setting on when granted. */
async function enableBrowserNotifications(client: CodeDenClient): Promise<boolean> {
  markNotificationOfferAnswered();
  const permission = await platform.requestNotificationPermission();
  if (permission !== "granted") return false;
  await client.updateSettings({ notifications: { browser: true } }).catch(() => undefined);
  return true;
}

/**
 * Wire the attention cues (§11.1) to the app: chime and sticky toast for blocking items that
 * arrive live, favicon badge and background title while any is open.
 */
function parseActiveSessionId(pathname: string | undefined): string | null {
  if (!pathname) return null;
  const match = /^\/sessions\/([^/?#]+)/.exec(pathname);
  if (!match?.[1]) return null;
  try {
    return decodeURIComponent(match[1]);
  } catch {
    return match[1];
  }
}

export function useAttention(): void {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const navigateRef = useRef(navigate);
  navigateRef.current = navigate;
  const pathname = useRouterState({ select: (s) => s.location.pathname });
  const activeSessionId = parseActiveSessionId(pathname);
  const { data } = useSnapshot();
  const focused = useWindowFocused();
  const [scopeTracker] = useState(createAttentionScopeTracker);
  const scopeKey = useSyncExternalStore(
    scopeTracker.subscribe,
    scopeTracker.read,
    scopeTracker.read,
  );
  const socket = useConnectionStore((s) => s.socket);
  const connectionPeriod = useConnectionStore((s) => s.connectionPeriod);
  const disconnected = useConnectionStore((s) => s.disconnected);
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const favicon = useMemo(() => createFaviconBadge(), []);
  const title = useMemo(() => createTitleFlasher(), []);
  const attention = useMemo(
    () =>
      scopeKey === null
        ? null
        : createAttention({
            chime: () => chime.play(),
            showToast: (item, { offerNotifications }) =>
              showAttentionToast(item, {
                offerNotifications,
                onOpen: () => void navigateRef.current(attentionTarget(item)),
                onEnableNotifications: () => enableBrowserNotifications(client),
                onDeclineNotifications: () => markNotificationOfferAnswered(),
              }),
            dismissToast: dismissAttentionToast,
            setFavicon: (active) => favicon.set(active),
            setBadge: (count) => platform.setBadge(count),
            setTitle: (state) => title.update(state),
            notify: (item) => {
              const content = nativeNotificationContent(item);
              platform.notify(content.title, {
                body: content.body,
                tag: item.id,
                onClick: () => void navigateRef.current(attentionTarget(item)),
              });
            },
            canOfferNotifications: () => canOfferNotifications(platform.notificationPermission()),
          }),
    [client, favicon, scopeKey, title],
  );
  const attentionQueryKey = useMemo(
    () => (scopeKey === null ? null : attentionPendingToolApprovalsKey(scopeKey)),
    [scopeKey],
  );

  const approvalsQuery = useQuery<AttentionPendingApprovalsResult>({
    queryKey: attentionQueryKey ?? DISABLED_ATTENTION_APPROVALS_KEY,
    queryFn:
      !isMockMode && attention !== null && scopeKey !== null
        ? async () => {
            const fetchSeq = attention.beginPendingFetch();
            const approvals = await fetchPendingToolApprovals();
            return { approvals, fetchSeq, scopeKey };
          }
        : skipToken,
    enabled: !isMockMode && attention !== null && attentionQueryKey !== null,
    retry: false,
    refetchOnWindowFocus: "always",
    structuralSharing: false,
  });

  const prevAttentionRef = useRef<Attention | null>(null);
  const prevFocusedRef = useRef(focused);
  const prevConnectionRef = useRef({
    connectionPeriod,
    disconnected,
    hostInstanceId,
    socket,
  });

  useEffect(() => chime.installUnlock(), []);

  useEffect(() => {
    const prev = prevConnectionRef.current;
    const reconnectedSocket =
      socket === "open" &&
      (prev.socket !== "open" ? connectionPeriod > 0 : connectionPeriod > prev.connectionPeriod);
    const recoveredDisconnect = prev.disconnected && !disconnected;
    const hostChanged =
      prev.hostInstanceId !== null &&
      hostInstanceId !== null &&
      prev.hostInstanceId !== hostInstanceId;
    prevConnectionRef.current = { connectionPeriod, disconnected, hostInstanceId, socket };

    const returnedFocus = !prevFocusedRef.current && focused;
    prevFocusedRef.current = focused;

    const sameAttention = prevAttentionRef.current === attention;
    prevAttentionRef.current = attention;

    if (!attention || scopeKey === null || scopeTracker.read() !== scopeKey) {
      return;
    }
    attention.setActiveSession(activeSessionId);

    if (sameAttention && (reconnectedSocket || recoveredDisconnect || hostChanged)) {
      attention.reconcilePending();
      if (!isMockMode) {
        invalidatePendingToolApprovals(queryClient);
      }
    } else if (sameAttention && returnedFocus && !isMockMode && attentionQueryKey) {
      void queryClient.refetchQueries(
        { queryKey: attentionQueryKey, exact: true, type: "active" },
        { cancelRefetch: false },
      );
    }

    if (!data) return;
    const pendingToolApprovalsResult =
      !isMockMode && approvalsQuery.data?.scopeKey === scopeKey ? approvalsQuery.data : undefined;
    attention.sync(data, focused, {
      pendingToolApprovals: pendingToolApprovalsResult?.approvals,
      pendingToolApprovalsLoaded: pendingToolApprovalsResult ? approvalsQuery.isSuccess : false,
      pendingToolApprovalsUpdatedAt: pendingToolApprovalsResult
        ? approvalsQuery.dataUpdatedAt
        : undefined,
      pendingToolApprovalsFetchSeq: pendingToolApprovalsResult?.fetchSeq,
    });
  }, [
    activeSessionId,
    approvalsQuery.data,
    approvalsQuery.dataUpdatedAt,
    approvalsQuery.isSuccess,
    attention,
    attentionQueryKey,
    connectionPeriod,
    data,
    disconnected,
    focused,
    hostInstanceId,
    queryClient,
    scopeKey,
    scopeTracker,
    socket,
  ]);

  useEffect(() => {
    if (!attention || scopeKey === null) return;
    return onLiveEvent((env) => {
      if (scopeTracker.read() !== scopeKey) return;
      const snap = queryClient.getQueryData<Snapshot>(snapshotKey);
      if (snap) attention.onEvent(env, snap);
    });
  }, [attention, queryClient, scopeKey, scopeTracker]);

  useEffect(() => {
    if (!attention || !attentionQueryKey) return;
    return () => {
      attention.reset();
      title.stop();
      favicon.set(false);
      if (!isMockMode) {
        queryClient.removeQueries({ queryKey: attentionQueryKey, exact: true });
      }
    };
  }, [attention, attentionQueryKey, favicon, queryClient, title]);
}

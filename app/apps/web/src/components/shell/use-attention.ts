import type { SessionToolApprovalRecord, Snapshot } from "@codeden/contracts";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  fetchPendingToolApprovals,
  pendingToolApprovalsKey,
} from "@/components/thread/session-tool-approvals";
import { type CodeDenClient, isMockMode, useClient } from "@/lib/api";
import { createAttention } from "@/lib/attention/attention";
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
import { useConnectionStore } from "@/stores/connection";
import { dismissAttentionToast, showAttentionToast } from "./attention-toast";

interface AttentionPendingApprovalsResult {
  approvals: SessionToolApprovalRecord[];
  fetchSeq: number;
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
export function useAttention(): void {
  const client = useClient();
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const navigateRef = useRef(navigate);
  navigateRef.current = navigate;
  const { data } = useSnapshot();
  const focused = useWindowFocused();
  const auth = useConnectionStore((s) => s.auth);
  const accountScope = useConnectionStore((s) => s.accountScope);
  const socket = useConnectionStore((s) => s.socket);
  const connectionPeriod = useConnectionStore((s) => s.connectionPeriod);
  const disconnected = useConnectionStore((s) => s.disconnected);
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const favicon = useMemo(() => createFaviconBadge(), []);
  const title = useMemo(() => createTitleFlasher(), []);
  const attention = useMemo(
    () =>
      createAttention({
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
    [client, favicon, title],
  );

  const approvalsQuery = useQuery<AttentionPendingApprovalsResult>({
    queryKey: [...pendingToolApprovalsKey(), "attention", accountScope ?? ""],
    queryFn: async () => {
      const fetchSeq = attention.beginPendingFetch();
      const approvals = await fetchPendingToolApprovals();
      return { approvals, fetchSeq };
    },
    enabled: !isMockMode && auth !== "unauthorized",
    retry: false,
    refetchOnWindowFocus: true,
    structuralSharing: false,
  });

  const prevAccountScopeRef = useRef<string | null>(accountScope);
  const prevAuthRef = useRef<string | null>(null);
  const prevConnectionRef = useRef({
    connectionPeriod,
    disconnected,
    hostInstanceId,
    socket,
  });

  useEffect(() => chime.installUnlock(), []);

  useEffect(() => {
    const accountChanged =
      prevAccountScopeRef.current !== null && prevAccountScopeRef.current !== accountScope;
    prevAccountScopeRef.current = accountScope;
    const becameUnauthorized = prevAuthRef.current !== "unauthorized" && auth === "unauthorized";
    prevAuthRef.current = auth;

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

    if (auth === "unauthorized" || accountChanged) {
      if (accountChanged || becameUnauthorized) {
        attention.reset();
        queryClient.removeQueries({ queryKey: pendingToolApprovalsKey() });
      }
      return;
    }

    if (reconnectedSocket || recoveredDisconnect || hostChanged) {
      attention.reconcilePending();
      if (!isMockMode) {
        void queryClient.invalidateQueries({ queryKey: pendingToolApprovalsKey() });
      }
    }

    if (!data) return;
    const pendingToolApprovalsResult = isMockMode ? undefined : approvalsQuery.data;
    attention.sync(data, focused, {
      pendingToolApprovals: pendingToolApprovalsResult?.approvals,
      pendingToolApprovalsLoaded: isMockMode ? false : approvalsQuery.isSuccess,
      pendingToolApprovalsUpdatedAt: isMockMode ? undefined : approvalsQuery.dataUpdatedAt,
      pendingToolApprovalsFetchSeq: pendingToolApprovalsResult?.fetchSeq,
    });
  }, [
    accountScope,
    approvalsQuery.data,
    approvalsQuery.dataUpdatedAt,
    approvalsQuery.isSuccess,
    attention,
    auth,
    connectionPeriod,
    data,
    disconnected,
    focused,
    hostInstanceId,
    queryClient,
    socket,
  ]);

  useEffect(
    () =>
      onLiveEvent((env) => {
        if (useConnectionStore.getState().auth === "unauthorized") return;
        const snap = queryClient.getQueryData<Snapshot>(snapshotKey);
        if (snap) attention.onEvent(env, snap);
      }),
    [attention, queryClient],
  );

  useEffect(
    () => () => {
      attention.reset();
      title.stop();
      favicon.set(false);
    },
    [attention, title, favicon],
  );
}

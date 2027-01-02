import { useQuery } from "@tanstack/react-query";
import { isBillingInactive } from "@/lib/account-rotation";
import { useApiOrigin, useClient } from "@/lib/api";
import { useProviderAccountsList } from "@/lib/api/provider-accounts-api";
import type { ResolvedDraft } from "@/lib/new-session";
import { useClientDisconnected } from "@/lib/offline-guard";
import {
  buildPolicySettingsRevision,
  resolvePermissionScope,
  selectPolicyAccountScope,
} from "@/lib/permission-scope";
import { useEnabledProviders, useSnapshot } from "@/lib/queries";
import {
  captureConnectionResponseGuard,
  isConnectionResponseGuardCurrent,
} from "@/lib/snapshot-inbox";
import { useConnectionStore } from "@/stores/connection";

export function useDraftPolicy(
  projectId: string,
  resolved: ResolvedDraft,
  requestedProvider: string | null | undefined,
  ready: boolean,
) {
  const client = useClient();
  const origin = useApiOrigin();
  const disconnected = useClientDisconnected();
  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId ?? "");
  const accountScope = useConnectionStore(selectPolicyAccountScope);
  const hostMode = useConnectionStore((s) => s.hostMode);
  const connectionPeriod = useConnectionStore((s) => s.connectionPeriod);
  const hostOriginExpired = useConnectionStore((s) => s.hostOriginExpired);
  const checkingDrafts = useConnectionStore((s) => s.checkingDrafts);
  const serverSwitching = hostOriginExpired || checkingDrafts;
  const policy = client.sessionPolicy;
  const snapshot = useSnapshot();
  const policySettingsRevision = snapshot.data
    ? buildPolicySettingsRevision(snapshot.data.settings, snapshot.data.executionMatrix)
    : "";
  const profiles = useProviderAccountsList();
  const providers = useEnabledProviders();
  const accounts = profiles.data?.accounts;
  const provider = resolved.provider?.id;
  const selection = {
    projectId,
    role: "agent" as const,
    provider,
    model: resolved.model ?? undefined,
    accountId: resolved.accountId ?? undefined,
    autonomy: resolved.autonomy,
    planMode: resolved.planMode,
  };
  const present = (id: string, kind: string | undefined) =>
    accounts?.some(
      ({ account, status }) =>
        account.id === id &&
        !isBillingInactive({ status }) &&
        account.providerKind === kind &&
        account.enabled &&
        account.archivedAt === null,
    );
  const missingProvider =
    !provider ||
    (!!requestedProvider && requestedProvider !== "auto" && requestedProvider !== provider);
  const loadingAccount = !!resolved.accountId && profiles.isPending;
  const missingAccount =
    !!resolved.accountId &&
    !loadingAccount &&
    (!present(resolved.accountId, provider) || profiles.isError);
  const canEvaluate =
    ready &&
    !!snapshot.data &&
    !snapshot.isError &&
    !!policy &&
    !missingProvider &&
    !disconnected &&
    !serverSwitching;
  const check = useQuery({
    queryKey: [
      "draft-policy",
      origin,
      hostInstanceId,
      accountScope,
      hostMode,
      connectionPeriod,
      policySettingsRevision,
      selection,
    ],
    enabled: canEvaluate,
    retry: false,
    staleTime: 0,
    gcTime: 0,
    networkMode: "always",
    queryFn: async ({ signal }) => {
      if (!policy) throw new Error("서버 정책을 확인할 수 없습니다.");
      const guard = captureConnectionResponseGuard();
      const expectedAccountScope = selectPolicyAccountScope(useConnectionStore.getState());
      const expectedHostMode = useConnectionStore.getState().hostMode;
      const decision = await policy.evaluate(selection);
      const latestConn = useConnectionStore.getState();
      if (
        signal.aborted ||
        !isConnectionResponseGuardCurrent(guard) ||
        latestConn.checkingDrafts ||
        selectPolicyAccountScope(latestConn) !== expectedAccountScope ||
        latestConn.hostMode !== expectedHostMode
      ) {
        throw new Error("Connection scope changed while evaluating draft policy");
      }
      return decision;
    },
  });
  const permissionScope = resolvePermissionScope({
    disconnected,
    serverSwitching,
    hasPolicyApi: Boolean(policy),
    hasTarget: true,
    hasProvider: !missingProvider,
    isLoading: snapshot.isPending || (canEvaluate && (check.isPending || check.isFetching)),
    isError: snapshot.isError || check.isError,
    decision: check.data,
  });
  const denied =
    !disconnected &&
    !serverSwitching &&
    (check.data?.code === "model_not_allowed" || missingAccount || missingProvider);
  const alternatives = useQuery({
    queryKey: [
      "draft-policy-options",
      origin,
      hostInstanceId,
      accountScope,
      hostMode,
      connectionPeriod,
      policySettingsRevision,
      selection,
      check.dataUpdatedAt,
    ],
    enabled: ready && !!policy && !!denied && !disconnected && !serverSwitching,
    networkMode: "always",
    staleTime: 0,
    gcTime: 0,
    retry: false,
    queryFn: async ({ signal }) => {
      if (!policy) throw new Error("허용 목록을 불러올 수 없습니다.");
      const guard = captureConnectionResponseGuard();
      const expectedAccountScope = selectPolicyAccountScope(useConnectionStore.getState());
      const expectedHostMode = useConnectionStore.getState().hostMode;
      const items = await policy.candidates();
      const latestConn = useConnectionStore.getState();
      if (
        signal.aborted ||
        !isConnectionResponseGuardCurrent(guard) ||
        latestConn.checkingDrafts ||
        selectPolicyAccountScope(latestConn) !== expectedAccountScope ||
        latestConn.hostMode !== expectedHostMode
      ) {
        throw new Error("Connection scope changed while loading policy candidates");
      }
      return items;
    },
  });
  const message =
    client.kind === "mock"
      ? null
      : disconnected
        ? "오프라인 상태입니다. 다시 연결된 뒤 서버에서 전송 권한을 확인합니다."
        : serverSwitching
          ? "서버 연결을 확인하는 중입니다. 확정 전까지 전송 권한은 미확인 상태입니다."
          : missingProvider
            ? "선택한 제공자를 사용할 수 없습니다. 다른 제공자를 선택하세요."
            : loadingAccount
              ? "계정 목록을 확인하고 있습니다."
              : missingAccount
                ? "선택한 계정을 확인할 수 없습니다. 계정을 다시 선택하세요."
                : !policy || snapshot.isError || check.isError
                  ? "서버에서 전송 권한을 확인하지 못했습니다."
                  : check.isPending || check.isFetching
                    ? "전송 권한을 확인하고 있습니다."
                    : check.data.allowed
                      ? null
                      : denied
                        ? `${resolved.model ?? "기본 모델"} · ${resolved.accountId ?? "기본 계정"} 조합은 허용되지 않습니다. 다른 모델이나 계정을 선택하세요.`
                        : (check.data.reason ?? "이 설정으로 전송할 수 없습니다.");
  const candidates =
    denied && !alternatives.isError && !alternatives.isFetching
      ? (alternatives.data?.filter(
          (entry) =>
            providers.some((available) => available.id === entry.provider) &&
            entry.model !== "default" &&
            (entry.account === "default" ||
              (!profiles.isError && present(entry.account, entry.provider))) &&
            (missingProvider ||
              missingAccount ||
              entry.provider !== provider ||
              entry.account !== (resolved.accountId ?? "default") ||
              entry.model !== resolved.model),
        ) ?? [])
      : [];
  return {
    message:
      message && denied && (alternatives.isError || profiles.isError)
        ? `${message} 허용 목록이나 계정을 불러오지 못했습니다. 다시 확인하세요.`
        : message,
    denied,
    candidates,
    accounts,
    decision: canEvaluate && !check.isFetching ? (check.data ?? null) : null,
    permissionScope,
    pending: check.isFetching || profiles.isFetching || snapshot.isFetching,
    refresh: () => {
      void snapshot.refetch();
      void profiles.refetch();
      if (canEvaluate) void check.refetch();
      if (policy && missingProvider && !disconnected && !serverSwitching) {
        void alternatives.refetch();
      }
    },
  };
}

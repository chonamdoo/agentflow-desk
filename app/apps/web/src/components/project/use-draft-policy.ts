import { useQuery } from "@tanstack/react-query";
import { isBillingInactive } from "@/lib/account-rotation";
import { useClient } from "@/lib/api";
import { useProviderAccountsList } from "@/lib/api/provider-accounts-api";
import type { ResolvedDraft } from "@/lib/new-session";
import { useEnabledProviders, useSnapshot } from "@/lib/queries";

export function useDraftPolicy(
  projectId: string,
  resolved: ResolvedDraft,
  requestedProvider: string | null | undefined,
  ready: boolean,
) {
  const client = useClient();
  const policy = client.sessionPolicy;
  const snapshot = useSnapshot();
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
  const check = useQuery({
    queryKey: ["draft-policy", selection],
    enabled: ready && !!policy && !missingProvider,
    retry: false,
    staleTime: 0,
    networkMode: "always",
    queryFn: async () => {
      if (!policy) throw new Error("서버 정책을 확인할 수 없습니다.");
      return policy.evaluate(selection);
    },
  });
  const denied = check.data?.code === "model_not_allowed" || missingAccount || missingProvider;
  const alternatives = useQuery({
    queryKey: ["draft-policy-options", selection, check.dataUpdatedAt],
    enabled: ready && !!policy && !!denied,
    networkMode: "always",
    staleTime: 0,
    gcTime: 0,
    retry: false,
    queryFn: () => {
      if (!policy) throw new Error("허용 목록을 불러올 수 없습니다.");
      return policy.candidates();
    },
  });
  const message =
    client.kind === "mock"
      ? null
      : missingProvider
        ? "선택한 제공자를 사용할 수 없습니다. 다른 제공자를 선택하세요."
        : loadingAccount
          ? "계정 목록을 확인하고 있습니다."
          : missingAccount
            ? "선택한 계정을 확인할 수 없습니다. 계정을 다시 선택하세요."
            : !policy || check.isError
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
    candidates,
    accounts,
    pending: check.isFetching || profiles.isFetching || snapshot.isFetching,
    refresh: () => {
      void snapshot.refetch();
      void profiles.refetch();
      if (policy && !missingProvider) void check.refetch();
      if (policy && missingProvider) void alternatives.refetch();
    },
  };
}

import type { ProviderAccountWithStatus } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { useClient } from "@/lib/api";
import type { DraftChoice, ResolvedDraft } from "@/lib/new-session";

export function useDraftPolicy(
  projectId: string,
  resolved: ResolvedDraft,
  choice: DraftChoice,
  accounts: readonly ProviderAccountWithStatus[] | undefined,
  ready: boolean,
) {
  const client = useClient();
  const policy = client.sessionPolicy;
  const provider = resolved.provider?.id;
  const selection = {
    projectId,
    provider,
    model: resolved.model ?? undefined,
    accountId: resolved.accountId ?? undefined,
    autonomy: resolved.autonomy,
    planMode: resolved.planMode,
  };
  const present = (id: string) =>
    accounts?.some(
      ({ account }) =>
        account.id === id &&
        account.providerKind === provider &&
        account.enabled &&
        account.archivedAt === null,
    );
  const missingProvider = !provider || (choice.provider !== null && choice.provider !== provider);
  const missingAccount = !!choice.accountId && !present(choice.accountId);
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
  const denied = check.data?.code === "model_not_allowed" || missingAccount;
  const alternatives = useQuery({
    queryKey: ["draft-policy-options", selection, check.dataUpdatedAt],
    enabled: ready && !!policy && denied && !missingProvider,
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
    denied && !missingProvider && !alternatives.isError
      ? (alternatives.data?.filter(
          (entry) =>
            entry.provider === provider &&
            entry.model !== "default" &&
            (entry.account === "default" || present(entry.account)) &&
            (entry.account !== (resolved.accountId ?? "default") || entry.model !== resolved.model),
        ) ?? [])
      : [];
  return {
    message,
    candidates,
    pending: check.isFetching,
    refresh: () => {
      if (policy && !missingProvider) void check.refetch();
    },
  };
}

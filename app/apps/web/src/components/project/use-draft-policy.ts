import { useQuery } from "@tanstack/react-query";
import { useClient } from "@/lib/api";
import { useProviderAccountsList } from "@/lib/api/provider-accounts-api";
import { translate, useI18n } from "@/lib/i18n";
import type { ResolvedDraft } from "@/lib/new-session";
import { useEnabledProviders, useSnapshot } from "@/lib/queries";
import { useLocaleStore } from "@/stores/locale";

export function useDraftPolicy(
  projectId: string,
  resolved: ResolvedDraft,
  requestedProvider: string | null | undefined,
  ready: boolean,
) {
  const client = useClient();
  const { t } = useI18n();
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
      ({ account }) =>
        account.id === id &&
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
      if (!policy) {
        throw new Error(
          translate(useLocaleStore.getState().language, "conflict.card.policy.unavailable"),
        );
      }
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
      if (!policy) {
        throw new Error(
          translate(useLocaleStore.getState().language, "conflict.card.policy.allowlistError"),
        );
      }
      return policy.candidates();
    },
  });
  const message =
    client.kind === "mock"
      ? null
      : missingProvider
        ? t("conflict.card.policy.providerUnavailable")
        : loadingAccount
          ? t("conflict.card.policy.checkingAccounts")
          : missingAccount
            ? t("conflict.card.policy.accountUnavailable")
            : !policy || check.isError
              ? t("conflict.card.policy.checkFailed")
              : check.isPending || check.isFetching
                ? t("conflict.card.policy.checking")
                : check.data.allowed
                  ? null
                  : denied
                    ? t("conflict.card.policy.comboDisallowed", {
                        model: resolved.model ?? t("conflict.card.policy.defaultModel"),
                        account: resolved.accountId ?? t("conflict.card.policy.defaultAccount"),
                      })
                    : (check.data.reason ?? t("conflict.card.policy.notAllowed"));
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
        ? t("conflict.card.policy.allowlistAndAccountsError", { message })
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

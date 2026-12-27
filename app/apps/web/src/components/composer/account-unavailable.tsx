import type { ProviderAccountWithStatus, Session } from "@codeden/contracts";
import type { QueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { Button } from "@/components/ui/button";
import { isBillingInactive } from "@/lib/account-rotation";
import { ApiRequestError } from "@/lib/api/http";
import { providerAccountsKey, useProviderAccountsList } from "@/lib/api/provider-accounts-api";
import { useI18n } from "@/lib/i18n";
import { useProjectArchived, useSession } from "@/lib/queries";
import { mayCallBot } from "@/lib/usage-limit";
import { useLayoutStore } from "@/stores/layout";
import { useTranscriptsStore } from "@/stores/transcripts";
import { useUiStore } from "@/stores/ui";

function explicitAccountId(accountId: string | null | undefined): string | null {
  const trimmed = accountId?.trim();
  return trimmed && !trimmed.startsWith("default:") ? trimmed : null;
}

function isUsableAccount(
  accounts: readonly ProviderAccountWithStatus[],
  provider: string,
  accountId: string,
): boolean {
  return accounts.some(
    ({ account, status }) =>
      account.id === accountId &&
      !isBillingInactive({ status }) &&
      account.enabled &&
      account.archivedAt === null &&
      account.providerKind === provider,
  );
}

export function reportAccountUnavailable(
  queryClient: QueryClient,
  sessionId: string,
  accountId: string | null | undefined,
  error: unknown,
): boolean {
  if (!(error instanceof ApiRequestError) || error.code !== "account_unavailable") {
    return false;
  }
  void queryClient.invalidateQueries({ queryKey: providerAccountsKey });
  useUiStore.getState().setAccountBlocked(sessionId, accountId ?? null);
  return true;
}

export function useAccountBlocked(
  session: Pick<Session, "id" | "provider" | "accountId">,
): boolean {
  const blocked = useUiStore((s) => s.accountBlocked[session.id]);
  const matches = blocked !== undefined && blocked.accountId === (session.accountId ?? null);
  const blockedId = matches ? explicitAccountId(blocked.accountId) : null;
  const accountsQuery = useProviderAccountsList({
    enabled: blockedId !== null,
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
  });
  if (!matches) return false;
  if (blockedId === null) return true;
  const accounts = accountsQuery.data?.accounts;
  if (
    accounts !== undefined &&
    !accountsQuery.isFetching &&
    !accountsQuery.isError &&
    accountsQuery.dataUpdatedAt > blocked.at &&
    isUsableAccount(accounts, session.provider, blockedId)
  ) {
    return false;
  }
  return true;
}

export function useChatAccountUnavailableForTurn(
  sessionId: string,
  turnId: string | null | undefined,
): boolean {
  const session = useSession(sessionId);
  const archived = useProjectArchived(session?.projectId);
  const calledBot = useTranscriptsStore((s) => mayCallBot(s.byId[sessionId], turnId));
  const active = Boolean(turnId && session && !archived && !session.archivedAt);
  const accounts = useProviderAccountsList({
    enabled: active,
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
  }).data?.accounts;
  if (!active || !session || accounts === undefined) return false;
  const chosen = explicitAccountId(session.accountId);
  if (chosen) return !isUsableAccount(accounts, session.provider, chosen);
  if (session.accountId?.trim().startsWith("default:")) return false;
  return !calledBot;
}

export function AccountUnavailableNotice({ sessionId }: { sessionId: string }) {
  const { t } = useI18n();
  const navigate = useNavigate();
  const inMainView = useLayoutStore((s) => s.activeRightSessionId === sessionId);
  const requestAccountPicker = useUiStore((s) => s.requestAccountPicker);
  const provider = useSession(sessionId)?.provider;
  const accounts = useProviderAccountsList({
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
  }).data?.accounts;
  const noneOn =
    provider !== undefined &&
    accounts !== undefined &&
    !accounts.some(
      ({ account, status }) =>
        account.enabled &&
        account.archivedAt === null &&
        !isBillingInactive({ status }) &&
        account.providerKind === provider,
    );
  const pick = () => {
    if (inMainView) requestAccountPicker(sessionId);
    else void navigate({ to: "/sessions/$sessionId", params: { sessionId } });
  };
  return (
    <div
      role="alert"
      data-part="note"
      data-tone="failed"
      className="flex flex-wrap items-center justify-end gap-[var(--s2u)] rounded-[var(--r-lg)] bg-[var(--card)] px-[var(--s3u)] py-[var(--s2u)] text-sm shadow-[var(--lift-1)]"
    >
      <span className="min-w-0 basis-full break-keep sm:flex-1 sm:basis-0">
        {t(noneOn ? "account.none" : "account.unavailable")}
      </span>
      {noneOn ? (
        <>
          <Button asChild size="sm" className="pointer-coarse:min-h-11">
            <Link to="/settings/$section" params={{ section: "providers" }}>
              {t("account.add")}
            </Link>
          </Button>
          <Button asChild size="sm" variant="outline" className="pointer-coarse:min-h-11">
            <Link to="/settings/$section" params={{ section: "providers" }}>
              {t("account.showOff")}
            </Link>
          </Button>
        </>
      ) : (
        <>
          <Button type="button" size="sm" className="pointer-coarse:min-h-11" onClick={pick}>
            {t("account.pick")}
          </Button>
          <Button asChild size="sm" variant="outline" className="pointer-coarse:min-h-11">
            <Link to="/settings/$section" params={{ section: "providers" }}>
              {t("account.manage")}
            </Link>
          </Button>
        </>
      )}
    </div>
  );
}

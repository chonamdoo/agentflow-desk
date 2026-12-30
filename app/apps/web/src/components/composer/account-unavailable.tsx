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
import { type AccountBlockedCode, useUiStore } from "@/stores/ui";

export function isAccountBlockedCode(code: string | null | undefined): code is AccountBlockedCode {
  return (
    code === "account_unavailable" ||
    code === "account_login_required" ||
    code === "account_identity_unverified"
  );
}

function explicitAccountId(accountId: string | null | undefined): string | null {
  const trimmed = accountId?.trim();
  return trimmed && !trimmed.startsWith("default:") ? trimmed : null;
}

function isUsableAccount(
  accounts: readonly ProviderAccountWithStatus[],
  provider: string,
  accountId: string,
  code: AccountBlockedCode = "account_unavailable",
): boolean {
  return accounts.some(
    ({ account, status }) =>
      account.id === accountId &&
      !isBillingInactive({ status }) &&
      account.enabled &&
      account.archivedAt === null &&
      account.providerKind === provider &&
      (code === "account_unavailable" || status.verificationState === "verified"),
  );
}

export function reportAccountUnavailable(
  queryClient: QueryClient,
  sessionId: string,
  accountId: string | null | undefined,
  error: unknown,
): boolean {
  if (!(error instanceof ApiRequestError) || !isAccountBlockedCode(error.code)) {
    return false;
  }
  void queryClient.invalidateQueries({ queryKey: providerAccountsKey });
  useUiStore.getState().setAccountBlocked(sessionId, accountId ?? null, error.code);
  return true;
}

export function useAccountBlocked(
  session: Pick<Session, "id" | "provider" | "accountId">,
): boolean {
  const blocked = useUiStore((s) => s.accountBlocked[session.id]);
  const matches = blocked !== undefined && blocked.accountId === (session.accountId ?? null);
  const blockedId = matches ? explicitAccountId(blocked.accountId) : null;
  const code = blocked?.code ?? "account_unavailable";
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
    isUsableAccount(accounts, session.provider, blockedId, code)
  ) {
    return false;
  }
  return true;
}

export function useChatAccountUnavailableForTurn(
  sessionId: string,
  turnId: string | null | undefined,
  code: AccountBlockedCode = "account_unavailable",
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
  if (chosen) return !isUsableAccount(accounts, session.provider, chosen, code);
  if (session.accountId?.trim().startsWith("default:")) return false;
  return !calledBot;
}

export function AccountUnavailableNotice({
  sessionId,
  code,
}: {
  sessionId: string;
  code?: AccountBlockedCode;
}) {
  const { t } = useI18n();
  const navigate = useNavigate();
  const inMainView = useLayoutStore((s) => s.activeRightSessionId === sessionId);
  const requestAccountPicker = useUiStore((s) => s.requestAccountPicker);
  const storedCode = useUiStore((s) => s.accountBlocked[sessionId]?.code);
  const effectiveCode = code ?? storedCode ?? "account_unavailable";
  const provider = useSession(sessionId)?.provider;
  const accounts = useProviderAccountsList({
    refetchOnMount: "always",
    refetchOnWindowFocus: "always",
  }).data?.accounts;
  const noneOn =
    effectiveCode === "account_unavailable" &&
    provider !== undefined &&
    accounts !== undefined &&
    !accounts.some(
      ({ account, status }) =>
        account.enabled &&
        account.archivedAt === null &&
        !isBillingInactive({ status }) &&
        account.providerKind === provider,
    );
  const messageKey =
    effectiveCode === "account_login_required"
      ? "providers.err.loginRequired"
      : effectiveCode === "account_identity_unverified"
        ? "providers.err.identityUnverified"
        : noneOn
          ? "account.none"
          : "account.unavailable";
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
      <span className="min-w-0 basis-full break-keep sm:flex-1 sm:basis-0">{t(messageKey)}</span>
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

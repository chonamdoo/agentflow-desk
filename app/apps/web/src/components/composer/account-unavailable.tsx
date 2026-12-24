import { Link, useNavigate } from "@tanstack/react-router";
import { Button } from "@/components/ui/button";
import { useProviderAccountsList } from "@/lib/api/provider-accounts-api";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/queries";
import { useLayoutStore } from "@/stores/layout";
import { useUiStore } from "@/stores/ui";

export function AccountUnavailableNotice({ sessionId }: { sessionId: string }) {
  const { t } = useI18n();
  const navigate = useNavigate();
  const inMainView = useLayoutStore((s) => s.activeRightSessionId === sessionId);
  const requestAccountPicker = useUiStore((s) => s.requestAccountPicker);
  const provider = useSession(sessionId)?.provider;
  const accounts = useProviderAccountsList({ refetchOnMount: "always" }).data?.accounts;
  const noneOn =
    provider !== undefined &&
    accounts !== undefined &&
    !accounts.some(
      ({ account }) =>
        account.enabled && account.archivedAt === null && account.providerKind === provider,
    );
  const pick = () => {
    if (inMainView) requestAccountPicker(sessionId);
    else void navigate({ to: "/sessions/$sessionId", params: { sessionId } });
  };
  return (
    <div
      role="alert"
      className="flex flex-wrap items-center justify-end gap-[var(--s2u)] px-[var(--s3u)] py-[var(--s2u)] text-sm"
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

import { Link, useNavigate } from "@tanstack/react-router";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { useLayoutStore } from "@/stores/layout";
import { useUiStore } from "@/stores/ui";

export function AccountUnavailableNotice({
  sessionId,
  onSendDefault,
  sendDisabled,
}: {
  sessionId: string;
  onSendDefault?: () => void;
  sendDisabled?: boolean;
}) {
  const { t } = useI18n();
  const navigate = useNavigate();
  const inMainView = useLayoutStore((s) => s.activeRightSessionId === sessionId);
  const requestAccountPicker = useUiStore((s) => s.requestAccountPicker);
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
        {t("account.unavailable")}
      </span>
      {onSendDefault && (
        <Button
          type="button"
          size="sm"
          variant="outline"
          className="pointer-coarse:min-h-11"
          disabled={sendDisabled}
          onClick={onSendDefault}
        >
          {t("account.sendDefault")}
        </Button>
      )}
      <Button type="button" size="sm" className="pointer-coarse:min-h-11" onClick={pick}>
        {t("account.pick")}
      </Button>
      <Button asChild size="sm" variant="outline" className="pointer-coarse:min-h-11">
        <Link to="/settings/$section" params={{ section: "providers" }}>
          {t("account.manage")}
        </Link>
      </Button>
    </div>
  );
}

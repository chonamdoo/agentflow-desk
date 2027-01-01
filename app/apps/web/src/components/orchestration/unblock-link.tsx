import { Link } from "@tanstack/react-router";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";

export function UnblockLink({
  unblock,
  projectId,
}: {
  readonly unblock: string | null | undefined;
  readonly projectId: string;
}) {
  const { t } = useI18n();
  const link =
    unblock === "project_permission" ? (
      <Link to="/projects/$projectId" params={{ projectId }} search={{ tab: "settings" }}>
        {t("role.unblockProjectPermission")}
      </Link>
    ) : unblock === "permission_limits" ? (
      <Link to="/settings/$section" params={{ section: "autonomy" }}>
        {t("role.unblockPermissionLimits")}
      </Link>
    ) : unblock === "inbox" ? (
      <Link to="/inbox">{t("attention.openInbox")}</Link>
    ) : null;
  if (!link) return null;
  return (
    <Button
      asChild
      variant="outline"
      size="xs"
      className="min-h-8 pointer-coarse:min-h-11"
      data-testid={`pm-unblock-${unblock}`}
    >
      {link}
    </Button>
  );
}

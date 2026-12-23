import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { useOpenMovedSession } from "@/lib/follow-session";
import { useI18n } from "@/lib/i18n";
import { useUiStore } from "@/stores/ui";

export function MovedSessionCard({ sessionId }: { sessionId: string }) {
  const to = useUiStore((s) => s.movedSessions[sessionId]?.to);
  return to ? <Notice from={sessionId} to={to} /> : null;
}

function Notice({ from, to }: { from: string; to: string }) {
  const { t } = useI18n();
  const openMoved = useOpenMovedSession();
  return (
    <Card
      role="status"
      className="mx-auto mb-[var(--s2u)] flex w-full max-w-[46rem] flex-col gap-[var(--s2u)] px-[var(--s3u)] py-[var(--s3u)] text-sm"
    >
      <span className="text-2xs text-muted-foreground">{t("session.moved.label")}</span>
      <span className="font-semibold">{t("session.moved.title")}</span>
      <span className="break-keep text-muted-foreground">{t("session.moved.body")}</span>
      <Button
        type="button"
        size="sm"
        className="self-end pointer-coarse:min-h-11"
        aria-label={t("session.moved.openName")}
        onClick={() => openMoved(from, to)}
      >
        {t("session.moved.open")}
      </Button>
    </Card>
  );
}

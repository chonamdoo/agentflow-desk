import { Link } from "@tanstack/react-router";
import { Factory } from "lucide-react";
import { EmptyState } from "@/components/common/bits";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

export function FactoryNotConnectedNotice({
  backToProjectId,
  className,
}: {
  backToProjectId?: string;
  className?: string;
}) {
  const { t } = useI18n();
  return (
    <div
      className={cn("rounded-xl border border-line bg-s1", className)}
      data-testid="factory-not-connected"
      role="status"
    >
      <EmptyState
        icon={<Factory />}
        title={t("factory.notConnected.title")}
        action={
          backToProjectId ? (
            <Button size="sm" variant="outline" asChild>
              <Link to="/projects/$projectId" params={{ projectId: backToProjectId }}>
                {t("factory.notConnected.back")}
              </Link>
            </Button>
          ) : undefined
        }
      />
    </div>
  );
}

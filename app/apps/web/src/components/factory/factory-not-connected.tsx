import type { FactoryStartThrottle } from "@codeden/contracts";
import { Link } from "@tanstack/react-router";
import { Factory } from "lucide-react";
import { EmptyState } from "@/components/common/bits";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

import { StartThrottleNotice } from "./start-throttle-notice";

export function FactoryNotConnectedNotice({
  startThrottle,
  backToProjectId,
  className,
}: {
  startThrottle?: FactoryStartThrottle | null;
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
      {startThrottle && (
        <StartThrottleNotice throttle={startThrottle} testId="factory-start-throttle" />
      )}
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

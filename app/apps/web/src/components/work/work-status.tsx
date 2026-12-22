import type { WorkTaskStatus } from "@codeden/contracts";
import type { CSSProperties } from "react";
import { Badge, type DsStatusTone } from "@/components/ui/design-system";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { WORK_STATUS_TONE } from "@/lib/work-tasks";

export function ToneDot({ tone, className }: { tone: DsStatusTone; className?: string }) {
  return (
    <span
      aria-hidden="true"
      data-tone={tone}
      className={cn("size-2 shrink-0 rounded-full bg-[var(--tone)]", className)}
      style={{ "--tone": `var(--${tone})` } as CSSProperties}
    />
  );
}

export function WorkStatusDot({
  status,
  className,
}: {
  status: WorkTaskStatus;
  className?: string;
}) {
  return <ToneDot tone={WORK_STATUS_TONE[status]} className={className} />;
}

export function WorkStatusBadge({ status }: { status: WorkTaskStatus }) {
  const { t } = useI18n();
  return (
    <Badge tone={WORK_STATUS_TONE[status]} className="shrink-0">
      {t(`work.status.${status}`)}
    </Badge>
  );
}

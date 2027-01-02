import { ShieldAlert } from "lucide-react";
import { useI18n } from "@/lib/i18n";
import { formatVisibleApprovalText } from "@/lib/invisible-chars";
import { normalizeSecurityWarning } from "@/lib/tool-approvals";
import { cn } from "@/lib/utils";

export function SecurityWarningBanner({
  warning,
  compact = false,
  testId = "approval-security-warning",
  className,
  bodyClassName,
}: {
  readonly warning?: string | null;
  readonly compact?: boolean;
  readonly testId?: string;
  readonly className?: string;
  readonly bodyClassName?: string;
}) {
  const { t } = useI18n();
  const normalized = normalizeSecurityWarning(warning);
  if (!normalized) return null;
  const visibleWarning = formatVisibleApprovalText(normalized);
  return (
    <div
      role="alert"
      data-testid={testId}
      data-security-warning="true"
      className={cn(
        "flex min-w-0 max-w-full items-start gap-[var(--s2u)] rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_14%,transparent)] px-[var(--s3u)] py-[var(--s2u)] text-2xs text-[var(--fg,var(--foreground))]",
        compact && "px-[var(--s2u)] py-[var(--s1_5u)]",
        className,
      )}
    >
      <ShieldAlert className="mt-0.5 size-4 shrink-0 text-[var(--failed)]" aria-hidden="true" />
      <div className="min-w-0 flex-1 space-y-[var(--s0_5u)]">
        <div className="font-semibold text-[var(--failed)]">
          {t("approval.securityWarningLabel")}
        </div>
        <p
          data-testid={`${testId}-text`}
          className={cn(
            "min-w-0 whitespace-pre-wrap wrap-anywhere leading-relaxed text-[var(--fg,var(--foreground))]",
            bodyClassName,
          )}
        >
          {visibleWarning}
        </p>
      </div>
    </div>
  );
}

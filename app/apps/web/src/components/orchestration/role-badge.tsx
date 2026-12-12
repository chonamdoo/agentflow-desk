import type { Session } from "@codeden/contracts";
import { Bot, Lock } from "lucide-react";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { type MessageKey, useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

const roleTextKey: Record<
  Exclude<Session["role"], "agent">,
  { label: MessageKey; short: MessageKey }
> = {
  orchestrator: { label: "role.orchestrator", short: "role.orchestrator" },
  pm: { label: "role.pm", short: "role.pmShort" },
  worker: { label: "role.worker", short: "role.worker" },
};

/** The pill a role badge is drawn in (also used for the other message senders). */
export const badgePill =
  "inline-flex h-5 shrink-0 items-center gap-1 rounded-full border border-[color-mix(in_oklch,var(--ember,var(--primary))_32%,transparent)] bg-[color-mix(in_oklch,var(--ember,var(--primary))_12%,transparent)] px-2 text-3xs font-medium text-[var(--ember,var(--primary))]";

export function RoleBadge({
  role,
  short,
  className,
}: {
  role: Session["role"];
  short?: boolean;
  className?: string;
}) {
  const { t } = useI18n();
  if (role === "agent") return null;
  const text = roleTextKey[role];
  const pmTone =
    role === "pm"
      ? "border-[color-mix(in_oklch,var(--sealed,oklch(0.720_0.170_278))_34%,transparent)] bg-[color-mix(in_oklch,var(--sealed,oklch(0.720_0.170_278))_12%,transparent)] text-[var(--sealed,oklch(0.720_0.170_278))]"
      : undefined;
  return (
    <span className={cn(badgePill, pmTone, className)} data-role={role}>
      <Bot className="size-3" />
      {t(short ? text.short : text.label)}
    </span>
  );
}

export function ReadOnlyBadge({ className }: { className?: string }) {
  const { t } = useI18n();
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <span
          className={cn(
            "inline-flex h-6 shrink-0 items-center gap-1 rounded-full border border-[color-mix(in_oklch,var(--human,oklch(0.735_0.145_212))_34%,transparent)] bg-[color-mix(in_oklch,var(--human,oklch(0.735_0.145_212))_12%,transparent)] px-2.5 text-2xs font-medium text-[var(--human,oklch(0.735_0.145_212))]",
            className,
          )}
          data-testid="read-only-badge"
        >
          <Lock className="size-3" /> {t("role.readonly")}
        </span>
      </TooltipTrigger>
      <TooltipContent className="max-w-64">{t("role.readonlyTip")}</TooltipContent>
    </Tooltip>
  );
}

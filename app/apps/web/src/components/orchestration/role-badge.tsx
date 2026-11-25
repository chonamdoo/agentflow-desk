import type { Role } from "@codeden/contracts";
import { Bot, Lock } from "lucide-react";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { cn } from "@/lib/utils";

const roleText: Record<Exclude<Role, "agent">, { label: string; short: string }> = {
  orchestrator: { label: "Orchestrator", short: "Orchestrator" },
  pm: { label: "Project manager", short: "PM" },
};

/** The pill a role badge is drawn in (also used for the other message senders). */
export const badgePill =
  "inline-flex h-5 shrink-0 items-center gap-1 rounded-full border border-[color-mix(in_oklch,var(--ember,var(--primary))_32%,transparent)] bg-[color-mix(in_oklch,var(--ember,var(--primary))_12%,transparent)] px-2 text-3xs font-medium text-[var(--ember,var(--primary))]";

export function RoleBadge({
  role,
  short,
  className,
}: {
  role: Role;
  short?: boolean;
  className?: string;
}) {
  if (role === "agent") return null;
  const text = roleText[role];
  const pmTone =
    role === "pm"
      ? "border-[color-mix(in_oklch,var(--sealed,oklch(0.720_0.170_278))_34%,transparent)] bg-[color-mix(in_oklch,var(--sealed,oklch(0.720_0.170_278))_12%,transparent)] text-[var(--sealed,oklch(0.720_0.170_278))]"
      : undefined;
  return (
    <span className={cn(badgePill, pmTone, className)} data-role={role}>
      <Bot className="size-3" />
      {short ? text.short : text.label}
    </span>
  );
}

export function ReadOnlyBadge({ className }: { className?: string }) {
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
          <Lock className="size-3" /> Read-only
        </span>
      </TooltipTrigger>
      <TooltipContent className="max-w-64">
        Reads the repo and runs read-only commands. Changes happen in agent sessions it starts.
      </TooltipContent>
    </Tooltip>
  );
}

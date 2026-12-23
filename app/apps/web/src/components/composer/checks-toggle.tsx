import {
  COMPLETION_CHECK_MAX_RETURNS,
  DEFAULT_CHECK_ROUNDS,
  type ProjectCheck,
} from "@codeden/contracts";
import { ListChecks } from "lucide-react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { cn } from "@/lib/utils";
import { TRIGGER_CLASS } from "./model-picker/trigger";

const ROUND_CHOICES = Array.from({ length: COMPLETION_CHECK_MAX_RETURNS }, (_, i) => i + 1);

/** The loop setting the toggle edits. */
export interface ChecksLoopValue {
  untilPass: boolean;
  maxRounds: number;
}

/**
 * "Keep going until checks pass" (§9 Project checks): after each turn CodeDen runs the project's
 * checks and sends failures back to the agent, up to a number of rounds. Shown only when there
 * are checks to run: the project's (New session) or the session's frozen ones (composer).
 */
export function ChecksToggle({
  checks,
  value,
  onChange,
  disabled,
}: {
  checks: ProjectCheck[];
  value: ChecksLoopValue;
  onChange: (next: ChecksLoopValue) => void;
  disabled?: boolean;
}) {
  const on = value.untilPass;
  const shown = { ...value, maxRounds: Math.min(value.maxRounds, COMPLETION_CHECK_MAX_RETURNS) };
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          size="sm"
          className={cn(TRIGGER_CLASS, on && "bg-primary/10 text-primary hover:text-primary")}
          aria-label="Keep going until checks pass"
          aria-pressed={on}
          disabled={disabled}
        >
          <ListChecks className="size-3.5" />
          Checks
          {on && <span className="tabular-nums opacity-80">×{shown.maxRounds}</span>}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="w-80" data-testid="checks-menu">
        <DropdownMenuCheckboxItem
          checked={on}
          onCheckedChange={(checked) => onChange({ ...shown, untilPass: checked === true })}
          onSelect={(e) => e.preventDefault()}
          className="items-start py-1.5"
        >
          <span className="min-w-0 flex-1">
            <span className="block text-[13px]">Keep going until checks pass</span>
            <span className="block text-2xs text-muted-foreground">
              After each turn AgentFlow runs the checks and sends failures back to the agent.
            </span>
          </span>
        </DropdownMenuCheckboxItem>
        <DropdownMenuSeparator />
        <DropdownMenuLabel className="text-2xs">At most this many rounds</DropdownMenuLabel>
        <DropdownMenuRadioGroup
          value={String(shown.maxRounds)}
          onValueChange={(v) => onChange({ ...shown, maxRounds: Number(v) })}
        >
          {ROUND_CHOICES.map((n) => (
            <DropdownMenuRadioItem
              key={n}
              value={String(n)}
              onSelect={(e) => e.preventDefault()}
              className="text-[13px]"
            >
              {n} {n === 1 ? "round" : "rounds"}
              {n === DEFAULT_CHECK_ROUNDS && (
                <span className="ml-auto text-2xs text-muted-foreground">default</span>
              )}
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
        <DropdownMenuSeparator />
        <DropdownMenuLabel className="text-2xs">The project's checks</DropdownMenuLabel>
        <ul className="space-y-0.5 px-2 pb-1.5">
          {checks.map((c) => (
            <li key={c.command} className="truncate font-mono text-[11.5px] text-muted-foreground">
              {c.command}
            </li>
          ))}
        </ul>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

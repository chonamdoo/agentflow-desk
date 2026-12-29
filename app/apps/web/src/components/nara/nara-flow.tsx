import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export type NaraFlowStepState = "pending" | "ok" | "now" | "mine" | "bad";

export interface NaraFlowStep {
  id: string;
  label: string;
  owner: string;
  ownerBadge?: ReactNode;
  statusLabel?: string;
  state: NaraFlowStepState;
}

export function NaraFlow({
  steps,
  editable = false,
  onEdit,
  className,
}: {
  steps: readonly NaraFlowStep[];
  editable?: boolean;
  onEdit?: () => void;
  className?: string;
}) {
  if (steps.length <= 1) return null;

  return (
    <div data-part="flow" className={cn("space-y-1", className)}>
      {editable && onEdit && (
        <div className="flex justify-end px-2">
          <button
            type="button"
            onClick={onEdit}
            className="nara-focus-inset rounded-[var(--r-sm)] px-2 py-0.5 text-[length:var(--t-2xs)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
          >
            고치기
          </button>
        </div>
      )}
      <ol className="nara-flw">
        {steps.map((step) => (
          <li key={step.id} data-state={step.state}>
            <i aria-hidden="true" />
            <span className="min-w-0 flex-1 truncate text-[length:var(--t-ui)]">{step.label}</span>
            {step.statusLabel && (
              <span className="shrink-0 text-[length:var(--t-3xs)] text-[var(--needs)]">
                {step.statusLabel}
              </span>
            )}
            {step.ownerBadge ? (
              <span className="inline-flex shrink-0 items-center gap-1 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                {step.ownerBadge}
              </span>
            ) : (
              <em className="shrink-0 text-[length:var(--t-2xs)] not-italic text-[var(--fg3)]">
                {step.owner}
              </em>
            )}
          </li>
        ))}
      </ol>
    </div>
  );
}

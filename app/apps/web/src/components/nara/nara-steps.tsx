import { Check } from "lucide-react";

export interface NaraStepsItem {
  id: string;
  label: string;
}

export function NaraSteps({
  steps,
  current,
  label,
  disabled = false,
  testId,
  onPick,
}: {
  steps: readonly NaraStepsItem[];
  current: number;
  label: string;
  disabled?: boolean;
  testId?: string;
  onPick: (index: number) => void;
}) {
  return (
    <ol
      data-part="steps"
      data-testid={testId}
      aria-label={label}
      className="flex justify-center gap-[var(--s0_5u)]"
    >
      {steps.map((step, index) => (
        <li
          key={step.id}
          className="flex items-center not-first:before:h-[var(--border-thick)] not-first:before:w-[var(--s5u)] not-first:before:bg-[var(--edge)] pointer-coarse:not-first:before:w-[var(--s2u)]"
        >
          <button
            type="button"
            aria-current={index === current ? "step" : undefined}
            disabled={disabled || index > current}
            onClick={() => onPick(index)}
            className="nara-focus-inset group flex min-h-[var(--sz-control-sm)] items-center gap-[var(--s1_5u)] rounded-[var(--r-button)] px-[var(--s2u)] text-[length:var(--t-ui)] whitespace-nowrap text-fg3 enabled:cursor-pointer enabled:hover:text-fg aria-[current=step]:font-semibold aria-[current=step]:text-fg pointer-coarse:min-h-[var(--sz-control-lg)] pointer-coarse:px-[var(--s1u)]"
          >
            <span className="grid size-[var(--s5u)] place-items-center rounded-[var(--r-pill)] bg-s3 text-[length:var(--t-2xs)] leading-none font-semibold group-aria-[current=step]:bg-action group-aria-[current=step]:text-action-ink">
              {index < current ? (
                <Check className="size-2.5" strokeWidth={3} aria-hidden="true" />
              ) : (
                index + 1
              )}
            </span>
            <span>{step.label}</span>
          </button>
        </li>
      ))}
    </ol>
  );
}

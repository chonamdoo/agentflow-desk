import { cn } from "@/lib/utils";

export interface UpdateNoticeDotProps {
  label: string;
  className?: string;
  testId?: string;
}

export function UpdateNoticeDot({
  label,
  className,
  testId = "update-notice-dot",
}: UpdateNoticeDotProps) {
  return (
    <span
      role="img"
      aria-label={label}
      data-testid={testId}
      className={cn(
        "inline-flex shrink-0 size-[var(--s1_5u)] rounded-full bg-[var(--amb)]",
        className,
      )}
    />
  );
}

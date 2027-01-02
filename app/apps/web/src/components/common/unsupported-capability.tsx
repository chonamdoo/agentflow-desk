import { Info } from "lucide-react";
import { cn } from "@/lib/utils";

export interface UnsupportedCapabilityReasonProps {
  reason?: string | null;
  reasons?: readonly string[];
  variant?: "inline" | "chip" | "list";
  testId?: string;
  title?: string;
  className?: string;
}

export function UnsupportedCapabilityReason({
  reason,
  reasons,
  variant = "inline",
  testId,
  title,
  className,
}: UnsupportedCapabilityReasonProps) {
  const list = (reasons ?? (reason ? [reason] : []))
    .map((entry) => entry.trim())
    .filter((entry) => entry.length > 0);
  if (list.length === 0) return null;

  if (variant === "chip") {
    const first = list[0];
    return (
      <span
        role="note"
        data-testid={testId}
        data-unsupported-capability="true"
        title={title ?? first}
        className={cn(
          "inline-flex max-w-full items-center gap-[var(--s1u)] rounded-[var(--r-sm)] bg-[var(--s2)] px-[var(--s1_5u)] py-0.5 text-[length:var(--t-2xs)] text-[var(--fg3)]",
          className,
        )}
      >
        <Info className="size-3 shrink-0" aria-hidden="true" />
        <span className="truncate">{first}</span>
      </span>
    );
  }

  if (variant === "list") {
    return (
      <div
        role="note"
        data-testid={testId}
        data-unsupported-capability="true"
        className={cn(
          "rounded-[var(--r-md)] bg-[var(--s2)]/70 px-[var(--s3u)] py-[var(--s2u)] text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg3)]",
          className,
        )}
      >
        <ul className="space-y-[var(--s1u)]">
          {list.map((item) => (
            <li key={item} className="flex items-start gap-[var(--s1_5u)] break-words">
              <Info className="mt-0.5 size-3.5 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
              <span className="min-w-0 flex-1">{item}</span>
            </li>
          ))}
        </ul>
      </div>
    );
  }

  return (
    <p
      role="note"
      data-testid={testId}
      data-unsupported-capability="true"
      title={title}
      className={cn(
        "flex items-start gap-[var(--s1_5u)] text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg3)]",
        className,
      )}
    >
      <Info className="mt-0.5 size-3.5 shrink-0" aria-hidden="true" />
      <span className="min-w-0 flex-1 break-words">{list[0]}</span>
    </p>
  );
}

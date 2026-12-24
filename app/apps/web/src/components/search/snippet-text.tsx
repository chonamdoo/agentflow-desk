import { searchMatchRanges } from "@codeden/contracts";
import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export function SnippetText({
  text,
  terms,
  className,
}: {
  text: string;
  terms: string[];
  className?: string;
}) {
  const parts: ReactNode[] = [];
  let offset = 0;
  for (const [start, end] of searchMatchRanges(text, terms)) {
    if (offset < start) parts.push(text.slice(offset, start));
    parts.push(
      <mark
        key={start}
        className="rounded-[var(--r-xs)] bg-[color-mix(in_oklch,var(--ember,var(--primary))_24%,transparent)] px-0.5 font-medium text-foreground"
      >
        {text.slice(start, end)}
      </mark>,
    );
    offset = end;
  }
  return (
    <span className={cn("min-w-0", className)}>
      {parts}
      {text.slice(offset)}
    </span>
  );
}

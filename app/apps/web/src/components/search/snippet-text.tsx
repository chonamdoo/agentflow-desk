import type { SnippetPart } from "@codeden/contracts";
import { cn } from "@/lib/utils";

export function SnippetText({ parts, className }: { parts: SnippetPart[]; className?: string }) {
  let offset = 0;
  const keyed = parts.map((part) => {
    const key = `${offset}:${part.match ? "m" : "t"}:${part.text.length}`;
    offset += part.text.length;
    return { key, part };
  });
  return (
    <span className={cn("min-w-0", className)}>
      {keyed.map(({ key, part }) =>
        part.match ? (
          <mark
            key={key}
            className="rounded-[3px] bg-[color-mix(in_oklch,var(--ember,var(--primary))_24%,transparent)] px-0.5 font-medium text-foreground"
          >
            {part.text}
          </mark>
        ) : (
          <span key={key}>{part.text}</span>
        ),
      )}
    </span>
  );
}

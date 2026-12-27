import { cn } from "@/lib/utils";

/** Rising bars: how hard the model thinks. `level` of `of` bars are filled. */
export function EffortGlyph({
  level,
  of,
  className,
}: {
  level: number;
  of: number;
  className?: string;
}) {
  const bars = Array.from({ length: of }, (_, i) => i + 1);
  return (
    <span className={cn("flex h-3 shrink-0 items-end gap-[var(--s0_5u)]", className)} aria-hidden>
      {bars.map((bar) => (
        <span
          key={bar}
          className={cn(
            "w-0.75 rounded-full",
            bar <= level ? "bg-primary" : "bg-muted-foreground/30",
          )}
          style={{ height: `${4 + ((bar - 1) * 8) / Math.max(1, of - 1)}px` }}
        />
      ))}
    </span>
  );
}

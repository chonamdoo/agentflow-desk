import { BrandMark } from "@/components/ui/brand-logo";
import { cn } from "@/lib/utils";

export function Logo({
  className,
  small = false,
  tile = false,
}: {
  className?: string;
  small?: boolean;
  tile?: boolean;
}) {
  const mark = (
    <svg
      viewBox="0 0 1024 1024"
      className={cn(tile ? "size-[68%]" : "shrink-0", !tile && className)}
      style={{ color: tile ? "var(--tile-fg)" : "var(--ember, var(--primary))" }}
      aria-hidden="true"
    >
      <BrandMark small={small} fill="currentColor" />
    </svg>
  );

  if (!tile) return mark;

  return (
    <span
      className={cn(
        "inline-grid shrink-0 place-items-center rounded-[22%] bg-[var(--tile-bg)] shadow-[inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line-2)]",
        className,
      )}
      aria-hidden="true"
    >
      {mark}
    </span>
  );
}

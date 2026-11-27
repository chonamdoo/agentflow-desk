import { cn } from "@/lib/utils";

const MONOGRAM_A =
  "M478 190h68a44 44 0 0 1 41 28l196 520a40 40 0 0 1-37 54h-40a44 44 0 0 1-41-28L512 400 359 764a44 44 0 0 1-41 28h-40a40 40 0 0 1-37-54l196-520a44 44 0 0 1 41-28Z";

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
      style={{ color: tile ? "var(--tile-fg, #F5A93C)" : "var(--ember, var(--primary))" }}
      aria-hidden="true"
    >
      {small ? (
        <g fill="currentColor" stroke="currentColor" strokeLinejoin="round">
          <path d={MONOGRAM_A} strokeWidth={36} />
          <rect x="358" y="574" width="308" height="118" rx="59" stroke="none" />
        </g>
      ) : (
        <g fill="currentColor">
          <path d={MONOGRAM_A} />
          <rect x="372" y="588" width="280" height="90" rx="45" />
        </g>
      )}
    </svg>
  );

  if (!tile) return mark;

  return (
    <span
      className={cn(
        "inline-grid shrink-0 place-items-center rounded-[22%] bg-[#0b0d12] shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%)),inset_0_0_0_1px_var(--line-2,oklch(1_0_0/11%))]",
        className,
      )}
      aria-hidden="true"
    >
      {mark}
    </span>
  );
}

import { cn } from "@/lib/utils";

const MARK_PATH =
  "M13.6 6.2L18.4 6.2L27.6 25.8L22.6 25.8L16.0 11.2L9.4 25.8L4.4 25.8ZM14.0 20.6H18.0V25.8H14.0Z";

export function Logo({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 32 32" className={cn("shrink-0", className)} aria-hidden="true">
      <rect width="32" height="32" rx="8" className="fill-foreground/[0.06]" />
      <path d={MARK_PATH} fillRule="evenodd" className="fill-primary" />
    </svg>
  );
}

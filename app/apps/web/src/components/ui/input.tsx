import { cn } from "cn";
import type * as React from "react";

function Input({ className, type, ...props }: React.ComponentProps<"input">) {
  return (
    <input
      type={type}
      data-slot="input"
      className={cn(
        "h-9 w-full min-w-0 rounded-[var(--r-md)] border border-line-2 bg-sunk px-[var(--s2_5u)] py-[var(--s1_5u)] text-base text-fg transition-[border-color,box-shadow] duration-[var(--dur-1)] outline-none file:inline-flex file:h-6 file:border-0 file:bg-transparent file:text-sm file:font-medium file:text-fg placeholder:text-fg4 focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring/50 disabled:pointer-events-none disabled:cursor-not-allowed disabled:opacity-[var(--op-muted)] aria-invalid:border-failed aria-invalid:ring-2 aria-invalid:ring-failed/25 md:text-[length:var(--t-ui)]",
        className,
      )}
      {...props}
    />
  );
}

export { Input };

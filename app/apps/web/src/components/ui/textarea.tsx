import { cn } from "cn";
import type * as React from "react";

function Textarea({ className, ...props }: React.ComponentProps<"textarea">) {
  return (
    <textarea
      data-slot="textarea"
      className={cn(
        "flex field-sizing-content min-h-16 w-full rounded-[var(--r-md)] border border-line-2 bg-sunk px-2.5 py-2 text-base text-fg transition-[border-color,box-shadow] duration-[var(--dur-1)] outline-none placeholder:text-fg4 focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring/50 disabled:cursor-not-allowed disabled:opacity-45 aria-invalid:border-failed aria-invalid:ring-2 aria-invalid:ring-failed/25 md:text-[var(--t-ui)]",
        className,
      )}
      {...props}
    />
  );
}

export { Textarea };

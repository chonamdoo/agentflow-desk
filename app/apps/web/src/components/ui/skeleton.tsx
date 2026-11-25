import { cn } from "cn";

function Skeleton({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div data-slot="skeleton" className={cn("sk rounded-[var(--r-sm)]", className)} {...props} />
  );
}

export { Skeleton };

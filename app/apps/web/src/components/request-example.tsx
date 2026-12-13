import type { LucideIcon } from "lucide-react";
import type { ComponentPropsWithoutRef } from "react";
import { Logo } from "@/components/shell/logo";
import { cn } from "@/lib/utils";

export function RequestHeading({ title }: { title: string }) {
  return (
    <div className="request-heading">
      <Logo tile className="size-11" />
      <h2>{title}</h2>
    </div>
  );
}

export function RequestExample({
  icon: Icon,
  className,
  children,
  ...props
}: ComponentPropsWithoutRef<"button"> & { icon: LucideIcon }) {
  return (
    <button type="button" className={cn("request-example", className)} {...props}>
      <span aria-hidden="true">
        <Icon size={18} strokeWidth={1.8} />
      </span>
      <span>{children}</span>
    </button>
  );
}

import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";
import { Slot } from "radix-ui";
import type * as React from "react";

const buttonVariants = cva(
  "group/button inline-flex shrink-0 items-center justify-center rounded-[var(--r-md)] border border-transparent bg-clip-padding text-[var(--t-ui)] font-semibold whitespace-nowrap transition-[background-color,color,transform,box-shadow,border-color] duration-[var(--dur-2)] ease-[var(--e-spring)] outline-none select-none focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring/60 active:not-aria-[haspopup]:scale-[0.985] disabled:pointer-events-none disabled:opacity-36 data-[pending=true]:cursor-progress data-[pending=true]:bg-s1 data-[pending=true]:text-fg3 data-[pending=true]:shadow-[inset_0_0_0_1px_var(--line)] aria-invalid:border-failed aria-invalid:ring-2 aria-invalid:ring-failed/25 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4",
  {
    variants: {
      variant: {
        default:
          "bg-action text-action-ink shadow-[var(--lift-1)] hover:-translate-y-px hover:bg-[color-mix(in_oklch,var(--action)_90%,var(--bg))] hover:shadow-[var(--lift-2)]",
        action:
          "bg-action text-action-ink shadow-[var(--lift-1)] hover:-translate-y-px hover:bg-[color-mix(in_oklch,var(--action)_90%,var(--bg))] hover:shadow-[var(--lift-2)]",
        outline:
          "border-line-2 bg-s1 text-fg shadow-[inset_0_1px_0_var(--hl),var(--lift-1)] hover:-translate-y-px hover:bg-s2 hover:shadow-[inset_0_1px_0_var(--hl-2),var(--lift-2)] aria-expanded:bg-s2 aria-expanded:text-fg",
        secondary:
          "bg-s2 text-fg shadow-[inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line-2),var(--lift-1)] hover:-translate-y-px hover:bg-s3 hover:shadow-[inset_0_1px_0_var(--hl-2),inset_0_0_0_1px_var(--line-2),var(--lift-2)] aria-expanded:bg-s3 aria-expanded:text-fg",
        ghost:
          "bg-transparent text-fg3 shadow-none hover:bg-s2 hover:text-fg aria-expanded:bg-s2 aria-expanded:text-fg",
        destructive:
          "bg-[color-mix(in_oklch,var(--failed)_14%,transparent)] text-failed shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--failed)_38%,transparent)] hover:-translate-y-px hover:bg-[color-mix(in_oklch,var(--failed)_22%,transparent)] focus-visible:border-failed/40 focus-visible:ring-failed/30",
        danger:
          "bg-[color-mix(in_oklch,var(--failed)_14%,transparent)] text-failed shadow-[inset_0_0_0_1px_color-mix(in_oklch,var(--failed)_38%,transparent)] hover:-translate-y-px hover:bg-[color-mix(in_oklch,var(--failed)_22%,transparent)] focus-visible:border-failed/40 focus-visible:ring-failed/30",
        link: "text-fg underline-offset-4 hover:underline",
      },
      size: {
        default:
          "h-8.5 gap-1.5 px-3.5 has-data-[icon=inline-end]:pr-2.5 has-data-[icon=inline-start]:pl-2.5",
        xs: "h-6 gap-1 rounded-[var(--r-sm)] px-2 text-2xs in-data-[slot=button-group]:rounded-[var(--r-md)] has-data-[icon=inline-end]:pr-1.5 has-data-[icon=inline-start]:pl-1.5 [&_svg:not([class*='size-'])]:size-3",
        sm: "h-7 gap-1 rounded-[var(--r-sm)] px-2.5 text-2xs in-data-[slot=button-group]:rounded-[var(--r-md)] has-data-[icon=inline-end]:pr-2 has-data-[icon=inline-start]:pl-2 [&_svg:not([class*='size-'])]:size-3.5",
        lg: "h-11 gap-2 px-4.5 text-[var(--t-body)] has-data-[icon=inline-end]:pr-3.5 has-data-[icon=inline-start]:pl-3.5",
        icon: "size-8",
        "icon-xs":
          "size-6 rounded-[var(--r-sm)] in-data-[slot=button-group]:rounded-[var(--r-md)] [&_svg:not([class*='size-'])]:size-3",
        "icon-sm": "size-7 rounded-[var(--r-sm)] in-data-[slot=button-group]:rounded-[var(--r-md)]",
        "icon-lg": "size-9",
      },
    },
    defaultVariants: {
      variant: "default",
      size: "default",
    },
  },
);

function Button({
  className,
  variant = "default",
  size = "default",
  asChild = false,
  pending = false,
  ...props
}: React.ComponentProps<"button"> &
  VariantProps<typeof buttonVariants> & {
    asChild?: boolean;
    pending?: boolean;
  }) {
  const Comp = asChild ? Slot.Root : "button";

  return (
    <Comp
      data-slot="button"
      data-variant={variant}
      data-size={size}
      data-pending={pending ? "true" : undefined}
      aria-busy={pending || undefined}
      className={cn(buttonVariants({ variant, size, className }))}
      {...props}
    />
  );
}

export { Button, buttonVariants };

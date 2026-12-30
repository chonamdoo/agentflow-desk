import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "cn";
import { Slot } from "radix-ui";
import type * as React from "react";

const STYLED_BUTTON_BASE =
  "group/button inline-flex shrink-0 items-center justify-center rounded-[var(--r-button)] border border-transparent bg-clip-padding text-[length:var(--t-ui)] font-semibold whitespace-nowrap transition-[background-color,color,transform,box-shadow,border-color] duration-[var(--dur-enter)] ease-[var(--e-spring)] outline-none select-none focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] active:not-aria-[haspopup]:scale-[var(--press-scale)] disabled:pointer-events-none disabled:bg-s2 disabled:text-fg4 disabled:opacity-100 disabled:shadow-none dark:disabled:bg-s2 data-[pending=true]:cursor-progress data-[pending=true]:bg-s1 data-[pending=true]:text-fg3 data-[pending=true]:shadow-[inset_0_0_0_1px_var(--line)] aria-invalid:border-failed aria-invalid:ring-2 aria-invalid:ring-failed/25 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-[var(--sz-icon-md)]";

const NEUTRAL_BUTTON = `${STYLED_BUTTON_BASE} border-line bg-s2 text-fg shadow-none hover:-translate-y-px hover:bg-s3 hover:shadow-[var(--lift-1)] aria-expanded:bg-s3 dark:bg-s3 dark:hover:bg-[color-mix(in_oklch,var(--s3)_88%,var(--fg))] disabled:border-transparent`;

const buttonVariants = cva("", {
  variants: {
    variant: {
      default: `${STYLED_BUTTON_BASE} bg-action text-action-ink shadow-[var(--lift-1)] hover:-translate-y-px hover:bg-[color-mix(in_oklch,var(--action)_90%,var(--bg))] hover:shadow-[var(--lift-2)]`,
      action: `${STYLED_BUTTON_BASE} bg-action text-action-ink shadow-[var(--lift-1)] hover:-translate-y-px hover:bg-[color-mix(in_oklch,var(--action)_90%,var(--bg))] hover:shadow-[var(--lift-2)]`,
      outline: `${STYLED_BUTTON_BASE} border-line-2 bg-s1 text-fg shadow-[inset_0_1px_0_var(--hl),var(--lift-1)] hover:-translate-y-px hover:bg-s2 hover:shadow-[inset_0_1px_0_var(--hl-2),var(--lift-2)] aria-expanded:bg-s2 aria-expanded:text-fg`,
      field: `${STYLED_BUTTON_BASE} button-field text-fg shadow-none hover:bg-s2 aria-expanded:bg-s2`,
      secondary: NEUTRAL_BUTTON,
      ghost: `${STYLED_BUTTON_BASE} bg-transparent text-fg3 shadow-none disabled:bg-transparent dark:disabled:bg-transparent hover:bg-s2 hover:text-fg aria-expanded:bg-s2 aria-expanded:text-fg`,
      destructive: NEUTRAL_BUTTON,
      danger: NEUTRAL_BUTTON,
      tonal: `${STYLED_BUTTON_BASE} bg-clip-border bg-s2 text-fg shadow-none in-data-[surface=lift]:bg-bg hover:bg-s3 dark:bg-s3 dark:in-data-[surface=lift]:bg-s3 dark:hover:bg-[color-mix(in_oklch,var(--s3)_88%,var(--fg))] disabled:in-data-[surface=lift]:bg-s2 [&_svg]:text-fg3 [&_svg]:transition-[rotate] [&_svg]:duration-[var(--dur-1)] aria-expanded:[&_svg]:rotate-90`,
      text: `${STYLED_BUTTON_BASE} bg-transparent font-medium text-fg2 shadow-none hover:text-fg disabled:bg-transparent dark:disabled:bg-transparent`,
      link: `${STYLED_BUTTON_BASE} text-fg disabled:bg-transparent dark:disabled:bg-transparent underline-offset-4 hover:underline`,
      unstyled: "",
    },
    size: {
      default:
        "h-[var(--sz-control-md)] gap-[var(--s1_5u)] px-[var(--s3_5u)] has-data-[icon=inline-end]:pr-[var(--s2_5u)] has-data-[icon=inline-start]:pl-[var(--s2_5u)]",
      xs: "h-6 gap-[var(--s1u)] rounded-[var(--r-sm)] px-[var(--s2u)] text-2xs in-data-[slot=button-group]:rounded-[var(--r-md)] has-data-[icon=inline-end]:pr-[var(--s1_5u)] has-data-[icon=inline-start]:pl-[var(--s1_5u)] [&_svg:not([class*='size-'])]:size-[var(--sz-icon-sm)]",
      sm: "h-[var(--sz-control-sm)] gap-[var(--s1u)] rounded-[var(--r-sm)] px-[var(--s2_5u)] text-2xs in-data-[slot=button-group]:rounded-[var(--r-md)] has-data-[icon=inline-end]:pr-[var(--s2u)] has-data-[icon=inline-start]:pl-[var(--s2u)] [&_svg:not([class*='size-'])]:size-[var(--sz-icon-sm)]",
      line: "h-[calc(var(--sz-control-sm)_+_var(--s1_5u))] gap-[var(--s0_5u)] px-[calc(var(--s2_5u)-var(--border-hairline))]",
      lg: "h-[var(--sz-control-lg)] gap-[var(--s2u)] px-[var(--s5u)] text-[length:var(--t-body)] has-data-[icon=inline-end]:pr-[var(--s3_5u)] has-data-[icon=inline-start]:pl-[var(--s3_5u)]",
      icon: "size-8",
      "icon-xs":
        "size-6 rounded-[var(--r-sm)] in-data-[slot=button-group]:rounded-[var(--r-md)] [&_svg:not([class*='size-'])]:size-[var(--sz-icon-sm)]",
      "icon-sm":
        "size-[var(--sz-control-sm)] rounded-[var(--r-sm)] in-data-[slot=button-group]:rounded-[var(--r-md)]",
      "icon-lg": "size-9",
      unstyled: "",
    },
  },
  compoundVariants: [
    {
      variant: "text",
      size: ["default", "line"],
      class: "px-[calc(var(--s3u)-var(--border-hairline))]",
    },
  ],
  defaultVariants: {
    variant: "default",
    size: "default",
  },
});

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

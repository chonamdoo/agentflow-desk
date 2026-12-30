import { cn } from "cn";
import { Switch as SwitchPrimitive } from "radix-ui";
import type * as React from "react";

function Switch({
  className,
  size = "default",
  ...props
}: React.ComponentProps<typeof SwitchPrimitive.Root> & {
  size?: "sm" | "default" | "list";
}) {
  return (
    <SwitchPrimitive.Root
      data-slot="switch"
      data-size={size}
      className={cn(
        "peer group/switch relative inline-flex shrink-0 items-center justify-center rounded-full border-0 outline-none data-disabled:cursor-not-allowed data-disabled:opacity-45 pointer-coarse:min-h-[calc(var(--s8u)-var(--s1u))] pointer-coarse:min-w-[calc(var(--s8u)-var(--s1u))]",
        size === "list" && "pointer-coarse:mx-[calc(var(--s1_5u)/-2)] pointer-coarse:my-[calc(var(--s0_5u)/-2)]",
        className,
      )}
      {...props}
    >
      <span
        data-slot="switch-track"
        className="inline-flex shrink-0 items-center rounded-full border border-transparent transition-[background-color,box-shadow] duration-[var(--dur-1)] ease-[var(--e-out)] group-focus-visible/switch:border-ring group-focus-visible/switch:ring-2 group-focus-visible/switch:ring-ring/50 group-aria-invalid/switch:border-failed group-aria-invalid/switch:ring-2 group-aria-invalid/switch:ring-failed/25 group-data-[size=list]/switch:h-5.5 group-data-[size=list]/switch:w-9.5 group-data-[size=default]/switch:h-5 group-data-[size=default]/switch:w-9 group-data-[size=sm]/switch:h-3.75 group-data-[size=sm]/switch:w-6.5 group-data-[state=checked]/switch:bg-ember group-data-[state=unchecked]/switch:bg-s3 group-data-[state=unchecked]/switch:shadow-[inset_0_0_0_1px_var(--line-2)]"
      >
        <SwitchPrimitive.Thumb
          data-slot="switch-thumb"
          className="pointer-events-none block rounded-full data-unchecked:bg-s1 ring-0 dark:data-unchecked:bg-fg transition-transform duration-[var(--dur-1)] ease-[var(--e-out)] group-data-[size=list]/switch:size-4.5 group-data-[size=list]/switch:data-checked:translate-x-4.25 group-data-[size=list]/switch:data-unchecked:translate-x-px group-data-[size=default]/switch:size-4 group-data-[size=sm]/switch:size-3 group-data-[size=default]/switch:data-checked:translate-x-[calc(100%+2px)] group-data-[size=sm]/switch:data-checked:translate-x-[calc(100%)] data-checked:bg-ember-ink group-data-[size=default]/switch:data-unchecked:translate-x-px group-data-[size=sm]/switch:data-unchecked:translate-x-px"
        />
      </span>
    </SwitchPrimitive.Root>
  );
}

export { Switch };

import { cn } from "cn";
import { CheckIcon, ChevronRightIcon } from "lucide-react";
import { DropdownMenu as DropdownMenuPrimitive } from "radix-ui";
import type * as React from "react";

function DropdownMenu({ ...props }: React.ComponentProps<typeof DropdownMenuPrimitive.Root>) {
  return <DropdownMenuPrimitive.Root data-slot="dropdown-menu" {...props} />;
}

function DropdownMenuTrigger({
  ...props
}: React.ComponentProps<typeof DropdownMenuPrimitive.Trigger>) {
  return <DropdownMenuPrimitive.Trigger data-slot="dropdown-menu-trigger" {...props} />;
}

function DropdownMenuContent({
  className,
  align = "start",
  sideOffset = 4,
  collisionPadding = 8,
  ...props
}: React.ComponentProps<typeof DropdownMenuPrimitive.Content>) {
  return (
    <DropdownMenuPrimitive.Portal>
      <DropdownMenuPrimitive.Content
        data-slot="dropdown-menu-content"
        collisionPadding={collisionPadding}
        sideOffset={sideOffset}
        align={align}
        className={cn(
          "z-50 max-h-(--radix-dropdown-menu-content-available-height) w-(--radix-dropdown-menu-trigger-width) min-w-44 origin-(--radix-dropdown-menu-content-transform-origin) scroll-py-[var(--s1u)] overflow-x-hidden overflow-y-auto rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s1u)] text-fg shadow-[var(--lift-2)] duration-[var(--dur-1)] data-[side=bottom]:slide-in-from-top-2 data-[side=left]:slide-in-from-right-2 data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2 data-[state=closed]:overflow-hidden data-open:animate-in data-open:fade-in-0 data-open:zoom-in-95 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-95",
          className,
        )}
        {...props}
      />
    </DropdownMenuPrimitive.Portal>
  );
}

function DropdownMenuGroup({ ...props }: React.ComponentProps<typeof DropdownMenuPrimitive.Group>) {
  return <DropdownMenuPrimitive.Group data-slot="dropdown-menu-group" {...props} />;
}

function DropdownMenuItem({
  className,
  variant = "default",
  ...props
}: React.ComponentProps<typeof DropdownMenuPrimitive.Item> & {
  variant?: "default" | "destructive";
}) {
  return (
    <DropdownMenuPrimitive.Item
      data-slot="dropdown-menu-item"
      data-variant={variant}
      className={cn(
        "group/dropdown-menu-item relative flex min-h-[var(--sz-control-sm)] cursor-default items-center gap-[var(--s2u)] rounded-[var(--r-sm)] px-[var(--s2u)] py-[calc((var(--sz-control-sm)-var(--lh-body))/2)] text-[length:var(--t-body)] leading-[var(--lh-body)] text-[var(--fg2)] outline-hidden select-none focus:bg-[var(--s2)] focus:text-[var(--fg)] data-[variant=destructive]:text-[var(--failed)] data-[variant=destructive]:focus:bg-[color-mix(in_oklch,var(--failed)_12%,transparent)] data-[variant=destructive]:focus:text-[var(--failed)] data-disabled:pointer-events-none data-disabled:opacity-50 pointer-coarse:min-h-[var(--sz-control-lg)] [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-3.5",
        className,
      )}
      {...props}
    />
  );
}

function DropdownMenuCheckboxItem({
  className,
  children,
  checked,
  ...props
}: React.ComponentProps<typeof DropdownMenuPrimitive.CheckboxItem>) {
  return (
    <DropdownMenuPrimitive.CheckboxItem
      data-slot="dropdown-menu-checkbox-item"
      className={cn(
        "relative flex min-h-[var(--sz-control-sm)] cursor-default items-center gap-[var(--s2u)] rounded-[var(--r-sm)] py-[calc((var(--sz-control-sm)-var(--lh-body))/2)] pr-[var(--s7u)] pl-[var(--s2u)] text-[length:var(--t-body)] leading-[var(--lh-body)] text-[var(--fg2)] outline-hidden select-none focus:bg-[var(--s2)] focus:text-[var(--fg)] data-disabled:pointer-events-none data-disabled:opacity-50 pointer-coarse:min-h-[var(--sz-control-lg)] [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-3.5",
        className,
      )}
      checked={checked}
      {...props}
    >
      <span
        className="pointer-events-none absolute right-[var(--s2u)] flex items-center justify-center text-[var(--fg3)]"
        data-slot="dropdown-menu-checkbox-item-indicator"
      >
        <DropdownMenuPrimitive.ItemIndicator>
          <CheckIcon />
        </DropdownMenuPrimitive.ItemIndicator>
      </span>
      {children}
    </DropdownMenuPrimitive.CheckboxItem>
  );
}

function DropdownMenuRadioGroup({
  ...props
}: React.ComponentProps<typeof DropdownMenuPrimitive.RadioGroup>) {
  return <DropdownMenuPrimitive.RadioGroup data-slot="dropdown-menu-radio-group" {...props} />;
}

function DropdownMenuRadioItem({
  className,
  children,
  ...props
}: React.ComponentProps<typeof DropdownMenuPrimitive.RadioItem>) {
  return (
    <DropdownMenuPrimitive.RadioItem
      data-slot="dropdown-menu-radio-item"
      className={cn(
        "relative flex min-h-[var(--sz-control-sm)] cursor-default items-center gap-[var(--s2u)] rounded-[var(--r-sm)] py-[calc((var(--sz-control-sm)-var(--lh-body))/2)] pr-[var(--s7u)] pl-[var(--s2u)] text-[length:var(--t-body)] leading-[var(--lh-body)] text-[var(--fg2)] outline-hidden select-none focus:bg-[var(--s2)] focus:text-[var(--fg)] data-disabled:pointer-events-none data-disabled:opacity-50 pointer-coarse:min-h-[var(--sz-control-lg)] [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-3.5",
        className,
      )}
      {...props}
    >
      <span
        className="pointer-events-none absolute right-[var(--s2u)] flex items-center justify-center text-[var(--fg3)]"
        data-slot="dropdown-menu-radio-item-indicator"
      >
        <DropdownMenuPrimitive.ItemIndicator>
          <CheckIcon />
        </DropdownMenuPrimitive.ItemIndicator>
      </span>
      {children}
    </DropdownMenuPrimitive.RadioItem>
  );
}

function DropdownMenuSub({ ...props }: React.ComponentProps<typeof DropdownMenuPrimitive.Sub>) {
  return <DropdownMenuPrimitive.Sub data-slot="dropdown-menu-sub" {...props} />;
}

function DropdownMenuSubTrigger({
  className,
  children,
  ...props
}: React.ComponentProps<typeof DropdownMenuPrimitive.SubTrigger>) {
  return (
    <DropdownMenuPrimitive.SubTrigger
      data-slot="dropdown-menu-sub-trigger"
      className={cn(
        "flex min-h-[var(--sz-control-sm)] cursor-default items-center gap-[var(--s2u)] rounded-[var(--r-sm)] px-[var(--s2u)] py-[calc((var(--sz-control-sm)-var(--lh-body))/2)] text-[length:var(--t-body)] leading-[var(--lh-body)] text-[var(--fg2)] outline-hidden select-none focus:bg-[var(--s2)] focus:text-[var(--fg)] data-[state=open]:bg-[var(--s2)] data-[state=open]:text-[var(--fg)] pointer-coarse:min-h-[var(--sz-control-lg)]",
        className,
      )}
      {...props}
    >
      <span className="min-w-0 flex-1 truncate">{children}</span>
      <ChevronRightIcon
        className="ml-auto size-3.5 shrink-0 text-[var(--fg3)]"
        aria-hidden="true"
      />
    </DropdownMenuPrimitive.SubTrigger>
  );
}

function DropdownMenuSubContent({
  className,
  collisionPadding = 8,
  sideOffset,
  ...props
}: React.ComponentProps<typeof DropdownMenuPrimitive.SubContent>) {
  const resolvedSideOffset =
    sideOffset ?? (typeof window !== "undefined" && window.innerWidth < 440 ? -192 : undefined);
  return (
    <DropdownMenuPrimitive.Portal>
      <DropdownMenuPrimitive.SubContent
        data-slot="dropdown-menu-sub-content"
        collisionPadding={collisionPadding}
        sideOffset={resolvedSideOffset}
        className={cn(
          "z-50 max-h-(--radix-dropdown-menu-content-available-height) min-w-44 max-w-[calc(100dvw-2*var(--s2u))] origin-(--radix-dropdown-menu-content-transform-origin) overflow-x-hidden overflow-y-auto rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s1u)] text-fg shadow-[var(--lift-2)] duration-[var(--dur-1)] data-open:animate-in data-open:fade-in-0 data-open:zoom-in-95 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-95",
          className,
        )}
        {...props}
      />
    </DropdownMenuPrimitive.Portal>
  );
}

function DropdownMenuLabel({
  className,
  ...props
}: React.ComponentProps<typeof DropdownMenuPrimitive.Label>) {
  return (
    <DropdownMenuPrimitive.Label
      data-slot="dropdown-menu-label"
      className={cn(
        "px-[var(--s2u)] py-[var(--s0_5u)] text-[length:var(--t-2xs)] font-normal text-[var(--fg4)]",
        className,
      )}
      {...props}
    />
  );
}

function DropdownMenuSeparator({
  className,
  ...props
}: React.ComponentProps<typeof DropdownMenuPrimitive.Separator>) {
  return (
    <DropdownMenuPrimitive.Separator
      data-slot="dropdown-menu-separator"
      className={cn("mx-[var(--s2u)] my-[var(--s1u)] h-px bg-[var(--line)]", className)}
      {...props}
    />
  );
}

export {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
};

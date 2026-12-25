import { cn } from "cn";
import { Check, CheckIcon, ChevronRightIcon } from "lucide-react";
import { ContextMenu as ContextMenuPrimitive } from "radix-ui";
import type * as React from "react";
import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

function ContextMenu({ ...props }: React.ComponentProps<typeof ContextMenuPrimitive.Root>) {
  return <ContextMenuPrimitive.Root data-slot="context-menu" {...props} />;
}

function ContextMenuTrigger({
  className,
  ...props
}: React.ComponentProps<typeof ContextMenuPrimitive.Trigger>) {
  return (
    <ContextMenuPrimitive.Trigger
      data-slot="context-menu-trigger"
      className={cn("select-none", className)}
      {...props}
    />
  );
}

function ContextMenuGroup({ ...props }: React.ComponentProps<typeof ContextMenuPrimitive.Group>) {
  return <ContextMenuPrimitive.Group data-slot="context-menu-group" {...props} />;
}

function ContextMenuPortal({ ...props }: React.ComponentProps<typeof ContextMenuPrimitive.Portal>) {
  return <ContextMenuPrimitive.Portal data-slot="context-menu-portal" {...props} />;
}

function ContextMenuSub({ ...props }: React.ComponentProps<typeof ContextMenuPrimitive.Sub>) {
  return <ContextMenuPrimitive.Sub data-slot="context-menu-sub" {...props} />;
}

function ContextMenuRadioGroup({
  ...props
}: React.ComponentProps<typeof ContextMenuPrimitive.RadioGroup>) {
  return <ContextMenuPrimitive.RadioGroup data-slot="context-menu-radio-group" {...props} />;
}

function ContextMenuContent({
  className,
  ...props
}: React.ComponentProps<typeof ContextMenuPrimitive.Content> & {
  side?: "top" | "right" | "bottom" | "left";
}) {
  return (
    <ContextMenuPrimitive.Portal>
      <ContextMenuPrimitive.Content
        data-slot="context-menu-content"
        className={cn(
          "z-50 max-h-(--radix-context-menu-content-available-height) min-w-36 origin-(--radix-context-menu-content-transform-origin) overflow-x-hidden overflow-y-auto rounded-[var(--r-lg)] bg-s3 p-1 text-fg shadow-[var(--lift-3)] ring-1 ring-line-2 duration-[var(--dur-1)] data-[side=bottom]:slide-in-from-top-2 data-[side=left]:slide-in-from-right-2 data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2 data-open:animate-in data-open:fade-in-0 data-open:zoom-in-95 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-95",
          className,
        )}
        {...props}
      />
    </ContextMenuPrimitive.Portal>
  );
}

function ContextMenuItem({
  className,
  inset,
  variant = "default",
  ...props
}: React.ComponentProps<typeof ContextMenuPrimitive.Item> & {
  inset?: boolean;
  variant?: "default" | "destructive";
}) {
  return (
    <ContextMenuPrimitive.Item
      data-slot="context-menu-item"
      data-inset={inset}
      data-variant={variant}
      className={cn(
        "group/context-menu-item relative flex cursor-default items-center gap-1.5 rounded-md px-1.5 py-1 text-sm outline-hidden select-none focus:bg-accent focus:text-accent-foreground data-inset:pl-7 data-[variant=destructive]:text-destructive data-[variant=destructive]:focus:bg-destructive/10 data-[variant=destructive]:focus:text-destructive dark:data-[variant=destructive]:focus:bg-destructive/20 data-disabled:pointer-events-none data-disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4 focus:*:[svg]:text-accent-foreground data-[variant=destructive]:*:[svg]:text-destructive",
        className,
      )}
      {...props}
    />
  );
}

function ContextMenuSubTrigger({
  className,
  inset,
  children,
  ...props
}: React.ComponentProps<typeof ContextMenuPrimitive.SubTrigger> & {
  inset?: boolean;
}) {
  return (
    <ContextMenuPrimitive.SubTrigger
      data-slot="context-menu-sub-trigger"
      data-inset={inset}
      className={cn(
        "flex cursor-default items-center gap-1.5 rounded-md px-1.5 py-1 text-sm outline-hidden select-none focus:bg-accent focus:text-accent-foreground data-inset:pl-7 data-open:bg-accent data-open:text-accent-foreground [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4",
        className,
      )}
      {...props}
    >
      {children}
      <ChevronRightIcon className="ml-auto" />
    </ContextMenuPrimitive.SubTrigger>
  );
}

function ContextMenuSubContent({
  className,
  ...props
}: React.ComponentProps<typeof ContextMenuPrimitive.SubContent>) {
  return (
    <ContextMenuPrimitive.SubContent
      data-slot="context-menu-sub-content"
      className={cn(
        "z-50 min-w-32 origin-(--radix-context-menu-content-transform-origin) overflow-hidden rounded-lg border bg-popover p-1 text-popover-foreground shadow-lg duration-100 data-[side=bottom]:slide-in-from-top-2 data-[side=left]:slide-in-from-right-2 data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2 data-open:animate-in data-open:fade-in-0 data-open:zoom-in-95 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-95",
        className,
      )}
      {...props}
    />
  );
}

function ContextMenuCheckboxItem({
  className,
  children,
  checked,
  inset,
  ...props
}: React.ComponentProps<typeof ContextMenuPrimitive.CheckboxItem> & {
  inset?: boolean;
}) {
  return (
    <ContextMenuPrimitive.CheckboxItem
      data-slot="context-menu-checkbox-item"
      data-inset={inset}
      className={cn(
        "relative flex cursor-default items-center gap-1.5 rounded-md py-1 pr-8 pl-1.5 text-sm outline-hidden select-none focus:bg-accent focus:text-accent-foreground data-inset:pl-7 data-disabled:pointer-events-none data-disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4",
        className,
      )}
      checked={checked}
      {...props}
    >
      <span className="pointer-events-none absolute right-2">
        <ContextMenuPrimitive.ItemIndicator>
          <CheckIcon />
        </ContextMenuPrimitive.ItemIndicator>
      </span>
      {children}
    </ContextMenuPrimitive.CheckboxItem>
  );
}

function ContextMenuRadioItem({
  className,
  children,
  inset,
  ...props
}: React.ComponentProps<typeof ContextMenuPrimitive.RadioItem> & {
  inset?: boolean;
}) {
  return (
    <ContextMenuPrimitive.RadioItem
      data-slot="context-menu-radio-item"
      data-inset={inset}
      className={cn(
        "relative flex cursor-default items-center gap-1.5 rounded-md py-1 pr-8 pl-1.5 text-sm outline-hidden select-none focus:bg-accent focus:text-accent-foreground data-inset:pl-7 data-disabled:pointer-events-none data-disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4",
        className,
      )}
      {...props}
    >
      <span className="pointer-events-none absolute right-2">
        <ContextMenuPrimitive.ItemIndicator>
          <CheckIcon />
        </ContextMenuPrimitive.ItemIndicator>
      </span>
      {children}
    </ContextMenuPrimitive.RadioItem>
  );
}

function ContextMenuLabel({
  className,
  inset,
  ...props
}: React.ComponentProps<typeof ContextMenuPrimitive.Label> & {
  inset?: boolean;
}) {
  return (
    <ContextMenuPrimitive.Label
      data-slot="context-menu-label"
      data-inset={inset}
      className={cn(
        "px-1.5 py-1 text-xs font-medium text-muted-foreground data-inset:pl-7",
        className,
      )}
      {...props}
    />
  );
}

function ContextMenuSeparator({
  className,
  ...props
}: React.ComponentProps<typeof ContextMenuPrimitive.Separator>) {
  return (
    <ContextMenuPrimitive.Separator
      data-slot="context-menu-separator"
      className={cn("-mx-1 my-1 h-px bg-border", className)}
      {...props}
    />
  );
}

function ContextMenuShortcut({ className, ...props }: React.ComponentProps<"span">) {
  return (
    <span
      data-slot="context-menu-shortcut"
      className={cn(
        "ml-auto text-xs tracking-widest text-muted-foreground group-focus/context-menu-item:text-accent-foreground",
        className,
      )}
      {...props}
    />
  );
}

export interface DsContextMenuHeader {
  readonly title: string;
  readonly subtitle?: string;
}

export type DsContextMenuEntry =
  | { readonly kind: "separator" }
  | { readonly kind: "group"; readonly label: string }
  | {
      readonly kind: "item";
      readonly id: string;
      readonly label: string;
      readonly icon?: ReactNode;
      readonly shortcut?: string;
      readonly checked?: boolean;
      readonly humanOnly?: boolean;
      readonly danger?: boolean;
      readonly disabled?: boolean;
      readonly disabledReason?: string;
      readonly onSelect?: () => void;
    };

export interface DsContextMenuProps {
  readonly open: boolean;
  readonly x: number;
  readonly y: number;
  readonly header?: DsContextMenuHeader;
  readonly entries: readonly DsContextMenuEntry[];
  readonly onClose: () => void;
}

const MENU_WIDTH = 248;
const VIEWPORT_MARGIN = 8;

export function DsContextMenu({ open, x, y, header, entries, onClose }: DsContextMenuProps) {
  const menuRef = useRef<HTMLDivElement | null>(null);
  const [pos, setPos] = useState<{ left: number; top: number }>({ left: x, top: y });
  const [activeIndex, setActiveIndex] = useState<number>(-1);

  const actionableIndices = entries.reduce<number[]>((acc, entry, idx) => {
    if (entry.kind === "item" && !entry.disabled) acc.push(idx);
    return acc;
  }, []);

  useLayoutEffect(() => {
    if (!open) return;
    setActiveIndex(-1);
    const el = menuRef.current;
    const width = el?.offsetWidth || MENU_WIDTH;
    const height = el?.offsetHeight || 260;
    const vw = typeof window !== "undefined" ? window.innerWidth : 1280;
    const vh = typeof window !== "undefined" ? window.innerHeight : 800;
    const maxLeft = Math.max(VIEWPORT_MARGIN, vw - width - VIEWPORT_MARGIN);
    const maxTop = Math.max(VIEWPORT_MARGIN, vh - height - VIEWPORT_MARGIN);
    const rawLeft = x + width + VIEWPORT_MARGIN > vw ? x - width : x;
    const rawTop = y + height + VIEWPORT_MARGIN > vh ? y - height : y;
    setPos({
      left: Math.max(VIEWPORT_MARGIN, Math.min(rawLeft, maxLeft)),
      top: Math.max(VIEWPORT_MARGIN, Math.min(rawTop, maxTop)),
    });
  }, [open, x, y]);

  useEffect(() => {
    if (!open) return;
    const handlePointerDown = (event: MouseEvent) => {
      if (menuRef.current?.contains(event.target as Node)) return;
      onClose();
    };
    const handleOutsideScroll = (event: WheelEvent | TouchEvent) => {
      if (event.target instanceof Node && menuRef.current?.contains(event.target)) return;
      onClose();
    };
    const handleResize = () => onClose();
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        onClose();
        return;
      }
      if (event.key === "ArrowDown" && actionableIndices.length > 0) {
        event.preventDefault();
        setActiveIndex((prev) => {
          const curPos = actionableIndices.indexOf(prev);
          return actionableIndices[(curPos + 1) % actionableIndices.length] ?? -1;
        });
        return;
      }
      if (event.key === "ArrowUp" && actionableIndices.length > 0) {
        event.preventDefault();
        setActiveIndex((prev) => {
          const curPos = actionableIndices.indexOf(prev);
          const nextPos = curPos <= 0 ? actionableIndices.length - 1 : curPos - 1;
          return actionableIndices[nextPos] ?? -1;
        });
        return;
      }
      if (event.key === "Enter" && activeIndex >= 0) {
        const entry = entries[activeIndex];
        if (entry?.kind === "item" && !entry.disabled) {
          event.preventDefault();
          entry.onSelect?.();
          onClose();
        }
      }
    };
    window.addEventListener("mousedown", handlePointerDown, true);
    window.addEventListener("wheel", handleOutsideScroll, { capture: true, passive: true });
    window.addEventListener("touchmove", handleOutsideScroll, { capture: true, passive: true });
    window.addEventListener("resize", handleResize);
    window.addEventListener("keydown", handleKeyDown, true);
    return () => {
      window.removeEventListener("mousedown", handlePointerDown, true);
      window.removeEventListener("wheel", handleOutsideScroll, { capture: true });
      window.removeEventListener("touchmove", handleOutsideScroll, { capture: true });
      window.removeEventListener("resize", handleResize);
      window.removeEventListener("keydown", handleKeyDown, true);
    };
  }, [open, onClose, entries, actionableIndices, activeIndex]);

  if (!open || typeof document === "undefined") return null;

  let separatorCount = 0;
  let groupCount = 0;

  return createPortal(
    <div
      ref={menuRef}
      role="menu"
      data-testid="ds-context-menu"
      className="cm"
      style={{ left: `${pos.left}px`, top: `${pos.top}px` }}
      onContextMenu={(e) => e.preventDefault()}
    >
      {header && (
        <div className="cm-hd">
          <div className="n truncate">{header.title}</div>
          {header.subtitle && <div className="s truncate">{header.subtitle}</div>}
        </div>
      )}
      {entries.map((entry, idx) => {
        if (entry.kind === "separator") {
          separatorCount += 1;
          return <hr key={`sep-${separatorCount}`} className="cm-sep" />;
        }
        if (entry.kind === "group") {
          groupCount += 1;
          return (
            <div key={`grp-${entry.label}-${groupCount}`} className="cm-g">
              {entry.label}
            </div>
          );
        }
        const isCurrent = activeIndex === idx;
        return (
          <div key={entry.id}>
            <button
              type="button"
              role="menuitem"
              className="cm-i"
              disabled={entry.disabled}
              data-off={entry.disabled ? "" : undefined}
              data-danger={entry.danger ? "" : undefined}
              data-human={entry.humanOnly ? "" : undefined}
              data-cur={isCurrent ? "" : undefined}
              onMouseEnter={() => {
                if (!entry.disabled) setActiveIndex(idx);
              }}
              onClick={() => {
                if (entry.disabled) return;
                entry.onSelect?.();
                onClose();
              }}
            >
              {entry.checked !== undefined ? (
                <span className="cm-ck inline-flex items-center justify-center">
                  {entry.checked ? <Check className="size-3.5" /> : null}
                </span>
              ) : (
                entry.icon && <span className="g inline-flex items-center">{entry.icon}</span>
              )}
              <span className="t">{entry.label}</span>
              {entry.shortcut && <span className="k">{entry.shortcut}</span>}
            </button>
            {entry.disabled && entry.disabledReason && (
              <div className="cm-why">{entry.disabledReason}</div>
            )}
          </div>
        );
      })}
    </div>,
    document.body,
  );
}

export {
  ContextMenu,
  ContextMenuCheckboxItem,
  ContextMenuContent,
  ContextMenuGroup,
  ContextMenuItem,
  ContextMenuLabel,
  ContextMenuPortal,
  ContextMenuRadioGroup,
  ContextMenuRadioItem,
  ContextMenuSeparator,
  ContextMenuShortcut,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
};

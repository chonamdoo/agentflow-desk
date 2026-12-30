import { cn } from "cn";
import { Check, ChevronRight } from "lucide-react";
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

function ContextMenuContent({
  className,
  collisionPadding = 8,
  ...props
}: React.ComponentProps<typeof ContextMenuPrimitive.Content> & {
  side?: "top" | "right" | "bottom" | "left";
}) {
  return (
    <ContextMenuPrimitive.Portal>
      <ContextMenuPrimitive.Content
        data-slot="context-menu-content"
        collisionPadding={collisionPadding}
        className={cn(
          "z-50 max-h-(--radix-context-menu-content-available-height) min-w-44 origin-(--radix-context-menu-content-transform-origin) overflow-x-hidden overflow-y-auto rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s1u)] text-fg shadow-[var(--lift-2)] duration-[var(--dur-1)] data-[side=bottom]:slide-in-from-top-2 data-[side=left]:slide-in-from-right-2 data-[side=right]:slide-in-from-left-2 data-[side=top]:slide-in-from-bottom-2 data-open:animate-in data-open:fade-in-0 data-open:zoom-in-95 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-95",
          className,
        )}
        {...props}
      />
    </ContextMenuPrimitive.Portal>
  );
}

function ContextMenuItem({
  className,
  variant = "default",
  ...props
}: React.ComponentProps<typeof ContextMenuPrimitive.Item> & {
  variant?: "default" | "destructive";
}) {
  return (
    <ContextMenuPrimitive.Item
      data-slot="context-menu-item"
      data-variant={variant}
      className={cn(
        "group/context-menu-item relative flex min-h-[var(--sz-control-sm)] cursor-default items-center gap-[var(--s2u)] rounded-[var(--r-sm)] px-[var(--s2u)] py-[calc((var(--sz-control-sm)-var(--lh-body))/2)] text-[length:var(--t-body)] leading-[var(--lh-body)] text-[var(--fg2)] outline-hidden select-none focus:bg-[var(--s2)] focus:text-[var(--fg)] data-[variant=destructive]:text-[var(--failed)] data-[variant=destructive]:focus:bg-[color-mix(in_oklch,var(--failed)_12%,transparent)] data-[variant=destructive]:focus:text-[var(--failed)] data-disabled:pointer-events-none data-disabled:opacity-50 pointer-coarse:min-h-[var(--sz-control-lg)] [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-3.5",
        className,
      )}
      {...props}
    />
  );
}

function ContextMenuSub({ ...props }: React.ComponentProps<typeof ContextMenuPrimitive.Sub>) {
  return <ContextMenuPrimitive.Sub data-slot="context-menu-sub" {...props} />;
}

function ContextMenuSubTrigger({
  className,
  children,
  ...props
}: React.ComponentProps<typeof ContextMenuPrimitive.SubTrigger>) {
  return (
    <ContextMenuPrimitive.SubTrigger
      data-slot="context-menu-sub-trigger"
      className={cn(
        "flex min-h-[var(--sz-control-sm)] cursor-default items-center gap-[var(--s2u)] rounded-[var(--r-sm)] px-[var(--s2u)] py-[calc((var(--sz-control-sm)-var(--lh-body))/2)] text-[length:var(--t-body)] leading-[var(--lh-body)] text-[var(--fg2)] outline-hidden select-none focus:bg-[var(--s2)] focus:text-[var(--fg)] data-[state=open]:bg-[var(--s2)] data-[state=open]:text-[var(--fg)] pointer-coarse:min-h-[var(--sz-control-lg)]",
        className,
      )}
      {...props}
    >
      <span className="min-w-0 flex-1 truncate">{children}</span>
      <ChevronRight className="ml-auto size-3.5 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
    </ContextMenuPrimitive.SubTrigger>
  );
}

function ContextMenuSubContent({
  className,
  collisionPadding = 8,
  sideOffset,
  ...props
}: React.ComponentProps<typeof ContextMenuPrimitive.SubContent>) {
  const resolvedSideOffset =
    sideOffset ?? (typeof window !== "undefined" && window.innerWidth < 440 ? -192 : undefined);
  return (
    <ContextMenuPrimitive.Portal>
      <ContextMenuPrimitive.SubContent
        data-slot="context-menu-sub-content"
        collisionPadding={collisionPadding}
        sideOffset={resolvedSideOffset}
        className={cn(
          "z-50 max-h-(--radix-context-menu-content-available-height) min-w-44 max-w-[calc(100dvw-2*var(--s2u))] origin-(--radix-context-menu-content-transform-origin) overflow-x-hidden overflow-y-auto rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)] p-[var(--s1u)] text-fg shadow-[var(--lift-2)] duration-[var(--dur-1)] data-open:animate-in data-open:fade-in-0 data-open:zoom-in-95 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-95",
          className,
        )}
        {...props}
      />
    </ContextMenuPrimitive.Portal>
  );
}

function ContextMenuSeparator({
  className,
  ...props
}: React.ComponentProps<typeof ContextMenuPrimitive.Separator>) {
  return (
    <ContextMenuPrimitive.Separator
      data-slot="context-menu-separator"
      className={cn("mx-[var(--s2u)] my-[var(--s1u)] h-px bg-[var(--line)]", className)}
      {...props}
    />
  );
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
  readonly entries: readonly DsContextMenuEntry[];
  readonly onClose: () => void;
}

const MENU_WIDTH = 216;
const VIEWPORT_MARGIN = 8;

export function DsContextMenu({ open, x, y, entries, onClose }: DsContextMenuProps) {
  const menuRef = useRef<HTMLDivElement | null>(null);
  const returnFocusRef = useRef<HTMLElement | null>(null);
  const [pos, setPos] = useState<{ left: number; top: number }>({ left: x, top: y });
  const [activeIndex, setActiveIndex] = useState<number>(-1);

  const actionableIndices = entries.reduce<number[]>((acc, entry, idx) => {
    if (entry.kind === "item" && !entry.disabled) acc.push(idx);
    return acc;
  }, []);

  useLayoutEffect(() => {
    if (!open) return;
    if (!returnFocusRef.current && document.activeElement instanceof HTMLElement) {
      returnFocusRef.current = document.activeElement;
    }
    setActiveIndex(-1);
    const el = menuRef.current;
    const width = el?.offsetWidth || MENU_WIDTH;
    const vh = typeof window !== "undefined" ? window.innerHeight : 800;
    const height = Math.min(el?.offsetHeight || 220, Math.max(0, vh - VIEWPORT_MARGIN * 2));
    const vw = typeof window !== "undefined" ? window.innerWidth : 1280;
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
    const restoreFocus = () => {
      const target = returnFocusRef.current;
      returnFocusRef.current = null;
      if (target?.isConnected) target.focus();
    };
    const activateEntry = (entry: Extract<DsContextMenuEntry, { kind: "item" }>) => {
      const prevTarget = returnFocusRef.current;
      returnFocusRef.current = null;
      const urlBefore = typeof window !== "undefined" ? window.location.href : "";
      entry.onSelect?.();
      onClose();
      queueMicrotask(() => {
        if (
          prevTarget?.isConnected &&
          typeof window !== "undefined" &&
          window.location.href === urlBefore &&
          (document.activeElement === document.body || document.activeElement === null)
        ) {
          prevTarget.focus();
        }
      });
    };
    const handlePointerDown = (event: MouseEvent) => {
      if (menuRef.current?.contains(event.target as Node)) return;
      returnFocusRef.current = null;
      onClose();
    };
    const handleOutsideScroll = (event: WheelEvent | TouchEvent) => {
      if (event.target instanceof Node && menuRef.current?.contains(event.target)) return;
      returnFocusRef.current = null;
      onClose();
    };
    const handleResize = () => {
      returnFocusRef.current = null;
      onClose();
    };
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === "Escape") {
        event.preventDefault();
        onClose();
        restoreFocus();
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
      if ((event.key === "Enter" || event.key === " ") && activeIndex >= 0) {
        const entry = entries[activeIndex];
        if (entry?.kind === "item" && !entry.disabled) {
          event.preventDefault();
          activateEntry(entry);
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
        const isRadio = entry.checked !== undefined;
        return (
          <div key={entry.id}>
            <button
              type="button"
              role={isRadio ? "menuitemradio" : "menuitem"}
              aria-checked={isRadio ? entry.checked : undefined}
              className="cm-i"
              disabled={entry.disabled}
              data-off={entry.disabled ? "" : undefined}
              data-danger={entry.danger ? "" : undefined}
              data-human={entry.humanOnly ? "" : undefined}
              data-checked={entry.checked ? "" : undefined}
              data-cur={isCurrent ? "" : undefined}
              onMouseEnter={() => {
                if (!entry.disabled) setActiveIndex(idx);
              }}
              onClick={() => {
                if (entry.disabled) return;
                const prevTarget = returnFocusRef.current;
                returnFocusRef.current = null;
                const urlBefore = typeof window !== "undefined" ? window.location.href : "";
                entry.onSelect?.();
                onClose();
                queueMicrotask(() => {
                  if (
                    prevTarget?.isConnected &&
                    typeof window !== "undefined" &&
                    window.location.href === urlBefore &&
                    (document.activeElement === document.body || document.activeElement === null)
                  ) {
                    prevTarget.focus();
                  }
                });
              }}
            >
              <span className="t">{entry.label}</span>
              {entry.shortcut && <span className="k">{entry.shortcut}</span>}
              {entry.checked && (
                <span className="cm-ck inline-flex items-center justify-center">
                  <Check className="size-3.5" aria-hidden="true" />
                </span>
              )}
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
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
};

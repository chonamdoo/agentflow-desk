import { Ellipsis } from "lucide-react";
import {
  type ComponentType,
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactElement,
  type ReactNode,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { cn } from "@/lib/utils";

export interface RowMenuAction {
  label: string;
  hint?: string;
  children?: RowMenuAction[];
  onSelect: () => void;
  disabled?: boolean;
  variant?: "default" | "destructive";
  keepFocus?: boolean;
}

export type RowMenuEntry = RowMenuAction | "separator";

export interface RowMenuState {
  open: boolean;
  setOpen: (open: boolean) => void;
  onKeyDown: (event: KeyboardEvent) => void;
  onContextMenu: (event: MouseEvent) => void;
  onPointerDown: (event: ReactPointerEvent) => void;
  onPointerMove: (event: ReactPointerEvent) => void;
  onPointerEnd: () => void;
  keepFocus: { current: boolean };
  openerRef: { current: HTMLElement | null };
}

const LONG_PRESS_MS = 500;
const LONG_PRESS_MOVE_PX = 10;

export function useRowMenu(): RowMenuState {
  const [open, setOpen] = useState(false);
  const keyboardAt = useRef(0);
  const keepFocus = useRef(false);
  const openerRef = useRef<HTMLElement | null>(null);
  const longPressTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const longPressOrigin = useRef<{ x: number; y: number } | null>(null);
  return useMemo(() => {
    const clearLongPress = () => {
      if (longPressTimer.current !== null) {
        clearTimeout(longPressTimer.current);
        longPressTimer.current = null;
      }
      longPressOrigin.current = null;
    };
    return {
      open,
      setOpen,
      keepFocus,
      openerRef,
      onKeyDown(event: KeyboardEvent) {
        if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) return;
        event.preventDefault();
        openerRef.current =
          document.activeElement instanceof HTMLElement &&
          document.activeElement !== document.body &&
          document.activeElement !== document.documentElement
            ? document.activeElement
            : null;
        keyboardAt.current = Date.now();
        setOpen(true);
      },
      onContextMenu(event: MouseEvent) {
        clearLongPress();
        if (Date.now() - keyboardAt.current < 1000) {
          event.preventDefault();
          return;
        }
        const active = document.activeElement;
        openerRef.current =
          active instanceof HTMLElement &&
          active !== document.body &&
          active !== document.documentElement &&
          event.currentTarget.contains(active)
            ? active
            : null;
      },
      onPointerDown(event: ReactPointerEvent) {
        if (event.pointerType !== "touch") return;
        clearLongPress();
        const target = event.currentTarget instanceof HTMLElement ? event.currentTarget : null;
        longPressOrigin.current = { x: event.clientX, y: event.clientY };
        longPressTimer.current = setTimeout(() => {
          longPressTimer.current = null;
          longPressOrigin.current = null;
          openerRef.current = target;
          setOpen(true);
        }, LONG_PRESS_MS);
      },
      onPointerMove(event: ReactPointerEvent) {
        if (!longPressOrigin.current) return;
        const dx = event.clientX - longPressOrigin.current.x;
        const dy = event.clientY - longPressOrigin.current.y;
        if (Math.hypot(dx, dy) > LONG_PRESS_MOVE_PX) {
          clearLongPress();
        }
      },
      onPointerEnd() {
        clearLongPress();
      },
    };
  }, [open]);
}

type ItemComponent = ComponentType<{
  onSelect?: (event: Event) => void;
  disabled?: boolean;
  variant?: "default" | "destructive";
  className?: string;
  children?: ReactNode;
}>;

interface MenuPrimitives {
  Item: ItemComponent;
  Separator: ComponentType;
  Sub: ComponentType<{ children?: ReactNode }>;
  SubTrigger: ComponentType<{ children?: ReactNode }>;
  SubContent: ComponentType<{ children?: ReactNode }>;
}

function ActionLabel({ entry }: { entry: RowMenuAction }) {
  return entry.hint ? (
    <span className="flex min-w-0 flex-1 flex-col py-[var(--s0_5u)]">
      <span className="truncate">{entry.label}</span>
      <span className="text-[length:var(--t-2xs)] leading-tight text-[var(--fg4)]">
        {entry.hint}
      </span>
    </span>
  ) : (
    <span className="min-w-0 flex-1 truncate">{entry.label}</span>
  );
}

function Entries({
  entries,
  menu,
  primitives,
}: {
  entries: RowMenuEntry[];
  menu: RowMenuState;
  primitives: MenuPrimitives;
}) {
  const { Item, Separator, Sub, SubTrigger, SubContent } = primitives;
  let separatorIndex = 0;
  return entries.map((entry) => {
    if (entry === "separator") {
      separatorIndex += 1;
      return <Separator key={`separator-${separatorIndex}`} />;
    }
    if (entry.children?.length) {
      return (
        <Sub key={entry.label}>
          <SubTrigger>{entry.label}</SubTrigger>
          <SubContent>
            {entry.children.map((child) => (
              <Item
                key={child.label}
                disabled={child.disabled}
                variant={child.variant}
                onSelect={() => {
                  menu.keepFocus.current = Boolean(child.keepFocus);
                  child.onSelect();
                }}
              >
                <ActionLabel entry={child} />
              </Item>
            ))}
            {entry.hint && (
              <>
                <Separator />
                <div className="px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-2xs)] leading-tight text-[var(--fg4)]">
                  {entry.hint}
                </div>
              </>
            )}
          </SubContent>
        </Sub>
      );
    }
    return (
      <Item
        key={entry.label}
        disabled={entry.disabled}
        variant={entry.variant}
        onSelect={() => {
          menu.keepFocus.current = Boolean(entry.keepFocus);
          entry.onSelect();
        }}
      >
        <ActionLabel entry={entry} />
      </Item>
    );
  });
}

function closeAutoFocus(menu: RowMenuState) {
  return (event: Event) => {
    if (!menu.keepFocus.current) return;
    menu.keepFocus.current = false;
    event.preventDefault();
  };
}

const CONTEXT_PRIMITIVES: MenuPrimitives = {
  Item: ContextMenuItem,
  Separator: ContextMenuSeparator,
  Sub: ContextMenuSub,
  SubTrigger: ContextMenuSubTrigger,
  SubContent: ContextMenuSubContent,
};

const DROPDOWN_PRIMITIVES: MenuPrimitives = {
  Item: DropdownMenuItem,
  Separator: DropdownMenuSeparator,
  Sub: DropdownMenuSub,
  SubTrigger: DropdownMenuSubTrigger,
  SubContent: DropdownMenuSubContent,
};

export function RowMenu({
  menu,
  entries,
  children,
}: {
  menu: RowMenuState;
  entries: RowMenuEntry[];
  children: ReactElement;
}) {
  return (
    <ContextMenu>
      <ContextMenuTrigger
        asChild
        onKeyDown={menu.onKeyDown}
        onContextMenu={menu.onContextMenu}
        onPointerDown={menu.onPointerDown}
        onPointerMove={menu.onPointerMove}
        onPointerUp={menu.onPointerEnd}
        onPointerCancel={menu.onPointerEnd}
      >
        {children}
      </ContextMenuTrigger>
      <ContextMenuContent className="w-54" onCloseAutoFocus={closeAutoFocus(menu)}>
        <Entries entries={entries} menu={menu} primitives={CONTEXT_PRIMITIVES} />
      </ContextMenuContent>
    </ContextMenu>
  );
}

export function RowMenuButton({
  menu,
  entries,
  label,
  className,
}: {
  menu: RowMenuState;
  entries: RowMenuEntry[];
  label: string;
  className?: string;
}) {
  const triggerRef = useRef<HTMLButtonElement>(null);
  return (
    <DropdownMenu
      open={menu.open}
      onOpenChange={(nextOpen) => {
        if (nextOpen) menu.openerRef.current = triggerRef.current;
        menu.setOpen(nextOpen);
      }}
    >
      <DropdownMenuTrigger
        ref={triggerRef}
        aria-label={label}
        title="More actions"
        onPointerDown={(e) => e.stopPropagation()}
        className={cn(
          "flex size-6 shrink-0 items-center justify-center rounded-md text-muted-foreground outline-none hover:bg-sidebar-border hover:text-foreground focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)] focus-visible:outline-offset-[calc(-1*var(--border-focus))] data-[state=open]:bg-sidebar-border data-[state=open]:text-foreground",
          className,
        )}
      >
        <Ellipsis className="size-3.5" />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-54" onCloseAutoFocus={closeAutoFocus(menu)}>
        <Entries entries={entries} menu={menu} primitives={DROPDOWN_PRIMITIVES} />
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

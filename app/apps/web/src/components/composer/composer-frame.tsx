import { ArrowUp, Paperclip, Plus, SlidersHorizontal } from "lucide-react";
import { type ComponentProps, type ReactNode, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Popover, PopoverAnchor, PopoverContent } from "@/components/ui/popover";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

export function ComposerFrame({ className, ...props }: ComponentProps<"fieldset">) {
  return <fieldset data-part="input" className={cn("message-box", className)} {...props} />;
}

export function ComposerToolbar({ className, ...props }: ComponentProps<"div">) {
  return <div className={cn("message-tools", className)} {...props} />;
}

export function ComposerForm({ children, className, ...props }: ComponentProps<"form">) {
  return (
    <form className="message-dock" {...props}>
      <ComposerFrame className={className}>
        <div className="grid min-w-0 grid-cols-1 gap-[var(--s2u)]">{children}</div>
      </ComposerFrame>
    </form>
  );
}

export function ComposerAttachButton({
  "aria-label": label,
  ...props
}: Pick<ComponentProps<"button">, "aria-label" | "disabled" | "onClick"> & {
  "data-testid"?: string;
}) {
  const { t } = useI18n();
  const button = useRef<HTMLButtonElement>(null);
  const [offset, setOffset] = useState(0);
  return (
    <TooltipProvider>
      <Tooltip
        onOpenChange={(open) => {
          const target = button.current;
          const frame = target?.closest(".message-box");
          if (open && target && frame) {
            setOffset(target.getBoundingClientRect().top - frame.getBoundingClientRect().top);
          }
        }}
      >
        <TooltipTrigger asChild>
          <Button
            ref={button}
            type="button"
            variant="ghost"
            size="icon"
            className="message-attach nara-focus-inset"
            aria-label={label ?? t("composer.attachAria")}
            {...props}
          >
            <Plus aria-hidden="true" className="size-[var(--sz-icon-lg)]" />
          </Button>
        </TooltipTrigger>
        <TooltipContent side="top" align="start" sideOffset={offset}>
          {t("composer.attachTooltip")}
        </TooltipContent>
      </Tooltip>
    </TooltipProvider>
  );
}

export type ComposerToolsOverflow = {
  expanded: boolean;
  onExpandedChange: (expanded: boolean) => void;
};

export type ComposerToolsContext = {
  label: string;
  description: string;
  pctLabel: string | null;
  icon: ReactNode;
  content: ReactNode;
  onOpen?: () => void;
};

function hasExternalFocusTarget(trigger: HTMLElement | null, closingContent: EventTarget | null) {
  if (typeof document === "undefined") return false;
  const active = document.activeElement;
  if (!(active instanceof Element) || !active.isConnected) return false;
  if (active === document.body || active === document.documentElement) return false;
  if (trigger?.contains(active)) return false;
  if (closingContent instanceof Node && closingContent.contains(active)) return false;
  return true;
}

export function ComposerToolsMenu({
  onAttach,
  disabled,
  overflow,
  context,
  alwaysMenu = false,
  items,
  "data-testid": testId,
}: {
  onAttach: () => void;
  disabled?: boolean;
  overflow?: ComposerToolsOverflow;
  context?: ComposerToolsContext;
  alwaysMenu?: boolean;
  items?: ReactNode;
  "data-testid"?: string;
}) {
  const { t } = useI18n();
  const [menuOpen, setMenuOpen] = useState(false);
  const [contextOpen, setContextOpen] = useState(false);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const openingContextRef = useRef(false);
  const restoreFocusOnPopoverCloseRef = useRef(false);
  const hasContext = Boolean(context);
  const showMenu = Boolean(alwaysMenu || overflow || context || items);
  const triggerDisabled = Boolean(disabled && !hasContext && !overflow && !items);

  if (!hasContext && contextOpen) {
    setContextOpen(false);
  }
  if ((!showMenu || triggerDisabled) && menuOpen) {
    setMenuOpen(false);
  }

  if (!showMenu) {
    return <ComposerAttachButton data-testid={testId} disabled={disabled} onClick={onAttach} />;
  }

  const triggerButton = (
    <Button
      ref={triggerRef}
      type="button"
      variant="ghost"
      size="icon"
      className="message-attach nara-focus-inset"
      aria-label={t("composer.inputTools")}
      disabled={triggerDisabled}
      data-testid={testId}
    >
      <Plus aria-hidden="true" className="size-[var(--sz-icon-lg)]" />
    </Button>
  );

  const menuContent = (
    <DropdownMenuContent
      side="top"
      align="start"
      className="w-auto min-w-36"
      onCloseAutoFocus={(event) => {
        const shouldOpenContext = openingContextRef.current;
        openingContextRef.current = false;
        if (hasExternalFocusTarget(triggerRef.current, event.currentTarget)) {
          event.preventDefault();
          return;
        }
        if (shouldOpenContext && hasContext && !triggerDisabled) {
          event.preventDefault();
          setContextOpen(true);
        }
      }}
    >
      <DropdownMenuItem
        disabled={disabled}
        onSelect={() => {
          if (!disabled) onAttach();
        }}
      >
        <Paperclip aria-hidden="true" />
        {t("composer.attachAria")}
      </DropdownMenuItem>
      {items}
      {overflow ? (
        <DropdownMenuCheckboxItem
          checked={overflow.expanded}
          onCheckedChange={(checked) => overflow.onExpandedChange(Boolean(checked))}
        >
          <SlidersHorizontal aria-hidden="true" />
          {t("thread.more")}
        </DropdownMenuCheckboxItem>
      ) : null}
      {context ? (
        <>
          <DropdownMenuSeparator />
          <DropdownMenuItem
            data-composer-picker="context"
            aria-label={context.description}
            onSelect={() => {
              openingContextRef.current = true;
              context.onOpen?.();
            }}
          >
            {context.icon}
            <span>{context.label}</span>
            {context.pctLabel !== null ? (
              <span className="ml-auto text-muted-foreground tabular-nums">{context.pctLabel}</span>
            ) : null}
          </DropdownMenuItem>
        </>
      ) : null}
    </DropdownMenuContent>
  );

  return (
    <Popover
      open={hasContext && contextOpen}
      onOpenChange={(open) => {
        if (open && !hasContext) return;
        if (open) restoreFocusOnPopoverCloseRef.current = false;
        setContextOpen(open);
      }}
    >
      <DropdownMenu
        open={!triggerDisabled && menuOpen}
        onOpenChange={(open) => {
          if (triggerDisabled && open) return;
          setMenuOpen(open);
          if (open) {
            openingContextRef.current = false;
            restoreFocusOnPopoverCloseRef.current = false;
            setContextOpen(false);
          }
        }}
      >
        <PopoverAnchor asChild>
          <DropdownMenuTrigger asChild>{triggerButton}</DropdownMenuTrigger>
        </PopoverAnchor>
        {menuContent}
      </DropdownMenu>
      {context ? (
        <PopoverContent
          aria-label={context.label}
          side="top"
          align="start"
          collisionPadding={12}
          onEscapeKeyDown={() => {
            restoreFocusOnPopoverCloseRef.current = true;
          }}
          onCloseAutoFocus={(event) => {
            const shouldRestoreFocus = restoreFocusOnPopoverCloseRef.current;
            restoreFocusOnPopoverCloseRef.current = false;
            if (hasExternalFocusTarget(triggerRef.current, event.currentTarget)) {
              event.preventDefault();
              return;
            }
            if (shouldRestoreFocus) {
              event.preventDefault();
              triggerRef.current?.focus();
            }
          }}
          className="max-h-(--radix-popover-content-available-height) w-(--sz-composer-panel) max-w-(--radix-popover-content-available-width) overflow-y-auto rounded-[var(--r-xl)] bg-s1 p-(--s4u)"
        >
          {context.content}
        </PopoverContent>
      ) : null}
    </Popover>
  );
}

export function ComposerSubmitButton({
  "aria-label": label,
  className,
  icon,
  type = "button",
  ...props
}: Pick<ComponentProps<"button">, "aria-label" | "className" | "disabled" | "onClick" | "type"> & {
  icon?: ReactNode;
  "data-testid"?: string;
}) {
  const { t } = useI18n();
  return (
    <Button
      type={type}
      size="icon-sm"
      data-composer-submit=""
      className={cn(
        "nara-focus-inset rounded-full bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] transition-transform hover:scale-105 hover:bg-[var(--action-hover,var(--foreground))]/90 disabled:bg-[var(--s3)] disabled:text-[var(--fg4)] disabled:opacity-100",
        className,
      )}
      aria-label={label ?? t("role.send")}
      {...props}
    >
      {icon ?? <ArrowUp aria-hidden="true" />}
    </Button>
  );
}

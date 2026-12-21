import { ArrowUp, Plus } from "lucide-react";
import { type ComponentProps, type ReactNode, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "@/components/ui/tooltip";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

export function ComposerFrame({ className, ...props }: ComponentProps<"fieldset">) {
  return <fieldset className={cn("message-box", className)} {...props} />;
}

export function ComposerToolbar({ className, ...props }: ComponentProps<"div">) {
  return <div className={cn("message-tools", className)} {...props} />;
}

export function ComposerForm({ children, className, ...props }: ComponentProps<"form">) {
  return (
    <form className="message-dock" {...props}>
      <ComposerFrame className={className}>{children}</ComposerFrame>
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
            className="message-attach"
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
        "rounded-full bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))] transition-transform hover:scale-105 hover:bg-[var(--action-hover,var(--foreground))]/90",
        className,
      )}
      aria-label={label ?? t("role.send")}
      {...props}
    >
      {icon ?? <ArrowUp aria-hidden="true" />}
    </Button>
  );
}

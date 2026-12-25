"use client";

import { cn } from "cn";
import { XIcon } from "lucide-react";
import { type ReactNode, type RefObject, useLayoutEffect, useRef } from "react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useI18n } from "@/lib/i18n";
import { glassDialogStyle, shellMetrics } from "@/lib/shell-metrics";
import { useResolvedTheme } from "@/stores/theme";

export interface ActionSheetDialogProps {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly title: string;
  readonly description?: string;
  readonly glass?: boolean;
  readonly testId?: string;
  readonly ariaLabel?: string;
  readonly returnFocusTo?: RefObject<HTMLElement | null>;
  readonly footer?: ReactNode;
  readonly contentClassName?: string;
  readonly bodyClassName?: string;
  readonly children: ReactNode;
}

export function ActionSheetDialog({
  open,
  onOpenChange,
  title,
  description,
  glass = false,
  testId,
  ariaLabel,
  returnFocusTo,
  footer,
  contentClassName,
  bodyClassName,
  children,
}: ActionSheetDialogProps) {
  const theme = useResolvedTheme();
  const { t } = useI18n();
  const wasOpenRef = useRef(false);
  const lastFocusedRef = useRef<HTMLElement | null>(null);
  const capturedTriggerRef = useRef<HTMLElement | null>(null);

  useLayoutEffect(() => {
    const wasOpen = wasOpenRef.current;
    wasOpenRef.current = open;
    if (typeof document === "undefined") return;
    if (!open) {
      if (wasOpen) {
        const target = returnFocusTo?.current ?? capturedTriggerRef.current;
        if (target?.isConnected && document.activeElement !== target) {
          target.focus();
        }
      }
      const recordFocus = () => {
        const active = document.activeElement;
        if (active instanceof HTMLElement && active !== document.body) {
          lastFocusedRef.current = active;
        }
      };
      recordFocus();
      document.addEventListener("focusin", recordFocus);
      return () => {
        document.removeEventListener("focusin", recordFocus);
      };
    }
    if (!wasOpen) {
      const active = document.activeElement;
      const outsideActive =
        active instanceof HTMLElement &&
        active !== document.body &&
        !active.closest('[data-slot="dialog-content"]')
          ? active
          : null;
      capturedTriggerRef.current = outsideActive ?? lastFocusedRef.current;
    }
  }, [open, returnFocusTo]);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        showCloseButton={false}
        data-testid={testId}
        style={glass ? glassDialogStyle(theme) : undefined}
        overlayStyle={
          glass ? { backgroundColor: shellMetrics.glassDialog.scrim[theme] } : undefined
        }
        data-sheet-width="590"
        aria-label={ariaLabel}
        {...(description ? {} : { "aria-describedby": undefined })}
        onCloseAutoFocus={(event) => {
          const target = returnFocusTo?.current ?? capturedTriggerRef.current;
          capturedTriggerRef.current = null;
          if (target?.isConnected) {
            event.preventDefault();
            target.focus();
          }
        }}
        className={cn(
          "flex max-h-[calc(100dvh-var(--s9u))] w-[min(590px,calc(100%-var(--s7u)))] max-w-[590px] flex-col gap-0 overflow-y-auto rounded-[var(--r-xl)] border border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] p-0 text-sm text-foreground shadow-[var(--lift-3)] ring-0 sm:max-w-[590px]",
          contentClassName,
        )}
      >
        <DialogHeader className="sticky top-0 z-10 flex flex-row items-start justify-between gap-[var(--s3u)] border-b border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-[var(--s5u)] py-[var(--s3u)]">
          <div className="flex min-w-0 flex-1 flex-col gap-[var(--s1u)]">
            <DialogTitle className="text-base font-semibold tracking-[-0.01em] text-foreground">
              {title}
            </DialogTitle>
            {description ? (
              <DialogDescription className="text-xs leading-relaxed text-muted-foreground">
                {description}
              </DialogDescription>
            ) : null}
          </div>
          <DialogClose data-slot="dialog-close" asChild>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              data-testid="action-sheet-close-btn"
              className="shrink-0"
            >
              <XIcon />
              <span className="sr-only">{t("common.close")}</span>
            </Button>
          </DialogClose>
        </DialogHeader>
        <div
          className={cn(
            "flex min-h-0 flex-1 flex-col gap-[var(--s4u)] overflow-y-auto p-[var(--s5u)]",
            bodyClassName,
          )}
        >
          {children}
        </div>
        {footer ? (
          <div className="flex flex-wrap items-center justify-end gap-[var(--s2u)] border-t border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-[var(--s5u)] py-[var(--s4u)]">
            {footer}
          </div>
        ) : null}
      </DialogContent>
    </Dialog>
  );
}

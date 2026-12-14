"use client";

import { cn } from "cn";
import { type ReactNode, type RefObject, useLayoutEffect, useRef } from "react";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";

export interface ActionSheetDialogProps {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly title: string;
  readonly description?: string;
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
  testId,
  ariaLabel,
  returnFocusTo,
  footer,
  contentClassName,
  bodyClassName,
  children,
}: ActionSheetDialogProps) {
  const wasOpenRef = useRef(false);
  const capturedTriggerRef = useRef<HTMLElement | null>(null);

  if (open && !wasOpenRef.current && typeof document !== "undefined") {
    const active = document.activeElement;
    capturedTriggerRef.current =
      active instanceof HTMLElement && active !== document.body ? active : null;
  }

  useLayoutEffect(() => {
    const wasOpen = wasOpenRef.current;
    wasOpenRef.current = open;
    if (wasOpen && !open) {
      const target = returnFocusTo?.current ?? capturedTriggerRef.current;
      capturedTriggerRef.current = null;
      if (target?.isConnected && document.activeElement !== target) {
        target.focus();
      }
    }
  }, [open, returnFocusTo]);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        data-testid={testId}
        data-sheet-width="590"
        aria-label={ariaLabel}
        onCloseAutoFocus={(event) => {
          const target = returnFocusTo?.current ?? capturedTriggerRef.current;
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
        <DialogHeader className="sticky top-0 z-10 border-b border-[var(--line,var(--border))] bg-[var(--s1,var(--card))] px-[var(--s5u)] py-[var(--s3u)] pr-[var(--s8u)]">
          <DialogTitle className="text-base font-semibold tracking-[-0.01em] text-foreground">
            {title}
          </DialogTitle>
          {description ? (
            <DialogDescription className="text-xs leading-relaxed text-muted-foreground">
              {description}
            </DialogDescription>
          ) : null}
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

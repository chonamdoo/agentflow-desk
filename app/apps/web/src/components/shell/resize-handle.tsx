import {
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  useRef,
} from "react";
import { cn } from "@/lib/utils";

/**
 * A 1px divider with a wide invisible grab area. Drag to resize, double-click to reset.
 * `direction` is +1 when dragging right/down grows the panel, -1 when it shrinks it.
 */
export function ResizeHandle({
  orientation = "vertical",
  value,
  direction,
  min,
  max,
  step = 20,
  testId,
  onResize,
  onReset,
  label,
  className,
}: {
  orientation?: "vertical" | "horizontal";
  value: number;
  direction: 1 | -1;
  min?: number;
  max?: number;
  step?: number;
  testId?: string;
  onResize: (next: number) => void;
  onReset?: () => void;
  label: string;
  className?: string;
}) {
  const start = useRef<{ pos: number; value: number } | null>(null);
  const vertical = orientation === "vertical";
  const keyboardEnabled = min !== undefined && max !== undefined;
  const clamp = (next: number) => {
    if (min !== undefined && max !== undefined) {
      return Math.min(max, Math.max(min, next));
    }
    return next;
  };

  const onPointerDown = (e: ReactPointerEvent<HTMLHRElement>) => {
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    start.current = { pos: vertical ? e.clientX : e.clientY, value };
    document.body.style.cursor = vertical ? "col-resize" : "row-resize";
    document.body.style.userSelect = "none";
  };
  const onPointerMove = (e: ReactPointerEvent<HTMLHRElement>) => {
    if (!start.current) return;
    const delta = (vertical ? e.clientX : e.clientY) - start.current.pos;
    onResize(clamp(start.current.value + delta * direction));
  };
  const end = () => {
    start.current = null;
    document.body.style.cursor = "";
    document.body.style.userSelect = "";
  };
  const onKeyDown = (e: ReactKeyboardEvent<HTMLHRElement>) => {
    if (!keyboardEnabled) return;
    const deltaStep = e.shiftKey ? step * 4 : step;
    if (vertical && e.key === "ArrowLeft") {
      e.preventDefault();
      onResize(clamp(value - deltaStep * direction));
    } else if (vertical && e.key === "ArrowRight") {
      e.preventDefault();
      onResize(clamp(value + deltaStep * direction));
    } else if (!vertical && e.key === "ArrowUp") {
      e.preventDefault();
      onResize(clamp(value - deltaStep * direction));
    } else if (!vertical && e.key === "ArrowDown") {
      e.preventDefault();
      onResize(clamp(value + deltaStep * direction));
    } else if (e.key === "Home") {
      e.preventDefault();
      onResize(min);
    } else if (e.key === "End") {
      e.preventDefault();
      onResize(max);
    } else if (e.key === "Enter" && onReset) {
      e.preventDefault();
      onReset();
    }
  };

  return (
    <hr
      data-testid={testId}
      aria-orientation={vertical ? "vertical" : "horizontal"}
      aria-label={label}
      aria-valuenow={Math.round(value)}
      aria-valuemin={min !== undefined ? Math.round(min) : undefined}
      aria-valuemax={max !== undefined ? Math.round(max) : undefined}
      tabIndex={keyboardEnabled ? 0 : -1}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={end}
      onPointerCancel={end}
      onKeyDown={onKeyDown}
      onDoubleClick={onReset}
      className={cn(
        "relative z-10 shrink-0 overflow-visible border-0 bg-transparent transition-colors focus-visible:outline-none focus-visible:before:bg-primary/70",
        "before:absolute before:transition-colors hover:before:bg-primary/40 active:before:bg-primary/70 after:absolute",
        vertical
          ? "h-auto w-px cursor-col-resize before:inset-y-0 before:-left-[var(--border-focus)] before:w-0.75 after:inset-y-0 after:-left-1.5 after:w-3"
          : "h-px cursor-row-resize before:inset-x-0 before:-top-[var(--border-focus)] before:h-0.75 after:inset-x-0 after:-top-1.5 after:h-3",
        className,
      )}
    />
  );
}

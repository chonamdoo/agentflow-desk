import { type PointerEvent as ReactPointerEvent, useRef } from "react";
import { cn } from "@/lib/utils";

/**
 * A 1px divider with a wide invisible grab area. Drag to resize, double-click to reset.
 * `direction` is +1 when dragging right/down grows the panel, -1 when it shrinks it.
 */
export function ResizeHandle({
  orientation = "vertical",
  value,
  direction,
  onResize,
  onReset,
  label,
  className,
}: {
  orientation?: "vertical" | "horizontal";
  value: number;
  direction: 1 | -1;
  onResize: (next: number) => void;
  onReset?: () => void;
  label: string;
  className?: string;
}) {
  const start = useRef<{ pos: number; value: number } | null>(null);
  const vertical = orientation === "vertical";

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
    onResize(start.current.value + delta * direction);
  };
  const end = () => {
    start.current = null;
    document.body.style.cursor = "";
    document.body.style.userSelect = "";
  };

  return (
    <hr
      aria-orientation={vertical ? "vertical" : "horizontal"}
      aria-label={label}
      aria-valuenow={Math.round(value)}
      tabIndex={-1}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={end}
      onPointerCancel={end}
      onDoubleClick={onReset}
      className={cn(
        "relative z-10 shrink-0 overflow-visible border-0 bg-transparent transition-colors",
        "before:absolute before:transition-colors hover:before:bg-primary/40 active:before:bg-primary/70 after:absolute",
        vertical
          ? "h-auto w-px cursor-col-resize before:inset-y-0 before:-left-[var(--border-focus)] before:w-0.75 after:inset-y-0 after:-left-1.5 after:w-3"
          : "h-px cursor-row-resize before:inset-x-0 before:-top-[var(--border-focus)] before:h-0.75 after:inset-x-0 after:-top-1.5 after:h-3",
        className,
      )}
    />
  );
}

import { Box, LayoutGrid, type LucideIcon } from "lucide-react";
import { useId } from "react";
import { cn } from "@/lib/utils";
import type { ViewMode, ViewModeId } from "./view-mode";

const OPTIONS: { id: ViewModeId; label: string; title: string; icon: LucideIcon }[] = [
  { id: "board", label: "Board", title: "The pipeline as stages and cards", icon: LayoutGrid },
  {
    id: "floor",
    label: "Floor",
    title: "Factory floor: a 3D workshop with every agent at its station",
    icon: Box,
  },
];

/**
 * The Factory view's mode toggle (#420, #476): Board | Floor as one radio group. Arrow keys
 * move between the modes, like any radio group; only the chosen one is a Tab stop.
 */
export function ViewModeToggle({ view }: { view: ViewMode }) {
  const name = useId();
  return (
    <div
      role="radiogroup"
      aria-label="Factory view mode"
      className="inline-flex items-center rounded-md border border-border bg-muted/40 p-0.5"
      data-testid="factory-view-mode"
    >
      {OPTIONS.map((o) => {
        const on = o.id === view.mode;
        const Icon = o.icon;
        return (
          <label
            key={o.id}
            title={o.title}
            data-touch-target="true"
            data-testid={`factory-view-mode-${o.id}`}
            className={cn(
              "relative inline-flex h-7 cursor-pointer items-center gap-1.5 rounded-[var(--r-sm)] px-2 text-xs font-medium text-muted-foreground transition-colors hover:text-foreground has-focus-visible:ring-2 has-focus-visible:ring-ring [&_svg]:size-3.5",
              on && "bg-background text-foreground shadow-sm",
            )}
          >
            <input
              type="radio"
              name={name}
              checked={on}
              onChange={() => view.set(o.id)}
              className="sr-only"
            />
            <Icon aria-hidden />
            {o.label}
          </label>
        );
      })}
    </div>
  );
}

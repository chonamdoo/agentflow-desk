import { useId } from "react";
import { cn } from "@/lib/utils";
import type { StoreyFocus, StoreyTab } from "./scene/storeys";

/**
 * Floor mode's storey tabs (#476), beside the mode toggle in a dark factory: Workshop, Lookout
 * and Both, each with its agent count and an amber dot when someone there waits on a person.
 * One radio group: arrow keys move between them, and only the chosen one is a Tab stop.
 */
export function StoreyTabs({
  tabs,
  focus,
  onFocus,
}: {
  tabs: readonly StoreyTab[];
  focus: StoreyFocus;
  onFocus: (focus: StoreyFocus) => void;
}) {
  const name = useId();
  if (tabs.length === 0) return null;
  return (
    <div
      role="radiogroup"
      aria-label="Storey"
      className="inline-flex items-center rounded-md border border-border bg-muted/40 p-0.5"
      data-testid="factory-view-storeys"
    >
      {tabs.map((t) => {
        const on = t.id === focus;
        return (
          <label
            key={t.id}
            data-touch-target="true"
            data-testid={`factory-view-storey-${t.id}`}
            className={cn(
              "relative inline-flex h-7 cursor-pointer items-center gap-1.5 rounded-[var(--r-sm)] px-2 text-xs font-medium text-muted-foreground transition-colors hover:text-foreground has-focus-visible:ring-2 has-focus-visible:ring-ring",
              on && "bg-background text-foreground shadow-sm",
            )}
          >
            <input
              type="radio"
              name={name}
              checked={on}
              onChange={() => onFocus(t.id)}
              aria-label={`${t.label}: ${t.count} ${t.count === 1 ? "agent" : "agents"}${t.waiting ? ", someone waits on you" : ""}`}
              className="sr-only"
            />
            {t.label}
            <span className="rounded-full bg-muted px-1.5 text-2xs tabular-nums">{t.count}</span>
            {t.waiting && (
              <span
                aria-hidden
                className="size-1.5 rounded-full bg-status-waiting"
                data-testid="factory-view-storey-waiting"
              />
            )}
          </label>
        );
      })}
    </div>
  );
}

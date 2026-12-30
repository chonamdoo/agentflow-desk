import { AlertCircle, Info, WifiOff } from "lucide-react";
import type { ReactNode } from "react";
import { cn } from "@/lib/utils";

export type NaraNoteTone = "info" | "failed" | "offline";

export function NaraNote({
  title,
  reason,
  tone = "info",
  icon,
  count,
  iconAlign = "center",
  action,
  actionLabel,
  testId,
  onAction,
  className,
}: {
  title: string;
  reason?: ReactNode;
  tone?: NaraNoteTone;
  icon?: ReactNode;
  count?: number;
  iconAlign?: "center" | "start";
  action?: ReactNode;
  actionLabel?: string;
  testId?: string;
  onAction?: () => void;
  className?: string;
}) {
  return (
    <div
      data-part="note"
      data-tone={tone}
      data-surface="lift"
      data-testid={testId}
      role={tone === "failed" ? "alert" : "status"}
      className={cn(
        "flex items-center gap-3 rounded-[var(--r-lg)] bg-[var(--card)] p-3 pl-4 shadow-[var(--lift-1)]",
        className,
      )}
    >
      <span
        className={cn(
          "grid size-5 shrink-0 place-items-center",
          iconAlign === "start" && "self-start",
          tone === "failed" ? "text-[var(--failed)]" : "text-[var(--fg3)]",
        )}
      >
        {icon ??
          (tone === "failed" ? (
            <AlertCircle className="size-4" aria-hidden="true" />
          ) : tone === "offline" ? (
            <WifiOff className="size-4" aria-hidden="true" />
          ) : (
            <Info className="size-4" aria-hidden="true" />
          ))}
      </span>
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          <b className="truncate text-[length:var(--t-body)] font-semibold text-[var(--fg)]">
            {title}
          </b>
          {typeof count === "number" && count > 1 && (
            <span
              data-testid="nara-note-count"
              className="shrink-0 rounded-[var(--r-sm)] bg-[var(--hov)] px-1.5 py-0.5 text-[length:var(--t-2xs)] text-[var(--fg2)] tabular-nums"
            >
              {count}건
            </span>
          )}
        </div>
        {reason && (
          <div data-slot="note-reason" className="text-[length:var(--t-ui)] text-[var(--fg3)]">
            {reason}
          </div>
        )}
      </div>
      {action ??
        (actionLabel && onAction && (
          <button
            type="button"
            onClick={onAction}
            className="nara-focus-inset inline-flex min-h-9 shrink-0 items-center rounded-[var(--r-md)] bg-[var(--s3)] px-3 text-[length:var(--t-ui)] font-medium text-[var(--fg)] hover:bg-[var(--sel)] max-md:min-h-[var(--sz-control-lg)]"
          >
            {actionLabel}
          </button>
        ))}
    </div>
  );
}

import { AlertCircle, Check, ChevronRight, Loader2 } from "lucide-react";
import { type ReactNode, useState } from "react";
import { useLiveConnectionLost } from "@/lib/live-connection";
import { cn } from "@/lib/utils";

export type NaraRunState = "running" | "waiting" | "failed" | "offline" | "done";

export interface NaraRunSubtask {
  id: string;
  owner: string;
  summary: string;
  state: NaraRunState;
  conditionNote?: string;
}

export function NaraRun({
  actor,
  sentence,
  timeLabel,
  state = "running",
  doneCount,
  totalCount,
  etaLabel,
  failedCount,
  unknownCount,
  reason,
  safeToLeaveLabel,
  watchCheckedCount,
  watchPeriod,
  lastGoodTime,
  subtasks = [],
  detail,
  className,
}: {
  actor?: ReactNode;
  sentence: string;
  timeLabel: string;
  state?: NaraRunState;
  doneCount?: number;
  totalCount?: number;
  etaLabel?: string;
  failedCount?: number;
  unknownCount?: number;
  reason?: string;
  safeToLeaveLabel?: string;
  watchCheckedCount?: number;
  watchPeriod?: string;
  lastGoodTime?: string;
  subtasks?: readonly NaraRunSubtask[];
  detail?: ReactNode;
  className?: string;
}) {
  const [open, setOpen] = useState(false);
  const connectionLost = useLiveConnectionLost();
  const expandable =
    subtasks.length > 0 ||
    typeof watchCheckedCount === "number" ||
    Boolean(detail || reason || safeToLeaveLabel);
  const progress =
    typeof doneCount === "number" && typeof totalCount === "number" && totalCount > 0
      ? Math.min(100, Math.round((doneCount / totalCount) * 100))
      : null;

  return (
    <div data-part="run" data-state={state} className={cn("w-full", className)}>
      <button
        type="button"
        disabled={!expandable}
        aria-expanded={expandable ? open : undefined}
        onClick={() => setOpen((prev) => !prev)}
        className="nara-focus-inset flex min-h-9 w-full items-center gap-3 rounded-[var(--r-md)] px-1 text-left text-[var(--fg2)] hover:text-[var(--fg)] disabled:cursor-default"
      >
        <span className="grid size-5 shrink-0 place-items-center text-[var(--fg3)]">
          {state === "running" ? (
            <Loader2
              className={cn("size-4", !connectionLost && "animate-spin")}
              aria-hidden="true"
            />
          ) : state === "failed" ? (
            <AlertCircle className="size-4 text-[var(--failed)]" aria-hidden="true" />
          ) : state === "done" ? (
            <Check className="size-4 text-[var(--fg4)]" aria-hidden="true" />
          ) : (
            actor
          )}
        </span>
        <span className="flex min-w-0 flex-1 items-center gap-1.5">
          <span
            className={cn(
              "truncate text-[length:var(--t-body)]",
              state === "failed" && "text-[var(--failed)]",
            )}
          >
            {sentence}
          </span>
          {progress !== null && (
            <span className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
              {doneCount}/{totalCount}
              {etaLabel ? ` · ${etaLabel}` : ""}
            </span>
          )}
          {(failedCount ?? 0) > 0 && (
            <span
              data-testid="nara-run-failed-count"
              className="shrink-0 text-[length:var(--t-2xs)] text-[var(--failed)] tabular-nums"
            >
              실패 {failedCount}
            </span>
          )}
          {(unknownCount ?? 0) > 0 && (
            <span
              data-testid="nara-run-unknown-count"
              className="shrink-0 text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums"
            >
              결과 모름 {unknownCount}
            </span>
          )}
          {expandable && (
            <ChevronRight
              aria-hidden="true"
              className={cn(
                "size-3.5 shrink-0 text-[var(--fg4)] transition-transform duration-[var(--dur-1)]",
                open && "rotate-90",
              )}
            />
          )}
        </span>
        <time className="shrink-0 text-[length:var(--t-ui)] text-[var(--fg4)] tabular-nums">
          {timeLabel}
        </time>
      </button>
      {progress !== null && (
        <div className="mt-1 ml-8 h-1 overflow-hidden rounded-[var(--r-pill)] bg-[var(--s3)]">
          <div className="h-full bg-[var(--fg2)]" style={{ width: `${progress}%` }} />
        </div>
      )}
      {open && (
        <div className="mt-1 ml-8 space-y-1.5 pb-2 text-[length:var(--t-ui)] text-[var(--fg3)]">
          {reason && <p className="text-[var(--failed)]">{reason}</p>}
          {safeToLeaveLabel && <p>{safeToLeaveLabel}</p>}
          {typeof watchCheckedCount === "number" && (
            <p className="tabular-nums">
              확인한 건수 {watchCheckedCount}
              {watchPeriod ? ` · 기간 ${watchPeriod}` : ""}
              {lastGoodTime ? ` · 마지막 정상 ${lastGoodTime}` : ""}
            </p>
          )}
          {subtasks.map((task) => (
            <div key={task.id} className="flex items-center gap-2">
              <b className="shrink-0 font-medium text-[var(--fg2)]">{task.owner}</b>
              <span className="min-w-0 flex-1 truncate">{task.summary}</span>
              {task.conditionNote && (
                <span className="shrink-0 rounded-[var(--r-sm)] bg-[var(--hov)] px-1.5 py-0.5 text-[length:var(--t-2xs)]">
                  {task.conditionNote}
                </span>
              )}
            </div>
          ))}
          {detail}
        </div>
      )}
    </div>
  );
}

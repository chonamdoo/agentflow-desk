import type { AfRun } from "@codeden/contracts";
import { X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { cardStateBadgeClass } from "./af-card-list";

export function AfRunPanel({
  run,
  onClose,
}: {
  run: AfRun | null | undefined;
  onClose: () => void;
}) {
  if (!run) return null;

  const attempt = run.attempt;
  const lock = run.lock;
  const waiting = run.waiting;
  const cleanup = run.cleanup;

  return (
    <div
      data-testid="af-run-panel"
      className="rounded-xl border border-border bg-card/60 p-4 space-y-4 shadow-sm"
    >
      <div className="flex items-center justify-between border-b border-border/40 pb-3">
        <div className="flex items-center gap-2">
          <span className="font-mono text-sm font-semibold">Run {run.run}</span>
          <span
            className={cn(
              "inline-flex items-center rounded border px-1.5 py-0.5 text-2xs font-medium uppercase",
              cardStateBadgeClass(run.card_state),
            )}
          >
            {run.card_state}
          </span>
          {run.desired && (
            <span className="inline-flex items-center rounded bg-secondary px-1.5 py-0.5 text-3xs font-medium text-secondary-foreground">
              desired: {run.desired}
            </span>
          )}
        </div>
        <Button size="icon" variant="ghost" className="size-7" onClick={onClose}>
          <X className="size-4" />
        </Button>
      </div>

      <div className="grid grid-cols-1 md:grid-cols-2 gap-3 text-xs">
        <div>
          <span className="text-muted-foreground">워크트리 경로: </span>
          <span className="font-mono">{run.worktree || "없음"}</span>
        </div>
        {attempt && (
          <div>
            <span className="text-muted-foreground">시도(Attempt): </span>
            <span>
              {attempt.task} (#{attempt.n})
            </span>
          </div>
        )}
        {lock && (
          <div>
            <span className="text-muted-foreground">잠금(Lock): </span>
            <span>
              {lock.held ? "점유 중" : "해제됨"} {lock.pid ? `(PID: ${lock.pid})` : ""}{" "}
              {lock.verb ? `[${lock.verb}]` : ""}
            </span>
          </div>
        )}
        {waiting && waiting.kind !== "none" && (
          <div>
            <span className="text-muted-foreground">대기 사유: </span>
            <span className="font-medium text-amber-500">
              {waiting.kind}
              {waiting.retries ? ` (재시도: ${waiting.retries})` : ""}
            </span>
          </div>
        )}
      </div>

      {cleanup && (cleanup.pending?.length > 0 || cleanup.recovery?.length > 0) && (
        <div className="rounded-lg border border-border/50 bg-muted/40 p-3 space-y-2 text-xs">
          <div className="font-medium">정리(Cleanup) 상태</div>
          {cleanup.pending && cleanup.pending.length > 0 && (
            <div className="space-y-1">
              <div className="text-muted-foreground">
                대기 중인 정리 작업: {cleanup.pending.length}건
              </div>
              <ul className="list-disc list-inside space-y-0.5 text-2xs font-mono text-muted-foreground">
                {cleanup.pending
                  .map((p, i) => {
                    const text =
                      typeof p === "object" && p !== null
                        ? `${(p as { what?: string }).what || "작업"}${(p as { why?: string }).why ? ` (${(p as { why?: string }).why})` : ""}`
                        : String(p);
                    return { key: `cleanup-${i}-${text}`, text };
                  })
                  .map((item) => (
                    <li key={item.key}>{item.text}</li>
                  ))}
              </ul>
            </div>
          )}
          {cleanup.recovery && cleanup.recovery.length > 0 && (
            <div className="text-muted-foreground">복구 단계: {cleanup.recovery.join(", ")}</div>
          )}
        </div>
      )}
    </div>
  );
}

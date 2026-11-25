import type { AfRun } from "@codeden/contracts";
import { ShieldCheck, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { CardStateGlyph, cardStateBadgeClass } from "./af-card-list";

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
  const hasCleanup = Boolean(
    cleanup && (cleanup.pending?.length > 0 || cleanup.recovery?.length > 0),
  );
  const hasDiagnostics = Boolean(attempt || lock || run.scope?.grade || run.scope?.containment);

  return (
    <div
      data-testid="af-run-panel"
      className="rounded-xl border border-[color-mix(in_oklch,var(--fg,var(--foreground))_18%,transparent)] bg-[var(--s2,var(--card))] p-4 space-y-4 shadow-[var(--lift-2,inset_0_1px_0_oklch(1_0_0/9%),0_4px_12px_-2px_oklch(0_0_0/36%))]"
    >
      <div className="flex items-center justify-between border-b border-[var(--line,var(--border))] pb-3">
        <div className="flex flex-wrap items-center gap-2">
          <span className="inline-flex items-center gap-1 text-3xs font-semibold uppercase tracking-[0.07em] text-[var(--fg4,var(--muted-foreground))]">
            <ShieldCheck className="size-3.5 text-[var(--fg3,var(--muted-foreground))]" />
            권위 실행 사실
          </span>
          <span className="font-mono text-sm font-semibold text-[var(--fg,var(--foreground))]">
            Run {run.run}
          </span>
          <span
            className={cn(
              "inline-flex items-center gap-1 rounded-full border px-2 py-0.5 font-mono text-2xs font-medium uppercase tracking-[0.02em]",
              cardStateBadgeClass(run.card_state),
            )}
          >
            <CardStateGlyph state={run.card_state} />
            {run.card_state}
          </span>
          {run.desired && (
            <span className="inline-flex items-center rounded-full border border-[var(--line,var(--border))] bg-[var(--s1,var(--secondary))] px-2 py-0.5 font-mono text-3xs font-medium text-[var(--fg2,var(--secondary-foreground))]">
              desired: {run.desired}
            </span>
          )}
        </div>
        <Button size="icon" variant="ghost" className="size-7" onClick={onClose}>
          <X className="size-4" />
        </Button>
      </div>

      <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-2 rounded-lg border border-[var(--line,var(--border))] bg-[var(--s1,var(--background))]/70 px-3.5 py-2.5 text-xs">
        <dt className="text-[var(--fg4,var(--muted-foreground))]">워크트리 경로</dt>
        <dd className="truncate font-mono text-[var(--fg,var(--foreground))]">
          {run.worktree || "없음"}
        </dd>
        {waiting && waiting.kind !== "none" && (
          <>
            <dt className="text-[var(--fg4,var(--muted-foreground))]">대기 사유</dt>
            <dd className="font-mono font-medium text-[var(--needs,var(--status-waiting))]">
              {waiting.kind}
              {waiting.retries ? ` (재시도: ${waiting.retries})` : ""}
            </dd>
          </>
        )}
        {run.scope?.grade && (
          <>
            <dt className="text-[var(--fg4,var(--muted-foreground))]">scope.grade</dt>
            <dd className="font-mono text-[var(--fg,var(--foreground))]">{run.scope.grade}</dd>
          </>
        )}
      </dl>

      {hasCleanup && cleanup && (
        <div
          data-testid="af-run-cleanup"
          className="rounded-lg border border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_32%,transparent)] bg-[var(--sunk,var(--muted))]/70 p-3 space-y-2 text-xs"
        >
          <div className="flex items-center justify-between">
            <span className="font-medium text-[var(--fg,var(--foreground))]">
              정리(Cleanup) 상태
            </span>
            <span className="font-mono text-3xs text-[var(--needs,var(--status-waiting))]">
              cleanup.pending: {cleanup.pending?.length ?? 0}
            </span>
          </div>
          {cleanup.pending && cleanup.pending.length > 0 && (
            <div className="space-y-1">
              <div className="text-[var(--fg3,var(--muted-foreground))]">
                대기 중인 정리 작업: {cleanup.pending.length}건
              </div>
              <ul className="list-disc list-inside space-y-0.5 text-2xs font-mono text-[var(--fg2,var(--muted-foreground))]">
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
          {cleanup.recovery && cleanup.recovery.length > 0 ? (
            <div className="font-mono text-2xs text-[var(--fg3,var(--muted-foreground))]">
              복구 단계: {cleanup.recovery.join(", ")}
            </div>
          ) : (
            <div className="text-2xs text-[var(--fg4,var(--muted-foreground))]">
              복구 단계: 비어 있습니다. 범위 밖에서 다음 조작이 일어날 때 정리됩니다.
            </div>
          )}
        </div>
      )}

      {hasDiagnostics && (
        <details
          open
          className="rounded-lg border border-[var(--line,var(--border))] bg-[var(--sunk,var(--muted))]/50 px-3.5 py-2.5 text-xs"
        >
          <summary className="cursor-pointer select-none text-3xs font-semibold uppercase tracking-[0.06em] text-[var(--fg4,var(--muted-foreground))] hover:text-[var(--fg,var(--foreground))]">
            자세히 — 진단용
          </summary>
          <dl className="mt-2.5 grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1.5 font-mono text-2xs">
            {attempt && (
              <>
                <dt className="text-[var(--fg4,var(--muted-foreground))]">시도(Attempt)</dt>
                <dd className="text-[var(--fg2,var(--foreground))]">
                  {attempt.task} (#{attempt.n})
                </dd>
              </>
            )}
            {lock && (
              <>
                <dt className="text-[var(--fg4,var(--muted-foreground))]">잠금(Lock)</dt>
                <dd className="text-[var(--fg2,var(--foreground))]">
                  {lock.held ? "점유 중" : "해제됨"} {lock.pid ? `(PID: ${lock.pid})` : ""}{" "}
                  {lock.verb ? `[${lock.verb}]` : ""}
                </dd>
              </>
            )}
            {run.scope?.containment && (
              <>
                <dt className="text-[var(--fg4,var(--muted-foreground))]">containment</dt>
                <dd className="text-[var(--fg2,var(--foreground))]">{run.scope.containment}</dd>
              </>
            )}
          </dl>
        </details>
      )}
    </div>
  );
}

import type { AfPr, AfRun } from "@codeden/contracts";
import { ShieldCheck, X } from "lucide-react";
import { useState } from "react";
import type { QaSessionScope } from "@/components/qa/qa-helpers";
import { TaskQaTab } from "@/components/qa/task-qa-tab";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { CardStateGlyph, cardStateBadgeClass } from "./af-card-list";
import { AfRunReviewersView } from "./af-review-panel";
import { resolveAuthoritativeRunState } from "./af-run-truth";

type AfRunPanelTab = "overview" | "qa";

export function AfRunPanel({
  run,
  projectId,
  prs,
  sessionScope,
  initialTab = "overview",
  onClose,
}: {
  run: AfRun | null | undefined;
  projectId?: string;
  prs?: readonly AfPr[];
  sessionScope?: QaSessionScope | null;
  initialTab?: AfRunPanelTab;
  onClose: () => void;
}) {
  const [activeTab, setActiveTab] = useState<AfRunPanelTab>(initialTab);
  if (!run) return null;

  const authState = resolveAuthoritativeRunState(run);
  const effectiveProjectId = projectId ?? run.project ?? "";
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
      data-state={authState.displayState}
      data-run-done={authState.runDoneConfirmed ? "true" : "false"}
      className="authority space-y-4 p-4"
    >
      <div className="flex items-center justify-between border-b border-[var(--line)] pb-3">
        <div className="flex flex-wrap items-center gap-2">
          <span className="ah mb-0">
            <ShieldCheck className="size-3.5 text-[var(--fg3)]" />
            권위 실행 사실
          </span>
          <span className="font-mono text-sm font-semibold text-[var(--fg)]">Run {run.run}</span>
          <span
            data-testid="af-run-panel-state"
            className={cn(
              "inline-flex items-center gap-1 rounded-full border px-2 py-0.5 font-mono text-2xs font-medium uppercase tracking-[0.02em]",
              cardStateBadgeClass(authState.displayState),
            )}
          >
            <CardStateGlyph state={authState.displayState} />
            {authState.displayState}
          </span>
          {run.desired && (
            <span className="chip t-3xs py-0.5 font-mono">desired: {run.desired}</span>
          )}
        </div>
        <Button size="icon" variant="ghost" className="size-7" onClick={onClose}>
          <X className="size-4" />
        </Button>
      </div>

      {authState.unverifiedCompletionClaim && (
        <div
          role="status"
          data-testid="af-run-done-missing"
          className="rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--needs)_36%,transparent)] bg-[color-mix(in_oklch,var(--needs)_10%,var(--s1))] px-[var(--s3u)] py-[var(--s2u)] text-xs text-[var(--needs)]"
        >
          run.done 원장 기록이 없어 자기 보고({authState.claimedState})를 완료로 인정하지 않습니다.
        </div>
      )}

      <div className="seg" role="tablist" aria-label="작업 상세 탭" data-testid="af-run-panel-tabs">
        {(
          [
            { id: "overview", label: "개요" },
            { id: "qa", label: "QA" },
          ] as const
        ).map((tab) => {
          const selected = activeTab === tab.id;
          return (
            <button
              key={tab.id}
              type="button"
              role="tab"
              aria-selected={selected}
              data-testid={`af-run-tab-${tab.id}`}
              className={
                selected
                  ? "bg-[var(--s2)] font-semibold text-[var(--fg)] [box-shadow:inset_0_1px_0_var(--hl),inset_0_0_0_1px_var(--line)]"
                  : undefined
              }
              onClick={() => setActiveTab(tab.id)}
            >
              {tab.label}
            </button>
          );
        })}
      </div>

      {activeTab === "qa" ? (
        <TaskQaTab
          projectId={effectiveProjectId}
          afRun={run.run}
          prs={prs}
          sessionScope={sessionScope}
        />
      ) : (
        <>
          <dl className="kv rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)]/80 px-3.5 py-2.5">
            <dt>워크트리 경로</dt>
            <dd className="text-[var(--fg)]">{run.worktree || "없음"}</dd>
            {waiting && waiting.kind !== "none" && (
              <>
                <dt>대기 사유</dt>
                <dd className="font-medium text-[var(--needs)]">
                  {waiting.kind}
                  {waiting.retries ? ` (재시도: ${waiting.retries})` : ""}
                </dd>
              </>
            )}
            {run.scope?.grade && (
              <>
                <dt>scope.grade</dt>
                <dd className="text-[var(--fg)]">{run.scope.grade}</dd>
              </>
            )}
          </dl>

          <AfRunReviewersView review={run.review} />

          {hasCleanup && cleanup && (
            <div
              data-testid="af-run-cleanup"
              className="space-y-2 rounded-[var(--r-md)] border border-[color-mix(in_oklch,var(--needs)_32%,transparent)] bg-[var(--sunk)]/80 p-3 text-xs"
            >
              <div className="flex items-center justify-between">
                <span className="font-medium text-[var(--fg)]">정리(Cleanup) 상태</span>
                <span className="font-mono text-3xs text-[var(--needs)]">
                  cleanup.pending: {cleanup.pending?.length ?? 0}
                </span>
              </div>
              {cleanup.pending && cleanup.pending.length > 0 && (
                <div className="space-y-1">
                  <div className="text-[var(--fg3)]">
                    대기 중인 정리 작업: {cleanup.pending.length}건
                  </div>
                  <ul className="list-inside list-disc space-y-0.5 font-mono text-2xs text-[var(--fg2)]">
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
                <div className="font-mono text-2xs text-[var(--fg3)]">
                  복구 단계: {cleanup.recovery.join(", ")}
                </div>
              ) : (
                <div className="text-2xs text-[var(--fg4)]">
                  복구 단계: 비어 있습니다. 범위 밖에서 다음 조작이 일어날 때 정리됩니다.
                </div>
              )}
            </div>
          )}

          {hasDiagnostics && (
            <details
              open
              className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--sunk)]/60 px-3.5 py-2.5 text-xs"
            >
              <summary className="cursor-pointer select-none text-3xs font-semibold uppercase tracking-[0.06em] text-[var(--fg4)] hover:text-[var(--fg)]">
                자세히 — 진단용
              </summary>
              <dl className="kv mt-2.5">
                {attempt && (
                  <>
                    <dt>시도(Attempt)</dt>
                    <dd className="text-[var(--fg2)]">
                      {attempt.task} (#{attempt.n})
                    </dd>
                  </>
                )}
                {lock && (
                  <>
                    <dt>잠금(Lock)</dt>
                    <dd className="text-[var(--fg2)]">
                      {lock.held ? "점유 중" : "해제됨"} {lock.pid ? `(PID: ${lock.pid})` : ""}{" "}
                      {lock.verb ? `[${lock.verb}]` : ""}
                    </dd>
                  </>
                )}
                {run.scope?.containment && (
                  <>
                    <dt>containment</dt>
                    <dd className="text-[var(--fg2)]">{run.scope.containment}</dd>
                  </>
                )}
              </dl>
            </details>
          )}
        </>
      )}
    </div>
  );
}

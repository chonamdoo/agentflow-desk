import type { AfProjectState, AfRun, AfState } from "@codeden/contracts";
import { ShieldAlert, ShieldCheck } from "lucide-react";
import { cn } from "@/lib/utils";

export const BEST_EFFORT_NOTICE =
  "이 환경에서는 취소 뒤에 남는 프로세스가 없다는 것을 보증하지 않습니다. 취소는 접수되고, 새 실행은 막히고, 알려진 프로세스는 끝냅니다.";

export const ABORTING_SLOW_HEADING = "남은 프로세스가 있을 수 있다. 확인하는 법";
export const ABORTING_THRESHOLD_MS = 30_000;

export function isBestEffortGrade(grade: string | null | undefined): boolean {
  const normalized = grade?.trim().toUpperCase();
  return normalized === "C" || normalized === "D";
}

export function isBestEffortStdout(stdout: string | null | undefined): boolean {
  if (!stdout) return false;
  for (const line of stdout.split("\n")) {
    const trimmed = line.trim();
    if (!trimmed.startsWith("{")) continue;
    try {
      const parsed = JSON.parse(trimmed) as { guarantee?: unknown };
      if (parsed.guarantee === "best_effort") return true;
    } catch {}
  }
  return false;
}

export interface AfScopeHeaderInfo {
  grade: string | null;
  containment: string | null;
  timer: boolean | null;
}

export function resolveAfScopeHeader(
  afState: AfState | undefined,
  afProject: AfProjectState | undefined,
  runs: readonly AfRun[] = [],
  selectedRun?: AfRun | null,
): AfScopeHeaderInfo {
  const grade =
    afProject?.scope?.grade ??
    selectedRun?.scope?.grade ??
    runs.find((r) => r.scope?.grade)?.scope?.grade ??
    afState?.scope?.grade ??
    null;
  const containment =
    afProject?.scope?.containment ??
    selectedRun?.scope?.containment ??
    runs.find((r) => r.scope?.containment)?.scope?.containment ??
    afState?.scope?.containment ??
    null;
  const timer = afProject?.recovery?.timer ?? afState?.recovery?.timer ?? null;
  return { grade, containment, timer };
}

export function AfScopeHeaderBadge({ info }: { info: AfScopeHeaderInfo }) {
  const bestEffort = isBestEffortGrade(info.grade);
  const timerText = info.timer === true ? "on" : info.timer === false ? "off" : "미확인";
  const Icon = bestEffort ? ShieldAlert : ShieldCheck;

  return (
    <div
      data-testid="af-scope-header-badge"
      title={bestEffort ? BEST_EFFORT_NOTICE : undefined}
      className="inline-flex flex-wrap items-center gap-1.5 font-mono text-3xs font-medium"
    >
      <span
        data-testid="af-header-grade"
        data-grade={info.grade ?? ""}
        className={cn(
          "inline-flex items-center gap-1 rounded-full border px-2 py-0.5 shadow-[inset_0_1px_0_var(--hl,oklch(1_0_0/7%))]",
          bestEffort
            ? "border-[color-mix(in_oklch,var(--needs,var(--status-waiting))_40%,transparent)] bg-[color-mix(in_oklch,var(--needs,var(--status-waiting))_12%,transparent)] text-[var(--needs,var(--status-waiting))]"
            : "border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] text-[var(--fg2,var(--secondary-foreground))]",
        )}
      >
        <Icon className="size-3 shrink-0" />
        scope.grade: {info.grade ?? "미확인"}
      </span>
      <span
        data-testid="af-header-containment"
        data-containment={info.containment ?? ""}
        className="inline-flex items-center rounded-full border border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] px-2 py-0.5 text-[var(--fg3,var(--secondary-foreground))]"
      >
        containment: {info.containment ?? "미확인"}
      </span>
      <span
        data-testid="af-header-recovery-timer"
        data-recovery-timer={info.timer === null ? "" : String(info.timer)}
        className={cn(
          "inline-flex items-center rounded-full border px-2 py-0.5",
          info.timer === true
            ? "border-[color-mix(in_oklch,var(--done,var(--status-done))_34%,transparent)] bg-[color-mix(in_oklch,var(--done,var(--status-done))_12%,transparent)] text-[var(--done,var(--status-done))]"
            : "border-[var(--line,var(--border))] bg-[var(--s2,var(--secondary))] text-[var(--fg3,var(--secondary-foreground))]",
        )}
      >
        recovery.timer: {timerText}
      </span>
    </div>
  );
}

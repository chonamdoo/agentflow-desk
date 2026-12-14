import {
  type AfProjectState,
  AfProjectStateSchema,
  type AfRun,
  type AfState,
} from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { Shield, ShieldAlert, ShieldCheck } from "lucide-react";
import type { CSSProperties } from "react";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";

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
    let parsed: { guarantee?: unknown } | null = null;
    try {
      parsed = JSON.parse(trimmed) as { guarantee?: unknown };
    } catch {
      parsed = null;
    }
    if (parsed?.guarantee === "best_effort") return true;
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

const doctorFields = AfProjectStateSchema.pick({ scope: true, recovery: true });

export function useAfScopeDiagnostics(
  state: AfState | undefined,
  project: AfProjectState | undefined,
  disconnected: boolean,
) {
  const client = useClient();
  const id = project?.id;
  const grade = project?.scope?.grade;
  const root = project?.state_root ?? state?.state_root;
  const available =
    id &&
    !disconnected &&
    !state?.state_root_mismatch &&
    !project.state_root_mismatch &&
    (!state?.state_root || state.state_root === root);
  const query = useQuery({
    queryKey: ["af", "doctor", root, id, project?.path, grade, Boolean(available)],
    enabled: false,
    gcTime: 0,
    retry: false,
    queryFn: async () => {
      if (!available) return null;
      const result = await client.afOp("doctor", { argv: ["--project", id] });
      const { doctor } = JSON.parse(result.stdout);
      if (
        doctor?.project?.id !== id ||
        doctor.project.registered !== true ||
        doctor.state_root?.mismatch !== false ||
        (root && doctor.state_root.resolved !== root)
      )
        return null;
      const report = doctorFields.parse(doctor);
      if (!report.scope?.grade || !report.scope.containment || !report.recovery) return null;
      if (grade && report.scope.grade !== grade) return null;
      return report;
    },
  });
  return {
    report: available && query.isSuccess ? query.data : null,
    check: available ? query.refetch : null,
    checking: query.isFetching,
    failed: query.isError || (query.isSuccess && !query.data),
  };
}

export function AfScopeHeaderBadge({ info }: { info: AfScopeHeaderInfo }) {
  const bestEffort = isBestEffortGrade(info.grade);
  const { t } = useI18n();
  const unknown = t("project.unknown");
  const timerText =
    info.timer === null ? unknown : t(info.timer ? "project.timerOn" : "project.timerOff");
  const Icon = bestEffort ? ShieldAlert : info.grade === "A" ? ShieldCheck : Shield;

  return (
    <div
      data-testid="af-scope-header-badge"
      title={bestEffort ? BEST_EFFORT_NOTICE : undefined}
      className="inline-flex min-w-0 max-w-full flex-wrap items-center gap-1.5 font-mono text-3xs font-medium"
    >
      <span
        data-testid="af-header-grade"
        data-grade={info.grade ?? ""}
        data-tone={bestEffort ? "" : undefined}
        style={bestEffort ? ({ "--tone": "var(--needs)" } as CSSProperties) : undefined}
        className="chip t-3xs py-0.5"
      >
        <Icon className="size-3 shrink-0" />
        {t("project.scopeGrade")}: {info.grade ?? unknown}
      </span>
      <span
        data-testid="af-header-containment"
        data-containment={info.containment ?? ""}
        data-tone=""
        style={{ "--tone": "var(--idle)" } as CSSProperties}
        className="chip t-3xs py-0.5"
      >
        {t("project.containment")}: {info.containment ?? unknown}
      </span>
      <span
        data-testid="af-header-recovery-timer"
        data-recovery-timer={info.timer === null ? "" : String(info.timer)}
        data-tone={info.timer === true ? "" : undefined}
        style={info.timer === true ? ({ "--tone": "var(--done)" } as CSSProperties) : undefined}
        className="chip t-3xs py-0.5"
      >
        {t("project.recoveryTimer")}: {timerText}
      </span>
    </div>
  );
}

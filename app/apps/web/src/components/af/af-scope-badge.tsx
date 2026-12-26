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
      const result = await client.afOp("doctor", { project: id });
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

export type AfScopeStatus = "problem" | "unreadable" | "known_ok" | "unchecked";

export function classifyAfScopeStatus(
  info: AfScopeHeaderInfo,
  options: {
    hasAfState: boolean;
    disconnected: boolean;
    diagnosticsFailed: boolean;
    stateRootMismatch?: boolean;
  },
): AfScopeStatus {
  const hasProblem =
    isBestEffortGrade(info.grade) ||
    info.containment === "none" ||
    info.timer === false ||
    Boolean(options.stateRootMismatch);
  if (hasProblem) return "problem";
  if (options.disconnected || !options.hasAfState || options.diagnosticsFailed) {
    return "unreadable";
  }
  if (info.grade !== null || info.containment !== null || info.timer !== null) {
    return "known_ok";
  }
  return "unchecked";
}

export function AfScopeHeaderBadge({
  info,
  status,
  stateRootMismatch = false,
}: {
  info: AfScopeHeaderInfo;
  status?: AfScopeStatus;
  stateRootMismatch?: boolean;
}) {
  const bestEffort = isBestEffortGrade(info.grade);
  const { t } = useI18n();
  const unknown = t("project.unknown");
  const resolvedStatus: AfScopeStatus =
    status ??
    classifyAfScopeStatus(info, {
      hasAfState: true,
      disconnected: false,
      diagnosticsFailed: false,
      stateRootMismatch,
    });

  if (resolvedStatus === "unchecked") return null;

  if (resolvedStatus === "unreadable") {
    return (
      <div
        data-testid="af-scope-header-badge"
        data-scope-status="unreadable"
        role="status"
        className="inline-flex min-w-0 max-w-full flex-wrap items-center gap-[var(--s1_5u)] text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]"
      >
        <Shield className="size-3.5 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
        <span data-testid="af-scope-unreadable" className="[overflow-wrap:anywhere]">
          {t("project.scopeUnreadable")}
        </span>
      </div>
    );
  }

  const timerText =
    info.timer === null ? unknown : t(info.timer ? "project.timerOn" : "project.timerOff");
  const hasProblem = resolvedStatus === "problem";
  const Icon = hasProblem ? ShieldAlert : info.grade === "A" ? ShieldCheck : Shield;
  const showTimer = info.timer !== null || hasProblem;

  return (
    <div
      data-testid="af-scope-header-badge"
      data-scope-status={resolvedStatus}
      title={bestEffort ? BEST_EFFORT_NOTICE : undefined}
      className="inline-flex min-w-0 max-w-full flex-wrap items-center gap-x-[var(--s2u)] gap-y-[var(--s1u)] text-[length:var(--t-2xs)] font-medium"
    >
      <Icon
        className={
          hasProblem
            ? "size-3.5 shrink-0 text-[var(--needs)]"
            : "size-3.5 shrink-0 text-[var(--fg3)]"
        }
        aria-hidden="true"
      />
      {info.grade !== null && (
        <span
          data-testid="af-header-grade"
          data-grade={info.grade}
          data-tone={bestEffort ? "" : undefined}
          style={bestEffort ? ({ "--tone": "var(--needs)" } as CSSProperties) : undefined}
          className={bestEffort ? "text-[var(--needs)]" : "text-[var(--fg2)]"}
        >
          {t("project.scopeGrade")}: {info.grade}
        </span>
      )}
      {info.containment !== null && (
        <span
          data-testid="af-header-containment"
          data-containment={info.containment}
          className={info.containment === "none" ? "text-[var(--needs)]" : "text-[var(--fg3)]"}
        >
          {t("project.containment")}: {info.containment}
        </span>
      )}
      {showTimer && (
        <span
          data-testid="af-header-recovery-timer"
          data-recovery-timer={info.timer === null ? "" : String(info.timer)}
          className={info.timer === false ? "text-[var(--needs)]" : "text-[var(--fg3)]"}
        >
          {t("project.recoveryTimer")}: {timerText}
        </span>
      )}
      {stateRootMismatch && (
        <span data-testid="af-header-state-root-mismatch" className="text-[var(--needs)]">
          {t("project.scopeStateRootMismatch")}
        </span>
      )}
    </div>
  );
}

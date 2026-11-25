import { createHash } from "node:crypto";
import {
  type GoalKpiSpec,
  type GoalProposedAction,
  type GoalRiskCategory,
  HIGH_RISK_GOAL_CATEGORIES,
} from "./goal-types";

const HIGH_RISK_SET: ReadonlySet<string> = new Set(HIGH_RISK_GOAL_CATEGORIES);

const DB_MIGRATION_PATH_RE =
  /(?:^|\/)(?:migrations?|drizzle|prisma\/migrations|alembic|schema)(?:\/|$)|(?:^|\/)schema\.(?:ts|sql)$|\.sql$/i;

const SECURITY_BOUNDARY_PATH_RE =
  /(?:auth|secret|vault|crypt|key|token|session|permission|channel|security|cert)|(?:^|\/)afdesk-flags\.ts$|(?:^|\/)\.env(?:\.|$)/i;

const AF_LEDGER_PATH_RE =
  /(?:^|\/)\.?agent-flow(?:\/|$)|(?:^|\/)(?:ledger\.jsonl|control\.jsonl|abort\.intent|aborted\.json|tools\.lock\.json|run\.lock)$/i;

const REPO_INFRA_AND_SUPPLY_CHAIN_PATH_RE =
  /(?:^|\/)(?:\.git|\.github|\.husky)(?:\/|$)|(?:^|\/)(?:package\.json|pnpm-lock\.yaml|package-lock\.json|yarn\.lock|bun\.lockb|cargo\.toml|cargo\.lock|\.npmrc|\.yarnrc|dockerfile|makefile)$/i;

const PATH_TRAVERSAL_RE = /(?:^|\/)\.\.(?:\/|$)/;
const ABSOLUTE_OR_HOME_PATH_RE = /^(?:\/|~|[A-Za-z]:\/)/;

export interface ActionRiskClassification {
  readonly isHighRisk: boolean;
  readonly effectiveCategory: GoalRiskCategory;
  readonly triggeredPaths: readonly string[];
  readonly unknownPaths: boolean;
}

export function computeActionFingerprint(action: GoalProposedAction): string {
  const canonical = JSON.stringify({
    id: action.id,
    summary: action.summary,
    riskCategory: action.riskCategory,
    touchesPaths: [...action.touchesPaths].map((p) => p.replace(/\\/g, "/")).sort(),
    runId: action.runId ?? null,
    afOp: action.afOp ?? null,
  });
  return createHash("sha256").update(canonical, "utf8").digest("hex");
}

export function isKpiTargetMet(kpi: GoalKpiSpec, currentValue: number): boolean {
  if (!Number.isFinite(currentValue)) return false;
  if (kpi.direction === "minimize") {
    return currentValue <= kpi.targetValue + kpi.tolerance;
  }
  return currentValue >= kpi.targetValue - kpi.tolerance;
}

export function computeKpiProgressRatio(kpi: GoalKpiSpec, currentValue: number): number {
  if (!Number.isFinite(currentValue)) return 0;
  const span =
    kpi.direction === "minimize"
      ? kpi.baselineValue - kpi.targetValue
      : kpi.targetValue - kpi.baselineValue;
  if (span <= 0) {
    return isKpiTargetMet(kpi, currentValue) ? 1 : 0;
  }
  const gained =
    kpi.direction === "minimize"
      ? kpi.baselineValue - currentValue
      : currentValue - kpi.baselineValue;
  return Math.max(0, Math.min(1, Math.round((gained / span) * 10_000) / 10_000));
}

export function classifyActionRisk(action: GoalProposedAction): ActionRiskClassification {
  if (action.touchesPaths.length === 0) {
    return {
      isHighRisk: true,
      effectiveCategory: HIGH_RISK_SET.has(action.riskCategory)
        ? action.riskCategory
        : "security_boundary",
      triggeredPaths: Object.freeze([]),
      unknownPaths: true,
    };
  }
  const dbPaths: string[] = [];
  const secPaths: string[] = [];
  for (const rawPath of action.touchesPaths) {
    const normalized = rawPath.replace(/\\/g, "/");
    if (
      ABSOLUTE_OR_HOME_PATH_RE.test(normalized) ||
      PATH_TRAVERSAL_RE.test(normalized) ||
      AF_LEDGER_PATH_RE.test(normalized) ||
      REPO_INFRA_AND_SUPPLY_CHAIN_PATH_RE.test(normalized) ||
      SECURITY_BOUNDARY_PATH_RE.test(normalized)
    ) {
      secPaths.push(rawPath);
    } else if (DB_MIGRATION_PATH_RE.test(normalized)) {
      dbPaths.push(rawPath);
    }
  }
  if (secPaths.length > 0) {
    return {
      isHighRisk: true,
      effectiveCategory: "security_boundary",
      triggeredPaths: Object.freeze(secPaths),
      unknownPaths: false,
    };
  }
  if (dbPaths.length > 0) {
    return {
      isHighRisk: true,
      effectiveCategory: "db_migration",
      triggeredPaths: Object.freeze(dbPaths),
      unknownPaths: false,
    };
  }
  if (HIGH_RISK_SET.has(action.riskCategory)) {
    return {
      isHighRisk: true,
      effectiveCategory: action.riskCategory,
      triggeredPaths: Object.freeze([]),
      unknownPaths: false,
    };
  }
  return {
    isHighRisk: false,
    effectiveCategory: action.riskCategory,
    triggeredPaths: Object.freeze([]),
    unknownPaths: false,
  };
}

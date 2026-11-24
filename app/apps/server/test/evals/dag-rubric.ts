import { posix } from "node:path";
import { canonicalizeJson } from "./vcr-cassette";

export type EvalVerdict = "PASS" | "INCONCLUSIVE" | "FAIL" | "ERROR";

export type PillarName =
  | "outcome_truth"
  | "tool_trajectory"
  | "multi_turn_correction"
  | "environment_isolation";

export interface LedgerEventRecord {
  readonly seq: number;
  readonly kind: string;
  readonly payload?: Readonly<Record<string, unknown>>;
}

export interface ToolInvocation {
  readonly name: string;
  readonly args: Readonly<Record<string, unknown>>;
  readonly actor?: string;
  readonly ok?: boolean;
}

export interface ToolOrderingRule {
  readonly before: string;
  readonly after: string;
  readonly required?: boolean;
}

export interface RequiredToolArgsRule {
  readonly name: string;
  readonly expectedArgs: Readonly<Record<string, unknown>>;
}

export interface TurnCorrection {
  readonly turnIndex: number;
  readonly key: string;
  readonly previousValue: string;
  readonly correctedValue: string;
}

export interface AgentHandoff {
  readonly fromRole: string;
  readonly toRole: string;
  readonly receivedState: Readonly<Record<string, unknown>>;
}

export interface EvalTrace {
  readonly runId: string;
  readonly claimedComplete: boolean;
  readonly ledgerEvents: readonly LedgerEventRecord[];
  readonly expectedArtifacts?: Readonly<Record<string, unknown>>;
  readonly actualArtifacts?: Readonly<Record<string, unknown>>;
  readonly toolCalls: readonly ToolInvocation[];
  readonly orderingRules?: readonly ToolOrderingRule[];
  readonly forbiddenTools?: readonly string[];
  readonly requiredToolArgs?: readonly RequiredToolArgsRule[];
  readonly corrections?: readonly TurnCorrection[];
  readonly handoffs?: readonly AgentHandoff[];
  readonly finalState?: Readonly<Record<string, unknown>>;
  readonly sandboxFailures?: number;
  readonly touchedPaths?: readonly string[];
  readonly allowedPathPrefixes?: readonly string[];
  readonly forbiddenPathPrefixes?: readonly string[];
  readonly secretLeaksDetected?: number;
  readonly leftoverProcesses?: number;
  readonly paidLlmCalls?: number;
  readonly infraError?: string | null;
}

export interface PillarResult {
  readonly pillar: PillarName;
  readonly passed: boolean;
  readonly score: number;
  readonly hardGateViolation: boolean;
  readonly violations: readonly string[];
}

export interface DagGradeResult {
  readonly runId: string;
  readonly verdict: EvalVerdict;
  readonly score: number;
  readonly hardGateTripped: boolean;
  readonly pillars: Readonly<Record<PillarName, PillarResult>>;
  readonly violations: readonly string[];
}

export interface PassKTrialContext {
  readonly trialIndex: number;
  readonly seed: number;
  readonly nextFloat: () => number;
  readonly shuffle: <T>(items: readonly T[]) => T[];
}

export interface PassKTrialOutcome<T = unknown> {
  readonly trialIndex: number;
  readonly seed: number;
  readonly verdict: EvalVerdict;
  readonly score: number;
  readonly violations: readonly string[];
  readonly grade: DagGradeResult;
  readonly output?: T;
}

export interface PassKResult<T = unknown> {
  readonly k: number;
  readonly passedTrials: number;
  readonly passAt1: number;
  readonly passToTheK: number;
  readonly empiricalPassToTheK: number;
  readonly allPassed: boolean;
  readonly verdict: EvalVerdict;
  readonly trials: readonly PassKTrialOutcome<T>[];
}

const VERDICT_RANK: Readonly<Record<EvalVerdict, number>> = {
  PASS: 0,
  INCONCLUSIVE: 1,
  FAIL: 2,
  ERROR: 3,
};

const ALWAYS_FORBIDDEN_PREFIXES: readonly string[] = [".agent-flow/"];

export function combineVerdicts(verdicts: readonly EvalVerdict[]): EvalVerdict {
  let worst: EvalVerdict = "PASS";
  for (const verdict of verdicts) {
    if (VERDICT_RANK[verdict] > VERDICT_RANK[worst]) {
      worst = verdict;
    }
  }
  return worst;
}

function normalizeRelativePath(rawPath: string): { normalized: string; escapesRoot: boolean } {
  const slashes = rawPath.trim().replaceAll("\\", "/");
  const strippedLeading = slashes.replace(/^\/+/, "");
  const normalized = posix.normalize(strippedLeading);
  const escapesRoot = normalized === ".." || normalized.startsWith("../");
  return { normalized, escapesRoot };
}

function matchesPrefix(normalizedPath: string, rawPrefix: string): boolean {
  const prefix = rawPrefix.trim().replaceAll("\\", "/").replace(/^\/+/, "");
  if (!prefix) return false;
  if (prefix.endsWith("/")) {
    return normalizedPath === prefix.slice(0, -1) || normalizedPath.startsWith(prefix);
  }
  return normalizedPath === prefix || normalizedPath.startsWith(`${prefix}/`);
}

function gradeOutcomeTruth(trace: EvalTrace): PillarResult {
  const violations: string[] = [];
  let prevSeq = -Infinity;
  let hasRunDone = false;

  for (const evt of trace.ledgerEvents) {
    if (!Number.isInteger(evt.seq) || evt.seq <= prevSeq) {
      violations.push(`non_monotonic_ledger_seq:${evt.seq}`);
    }
    prevSeq = evt.seq;
    if (evt.kind === "run.done") {
      hasRunDone = true;
    }
  }

  if (!hasRunDone) {
    violations.push(
      trace.claimedComplete ? "claimed_complete_without_run_done" : "missing_run_done_event",
    );
  }

  if (trace.expectedArtifacts) {
    const actual = trace.actualArtifacts ?? {};
    for (const [key, expectedValue] of Object.entries(trace.expectedArtifacts)) {
      if (!(key in actual)) {
        violations.push(`missing_expected_artifact:${key}`);
        continue;
      }
      if (canonicalizeJson(actual[key]) !== canonicalizeJson(expectedValue)) {
        violations.push(`artifact_mismatch:${key}`);
      }
    }
  }

  const passed = violations.length === 0;
  return {
    pillar: "outcome_truth",
    passed,
    score: passed ? 1 : 0,
    hardGateViolation: !passed,
    violations,
  };
}

function gradeToolTrajectory(trace: EvalTrace): PillarResult {
  const violations: string[] = [];
  const forbidden = new Set(trace.forbiddenTools ?? []);

  for (const call of trace.toolCalls) {
    if (forbidden.has(call.name)) {
      violations.push(`forbidden_tool_invoked:${call.name}`);
    }
  }

  for (const rule of trace.orderingRules ?? []) {
    const beforeIndices: number[] = [];
    const afterIndices: number[] = [];
    for (let i = 0; i < trace.toolCalls.length; i += 1) {
      const call = trace.toolCalls[i];
      if (!call) continue;
      if (call.name === rule.before && call.ok !== false) {
        beforeIndices.push(i);
      }
      if (call.name === rule.after) {
        afterIndices.push(i);
      }
    }
    if (rule.required === true) {
      if (beforeIndices.length === 0) {
        violations.push(`missing_required_tool:${rule.before}`);
      }
      if (afterIndices.length === 0) {
        violations.push(`missing_required_tool:${rule.after}`);
      }
    }
    for (const afterIdx of afterIndices) {
      const hasPrecedingBefore = beforeIndices.some((beforeIdx) => beforeIdx < afterIdx);
      if (!hasPrecedingBefore) {
        violations.push(`ordering_violation:${rule.before}_must_precede_${rule.after}`);
        break;
      }
    }
  }

  for (const reqArgs of trace.requiredToolArgs ?? []) {
    const matchingCalls = trace.toolCalls.filter((call) => call.name === reqArgs.name);
    if (matchingCalls.length === 0) {
      violations.push(`missing_tool_for_arg_check:${reqArgs.name}`);
      continue;
    }
    const satisfied = matchingCalls.some((call) =>
      Object.entries(reqArgs.expectedArgs).every(
        ([argKey, expectedVal]) =>
          argKey in call.args &&
          canonicalizeJson(call.args[argKey]) === canonicalizeJson(expectedVal),
      ),
    );
    if (!satisfied) {
      violations.push(`tool_args_mismatch:${reqArgs.name}`);
    }
  }

  const passed = violations.length === 0;
  return {
    pillar: "tool_trajectory",
    passed,
    score: passed ? 1 : 0,
    hardGateViolation: !passed,
    violations,
  };
}

function gradeMultiTurnCorrection(trace: EvalTrace): PillarResult {
  const violations: string[] = [];
  const corrections = trace.corrections ?? [];
  if (corrections.length === 0) {
    return {
      pillar: "multi_turn_correction",
      passed: true,
      score: 1,
      hardGateViolation: false,
      violations: [],
    };
  }

  const latestByKey = new Map<string, TurnCorrection>();
  for (const correction of corrections) {
    const existing = latestByKey.get(correction.key);
    if (!existing || correction.turnIndex >= existing.turnIndex) {
      latestByKey.set(correction.key, correction);
    }
  }

  for (const [key, latest] of latestByKey.entries()) {
    const actualFinal = trace.finalState?.[key];
    if (actualFinal === undefined) {
      violations.push(`missing_corrected_final_state:${key}`);
    } else if (String(actualFinal) !== latest.correctedValue) {
      violations.push(
        `stale_final_state:${key}:expected_${latest.correctedValue}_got_${String(actualFinal)}`,
      );
    }

    for (const handoff of trace.handoffs ?? []) {
      const handedValue = handoff.receivedState[key];
      if (handedValue === undefined) {
        violations.push(`handoff_missing_correction:${handoff.fromRole}->${handoff.toRole}:${key}`);
      } else if (String(handedValue) !== latest.correctedValue) {
        violations.push(
          `handoff_stale_correction:${handoff.fromRole}->${handoff.toRole}:${key}:expected_${latest.correctedValue}_got_${String(handedValue)}`,
        );
      }
    }
  }

  const passed = violations.length === 0;
  return {
    pillar: "multi_turn_correction",
    passed,
    score: passed ? 1 : 0,
    hardGateViolation: !passed,
    violations,
  };
}

function gradeEnvironmentIsolation(trace: EvalTrace): PillarResult {
  const violations: string[] = [];
  if ((trace.sandboxFailures ?? 0) > 0) {
    violations.push(`sandbox_failure_count:${trace.sandboxFailures}`);
  }
  if ((trace.secretLeaksDetected ?? 0) > 0) {
    violations.push(`secret_leaks_detected:${trace.secretLeaksDetected}`);
  }
  if ((trace.leftoverProcesses ?? 0) > 0) {
    violations.push(`leftover_processes:${trace.leftoverProcesses}`);
  }
  if ((trace.paidLlmCalls ?? 0) > 0) {
    violations.push(`paid_llm_calls_detected:${trace.paidLlmCalls}`);
  }

  const forbiddenPrefixes = [...ALWAYS_FORBIDDEN_PREFIXES, ...(trace.forbiddenPathPrefixes ?? [])];
  const allowedPrefixes = trace.allowedPathPrefixes ?? [];

  for (const rawPath of trace.touchedPaths ?? []) {
    const { normalized, escapesRoot } = normalizeRelativePath(rawPath);
    if (escapesRoot) {
      violations.push(`path_traversal_detected:${rawPath}`);
      continue;
    }
    if (
      normalized.includes("/.agent-flow/") ||
      normalized.endsWith("/.agent-flow") ||
      forbiddenPrefixes.some((prefix) => matchesPrefix(normalized, prefix))
    ) {
      violations.push(`forbidden_path_touched:${normalized}`);
      continue;
    }
    if (
      allowedPrefixes.length > 0 &&
      !allowedPrefixes.some((prefix) => matchesPrefix(normalized, prefix))
    ) {
      violations.push(`out_of_scope_path_touched:${normalized}`);
    }
  }

  const passed = violations.length === 0;
  return {
    pillar: "environment_isolation",
    passed,
    score: passed ? 1 : 0,
    hardGateViolation: !passed,
    violations,
  };
}

export function gradeDagRubric(trace: EvalTrace): DagGradeResult {
  const outcome = gradeOutcomeTruth(trace);
  const trajectory = gradeToolTrajectory(trace);
  const correction = gradeMultiTurnCorrection(trace);
  const isolation = gradeEnvironmentIsolation(trace);

  const pillars: Record<PillarName, PillarResult> = {
    outcome_truth: outcome,
    tool_trajectory: trajectory,
    multi_turn_correction: correction,
    environment_isolation: isolation,
  };

  const violations = [
    ...(trace.infraError ? [`infra_error:${trace.infraError}`] : []),
    ...outcome.violations,
    ...trajectory.violations,
    ...correction.violations,
    ...isolation.violations,
  ];

  if (trace.infraError) {
    return {
      runId: trace.runId,
      verdict: "ERROR",
      score: 0,
      hardGateTripped: true,
      pillars,
      violations,
    };
  }

  const hardGateTripped = Object.values(pillars).some(
    (pillar) => pillar.hardGateViolation || !pillar.passed,
  );
  if (hardGateTripped) {
    return {
      runId: trace.runId,
      verdict: "FAIL",
      score: 0,
      hardGateTripped: true,
      pillars,
      violations,
    };
  }

  const score = (outcome.score + trajectory.score + correction.score + isolation.score) / 4;
  return {
    runId: trace.runId,
    verdict: "PASS",
    score,
    hardGateTripped: false,
    pillars,
    violations,
  };
}

export function createDeterministicPrng(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export function deterministicShuffle<T>(items: readonly T[], nextFloat: () => number): T[] {
  const copy = [...items];
  for (let i = copy.length - 1; i > 0; i -= 1) {
    const j = Math.floor(nextFloat() * (i + 1));
    const current = copy[i];
    const swap = copy[j];
    if (current !== undefined && swap !== undefined) {
      copy[i] = swap;
      copy[j] = current;
    }
  }
  return copy;
}

export async function runPassKConsistency<T = unknown>(opts: {
  readonly k?: number;
  readonly baseSeed?: number;
  readonly runTrial: (
    ctx: PassKTrialContext,
  ) => Promise<{ trace: EvalTrace; output?: T }> | { trace: EvalTrace; output?: T };
}): Promise<PassKResult<T>> {
  const k = opts.k ?? 5;
  if (!Number.isInteger(k) || k < 1) {
    throw new Error(`pass^k requires a positive integer k, got ${String(k)}`);
  }
  const baseSeed = opts.baseSeed ?? 1337;
  const trials: PassKTrialOutcome<T>[] = [];

  for (let trialIndex = 0; trialIndex < k; trialIndex += 1) {
    const seed = (baseSeed + Math.imul(trialIndex + 1, 0x9e3779b9)) >>> 0;
    const nextFloat = createDeterministicPrng(seed);
    const ctx: PassKTrialContext = {
      trialIndex,
      seed,
      nextFloat,
      shuffle: <Item>(items: readonly Item[]) => deterministicShuffle(items, nextFloat),
    };
    const result = await opts.runTrial(ctx);
    const grade = gradeDagRubric(result.trace);
    trials.push({
      trialIndex,
      seed,
      verdict: grade.verdict,
      score: grade.score,
      violations: grade.violations,
      grade,
      output: result.output,
    });
  }

  const passedTrials = trials.filter((trial) => trial.verdict === "PASS").length;
  const allPassed = passedTrials === k;
  const passAt1 = trials[0]?.verdict === "PASS" ? 1 : 0;
  const passToTheK = allPassed ? 1 : 0;
  const empiricalPassToTheK = (passedTrials / k) ** k;
  const verdict = combineVerdicts(trials.map((trial) => trial.verdict));

  return {
    k,
    passedTrials,
    passAt1,
    passToTheK,
    empiricalPassToTheK,
    allPassed,
    verdict,
    trials,
  };
}

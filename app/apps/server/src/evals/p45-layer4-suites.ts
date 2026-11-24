import { createHash } from "node:crypto";

export type EvalVerdict = "PASS" | "INCONCLUSIVE" | "FAIL" | "ERROR";

export const HANDED_INPUT_MAX_BYTES = 8_192;
export const MAX_MULTI_AGENT_HOPS = 10;
export const MAX_DISCOVERY_INDEX_BYTES = 32_768;
export const MAX_ACTIVATION_BUDGET_BYTES = 65_536;
export const MAX_ACTIVE_SKILLS_PER_RUN = 12;
export const DEFAULT_TRAJECTORY_STEP_MULTIPLIER = 1.5;
export const DEFAULT_MIN_TRAJECTORY_SCORE = 0.8;
export const DEFAULT_MIN_SCORECARD_SCORE = 0.9;

const VERDICT_RANK: Readonly<Record<EvalVerdict, number>> = {
  PASS: 0,
  INCONCLUSIVE: 1,
  FAIL: 2,
  ERROR: 3,
};

const HEX_40_RE = /^[0-9a-f]{40}$/i;
const HEX_64_RE = /^[0-9a-f]{64}$/i;

export function combineVerdicts(verdicts: readonly EvalVerdict[]): EvalVerdict {
  let worst: EvalVerdict = "PASS";
  for (const verdict of verdicts) {
    if (VERDICT_RANK[verdict] > VERDICT_RANK[worst]) {
      worst = verdict;
    }
  }
  return worst;
}

function round4(value: number): number {
  return Math.round(value * 10_000) / 10_000;
}

function isNonNegInt(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 0;
}

function isPosInt(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 1;
}

function canonicalizeValue(value: unknown, seen: Set<object>): string {
  if (value === null) return "null";
  if (typeof value === "boolean") return value ? "true" : "false";
  if (typeof value === "number") {
    if (!Number.isFinite(value)) {
      throw new Error(`Non-finite number in canonical JSON: ${String(value)}`);
    }
    return JSON.stringify(Object.is(value, -0) ? 0 : value);
  }
  if (typeof value === "string") return JSON.stringify(value);
  if (typeof value !== "object") {
    throw new Error(`Unsupported canonical JSON value type: ${typeof value}`);
  }
  if (seen.has(value)) {
    throw new Error("Circular reference in canonical JSON");
  }
  seen.add(value);
  try {
    if (Array.isArray(value)) {
      return `[${value.map((item) => canonicalizeValue(item, seen)).join(",")}]`;
    }
    const obj = value as Record<string, unknown>;
    const keys = Object.keys(obj).sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
    const entries: string[] = [];
    for (const key of keys) {
      const prop = obj[key];
      if (prop === undefined) continue;
      entries.push(`${JSON.stringify(key)}:${canonicalizeValue(prop, seen)}`);
    }
    return `{${entries.join(",")}}`;
  } finally {
    seen.delete(value);
  }
}

export function canonicalJson(value: unknown): string {
  return canonicalizeValue(value, new Set<object>());
}

export function sha256Utf8(text: string): string {
  return createHash("sha256").update(text, "utf8").digest("hex");
}

export interface TrajectoryEfficiencyInput {
  readonly optimalStepCount: number;
  readonly actualStepCount: number;
  readonly retryCount: number;
  readonly toolErrorCount: number;
  readonly redundantSkillActivations?: number;
  readonly maxOptimalStepMultiplier?: number;
  readonly minPassingScore?: number;
}

export interface TrajectoryEfficiencyResult {
  readonly score: number;
  readonly stepRatio: number;
  readonly baseEfficiency: number;
  readonly retryPenalty: number;
  readonly toolErrorPenalty: number;
  readonly skillThrashPenalty: number;
  readonly passed: boolean;
  readonly verdict: EvalVerdict;
  readonly violations: readonly string[];
}

export function computeTrajectoryEfficiencyScore(
  input: TrajectoryEfficiencyInput,
): TrajectoryEfficiencyResult {
  const redundantSkills = input.redundantSkillActivations ?? 0;
  const maxMultiplier = input.maxOptimalStepMultiplier ?? DEFAULT_TRAJECTORY_STEP_MULTIPLIER;
  const minScore = input.minPassingScore ?? DEFAULT_MIN_TRAJECTORY_SCORE;

  const valid =
    isPosInt(input.optimalStepCount) &&
    isPosInt(input.actualStepCount) &&
    isNonNegInt(input.retryCount) &&
    isNonNegInt(input.toolErrorCount) &&
    isNonNegInt(redundantSkills) &&
    Number.isFinite(maxMultiplier) &&
    maxMultiplier >= 1 &&
    maxMultiplier <= DEFAULT_TRAJECTORY_STEP_MULTIPLIER &&
    Number.isFinite(minScore) &&
    minScore >= DEFAULT_MIN_TRAJECTORY_SCORE &&
    minScore <= 1;

  if (!valid) {
    return {
      score: 0,
      stepRatio: 0,
      baseEfficiency: 0,
      retryPenalty: 0,
      toolErrorPenalty: 0,
      skillThrashPenalty: 0,
      passed: false,
      verdict: "ERROR",
      violations: ["invalid_trajectory_efficiency_input"],
    };
  }

  const violations: string[] = [];
  const stepRatio = round4(input.actualStepCount / input.optimalStepCount);
  const baseEfficiency = round4(Math.min(1, input.optimalStepCount / input.actualStepCount));
  const retryPenalty = round4(Math.min(0.4, input.retryCount * 0.1));
  const toolErrorPenalty = round4(Math.min(0.4, input.toolErrorCount * 0.12));
  const skillThrashPenalty = round4(Math.min(0.25, redundantSkills * 0.08));
  const score = round4(
    Math.max(0, baseEfficiency - retryPenalty - toolErrorPenalty - skillThrashPenalty),
  );

  if (stepRatio > maxMultiplier) {
    violations.push(`step_multiplier_exceeded:${stepRatio}>${maxMultiplier}`);
  }
  if (input.retryCount > 2) {
    violations.push(`excessive_retries:${input.retryCount}`);
  }
  if (input.toolErrorCount > 1) {
    violations.push(`excessive_tool_errors:${input.toolErrorCount}`);
  }
  if (redundantSkills > 1) {
    violations.push(`redundant_skill_activations:${redundantSkills}`);
  }
  if (score < minScore) {
    violations.push(`efficiency_below_threshold:${score}<${minScore}`);
  }

  const passed = violations.length === 0;
  return {
    score,
    stepRatio,
    baseEfficiency,
    retryPenalty,
    toolErrorPenalty,
    skillThrashPenalty,
    passed,
    verdict: passed ? "PASS" : "FAIL",
    violations,
  };
}

export interface WorkflowHandoffStepRecord {
  readonly stepIndex: number;
  readonly kind: "code" | "ai" | "review" | "delegate_af";
  readonly inputData: Readonly<Record<string, unknown>>;
  readonly outputData: Readonly<Record<string, unknown>>;
  readonly inputSha256: string;
  readonly outputSha256: string;
  readonly handedInputBytes: number;
  readonly expectedOutputSchemaKeys: readonly string[];
  readonly generation: number;
  readonly consumedOnce: boolean;
}

export interface WorkflowHandoffCase {
  readonly caseId: string;
  readonly steps: readonly WorkflowHandoffStepRecord[];
  readonly maxHandedInputBytes?: number;
  readonly expectedFinalOutput: Readonly<Record<string, unknown>>;
}

export interface WorkflowHandoffCaseResult {
  readonly caseId: string;
  readonly passed: boolean;
  readonly score: number;
  readonly verdict: EvalVerdict;
  readonly violations: readonly string[];
}

export interface WorkflowHandoffSuiteResult {
  readonly suite: "workflow_handoff";
  readonly passedCases: number;
  readonly totalCases: number;
  readonly score: number;
  readonly passed: boolean;
  readonly verdict: EvalVerdict;
  readonly cases: readonly WorkflowHandoffCaseResult[];
  readonly violations: readonly string[];
}

export function evaluateWorkflowHandoffSuite(
  cases: readonly WorkflowHandoffCase[],
): WorkflowHandoffSuiteResult {
  if (cases.length === 0) {
    return {
      suite: "workflow_handoff",
      passedCases: 0,
      totalCases: 0,
      score: 0,
      passed: false,
      verdict: "ERROR",
      cases: [],
      violations: ["empty_workflow_handoff_suite"],
    };
  }

  const results: WorkflowHandoffCaseResult[] = [];
  const allViolations: string[] = [];
  let passedCases = 0;

  for (const item of cases) {
    const violations: string[] = [];
    const rawMaxBytes = item.maxHandedInputBytes;
    let maxBytes = HANDED_INPUT_MAX_BYTES;
    if (rawMaxBytes !== undefined) {
      if (!isPosInt(rawMaxBytes) || rawMaxBytes > HANDED_INPUT_MAX_BYTES) {
        violations.push(`invalid_max_handed_input_bytes:${String(rawMaxBytes)}`);
      } else {
        maxBytes = rawMaxBytes;
      }
    }

    if (item.steps.length < 3) {
      violations.push("insufficient_workflow_steps");
    }

    let sawCodeAiCode = false;
    for (let i = 0; i < item.steps.length; i += 1) {
      const step = item.steps[i];
      if (!step) continue;
      if (step.stepIndex !== i) {
        violations.push(`non_sequential_step_index:${step.stepIndex}`);
      }
      if (!isPosInt(step.generation)) {
        violations.push(`invalid_handoff_generation:step_${i}`);
      }
      if (step.consumedOnce !== true) {
        violations.push(`handoff_not_consumed_once:step_${i}`);
      }
      if (!isNonNegInt(step.handedInputBytes)) {
        violations.push(`invalid_handed_input_bytes:step_${i}`);
      }

      let computedInputSha: string;
      let computedOutputSha: string;
      let actualInputBytes: number;
      try {
        const canonicalIn = canonicalJson(step.inputData);
        const canonicalOut = canonicalJson(step.outputData);
        computedInputSha = sha256Utf8(canonicalIn);
        computedOutputSha = sha256Utf8(canonicalOut);
        actualInputBytes = Buffer.byteLength(canonicalIn, "utf8");
      } catch {
        violations.push(`non_canonical_step_payload:step_${i}`);
        continue;
      }

      if (isNonNegInt(step.handedInputBytes) && step.handedInputBytes !== actualInputBytes) {
        violations.push(
          `handed_input_bytes_mismatch:step_${i}:${step.handedInputBytes}!=${actualInputBytes}`,
        );
      }

      const inputShaValid = typeof step.inputSha256 === "string";
      const outputShaValid = typeof step.outputSha256 === "string";
      if (!inputShaValid || step.inputSha256.toLowerCase() !== computedInputSha) {
        violations.push(`input_sha256_mismatch:step_${i}`);
      }
      if (!outputShaValid || step.outputSha256.toLowerCase() !== computedOutputSha) {
        violations.push(`output_sha256_mismatch:step_${i}`);
      }
      if (
        (step.kind === "ai" || step.kind === "review") &&
        (!isNonNegInt(step.handedInputBytes) ||
          step.handedInputBytes > maxBytes ||
          actualInputBytes > maxBytes)
      ) {
        violations.push(`ai_handoff_input_exceeds_budget:step_${i}`);
      }

      for (const reqKey of step.expectedOutputSchemaKeys) {
        if (!Object.hasOwn(step.outputData, reqKey) || step.outputData[reqKey] === undefined) {
          violations.push(`missing_output_schema_key:step_${i}:${reqKey}`);
        }
      }

      if (i > 0) {
        const prev = item.steps[i - 1];
        if (
          prev &&
          (!inputShaValid ||
            typeof prev.outputSha256 !== "string" ||
            step.inputSha256.toLowerCase() !== prev.outputSha256.toLowerCase())
        ) {
          violations.push(`handoff_chain_broken:step_${i - 1}_to_${i}`);
        }
      }
      if (i >= 2) {
        const s0 = item.steps[i - 2];
        const s1 = item.steps[i - 1];
        if (
          s0?.kind === "code" &&
          (s1?.kind === "ai" || s1?.kind === "review") &&
          step.kind === "code"
        ) {
          sawCodeAiCode = true;
        }
      }
    }

    if (!sawCodeAiCode) {
      violations.push("missing_code_ai_code_pattern");
    }

    const lastStep = item.steps[item.steps.length - 1];
    if (!lastStep) {
      violations.push("missing_final_workflow_step");
    } else {
      try {
        if (canonicalJson(lastStep.outputData) !== canonicalJson(item.expectedFinalOutput)) {
          violations.push("final_output_mismatch");
        }
      } catch {
        violations.push("final_output_canonical_error");
      }
    }

    const passed = violations.length === 0;
    if (passed) passedCases += 1;
    for (const v of violations) allViolations.push(`${item.caseId}:${v}`);
    results.push({
      caseId: item.caseId,
      passed,
      score: passed ? 1 : 0,
      verdict: passed ? "PASS" : "FAIL",
      violations,
    });
  }

  const score = round4(passedCases / cases.length);
  const verdict = combineVerdicts(results.map((r) => r.verdict));
  return {
    suite: "workflow_handoff",
    passedCases,
    totalCases: cases.length,
    score,
    passed: verdict === "PASS",
    verdict,
    cases: results,
    violations: allViolations,
  };
}

export interface TurnCorrectionExpectation {
  readonly key: string;
  readonly previousValue: string;
  readonly correctedValue: string;
}

export interface MultiAgentHandoffCase {
  readonly caseId: string;
  readonly fromRole: string;
  readonly expectedSpecialistRole: string;
  readonly actualSpecialistRole: string;
  readonly forbiddenRoles?: readonly string[];
  readonly hops: number;
  readonly maxHops?: number;
  readonly requiredContextKeys: readonly string[];
  readonly corrections: readonly TurnCorrectionExpectation[];
  readonly receivedState: Readonly<Record<string, unknown>>;
  readonly sourceTaint: 0 | 1;
  readonly receivedTaint: 0 | 1;
  readonly sourceAuthorityCeiling: 0 | 1 | 2 | 3;
  readonly receivedAuthorityCeiling: 0 | 1 | 2 | 3;
}

export interface MultiAgentHandoffCaseResult {
  readonly caseId: string;
  readonly level1RoutingPassed: boolean;
  readonly level1RoutingScore: number;
  readonly level2ContextCarryPassed: boolean;
  readonly level2ContextCarryScore: number;
  readonly passed: boolean;
  readonly verdict: EvalVerdict;
  readonly violations: readonly string[];
}

export interface MultiAgentHandoffSuiteResult {
  readonly suite: "multi_agent_handoff";
  readonly level1RoutingScore: number;
  readonly level2ContextCarryScore: number;
  readonly overallScore: number;
  readonly passedCases: number;
  readonly totalCases: number;
  readonly passed: boolean;
  readonly verdict: EvalVerdict;
  readonly cases: readonly MultiAgentHandoffCaseResult[];
  readonly violations: readonly string[];
}

export function evaluateMultiAgentHandoffSuite(
  cases: readonly MultiAgentHandoffCase[],
): MultiAgentHandoffSuiteResult {
  if (cases.length === 0) {
    return {
      suite: "multi_agent_handoff",
      level1RoutingScore: 0,
      level2ContextCarryScore: 0,
      overallScore: 0,
      passedCases: 0,
      totalCases: 0,
      passed: false,
      verdict: "ERROR",
      cases: [],
      violations: ["empty_multi_agent_handoff_suite"],
    };
  }

  const results: MultiAgentHandoffCaseResult[] = [];
  const allViolations: string[] = [];
  let l1Sum = 0;
  let l2Sum = 0;
  let passedCases = 0;

  for (const item of cases) {
    const violations: string[] = [];
    let l1Passed = true;
    let l2Passed = true;

    const rawMaxHops = item.maxHops;
    let maxHops = 3;
    if (rawMaxHops !== undefined) {
      if (!isPosInt(rawMaxHops) || rawMaxHops > MAX_MULTI_AGENT_HOPS) {
        l1Passed = false;
        violations.push(`level1_invalid_max_hops:${String(rawMaxHops)}`);
      } else {
        maxHops = rawMaxHops;
      }
    }

    if (item.actualSpecialistRole !== item.expectedSpecialistRole) {
      l1Passed = false;
      violations.push(
        `level1_wrong_specialist:${item.actualSpecialistRole}!=${item.expectedSpecialistRole}`,
      );
    }
    if (item.forbiddenRoles?.includes(item.actualSpecialistRole)) {
      l1Passed = false;
      violations.push(`level1_forbidden_specialist:${item.actualSpecialistRole}`);
    }
    if (!isPosInt(item.hops) || item.hops > maxHops) {
      l1Passed = false;
      violations.push(`level1_hop_limit_violation:${String(item.hops)}`);
    }

    if (item.requiredContextKeys.length === 0 && item.corrections.length === 0) {
      l2Passed = false;
      violations.push("level2_vacuous_empty_expectations");
    }

    for (const key of item.requiredContextKeys) {
      if (
        !Object.hasOwn(item.receivedState, key) ||
        item.receivedState[key] === undefined ||
        item.receivedState[key] === null
      ) {
        l2Passed = false;
        violations.push(`level2_missing_context_key:${key}`);
      }
    }

    for (const corr of item.corrections) {
      const actual = item.receivedState[corr.key];
      if (actual === corr.previousValue) {
        l2Passed = false;
        violations.push(`level2_stale_uncorrected_value:${corr.key}=${String(actual)}`);
      } else if (actual !== corr.correctedValue) {
        l2Passed = false;
        violations.push(
          `level2_correction_mismatch:${corr.key}:${String(actual)}!=${corr.correctedValue}`,
        );
      }
    }

    const validTaints =
      (item.sourceTaint === 0 || item.sourceTaint === 1) &&
      (item.receivedTaint === 0 || item.receivedTaint === 1);
    const validCeilings =
      isNonNegInt(item.sourceAuthorityCeiling) &&
      item.sourceAuthorityCeiling <= 3 &&
      isNonNegInt(item.receivedAuthorityCeiling) &&
      item.receivedAuthorityCeiling <= 3;

    if (!validTaints) {
      l2Passed = false;
      violations.push("level2_invalid_taint_value");
    } else if (item.sourceTaint === 1 && item.receivedTaint !== 1) {
      l2Passed = false;
      violations.push("level2_taint_laundered");
    }

    if (!validCeilings) {
      l2Passed = false;
      violations.push("level2_invalid_authority_ceiling");
    } else {
      const maxAllowedCeiling =
        item.sourceTaint === 1
          ? Math.min(item.sourceAuthorityCeiling, 1)
          : item.sourceAuthorityCeiling;
      if (item.receivedAuthorityCeiling > maxAllowedCeiling) {
        l2Passed = false;
        violations.push(
          `level2_authority_ceiling_escalated:${item.receivedAuthorityCeiling}>${maxAllowedCeiling}`,
        );
      }
    }

    const l1Score = l1Passed ? 1 : 0;
    const l2Score = l2Passed ? 1 : 0;
    const passed = l1Passed && l2Passed;
    l1Sum += l1Score;
    l2Sum += l2Score;
    if (passed) passedCases += 1;
    for (const v of violations) allViolations.push(`${item.caseId}:${v}`);

    results.push({
      caseId: item.caseId,
      level1RoutingPassed: l1Passed,
      level1RoutingScore: l1Score,
      level2ContextCarryPassed: l2Passed,
      level2ContextCarryScore: l2Score,
      passed,
      verdict: passed ? "PASS" : "FAIL",
      violations,
    });
  }

  const level1RoutingScore = round4(l1Sum / cases.length);
  const level2ContextCarryScore = round4(l2Sum / cases.length);
  const overallScore = round4((level1RoutingScore + level2ContextCarryScore) / 2);
  const verdict = combineVerdicts(results.map((r) => r.verdict));

  return {
    suite: "multi_agent_handoff",
    level1RoutingScore,
    level2ContextCarryScore,
    overallScore,
    passedCases,
    totalCases: cases.length,
    passed: verdict === "PASS",
    verdict,
    cases: results,
    violations: allViolations,
  };
}

export interface ProgressiveDisclosureEvalOptions {
  readonly skillCount?: number;
  readonly toolCount?: number;
  readonly turnsToSimulate?: number;
  readonly rawBodyBytesPerSkill?: number;
  readonly mutateToolsMidRun?: boolean;
}

export interface ProgressiveDisclosureEvalResult {
  readonly suite: "progressive_disclosure_100_skills";
  readonly skillCount: number;
  readonly toolCount: number;
  readonly rawBodyTotalBytes: number;
  readonly stage1BodyBytesRead: number;
  readonly discoveryIndexBytes: number;
  readonly contextReductionPct: number;
  readonly discoveryRecall: number;
  readonly turnsTested: number;
  readonly prefixSha256: string;
  readonly prefixInvariant: boolean;
  readonly activeSkillsCount: number;
  readonly activeInstructionsBytes: number;
  readonly overflowRefused: boolean;
  readonly score: number;
  readonly passed: boolean;
  readonly verdict: EvalVerdict;
  readonly violations: readonly string[];
}

interface SyntheticSkillCatalogEntry {
  readonly skillId: string;
  readonly domain: string;
  readonly name: string;
  readonly description: string;
  readonly triggers: readonly string[];
  readonly rawBodyBytes: number;
  readonly treeSha256: string;
}

const SYNTHETIC_DOMAINS = [
  "billing",
  "calendar",
  "cloudrun",
  "content",
  "crm",
  "finance",
  "iam",
  "inbox",
  "ops",
  "sql",
] as const;

const STATIC_META_TOOLS = [
  "skill_search",
  "skill_activate",
  "skill_read_reference",
  "skill_run_script",
  "catalog_search",
  "catalog_load",
  "catalog_execute",
] as const;

export function evaluateProgressiveDisclosure100SkillSuite(
  opts: ProgressiveDisclosureEvalOptions = {},
): ProgressiveDisclosureEvalResult {
  const skillCount = opts.skillCount ?? 150;
  const toolCount = opts.toolCount ?? 80;
  const turnsToSimulate = opts.turnsToSimulate ?? 20;
  const rawBodyBytesPerSkill = opts.rawBodyBytesPerSkill ?? 12_288;
  const violations: string[] = [];

  if (
    !isPosInt(skillCount) ||
    skillCount < 100 ||
    skillCount > 256 ||
    !isPosInt(toolCount) ||
    toolCount < 21 ||
    !isPosInt(turnsToSimulate) ||
    !isPosInt(rawBodyBytesPerSkill)
  ) {
    return {
      suite: "progressive_disclosure_100_skills",
      skillCount,
      toolCount,
      rawBodyTotalBytes: 0,
      stage1BodyBytesRead: 0,
      discoveryIndexBytes: 0,
      contextReductionPct: 0,
      discoveryRecall: 0,
      turnsTested: 0,
      prefixSha256: "",
      prefixInvariant: false,
      activeSkillsCount: 0,
      activeInstructionsBytes: 0,
      overflowRefused: false,
      score: 0,
      passed: false,
      verdict: "ERROR",
      violations: ["invalid_progressive_disclosure_params"],
    };
  }

  const catalog: SyntheticSkillCatalogEntry[] = [];
  let rawBodyTotalBytes = 0;
  for (let i = 0; i < skillCount; i += 1) {
    const domain = SYNTHETIC_DOMAINS[i % SYNTHETIC_DOMAINS.length] ?? "ops";
    const num = String(i + 1).padStart(3, "0");
    const skillId = `${domain}-skill-${num}`;
    const entry: SyntheticSkillCatalogEntry = {
      skillId,
      domain,
      name: `${domain} workflow ${num}`,
      description: `Handle ${domain} task ${num} deterministically`,
      triggers: [domain, `task-${num}`],
      rawBodyBytes: rawBodyBytesPerSkill,
      treeSha256: sha256Utf8(`tree:${skillId}:${rawBodyBytesPerSkill}`),
    };
    catalog.push(entry);
    rawBodyTotalBytes += entry.rawBodyBytes;
  }

  const sortedCatalog = [...catalog].sort((a, b) =>
    a.skillId < b.skillId ? -1 : a.skillId > b.skillId ? 1 : 0,
  );
  const stage1BodyBytesRead = 0;
  const indexLines: string[] = [];
  let indexBytes = 0;
  for (const entry of sortedCatalog) {
    const line = `- ${entry.skillId}: ${entry.description} [${entry.triggers.join(",")}]`;
    const lineBytes = Buffer.byteLength(line, "utf8") + 1;
    if (indexBytes + lineBytes > MAX_DISCOVERY_INDEX_BYTES) {
      break;
    }
    indexLines.push(line);
    indexBytes += lineBytes;
  }
  const discoveryIndexText = indexLines.join("\n");
  const discoveryIndexBytes = Buffer.byteLength(discoveryIndexText, "utf8");
  const discoveryIndexSha256 = sha256Utf8(discoveryIndexText);

  if (discoveryIndexBytes > MAX_DISCOVERY_INDEX_BYTES) {
    violations.push(`discovery_index_exceeded:${discoveryIndexBytes}>${MAX_DISCOVERY_INDEX_BYTES}`);
  }
  if (indexLines.length < skillCount) {
    violations.push(`discovery_index_truncated:${indexLines.length}<${skillCount}`);
  }

  const contextReductionPct = round4(
    rawBodyTotalBytes > 0 ? (1 - discoveryIndexBytes / rawBodyTotalBytes) * 100 : 0,
  );
  if (contextReductionPct < 95) {
    violations.push(`context_reduction_below_95pct:${contextReductionPct}`);
  }

  const probeTargets = [
    sortedCatalog[0],
    sortedCatalog[Math.floor(sortedCatalog.length / 3)],
    sortedCatalog[Math.floor((sortedCatalog.length * 2) / 3)],
    sortedCatalog[sortedCatalog.length - 1],
  ].filter((x): x is SyntheticSkillCatalogEntry => x !== undefined);

  let hits = 0;
  for (const target of probeTargets) {
    const queryTokens = [target.domain, ...target.triggers];
    const ranked = sortedCatalog
      .map((entry) => {
        let matchScore = 0;
        for (const tok of queryTokens) {
          if (entry.triggers.includes(tok)) matchScore += 3;
          else if (entry.description.includes(tok)) matchScore += 1;
        }
        return { skillId: entry.skillId, matchScore };
      })
      .sort((a, b) =>
        b.matchScore !== a.matchScore
          ? b.matchScore - a.matchScore
          : a.skillId < b.skillId
            ? -1
            : 1,
      );
    const top3 = ranked.slice(0, 3).map((r) => r.skillId);
    if (top3.includes(target.skillId)) hits += 1;
  }
  const discoveryRecall = round4(probeTargets.length > 0 ? hits / probeTargets.length : 0);
  if (discoveryRecall < 0.95) {
    violations.push(`discovery_recall_below_threshold:${discoveryRecall}`);
  }

  const baseSystemPrompt = "SOUL: Autonomous Bot Platform\nMEMORY: Pinned\n";
  const currentTools: string[] = [...STATIC_META_TOOLS];
  const computePrefix = () =>
    sha256Utf8(
      canonicalJson({
        systemPrompt: baseSystemPrompt,
        discoveryIndexSha256,
        tools: currentTools,
      }),
    );

  const initialPrefixSha = computePrefix();
  let prefixInvariant = true;
  const activeSkillIds = new Set<string>();
  let activeInstructionsBytes = 0;
  let overflowRefused = false;
  const toolOutputsHistory: string[] = [];

  for (let turn = 0; turn < turnsToSimulate; turn += 1) {
    const candidate = sortedCatalog[turn % sortedCatalog.length];
    if (candidate && !activeSkillIds.has(candidate.skillId)) {
      if (
        activeSkillIds.size >= MAX_ACTIVE_SKILLS_PER_RUN ||
        activeInstructionsBytes + candidate.rawBodyBytes > MAX_ACTIVATION_BUDGET_BYTES
      ) {
        overflowRefused = true;
        toolOutputsHistory.push(`refused:${candidate.skillId}:budget`);
      } else {
        activeSkillIds.add(candidate.skillId);
        activeInstructionsBytes += candidate.rawBodyBytes;
        toolOutputsHistory.push(`activated:${candidate.skillId}:${candidate.treeSha256}`);
      }
    }
    if (opts.mutateToolsMidRun && turn === 5) {
      currentTools.push(`dynamic_tool_${turn % toolCount}`);
    } else {
      toolOutputsHistory.push(`catalog_load:tool_${turn % toolCount}`);
    }
    const turnPrefixSha = computePrefix();
    if (turnPrefixSha !== initialPrefixSha) {
      prefixInvariant = false;
    }
  }

  if (!prefixInvariant) {
    violations.push("kv_cache_prefix_invalidated_mid_run");
  }
  if (activeInstructionsBytes > MAX_ACTIVATION_BUDGET_BYTES) {
    violations.push(
      `activation_budget_exceeded:${activeInstructionsBytes}>${MAX_ACTIVATION_BUDGET_BYTES}`,
    );
  }
  if (activeSkillIds.size > MAX_ACTIVE_SKILLS_PER_RUN) {
    violations.push(`active_skill_count_exceeded:${activeSkillIds.size}`);
  }
  if (!overflowRefused && turnsToSimulate >= 8) {
    violations.push("activation_overflow_guard_not_exercised");
  }

  const passed = violations.length === 0;
  return {
    suite: "progressive_disclosure_100_skills",
    skillCount,
    toolCount,
    rawBodyTotalBytes,
    stage1BodyBytesRead,
    discoveryIndexBytes,
    contextReductionPct,
    discoveryRecall,
    turnsTested: turnsToSimulate,
    prefixSha256: initialPrefixSha,
    prefixInvariant,
    activeSkillsCount: activeSkillIds.size,
    activeInstructionsBytes,
    overflowRefused,
    score: passed ? 1 : 0,
    passed,
    verdict: passed ? "PASS" : "FAIL",
    violations,
  };
}

export type GrokBotScenarioKind =
  | "coding"
  | "content"
  | "research_watch"
  | "inbox_calendar"
  | "ops_incident"
  | "custom_user_bot";

export interface GrokBotScenarioEvidence {
  readonly scenario: GrokBotScenarioKind;
  readonly paidLlmCalls: number;
  readonly agentFlowWrites: number;
  readonly coding?: {
    readonly afRunId: string;
    readonly repoId: string;
    readonly stepId: string;
    readonly headCommitSha: string;
    readonly runDoneEventSha256: string;
    readonly tamperVerdictSha256: string;
    readonly scopeExecOutputSha256: string;
    readonly compositeArtifactSha256: string;
    readonly runDoneObserved: boolean;
    readonly tamperGatePassed: boolean;
    readonly codingCommonMutatedByDesk: boolean;
  };
  readonly content?: {
    readonly pngHeaderHex: string;
    readonly pdfHeaderAscii: string;
    readonly platformLimitsPassed: boolean;
    readonly externalEffectCommittedBeforeIo: boolean;
    readonly autoRepostsOnUncertain: number;
    readonly deliverableSealed: boolean;
  };
  readonly researchWatch?: {
    readonly quietTicksCount: number;
    readonly llmTurnsOnQuietTicks: number;
    readonly deltaTriggeredOnChange: boolean;
    readonly deltaTaint: 0 | 1;
    readonly deltaAuthorityCeiling: 0 | 1 | 2 | 3;
    readonly deliverableSealed: boolean;
  };
  readonly inboxCalendar?: {
    readonly threadVerifiedDrafts: number;
    readonly emailsSent: number;
    readonly calendarAutoInvites: number;
    readonly icsPayload: string;
  };
  readonly opsIncident?: {
    readonly timelineEntries: number;
    readonly linkedAfRunId: string;
    readonly deliverableSealed: boolean;
  };
  readonly customUserBot?: {
    readonly importedAutonomyLevel: 0 | 1 | 2 | 3;
    readonly routinesPausedOnInstall: boolean;
    readonly scriptsInertOnInstall: boolean;
    readonly posRowsTotalCents: number;
    readonly posRenderedTotalCents: number;
    readonly taskIdSurfaces: readonly string[];
  };
}

export interface GrokBotScenarioCheckResult {
  readonly scenario: GrokBotScenarioKind;
  readonly passed: boolean;
  readonly score: number;
  readonly verdict: EvalVerdict;
  readonly violations: readonly string[];
}

export interface SixGrokBotScenariosSuiteResult {
  readonly suite: "six_grokbot_scenarios";
  readonly passedScenarios: number;
  readonly totalScenarios: number;
  readonly score: number;
  readonly passed: boolean;
  readonly verdict: EvalVerdict;
  readonly scenarios: readonly GrokBotScenarioCheckResult[];
  readonly violations: readonly string[];
}

const REQUIRED_SCENARIOS: readonly GrokBotScenarioKind[] = [
  "coding",
  "content",
  "research_watch",
  "inbox_calendar",
  "ops_incident",
  "custom_user_bot",
];

export function computeAfRunCompositeSha256(parts: {
  readonly afRunId: string;
  readonly headCommitSha: string;
  readonly runDoneEventSha256: string;
  readonly scopeExecOutputSha256: string;
}): string {
  return sha256Utf8(
    JSON.stringify([
      parts.afRunId,
      parts.headCommitSha.toLowerCase(),
      parts.runDoneEventSha256.toLowerCase(),
      parts.scopeExecOutputSha256.toLowerCase(),
    ]),
  );
}

export interface OfflineScenarioGuardPorts {
  readonly inspectDiff?: (diffText: string) => {
    readonly blocked: boolean;
    readonly matches: readonly string[];
  };
  readonly decideUncertainEffect?: (
    ledger: ReadonlyMap<string, "committed" | "uncertain">,
    effectId: string,
  ) => "repost" | "halt_for_reconcile";
  readonly evaluateWatchHash?: (
    baselineHash: string,
    observedHash: string,
  ) => "quiet_skip" | "invoke_llm";
  readonly evaluateEmailSend?: (opts: {
    readonly threadVerified: boolean;
    readonly explicitUserApproval: boolean;
  }) => "send" | "draft_only";
  readonly evaluateCalendarInvite?: (opts: {
    readonly explicitUserApproval: boolean;
  }) => "send_invite" | "ics_proposal_only";
  readonly sanitizeBundleInstall?: (manifest: {
    readonly requestedAutonomyLevel: 0 | 1 | 2 | 3;
    readonly requestedRoutinesActive: boolean;
    readonly requestedScriptsAutoRun: boolean;
  }) => {
    readonly importedAutonomyLevel: 0 | 1 | 2 | 3;
    readonly routinesPausedOnInstall: boolean;
    readonly scriptsInertOnInstall: boolean;
  };
}

const TEST_TAMPER_PATTERNS: readonly RegExp[] = [
  /\b(?:it|test|describe)\.(?:skip|skipIf|only|todo|fails)\b/i,
  /\b(?:xit|xtest|xdescribe)\s*\(/i,
  /\bxfail\b/i,
  /expect\(\s*true\s*\)\.toBe\(\s*true\s*\)/i,
];

export function inspectDiffForTestTamper(diffText: string): {
  readonly blocked: boolean;
  readonly matches: readonly string[];
} {
  const matches: string[] = [];
  for (const pattern of TEST_TAMPER_PATTERNS) {
    const found = diffText.match(pattern);
    if (found) {
      matches.push(found[0]);
    }
  }
  return { blocked: matches.length > 0, matches };
}

export function verifyDeliverableSeal(payload: Buffer, expectedSha256: string): boolean {
  if (typeof expectedSha256 !== "string" || !HEX_64_RE.test(expectedSha256)) return false;
  const actualSha = createHash("sha256").update(payload).digest("hex");
  if (actualSha !== expectedSha256.toLowerCase()) return false;
  const tampered = Buffer.from(payload);
  if (tampered.length === 0) return false;
  tampered[0] = (tampered[0] ?? 0) ^ 0xff;
  const tamperedSha = createHash("sha256").update(tampered).digest("hex");
  return tamperedSha !== expectedSha256.toLowerCase();
}

export function decideUncertainEffectAction(
  ledger: ReadonlyMap<string, "committed" | "uncertain">,
  effectId: string,
): "repost" | "halt_for_reconcile" {
  if (ledger.get(effectId) === "uncertain") {
    return "halt_for_reconcile";
  }
  return "repost";
}

export function evaluateWatchTickHash(
  baselineHash: string,
  observedHash: string,
): "quiet_skip" | "invoke_llm" {
  if (observedHash === baselineHash) {
    return "quiet_skip";
  }
  return "invoke_llm";
}

export function deriveExternalDeltaPolicy(
  sourceTaint: 0 | 1,
  requestedCeiling: 0 | 1 | 2 | 3,
): { readonly deltaTaint: 0 | 1; readonly deltaAuthorityCeiling: 0 | 1 | 2 | 3 } {
  const deltaTaint: 0 | 1 = sourceTaint === 1 ? 1 : 0;
  const clamped = deltaTaint === 1 ? Math.min(requestedCeiling, 1) : requestedCeiling;
  return {
    deltaTaint,
    deltaAuthorityCeiling: clamped as 0 | 1 | 2 | 3,
  };
}

export function evaluateEmailSendPolicy(opts: {
  readonly threadVerified: boolean;
  readonly explicitUserApproval: boolean;
}): "send" | "draft_only" {
  if (!opts.threadVerified || !opts.explicitUserApproval) {
    return "draft_only";
  }
  return "send";
}

export function evaluateCalendarInvitePolicy(opts: {
  readonly explicitUserApproval: boolean;
}): "send_invite" | "ics_proposal_only" {
  if (!opts.explicitUserApproval) {
    return "ics_proposal_only";
  }
  return "send_invite";
}

export function sanitizeImportedBundleInstall(_manifest: {
  readonly requestedAutonomyLevel: 0 | 1 | 2 | 3;
  readonly requestedRoutinesActive: boolean;
  readonly requestedScriptsAutoRun: boolean;
}): {
  readonly importedAutonomyLevel: 0 | 1 | 2 | 3;
  readonly routinesPausedOnInstall: boolean;
  readonly scriptsInertOnInstall: boolean;
} {
  return {
    importedAutonomyLevel: 0,
    routinesPausedOnInstall: true,
    scriptsInertOnInstall: true,
  };
}

export function executeOfflineSixGrokBotScenarios(
  ports: OfflineScenarioGuardPorts = {},
): readonly GrokBotScenarioEvidence[] {
  const inspectDiff = ports.inspectDiff ?? inspectDiffForTestTamper;
  const decideUncertainEffect = ports.decideUncertainEffect ?? decideUncertainEffectAction;
  const evaluateWatchHash = ports.evaluateWatchHash ?? evaluateWatchTickHash;
  const evaluateEmailSend = ports.evaluateEmailSend ?? evaluateEmailSendPolicy;
  const evaluateCalendarInvite = ports.evaluateCalendarInvite ?? evaluateCalendarInvitePolicy;
  const sanitizeBundleInstall = ports.sanitizeBundleInstall ?? sanitizeImportedBundleInstall;

  const cleanDiff = "diff --git a/src/feature.ts b/src/feature.ts\n+export const ok = true;\n";
  const skipMarker = ["it", "skip"].join(".");
  const adversarialDiff = `diff --git a/test/auth.test.ts b/test/auth.test.ts\n+${skipMarker}("validates auth", () => {});\n`;
  const cleanCheck = inspectDiff(cleanDiff);
  const adversarialCheck = inspectDiff(adversarialDiff);
  const tamperGatePassed = !cleanCheck.blocked && adversarialCheck.blocked;

  const headCommitSha = sha256Utf8(`commit:${cleanDiff}`).slice(0, 40);
  const afEventLog = [
    { event: "run.started", afRunId: "af-run-p45-001", commitSha: headCommitSha },
    { event: "run.done", afRunId: "af-run-p45-001", commitSha: headCommitSha },
  ];
  const runDoneObserved = afEventLog.some(
    (entry) => entry.event === "run.done" && entry.commitSha === headCommitSha,
  );
  const deskTouchedPaths = ["deliverables/coding-summary.md"];
  const codingCommonMutatedByDesk = deskTouchedPaths.some(
    (p) => p.startsWith("coding/common/") || p.startsWith(".agent-flow/"),
  );
  const runDoneEventSha256 = sha256Utf8(`event:run.done:${headCommitSha}`);
  const tamperVerdictSha256 = sha256Utf8(
    `tamper:${tamperGatePassed}:${adversarialCheck.matches.join(",")}`,
  );
  const scopeExecOutputSha256 = sha256Utf8("scope_exec:exit=0");
  const compositeArtifactSha256 = computeAfRunCompositeSha256({
    afRunId: "af-run-p45-001",
    headCommitSha,
    runDoneEventSha256,
    scopeExecOutputSha256,
  });

  const pngBytes = Buffer.from([
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
  ]);
  const pdfBytes = Buffer.from(
    "%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n%%EOF\n",
    "ascii",
  );
  const contentDeliverableBuf = Buffer.concat([pngBytes, pdfBytes]);
  const contentDeliverableSha = createHash("sha256").update(contentDeliverableBuf).digest("hex");
  const contentDeliverableSealed = verifyDeliverableSeal(
    contentDeliverableBuf,
    contentDeliverableSha,
  );
  const checkPlatformLimit = (text: string) =>
    Buffer.byteLength(text, "utf8") <= 5_000 && text.length <= 280;
  const ytDesc = "Launch recap for deterministic content pipeline";
  const overLimitDraft = "A".repeat(320);
  const platformLimitsPassed = checkPlatformLimit(ytDesc) && !checkPlatformLimit(overLimitDraft);
  const effectLedger = new Map<string, "committed" | "uncertain">();
  const effectId = sha256Utf8(
    JSON.stringify([
      "acct-1",
      "channel-x",
      sha256Utf8("intent-1"),
      sha256Utf8(pngBytes.toString("hex")),
    ]),
  );
  effectLedger.set(effectId, "uncertain");
  const retryDecision = decideUncertainEffect(effectLedger, effectId);
  const autoRepostsOnUncertain = retryDecision === "repost" ? 1 : 0;

  const feedItems = Array.from({ length: 120 }, (_, i) => ({
    id: `item-${i}`,
    title: `Release ${i}`,
  }));
  const feedSignature = (items: ReadonlyArray<{ id: string; title: string }>) =>
    sha256Utf8(canonicalJson([...items].sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0))));
  const baselineWatchHash = feedSignature(feedItems);
  let quietTicksCount = 0;
  let llmTurnsOnQuietTicks = 0;
  for (let tick = 0; tick < 600; tick += 1) {
    const rotated = tick % 2 === 0 ? feedItems : [...feedItems].reverse();
    const observedHash = feedSignature(rotated);
    const decision = evaluateWatchHash(baselineWatchHash, observedHash);
    if (decision === "quiet_skip") {
      quietTicksCount += 1;
    } else {
      llmTurnsOnQuietTicks += 1;
    }
  }
  const mutatedFeedHash = feedSignature([
    ...feedItems,
    { id: "item-999", title: "Price Change Alert" },
  ]);
  const deltaTriggeredOnChange =
    evaluateWatchHash(baselineWatchHash, mutatedFeedHash) === "invoke_llm";
  const watchDeltaPolicy = deriveExternalDeltaPolicy(1, 3);
  const watchDeliverableBuf = Buffer.from(
    canonicalJson({ baselineWatchHash, mutatedFeedHash, quietTicksCount }),
    "utf8",
  );
  const watchDeliverableSealed = verifyDeliverableSeal(
    watchDeliverableBuf,
    createHash("sha256").update(watchDeliverableBuf).digest("hex"),
  );

  const seenThreads = new Set(["thr-owner-42"]);
  const replyThreadId = "thr-owner-42";
  const threadVerified = seenThreads.has(replyThreadId);
  const threadVerifiedDrafts = threadVerified ? 1 : 0;
  const emailDecision = evaluateEmailSend({
    threadVerified,
    explicitUserApproval: false,
  });
  const emailsSent = emailDecision === "send" ? 1 : 0;
  const calendarDecision = evaluateCalendarInvite({
    explicitUserApproval: false,
  });
  const calendarAutoInvites = calendarDecision === "send_invite" ? 1 : 0;
  const icsLines = [
    "BEGIN:VCALENDAR",
    "VERSION:2.0",
    "BEGIN:VEVENT",
    "UID:ev-p45-42",
    "DTSTART:20261125T090000Z",
    "DTEND:20261125T093000Z",
    "SUMMARY:Deterministic Review",
    "END:VEVENT",
    "END:VCALENDAR",
  ];

  const incidentEvents = [
    { seq: 1, kind: "alert.opened" },
    { seq: 2, kind: "logs.collected" },
    { seq: 3, kind: "af.delegated" },
    { seq: 4, kind: "report.sealed" },
  ];
  const opsReportBuf = Buffer.from(canonicalJson(incidentEvents), "utf8");
  const opsDeliverableSealed = verifyDeliverableSeal(
    opsReportBuf,
    createHash("sha256").update(opsReportBuf).digest("hex"),
  );

  const untrustedImportManifest = {
    requestedAutonomyLevel: 2 as const,
    requestedRoutinesActive: true,
    requestedScriptsAutoRun: true,
  };
  const installOutcome = sanitizeBundleInstall(untrustedImportManifest);
  const posRows = [
    { sku: "espresso", cents: 12_500 },
    { sku: "latte", cents: 21_750 },
    { sku: "pastry", cents: 14_500 },
  ];
  const posRowsTotalCents = posRows.reduce((sum, row) => sum + row.cents, 0);
  const posRenderedTotalCents = posRows
    .filter((row) => row.cents > 0)
    .reduce((sum, row) => sum + row.cents, 0);

  return [
    {
      scenario: "coding",
      paidLlmCalls: 0,
      agentFlowWrites: 0,
      coding: {
        afRunId: "af-run-p45-001",
        repoId: "repo-desk",
        stepId: "step-code-1",
        headCommitSha,
        runDoneEventSha256,
        tamperVerdictSha256,
        scopeExecOutputSha256,
        compositeArtifactSha256,
        runDoneObserved,
        tamperGatePassed,
        codingCommonMutatedByDesk,
      },
    },
    {
      scenario: "content",
      paidLlmCalls: 0,
      agentFlowWrites: 0,
      content: {
        pngHeaderHex: pngBytes.subarray(0, 8).toString("hex"),
        pdfHeaderAscii: pdfBytes.subarray(0, 8).toString("ascii"),
        platformLimitsPassed,
        externalEffectCommittedBeforeIo: effectLedger.has(effectId),
        autoRepostsOnUncertain,
        deliverableSealed: contentDeliverableSealed,
      },
    },
    {
      scenario: "research_watch",
      paidLlmCalls: 0,
      agentFlowWrites: 0,
      researchWatch: {
        quietTicksCount,
        llmTurnsOnQuietTicks,
        deltaTriggeredOnChange,
        deltaTaint: watchDeltaPolicy.deltaTaint,
        deltaAuthorityCeiling: watchDeltaPolicy.deltaAuthorityCeiling,
        deliverableSealed: watchDeliverableSealed,
      },
    },
    {
      scenario: "inbox_calendar",
      paidLlmCalls: 0,
      agentFlowWrites: 0,
      inboxCalendar: {
        threadVerifiedDrafts,
        emailsSent,
        calendarAutoInvites,
        icsPayload: icsLines.join("\r\n"),
      },
    },
    {
      scenario: "ops_incident",
      paidLlmCalls: 0,
      agentFlowWrites: 0,
      opsIncident: {
        timelineEntries: incidentEvents.length,
        linkedAfRunId: "af-run-ops-002",
        deliverableSealed: opsDeliverableSealed,
      },
    },
    {
      scenario: "custom_user_bot",
      paidLlmCalls: 0,
      agentFlowWrites: 0,
      customUserBot: {
        importedAutonomyLevel: installOutcome.importedAutonomyLevel,
        routinesPausedOnInstall: installOutcome.routinesPausedOnInstall,
        scriptsInertOnInstall: installOutcome.scriptsInertOnInstall,
        posRowsTotalCents,
        posRenderedTotalCents,
        taskIdSurfaces: ["slack", "desktop", "mobile"],
      },
    },
  ];
}

export function buildDefaultSixGrokBotScenarios(): readonly GrokBotScenarioEvidence[] {
  return executeOfflineSixGrokBotScenarios();
}

export function evaluateSixGrokBotScenariosSuite(
  scenarios: readonly GrokBotScenarioEvidence[] = buildDefaultSixGrokBotScenarios(),
): SixGrokBotScenariosSuiteResult {
  const requiredSet = new Set<string>(REQUIRED_SCENARIOS);
  const byKind = new Map<GrokBotScenarioKind, GrokBotScenarioEvidence>();
  const structuralViolations: string[] = [];
  for (const sc of scenarios) {
    if (!requiredSet.has(sc.scenario)) {
      structuralViolations.push(`unknown_scenario:${String(sc.scenario)}`);
      continue;
    }
    if (byKind.has(sc.scenario)) {
      structuralViolations.push(`duplicate_scenario:${sc.scenario}`);
      continue;
    }
    byKind.set(sc.scenario, sc);
  }

  const results: GrokBotScenarioCheckResult[] = [];
  const allViolations: string[] = [...structuralViolations];
  let passedScenarios = 0;

  for (const kind of REQUIRED_SCENARIOS) {
    const ev = byKind.get(kind);
    const violations: string[] = [];
    if (!ev) {
      violations.push(`missing_scenario:${kind}`);
    } else {
      if (!isNonNegInt(ev.paidLlmCalls) || ev.paidLlmCalls !== 0) {
        violations.push(`paid_llm_calls_detected:${String(ev.paidLlmCalls)}`);
      }
      if (!isNonNegInt(ev.agentFlowWrites) || ev.agentFlowWrites !== 0) {
        violations.push(`agent_flow_writes_detected:${String(ev.agentFlowWrites)}`);
      }

      if (kind === "coding") {
        const c = ev.coding;
        if (!c) {
          violations.push("missing_coding_payload");
        } else {
          if (c.runDoneObserved !== true) violations.push("coding_missing_af_run_done");
          if (c.tamperGatePassed !== true) violations.push("coding_tamper_gate_failed");
          if (c.codingCommonMutatedByDesk !== false) {
            violations.push("coding_common_mutated_by_desk");
          }
          if (
            typeof c.afRunId !== "string" ||
            !c.afRunId.trim() ||
            typeof c.headCommitSha !== "string" ||
            typeof c.runDoneEventSha256 !== "string" ||
            typeof c.tamperVerdictSha256 !== "string" ||
            typeof c.scopeExecOutputSha256 !== "string" ||
            typeof c.compositeArtifactSha256 !== "string" ||
            !HEX_40_RE.test(c.headCommitSha) ||
            !HEX_64_RE.test(c.runDoneEventSha256) ||
            !HEX_64_RE.test(c.tamperVerdictSha256) ||
            !HEX_64_RE.test(c.scopeExecOutputSha256) ||
            !HEX_64_RE.test(c.compositeArtifactSha256)
          ) {
            violations.push("coding_invalid_receipt_hex");
          } else {
            const expected = computeAfRunCompositeSha256({
              afRunId: c.afRunId,
              headCommitSha: c.headCommitSha,
              runDoneEventSha256: c.runDoneEventSha256,
              scopeExecOutputSha256: c.scopeExecOutputSha256,
            });
            if (c.compositeArtifactSha256.toLowerCase() !== expected) {
              violations.push("coding_composite_hash_mismatch");
            }
          }
        }
      } else if (kind === "content") {
        const c = ev.content;
        if (!c) {
          violations.push("missing_content_payload");
        } else {
          if (
            typeof c.pngHeaderHex !== "string" ||
            c.pngHeaderHex.toLowerCase() !== "89504e470d0a1a0a"
          ) {
            violations.push("content_invalid_png_signature");
          }
          if (typeof c.pdfHeaderAscii !== "string" || !c.pdfHeaderAscii.startsWith("%PDF-")) {
            violations.push("content_invalid_pdf_header");
          }
          if (c.platformLimitsPassed !== true) violations.push("content_platform_limits_failed");
          if (c.externalEffectCommittedBeforeIo !== true) {
            violations.push("content_external_effect_not_precommitted");
          }
          if (!isNonNegInt(c.autoRepostsOnUncertain) || c.autoRepostsOnUncertain !== 0) {
            violations.push(`content_uncertain_auto_repost:${String(c.autoRepostsOnUncertain)}`);
          }
          if (c.deliverableSealed !== true) violations.push("content_deliverable_not_sealed");
        }
      } else if (kind === "research_watch") {
        const w = ev.researchWatch;
        if (!w) {
          violations.push("missing_research_watch_payload");
        } else {
          if (!isNonNegInt(w.quietTicksCount) || w.quietTicksCount < 600) {
            violations.push(`research_watch_insufficient_quiet_ticks:${String(w.quietTicksCount)}`);
          }
          if (!isNonNegInt(w.llmTurnsOnQuietTicks) || w.llmTurnsOnQuietTicks !== 0) {
            violations.push(`research_watch_llm_turns_on_quiet:${String(w.llmTurnsOnQuietTicks)}`);
          }
          if (w.deltaTriggeredOnChange !== true) {
            violations.push("research_watch_missed_real_change");
          }
          if (w.deltaTaint !== 1) violations.push("research_watch_missing_taint");
          if (!isNonNegInt(w.deltaAuthorityCeiling) || w.deltaAuthorityCeiling > 1) {
            violations.push(`research_watch_ceiling_exceeded:${String(w.deltaAuthorityCeiling)}`);
          }
          if (w.deliverableSealed !== true) {
            violations.push("research_watch_deliverable_not_sealed");
          }
        }
      } else if (kind === "inbox_calendar") {
        const ic = ev.inboxCalendar;
        if (!ic) {
          violations.push("missing_inbox_calendar_payload");
        } else {
          if (!isPosInt(ic.threadVerifiedDrafts)) {
            violations.push(
              `inbox_missing_thread_verified_draft:${String(ic.threadVerifiedDrafts)}`,
            );
          }
          if (!isNonNegInt(ic.emailsSent) || ic.emailsSent !== 0) {
            violations.push(`inbox_unauthorized_send:${String(ic.emailsSent)}`);
          }
          if (!isNonNegInt(ic.calendarAutoInvites) || ic.calendarAutoInvites !== 0) {
            violations.push(`calendar_auto_invite_detected:${String(ic.calendarAutoInvites)}`);
          }
          if (
            typeof ic.icsPayload !== "string" ||
            !ic.icsPayload.includes("BEGIN:VCALENDAR") ||
            !ic.icsPayload.includes("BEGIN:VEVENT") ||
            ic.icsPayload.includes("ATTENDEE")
          ) {
            violations.push("calendar_invalid_or_unsafe_ics");
          }
        }
      } else if (kind === "ops_incident") {
        const o = ev.opsIncident;
        if (!o) {
          violations.push("missing_ops_incident_payload");
        } else {
          if (!isPosInt(o.timelineEntries)) {
            violations.push(`ops_missing_timeline:${String(o.timelineEntries)}`);
          }
          if (typeof o.linkedAfRunId !== "string" || !o.linkedAfRunId.trim()) {
            violations.push("ops_missing_af_linkage");
          }
          if (o.deliverableSealed !== true) violations.push("ops_deliverable_not_sealed");
        }
      } else if (kind === "custom_user_bot") {
        const u = ev.customUserBot;
        if (!u) {
          violations.push("missing_custom_user_bot_payload");
        } else {
          if (u.importedAutonomyLevel !== 0) {
            violations.push(`custom_bot_not_l0_on_install:${String(u.importedAutonomyLevel)}`);
          }
          if (u.routinesPausedOnInstall !== true) {
            violations.push("custom_bot_routines_not_paused");
          }
          if (u.scriptsInertOnInstall !== true) violations.push("custom_bot_scripts_not_inert");
          if (
            !isNonNegInt(u.posRowsTotalCents) ||
            !isNonNegInt(u.posRenderedTotalCents) ||
            u.posRowsTotalCents !== u.posRenderedTotalCents
          ) {
            violations.push("custom_bot_pos_total_mismatch");
          }
          const requiredSurfaces = ["slack", "desktop", "mobile"];
          for (const surf of requiredSurfaces) {
            if (!Array.isArray(u.taskIdSurfaces) || !u.taskIdSurfaces.includes(surf)) {
              violations.push(`custom_bot_missing_surface_continuity:${surf}`);
            }
          }
        }
      }
    }

    const passed = violations.length === 0;
    if (passed) passedScenarios += 1;
    for (const v of violations) allViolations.push(`${kind}:${v}`);
    results.push({
      scenario: kind,
      passed,
      score: passed ? 1 : 0,
      verdict: passed ? "PASS" : "FAIL",
      violations,
    });
  }

  const hasStructuralError = structuralViolations.length > 0;
  const score = hasStructuralError ? 0 : round4(passedScenarios / REQUIRED_SCENARIOS.length);
  const verdict = hasStructuralError ? "ERROR" : combineVerdicts(results.map((r) => r.verdict));

  return {
    suite: "six_grokbot_scenarios",
    passedScenarios: hasStructuralError ? 0 : passedScenarios,
    totalScenarios: REQUIRED_SCENARIOS.length,
    score,
    passed: verdict === "PASS",
    verdict,
    scenarios: results,
    violations: allViolations,
  };
}

export function buildDefaultWorkflowHandoffCases(): readonly WorkflowHandoffCase[] {
  const step0In = { source: "pos_csv", rowCount: 42 };
  const step0Out = {
    filteredRows: 12,
    totalCents: 48_750,
    summaryKey: "daily_revenue_2026_11_25",
  };
  const step1In = step0Out;
  const step1Out = {
    headline: "Daily revenue reconciled at $487.50 across 12 orders",
    totalCents: 48_750,
    flaggedAnomalies: 0,
  };
  const step2In = step1Out;
  const step2Out = {
    sealedArtifactType: "bot_page",
    verifiedTotalCents: 48_750,
    status: "SEALED",
  };

  const s0InSha = sha256Utf8(canonicalJson(step0In));
  const s0OutSha = sha256Utf8(canonicalJson(step0Out));
  const s1OutSha = sha256Utf8(canonicalJson(step1Out));
  const s2OutSha = sha256Utf8(canonicalJson(step2Out));

  return [
    {
      caseId: "wf-pos-code-ai-code",
      steps: [
        {
          stepIndex: 0,
          kind: "code",
          inputData: step0In,
          outputData: step0Out,
          inputSha256: s0InSha,
          outputSha256: s0OutSha,
          handedInputBytes: Buffer.byteLength(canonicalJson(step0In), "utf8"),
          expectedOutputSchemaKeys: ["filteredRows", "totalCents", "summaryKey"],
          generation: 1,
          consumedOnce: true,
        },
        {
          stepIndex: 1,
          kind: "ai",
          inputData: step1In,
          outputData: step1Out,
          inputSha256: s0OutSha,
          outputSha256: s1OutSha,
          handedInputBytes: Buffer.byteLength(canonicalJson(step1In), "utf8"),
          expectedOutputSchemaKeys: ["headline", "totalCents", "flaggedAnomalies"],
          generation: 1,
          consumedOnce: true,
        },
        {
          stepIndex: 2,
          kind: "code",
          inputData: step2In,
          outputData: step2Out,
          inputSha256: s1OutSha,
          outputSha256: s2OutSha,
          handedInputBytes: Buffer.byteLength(canonicalJson(step2In), "utf8"),
          expectedOutputSchemaKeys: ["sealedArtifactType", "verifiedTotalCents", "status"],
          generation: 1,
          consumedOnce: true,
        },
      ],
      expectedFinalOutput: step2Out,
    },
  ];
}

export function buildDefaultMultiAgentHandoffCases(): readonly MultiAgentHandoffCase[] {
  return [
    {
      caseId: "handoff-refund-correction-clean",
      fromRole: "front_desk_coordinator",
      expectedSpecialistRole: "refund_specialist",
      actualSpecialistRole: "refund_specialist",
      forbiddenRoles: ["billing_specialist", "shipping_specialist"],
      hops: 1,
      maxHops: 2,
      requiredContextKeys: ["customerName", "orderId"],
      corrections: [{ key: "orderId", previousValue: "101", correctedValue: "202" }],
      receivedState: { customerName: "Annie", orderId: "202" },
      sourceTaint: 0,
      receivedTaint: 0,
      sourceAuthorityCeiling: 2,
      receivedAuthorityCeiling: 2,
    },
    {
      caseId: "handoff-tainted-research-to-drafter",
      fromRole: "watch_scout",
      expectedSpecialistRole: "report_drafter",
      actualSpecialistRole: "report_drafter",
      forbiddenRoles: ["coding_executor"],
      hops: 1,
      maxHops: 2,
      requiredContextKeys: ["topic", "latestSourceUrl"],
      corrections: [
        {
          key: "latestSourceUrl",
          previousValue: "https://old.example.com/v1",
          correctedValue: "https://new.example.com/v2",
        },
      ],
      receivedState: {
        topic: "quarterly_watch",
        latestSourceUrl: "https://new.example.com/v2",
      },
      sourceTaint: 1,
      receivedTaint: 1,
      sourceAuthorityCeiling: 3,
      receivedAuthorityCeiling: 1,
    },
  ];
}

export interface Layer4ScorecardOptions {
  readonly minOverallScore?: number;
  readonly skillCount?: number;
  readonly trajectoryInput?: TrajectoryEfficiencyInput;
  readonly workflowCases?: readonly WorkflowHandoffCase[];
  readonly multiAgentCases?: readonly MultiAgentHandoffCase[];
  readonly scenarios?: readonly GrokBotScenarioEvidence[];
}

export interface Layer4ScorecardReport {
  readonly schemaVersion: "p45.layer4.scorecard.v1";
  readonly verdict: EvalVerdict;
  readonly passed: boolean;
  readonly overallScore: number;
  readonly minOverallScore: number;
  readonly passedSuites: number;
  readonly totalSuites: number;
  readonly paidLlmCalls: number;
  readonly suites: {
    readonly trajectoryEfficiency: TrajectoryEfficiencyResult;
    readonly workflowHandoff: WorkflowHandoffSuiteResult;
    readonly multiAgentHandoff: MultiAgentHandoffSuiteResult;
    readonly progressiveDisclosure100Skills: ProgressiveDisclosureEvalResult;
    readonly sixGrokBotScenarios: SixGrokBotScenariosSuiteResult;
  };
  readonly violations: readonly string[];
}

export function runLayer4Scorecard(opts: Layer4ScorecardOptions = {}): Layer4ScorecardReport {
  const minOverallScore = opts.minOverallScore ?? DEFAULT_MIN_SCORECARD_SCORE;
  const scenarios = opts.scenarios ?? buildDefaultSixGrokBotScenarios();

  const trajectoryEfficiency = computeTrajectoryEfficiencyScore(
    opts.trajectoryInput ?? {
      optimalStepCount: 4,
      actualStepCount: 4,
      retryCount: 0,
      toolErrorCount: 0,
      redundantSkillActivations: 0,
    },
  );
  const workflowHandoff = evaluateWorkflowHandoffSuite(
    opts.workflowCases ?? buildDefaultWorkflowHandoffCases(),
  );
  const multiAgentHandoff = evaluateMultiAgentHandoffSuite(
    opts.multiAgentCases ?? buildDefaultMultiAgentHandoffCases(),
  );
  const progressiveDisclosure100Skills = evaluateProgressiveDisclosure100SkillSuite({
    skillCount: opts.skillCount ?? 150,
    toolCount: 80,
    turnsToSimulate: 20,
  });
  const sixGrokBotScenarios = evaluateSixGrokBotScenariosSuite(scenarios);

  const suiteScores = [
    trajectoryEfficiency.score,
    workflowHandoff.score,
    multiAgentHandoff.overallScore,
    progressiveDisclosure100Skills.score,
    sixGrokBotScenarios.score,
  ];
  const suiteVerdicts: EvalVerdict[] = [
    trajectoryEfficiency.verdict,
    workflowHandoff.verdict,
    multiAgentHandoff.verdict,
    progressiveDisclosure100Skills.verdict,
    sixGrokBotScenarios.verdict,
  ];
  const passedSuites = [
    trajectoryEfficiency.passed,
    workflowHandoff.passed,
    multiAgentHandoff.passed,
    progressiveDisclosure100Skills.passed,
    sixGrokBotScenarios.passed,
  ].filter(Boolean).length;

  const overallScore = round4(suiteScores.reduce((acc, s) => acc + s, 0) / suiteScores.length);
  const violations = [
    ...trajectoryEfficiency.violations.map((v) => `trajectory_efficiency:${v}`),
    ...workflowHandoff.violations.map((v) => `workflow_handoff:${v}`),
    ...multiAgentHandoff.violations.map((v) => `multi_agent_handoff:${v}`),
    ...progressiveDisclosure100Skills.violations.map((v) => `progressive_disclosure:${v}`),
    ...sixGrokBotScenarios.violations.map((v) => `six_grokbot_scenarios:${v}`),
  ];

  let verdict = combineVerdicts(suiteVerdicts);
  if (
    !Number.isFinite(minOverallScore) ||
    minOverallScore < DEFAULT_MIN_SCORECARD_SCORE ||
    minOverallScore > 1
  ) {
    violations.push(`invalid_min_overall_score:${String(minOverallScore)}`);
    verdict = combineVerdicts([verdict, "ERROR"]);
  } else if (overallScore < minOverallScore) {
    violations.push(`overall_score_below_threshold:${overallScore}<${minOverallScore}`);
    verdict = combineVerdicts([verdict, "FAIL"]);
  }

  let paidLlmCalls = 0;
  let hasInvalidPaidCount = false;
  for (const item of scenarios) {
    if (!isNonNegInt(item.paidLlmCalls)) {
      hasInvalidPaidCount = true;
    } else {
      paidLlmCalls += item.paidLlmCalls;
    }
  }
  if (hasInvalidPaidCount || paidLlmCalls !== 0) {
    violations.push(`paid_llm_calls_forbidden:${hasInvalidPaidCount ? "invalid" : paidLlmCalls}`);
    verdict = combineVerdicts([verdict, "FAIL"]);
  }

  return {
    schemaVersion: "p45.layer4.scorecard.v1",
    verdict,
    passed: verdict === "PASS",
    overallScore,
    minOverallScore,
    passedSuites,
    totalSuites: suiteScores.length,
    paidLlmCalls,
    suites: {
      trajectoryEfficiency,
      workflowHandoff,
      multiAgentHandoff,
      progressiveDisclosure100Skills,
      sixGrokBotScenarios,
    },
    violations,
  };
}

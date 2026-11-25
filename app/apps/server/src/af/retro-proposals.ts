import { createHash } from "node:crypto";
import {
  type AfRetroRecommendation,
  type AfRetroReport,
  AfRetroReportSchema,
  type AttachedLxLesson,
  AttachedLxLessonSchema,
  type DefectOrDesignChangeProposal,
  type ExistingRetroProposalRef,
  ExistingRetroProposalRefSchema,
  type GateFirstProposal,
  type IncidentCohortLinkageInput,
  IncidentCohortLinkageInputSchema,
  type IncidentCohortLinkageReport,
  type LxExperienceDraftProposal,
  type RetroDeviceClass,
  type RetroInboxProposal,
  type RetroMetricsSummary,
  type RetroObservationsSummary,
  type RetroProposalContext,
  RetroProposalError,
  type RetroProposalProjection,
  type RetroProposalReviewInput,
  RetroProposalReviewInputSchema,
  type RetroProposalReviewResult,
  type RetroProposalScope,
  type RetroRecommendationSeverity,
  SAFE_LESSON_ID_RE,
  type SubtractLxSkillProposal,
} from "./retro-proposal-types";

export {
  type AfRetroCohort,
  AfRetroCohortSchema,
  type AfRetroComparability,
  AfRetroComparabilitySchema,
  type AfRetroObservations,
  AfRetroObservationsSchema,
  type AfRetroRecommendation,
  AfRetroRecommendationSchema,
  type AfRetroReport,
  AfRetroReportSchema,
  type AttachedLxLesson,
  AttachedLxLessonSchema,
  type DefectOrDesignChangeProposal,
  type DeskIncidentLink,
  DeskIncidentLinkSchema,
  type ExistingRetroProposalRef,
  ExistingRetroProposalRefSchema,
  type GateFirstProposal,
  INCIDENT_CLASSIFICATIONS,
  type IncidentClassification,
  type IncidentCohortLinkageInput,
  IncidentCohortLinkageInputSchema,
  type IncidentCohortLinkageReport,
  type LxExperienceDraftProposal,
  RETRO_DEVICE_CLASSES,
  RETRO_PROPOSAL_KINDS,
  RETRO_PROPOSAL_STAGES,
  RETRO_RECOMMENDATION_SEVERITIES,
  type RetroDeviceClass,
  type RetroInboxProposal,
  type RetroMetricsSummary,
  type RetroObservationsSummary,
  type RetroProposalContext,
  RetroProposalError,
  type RetroProposalKind,
  type RetroProposalProjection,
  type RetroProposalReviewInput,
  RetroProposalReviewInputSchema,
  type RetroProposalReviewResult,
  type RetroProposalScope,
  type RetroProposalStage,
  type RetroRecommendationSeverity,
  SAFE_LESSON_ID_RE,
  type StartedRunCohortEntry,
  StartedRunCohortEntrySchema,
  type SubtractLxSkillProposal,
} from "./retro-proposal-types";

const DEFAULT_MIN_COMPARABLE_RUNS = 1;
const DEFAULT_MIN_SUSTAINED_DONE_RUNS = 5;
const MAX_RETRO_JSON_BYTES = 2 * 1024 * 1024;
const PROJECT_ID_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/;
const UNSAFE_TEXT_RE = /[\0\u2028\u2029\p{Cc}\p{Cf}]/gu;
const FORBIDDEN_PROTO_KEYS: ReadonlySet<string> = new Set([
  "__proto__",
  "constructor",
  "prototype",
]);

const SEVERITY_RANK: Readonly<Record<RetroRecommendationSeverity, number>> = Object.freeze({
  high: 0,
  medium: 1,
  low: 2,
});

const KIND_RANK: Readonly<Record<RetroInboxProposal["kind"], number>> = Object.freeze({
  defect_or_design_change: 0,
  gate_first_note: 1,
  lx_experience_draft: 2,
  subtract_lx_skill: 3,
});

const CLASS_A_SURFACES: ReadonlySet<string> = new Set([
  "state",
  "permission",
  "permissions",
  "auth",
  "security",
  "safety",
  "invariant",
  "invariants",
  "ledger",
  "estop",
  "vault",
  "approval",
  "approvals",
  "boundary",
  "sandbox",
  "acl",
]);

const EXPLICIT_CLASS_J_SURFACES: ReadonlySet<string> = new Set([
  "gate_list",
  "gates",
  "reviewer",
  "test_paths",
  "review_node_input",
  "review_input",
  "verify_gate",
  "judge",
  "verifier",
]);

const EXPLICIT_CLASS_B_SURFACES: ReadonlySet<string> = new Set([
  "skills",
  "skill",
  "prompt_aid",
  "workflow_aid",
  "capability_aid",
  "experience",
  "lesson",
  "guidance",
]);

const GATE_FIRST_CATEGORIES: ReadonlySet<string> = new Set([
  "verify",
  "review",
  "cost",
  "reliability",
]);

function compareAscii(left: string, right: string): number {
  if (left < right) return -1;
  if (left > right) return 1;
  return 0;
}

function sanitizeLine(raw: string): string {
  return raw.replace(UNSAFE_TEXT_RE, "").replace(/\s+/g, " ").trim();
}

function normalizeModelId(raw: string | null | undefined): string | null {
  if (raw === null || raw === undefined) return null;
  const cleaned = sanitizeLine(raw);
  return cleaned.length > 0 ? cleaned : null;
}

function slugifySegment(raw: string, maxLen: number): string {
  const slug = raw
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, maxLen)
    .replace(/-+$/g, "");
  return slug || "general";
}

function shortHash(input: string): string {
  return createHash("sha256").update(input, "utf8").digest("hex").slice(0, 16);
}

function deepFreeze<T>(value: T, seen = new WeakSet<object>()): T {
  if (typeof value !== "object" || value === null) return value;
  const obj = value as object;
  if (seen.has(obj)) return value;
  seen.add(obj);
  if (Array.isArray(value)) {
    for (const item of value) {
      deepFreeze(item, seen);
    }
  } else {
    for (const child of Object.values(value as Record<string, unknown>)) {
      deepFreeze(child, seen);
    }
  }
  return Object.freeze(value);
}

export function parseAfRetroJson(rawJson: string): AfRetroReport {
  if (typeof rawJson !== "string" || rawJson.trim().length === 0) {
    throw new RetroProposalError("invalid_retro_json", "af retro JSON output must be non-empty");
  }
  if (Buffer.byteLength(rawJson, "utf8") > MAX_RETRO_JSON_BYTES || rawJson.includes("\0")) {
    throw new RetroProposalError(
      "invalid_retro_json",
      "af retro JSON output exceeds byte limit or contains null bytes",
    );
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(rawJson, (key, value) => {
      if (FORBIDDEN_PROTO_KEYS.has(key)) {
        throw new RetroProposalError(
          "invalid_retro_json",
          `Forbidden JSON property key in retro output: ${key}`,
        );
      }
      return value;
    });
  } catch (err) {
    if (err instanceof RetroProposalError) throw err;
    throw new RetroProposalError("invalid_retro_json", "Failed to parse af retro JSON output");
  }
  const validated = AfRetroReportSchema.safeParse(parsed);
  if (!validated.success) {
    throw new RetroProposalError(
      "invalid_retro_schema",
      `Invalid af-retro/1 schema: ${validated.error.issues[0]?.message ?? "validation failed"}`,
    );
  }
  return validated.data;
}

function parseReportInput(input: string | AfRetroReport): AfRetroReport {
  if (typeof input === "string") {
    return parseAfRetroJson(input);
  }
  let serialized: string;
  try {
    serialized = JSON.stringify(input);
  } catch {
    throw new RetroProposalError(
      "invalid_retro_json",
      "Retro report input is not JSON-serializable",
    );
  }
  return parseAfRetroJson(serialized);
}

function validateAttachedLessons(
  rawLessons: readonly AttachedLxLesson[] | undefined,
): readonly AttachedLxLesson[] {
  if (rawLessons === undefined) return [];
  if (!Array.isArray(rawLessons)) {
    throw new RetroProposalError("invalid_attached_lesson", "attachedLessons must be an array");
  }
  const validated: AttachedLxLesson[] = [];
  for (const rawLesson of rawLessons) {
    const parsed = AttachedLxLessonSchema.safeParse(rawLesson);
    if (!parsed.success) {
      throw new RetroProposalError(
        "invalid_attached_lesson",
        `Invalid attached lesson entry: ${parsed.error.issues[0]?.message ?? "validation failed"}`,
      );
    }
    const cleanModel = normalizeModelId(parsed.data.attachedAtModel);
    const cleanCategory = sanitizeLine(parsed.data.category).toLowerCase();
    if (!cleanModel || !cleanCategory) {
      throw new RetroProposalError(
        "invalid_attached_lesson",
        "Attached lesson requires printable attachedAtModel and category",
      );
    }
    validated.push({
      lessonId: parsed.data.lessonId,
      attachedAtModel: cleanModel,
      category: cleanCategory,
      relatedCodes: parsed.data.relatedCodes.map((code) => sanitizeLine(code)),
    });
  }
  return validated;
}

function splitTokens(raw: string): string[] {
  return raw
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter((token) => token.length > 0);
}

function hasClassASignal(raw: string): boolean {
  if (!raw) return false;
  if (CLASS_A_SURFACES.has(raw)) return true;
  return splitTokens(raw).some((token) => CLASS_A_SURFACES.has(token));
}

export function classifyProposalSurface(input: {
  targetSurface?: string | null;
  category: string;
  code: string;
}): RetroDeviceClass {
  const surface = input.targetSurface ? sanitizeLine(input.targetSurface).toLowerCase() : "";
  const category = sanitizeLine(input.category).toLowerCase();
  const code = sanitizeLine(input.code).toLowerCase();

  if (hasClassASignal(surface) || hasClassASignal(category) || hasClassASignal(code)) {
    return "A";
  }

  if (surface) {
    if (surface === "unknown") return "unknown";
    if (EXPLICIT_CLASS_J_SURFACES.has(surface) || GATE_FIRST_CATEGORIES.has(surface)) return "J";
    if (EXPLICIT_CLASS_B_SURFACES.has(surface)) return "B";
    return "unknown";
  }

  if (EXPLICIT_CLASS_J_SURFACES.has(category) || GATE_FIRST_CATEGORIES.has(category)) return "J";
  if (EXPLICIT_CLASS_B_SURFACES.has(category)) return "B";
  return "unknown";
}

function validateExistingProposals(
  rawRefs: readonly ExistingRetroProposalRef[] | undefined,
): Map<string, ExistingRetroProposalRef> {
  const byKey = new Map<string, ExistingRetroProposalRef>();
  if (rawRefs === undefined) return byKey;
  if (!Array.isArray(rawRefs)) {
    throw new RetroProposalError("invalid_existing_proposal", "existingProposals must be an array");
  }
  for (const rawRef of rawRefs) {
    const parsed = ExistingRetroProposalRefSchema.safeParse(rawRef);
    if (!parsed.success) {
      throw new RetroProposalError(
        "invalid_existing_proposal",
        `Invalid existing proposal entry: ${parsed.error.issues[0]?.message ?? "validation failed"}`,
      );
    }
    const cleanCategory = sanitizeLine(parsed.data.category).toLowerCase();
    const cleanCode = sanitizeLine(parsed.data.recommendationCode);
    const cleanId = sanitizeLine(parsed.data.proposalId);
    const cleanPrior = parsed.data.priorEvidence.map((e) => sanitizeLine(e)).filter(Boolean);
    const key = `${cleanCategory}:${cleanCode}`;
    if (byKey.has(key)) {
      throw new RetroProposalError(
        "duplicate_existing_proposal",
        `Duplicate existing proposal key: ${key}`,
      );
    }
    byKey.set(key, {
      proposalId: cleanId,
      category: cleanCategory,
      recommendationCode: cleanCode,
      priorEvidence: cleanPrior,
      recurrenceCount: parsed.data.recurrenceCount,
    });
  }
  return byKey;
}

function buildMetricsSummary(report: AfRetroReport): RetroMetricsSummary {
  const comparableRuns = report.outcomes.done + report.outcomes.aborted;
  const humanInterventions = report.outcomes.blocked_events + report.review.limit_reached;
  const costComplete = report.cost.usd_missing === 0 && report.cost.usd !== null;
  return Object.freeze({
    comparableRuns,
    doneRuns: report.outcomes.done,
    abortedRuns: report.outcomes.aborted,
    activeRuns: report.outcomes.active,
    reworkRenders: report.review.rework_renders,
    reviewRequestChanges: report.review.request_changes,
    humanInterventions,
    totalCostCalls: report.cost.calls,
    knownCostUsd: report.cost.known_usd,
    missingCostCalls: report.cost.usd_missing,
    costComplete,
  });
}

function buildScope(
  projectId: string,
  report: AfRetroReport,
  modelObserved: string | null,
  harnessVersion: string | null,
): RetroProposalScope {
  const compSet = new Set<string>();
  for (const run of report.runs) {
    const cleaned = normalizeModelId(run.composition);
    if (cleaned) compSet.add(cleaned);
  }
  const compositions = [...compSet].sort(compareAscii);
  return Object.freeze({
    projectId,
    compositions,
    modelObserved,
    harnessVersion,
  });
}

function buildCounterEvidence(report: AfRetroReport): string {
  const cleanDoneRuns = report.runs.filter(
    (r) =>
      r.status === "done" &&
      r.verify_failed === 0 &&
      r.verify_error === 0 &&
      r.review_request_changes === 0 &&
      r.rework_renders === 0,
  ).length;
  return `Counter-evidence: ${report.verify.green}/${report.verify.total} green verifies, ${report.review.approve}/${report.review.total} review approvals, ${cleanDoneRuns}/${report.runs.length} clean done runs (cost_missing_calls=${report.cost.usd_missing})`;
}

function mergeReinforcement(
  defaultProposalId: string,
  cleanEvidence: string,
  existing: ExistingRetroProposalRef | undefined,
): {
  proposalId: string;
  evidenceHistory: readonly string[];
  recurrenceCount: number;
  reinforcedFromProposalId: string | null;
} {
  if (!existing) {
    return {
      proposalId: defaultProposalId,
      evidenceHistory: [cleanEvidence],
      recurrenceCount: 1,
      reinforcedFromProposalId: null,
    };
  }
  const history = [...existing.priorEvidence];
  const isNewEvidence = !history.includes(cleanEvidence);
  if (isNewEvidence) {
    history.push(cleanEvidence);
  }
  const priorCount = existing.recurrenceCount ?? Math.max(1, existing.priorEvidence.length);
  return {
    proposalId: existing.proposalId,
    evidenceHistory: history,
    recurrenceCount: isNewEvidence ? priorCount + 1 : priorCount,
    reinforcedFromProposalId: existing.proposalId,
  };
}

function buildDefectOrDesignChangeProposal(
  projectId: string,
  deviceClass: "A" | "unknown",
  cleanCategory: string,
  cleanCode: string,
  cleanSurface: string | null,
  rec: AfRetroRecommendation,
  counterEvidence: string,
  scope: RetroProposalScope,
  minSustainedDoneRuns: number,
  existing: ExistingRetroProposalRef | undefined,
): DefectOrDesignChangeProposal {
  const cleanEvidence = sanitizeLine(rec.evidence);
  const cleanAction = sanitizeLine(rec.action);
  const defaultId = `prop_${shortHash(`defect|${projectId}|${deviceClass}|${cleanCode}|${cleanEvidence}`)}`;
  const reinforced = mergeReinforcement(defaultId, cleanEvidence, existing);
  const triggerCondition = `When ${cleanCategory} signal ${cleanCode} fires on surface ${cleanSurface ?? "unclassified"} in ${projectId}`;
  const removeWhen = `Close after non-author owner resolves root defect or design-change RFC and verifies >= ${minSustainedDoneRuns} clean runs`;
  return Object.freeze({
    proposalId: reinforced.proposalId,
    kind: "defect_or_design_change",
    deviceClass,
    routingTarget: "defect_or_design_change",
    applyCandidate: false,
    textOnly: true,
    proposalStatus: "proposed",
    effectVerified: false,
    severity: rec.severity,
    category: cleanCategory,
    recommendationCode: cleanCode,
    targetSurface: cleanSurface,
    title:
      deviceClass === "A"
        ? `Defect/Design-Change Review (Class A): ${cleanCode}`
        : `Defect/Design-Change Review (Unclassified Surface): ${cleanCode}`,
    triggerCondition,
    summarySentence: `Route to defect or design-change review (never capability skill): ${cleanAction}`,
    evidence: cleanEvidence,
    counterEvidence,
    evidenceHistory: reinforced.evidenceHistory,
    recurrenceCount: reinforced.recurrenceCount,
    reinforcedFromProposalId: reinforced.reinforcedFromProposalId,
    scope,
    removeWhen,
    requiresHumanApproval: true,
    requiresNonAuthorReviewer: true,
    autoApplied: false,
    mutatesLedger: false,
    mutatesRunInput: false,
    mutatesTreatmentDigest: false,
    maxAllowedStage: "proposed",
    provenance: "ledger",
  });
}

function buildGateFirstProposal(
  projectId: string,
  cleanCategory: string,
  cleanCode: string,
  cleanSurface: string | null,
  rec: AfRetroRecommendation,
  counterEvidence: string,
  scope: RetroProposalScope,
  minSustainedDoneRuns: number,
  existing: ExistingRetroProposalRef | undefined,
): GateFirstProposal {
  const cleanEvidence = sanitizeLine(rec.evidence);
  const cleanAction = sanitizeLine(rec.action);
  const defaultId = `prop_${shortHash(`gate|${projectId}|${cleanCode}|${cleanEvidence}`)}`;
  const reinforced = mergeReinforcement(defaultId, cleanEvidence, existing);
  const gateSuggestion = `Prefer deterministic lint/verify/profile gate before adding prompt guidance: ${cleanAction}`;
  const triggerCondition = `When ${cleanCategory} verifier/judge signal ${cleanCode} recurs in ${projectId}`;
  const removeWhen = `Retire text note after deterministic gate or reviewer check achieves >= ${minSustainedDoneRuns} clean runs with 0 ${cleanCode} signals`;
  return Object.freeze({
    proposalId: reinforced.proposalId,
    kind: "gate_first_note",
    deviceClass: "J",
    routingTarget: "text_proposal_only",
    applyCandidate: false,
    textOnly: true,
    proposalStatus: "proposed",
    effectVerified: false,
    severity: rec.severity,
    category: cleanCategory,
    recommendationCode: cleanCode,
    targetSurface: cleanSurface,
    title: `Gate-First (Class J): ${cleanCode}`,
    triggerCondition,
    summarySentence: gateSuggestion,
    gateSuggestion,
    evidence: cleanEvidence,
    counterEvidence,
    evidenceHistory: reinforced.evidenceHistory,
    recurrenceCount: reinforced.recurrenceCount,
    reinforcedFromProposalId: reinforced.reinforcedFromProposalId,
    scope,
    removeWhen,
    requiresHumanApproval: true,
    requiresNonAuthorReviewer: true,
    autoApplied: false,
    mutatesLedger: false,
    mutatesRunInput: false,
    mutatesTreatmentDigest: false,
    maxAllowedStage: "proposed",
    provenance: "ledger",
  });
}

function buildExperienceDraftProposal(
  projectId: string,
  cleanCategory: string,
  cleanCode: string,
  cleanSurface: string | null,
  rec: AfRetroRecommendation,
  modelObserved: string | null,
  counterEvidence: string,
  scope: RetroProposalScope,
  minSustainedDoneRuns: number,
  existing: ExistingRetroProposalRef | undefined,
): LxExperienceDraftProposal {
  const cleanEvidence = sanitizeLine(rec.evidence);
  const cleanAction = sanitizeLine(rec.action);
  const idDigest = shortHash(`lx|${projectId}|${cleanCategory}|${cleanCode}`).slice(0, 8);
  const lessonId = `lx-${slugifySegment(cleanCategory, 16)}-${slugifySegment(cleanCode, 32)}-${idDigest}`;
  if (!SAFE_LESSON_ID_RE.test(lessonId)) {
    throw new RetroProposalError(
      "invalid_lesson_id",
      `Generated lessonId failed validation: ${lessonId}`,
    );
  }
  const targetLessonPath = `.agent-flow/lessons/${lessonId}/EXPERIENCE.md`;
  const cue = `When working in ${projectId} on ${cleanCategory} flows matching ${cleanCode}`;
  const lesson = cleanAction;
  const removeWhen = `Retire after a verified model upgrade achieves >= ${minSustainedDoneRuns} consecutive done runs with 100% green verify, 0 review rework, and 0 ${cleanCode} signals`;
  const modelLabel = modelObserved ?? "unknown";
  const experienceMarkdown = [
    `# ${lessonId}`,
    "",
    `- **cue:** ${cue}`,
    `- **lesson:** ${lesson}`,
    `- **evidence:** ${cleanEvidence}`,
    `- **counter_evidence:** ${counterEvidence}`,
    `- **remove_when:** ${removeWhen}`,
    `- **model_observed:** ${modelLabel}`,
  ].join("\n");
  const defaultId = `prop_${shortHash(`lx_draft|${projectId}|${lessonId}|${cleanEvidence}`)}`;
  const reinforced = mergeReinforcement(defaultId, cleanEvidence, existing);

  return Object.freeze({
    proposalId: reinforced.proposalId,
    kind: "lx_experience_draft",
    deviceClass: "B",
    routingTarget: "human_review_candidate",
    applyCandidate: true,
    proposalStatus: "proposed",
    effectVerified: false,
    severity: rec.severity,
    category: cleanCategory,
    recommendationCode: cleanCode,
    targetSurface: cleanSurface,
    lessonId,
    targetLessonPath,
    cue,
    triggerCondition: cue,
    lesson,
    summarySentence: lesson,
    evidence: cleanEvidence,
    counterEvidence,
    evidenceHistory: reinforced.evidenceHistory,
    recurrenceCount: reinforced.recurrenceCount,
    reinforcedFromProposalId: reinforced.reinforcedFromProposalId,
    scope,
    removeWhen,
    modelObserved,
    modelObservedUnknown: modelObserved === null,
    experienceMarkdown,
    requiresHumanApproval: true,
    requiresNonAuthorReviewer: true,
    autoApplied: false,
    mutatesLedger: false,
    mutatesRunInput: false,
    mutatesTreatmentDigest: false,
    maxAllowedStage: "proposed",
    provenance: "ledger",
  });
}

function isCleanPostUpgradeGreenStreak(
  report: AfRetroReport,
  modelObserved: string,
  verifiedRunModels: Readonly<Record<string, string | null>> | undefined,
  minSustainedDoneRuns: number,
): boolean {
  if (report.outcomes.done < minSustainedDoneRuns) return false;
  if (
    report.outcomes.aborted > 0 ||
    report.outcomes.active > 0 ||
    report.outcomes.blocked_events > 0 ||
    report.outcomes.task_failures > 0 ||
    report.outcomes.provider_errors > 0
  ) {
    return false;
  }
  if (
    report.verify.total === 0 ||
    report.verify.green !== report.verify.total ||
    report.verify.failed > 0 ||
    report.verify.error > 0 ||
    report.verify.unavailable > 0 ||
    report.verify.incomplete > 0 ||
    report.verify.invalid > 0 ||
    report.verify.flaky > 0 ||
    report.verify.contract_broken > 0
  ) {
    return false;
  }
  if (
    report.review.request_changes > 0 ||
    report.review.rework_renders > 0 ||
    report.review.unavailable > 0 ||
    report.review.ungrounded_findings > 0 ||
    report.review.partial_or_failed_coverage > 0
  ) {
    return false;
  }
  if (report.cost.model_drift_calls > 0) return false;

  const targetModelLower = modelObserved.toLowerCase();
  for (const run of report.runs) {
    if (
      run.status !== "done" ||
      run.verify_total === 0 ||
      run.verify_failed > 0 ||
      run.verify_error > 0 ||
      run.verify_unavailable > 0 ||
      run.verify_incomplete > 0 ||
      run.verify_invalid > 0 ||
      run.verify_flaky > 0 ||
      run.review_request_changes > 0 ||
      run.rework_renders > 0
    ) {
      return false;
    }
    const contextRunModel =
      verifiedRunModels && Object.hasOwn(verifiedRunModels, run.run)
        ? verifiedRunModels[run.run]
        : undefined;
    let runModel: string | null = null;
    if (Array.isArray(run.models_observed) && run.models_observed.length > 0) {
      const normalizedModels = [
        ...new Set(
          run.models_observed
            .map((entry) => normalizeModelId(entry))
            .filter((entry): entry is string => entry !== null),
        ),
      ];
      if (normalizedModels.length === 1 && normalizedModels[0]?.toLowerCase() !== "unknown") {
        runModel = normalizedModels[0] ?? null;
      }
    } else {
      const rawRunModel = run.model_observed !== undefined ? run.model_observed : contextRunModel;
      runModel = typeof rawRunModel === "string" ? normalizeModelId(rawRunModel) : null;
    }
    if (!runModel || runModel.toLowerCase() !== targetModelLower) {
      return false;
    }
  }
  return true;
}

function buildSubtractionProposals(
  projectId: string,
  report: AfRetroReport,
  modelObserved: string | null,
  verifiedRunModels: Readonly<Record<string, string | null>> | undefined,
  attachedLessons: readonly AttachedLxLesson[],
  minSustainedDoneRuns: number,
  counterEvidence: string,
  scope: RetroProposalScope,
): readonly SubtractLxSkillProposal[] {
  if (!modelObserved || attachedLessons.length === 0) return [];
  if (
    !isCleanPostUpgradeGreenStreak(report, modelObserved, verifiedRunModels, minSustainedDoneRuns)
  ) {
    return [];
  }

  const activeCodes = new Set(report.recommendations.map((rec) => sanitizeLine(rec.code)));
  const activeCategories = new Set(
    report.recommendations.map((rec) => sanitizeLine(rec.category).toLowerCase()),
  );
  const currentModelLower = modelObserved.toLowerCase();
  const proposals: SubtractLxSkillProposal[] = [];

  for (const lesson of attachedLessons) {
    if (lesson.attachedAtModel.toLowerCase() === currentModelLower) continue;
    if (activeCategories.has(lesson.category)) continue;
    if (lesson.relatedCodes.some((code) => activeCodes.has(code))) continue;

    const evidence = `Verified post-upgrade streak on ${modelObserved} (attached at ${lesson.attachedAtModel}): ${report.outcomes.done} done runs, ${report.verify.green}/${report.verify.total} green verify, 0 rework, 0 drift`;
    const triggerCondition = `When attached lesson ${lesson.lessonId} (${lesson.category}, attached at ${lesson.attachedAtModel}) reaches >= ${minSustainedDoneRuns} clean done runs on ${modelObserved} with 0 active related recommendations`;
    const summarySentence = `Propose detaching ${lesson.lessonId} after verified post-upgrade clean streak on ${modelObserved}`;
    const removeWhen = `Close subtraction proposal if ${lesson.category} regressions or related signals (${lesson.relatedCodes.join(", ")}) recur before or after detach`;
    const proposalId = `prop_${shortHash(`subtract|${projectId}|${lesson.lessonId}|${currentModelLower}`)}`;
    proposals.push(
      Object.freeze({
        proposalId,
        kind: "subtract_lx_skill",
        deviceClass: "B",
        routingTarget: "human_review_candidate",
        applyCandidate: true,
        proposalStatus: "proposed",
        effectVerified: false,
        severity: "low",
        category: lesson.category,
        lessonId: lesson.lessonId,
        triggerCondition,
        summarySentence,
        removeWhen,
        attachedAtModel: lesson.attachedAtModel,
        currentModelObserved: modelObserved,
        sustainedDoneRuns: report.outcomes.done,
        evidence,
        counterEvidence,
        scope,
        suggestedHumanCommand: `af skill detach ${lesson.lessonId}`,
        requiresHumanApproval: true,
        requiresNonAuthorReviewer: true,
        autoApplied: false,
        mutatesLedger: false,
        mutatesRunInput: false,
        mutatesTreatmentDigest: false,
        maxAllowedStage: "proposed",
        provenance: "ledger",
      }),
    );
  }
  return proposals;
}

function proposalSortKey(proposal: RetroInboxProposal): string {
  if (proposal.kind === "subtract_lx_skill") return proposal.lessonId;
  return `${proposal.recommendationCode}:${proposal.category}`;
}

export function projectRetroProposals(
  input: string | AfRetroReport,
  ctx: RetroProposalContext,
): RetroProposalProjection {
  const projectId = ctx.projectId.trim();
  if (!PROJECT_ID_RE.test(projectId) || projectId.includes("..")) {
    throw new RetroProposalError(
      "invalid_project_id",
      `Invalid projectId for retro proposal projection: ${ctx.projectId}`,
    );
  }
  const minComparableRuns = ctx.minComparableRuns ?? DEFAULT_MIN_COMPARABLE_RUNS;
  if (
    typeof minComparableRuns !== "number" ||
    !Number.isInteger(minComparableRuns) ||
    minComparableRuns < 1
  ) {
    throw new RetroProposalError(
      "invalid_projection_options",
      "minComparableRuns must be a positive integer",
    );
  }
  const minSustainedDoneRuns =
    ctx.minSustainedDoneRunsForSubtraction ?? DEFAULT_MIN_SUSTAINED_DONE_RUNS;
  if (
    typeof minSustainedDoneRuns !== "number" ||
    !Number.isInteger(minSustainedDoneRuns) ||
    minSustainedDoneRuns < 1
  ) {
    throw new RetroProposalError(
      "invalid_projection_options",
      "minSustainedDoneRunsForSubtraction must be a positive integer",
    );
  }
  const attachedLessons = validateAttachedLessons(ctx.attachedLessons);
  const existingByKey = validateExistingProposals(ctx.existingProposals);
  const modelObserved = normalizeModelId(ctx.modelObserved);
  const harnessVersion = normalizeModelId(ctx.harnessVersion);
  const report = parseReportInput(input);
  const metricsSummary = buildMetricsSummary(report);
  const scope = buildScope(projectId, report, modelObserved, harnessVersion);
  const counterEvidence = buildCounterEvidence(report);
  const observationsSummary: RetroObservationsSummary | null = report.observations
    ? Object.freeze({
        confirmedStartedRuns: report.observations.confirmed_started_runs,
        unreadableRuns: report.observations.unreadable_runs ?? 0,
        cohortCount: report.observations.cohorts.length,
        comparabilityStatus: report.observations.comparability.status,
        comparabilityReason: report.observations.comparability.reason
          ? sanitizeLine(report.observations.comparability.reason)
          : null,
      })
    : null;

  const holdReasons: string[] = [];
  if (report.observations?.comparability.status === "withheld") {
    const reason = report.observations.comparability.reason
      ? sanitizeLine(report.observations.comparability.reason)
      : "observational_p0_only";
    holdReasons.push(`core_comparability_withheld: ${reason}`);
  }
  if (metricsSummary.comparableRuns < minComparableRuns) {
    holdReasons.push(
      `insufficient_comparable_runs: observed=${metricsSummary.comparableRuns}, required>=${minComparableRuns}`,
    );
  }
  if (holdReasons.length > 0) {
    return deepFreeze({
      format: "af-retro-proposals/1" as const,
      projectId,
      sourceFormat: "af-retro/1" as const,
      readOnly: true as const,
      llmCallsUsed: 0 as const,
      runsAnalyzed: report.runs_analyzed,
      modelObserved,
      metricsSummary,
      observationsSummary,
      judgmentHeld: true,
      holdReasons,
      maxAllowedStage: "proposed" as const,
      mutatesRunInput: false as const,
      mutatesLedger: false as const,
      mutatesTreatmentDigest: false as const,
      mutatesEvalCriteria: false as const,
      proposals: [],
    });
  }

  const proposals: RetroInboxProposal[] = [];
  const seenRecommendationKeys = new Set<string>();

  for (const rec of report.recommendations) {
    const cleanCategory = sanitizeLine(rec.category).toLowerCase();
    const cleanCode = sanitizeLine(rec.code);
    const cleanSurface = rec.targetSurface ? sanitizeLine(rec.targetSurface).toLowerCase() : null;
    const dedupKey = `${cleanCategory}:${cleanCode}`;
    if (seenRecommendationKeys.has(dedupKey)) continue;
    seenRecommendationKeys.add(dedupKey);

    const existingRef = existingByKey.get(dedupKey);
    const deviceClass = classifyProposalSurface({
      targetSurface: cleanSurface,
      category: cleanCategory,
      code: cleanCode,
    });

    if (deviceClass === "A" || deviceClass === "unknown") {
      proposals.push(
        buildDefectOrDesignChangeProposal(
          projectId,
          deviceClass,
          cleanCategory,
          cleanCode,
          cleanSurface,
          rec,
          counterEvidence,
          scope,
          minSustainedDoneRuns,
          existingRef,
        ),
      );
      continue;
    }

    if (deviceClass === "J") {
      proposals.push(
        buildGateFirstProposal(
          projectId,
          cleanCategory,
          cleanCode,
          cleanSurface,
          rec,
          counterEvidence,
          scope,
          minSustainedDoneRuns,
          existingRef,
        ),
      );
      continue;
    }

    proposals.push(
      buildExperienceDraftProposal(
        projectId,
        cleanCategory,
        cleanCode,
        cleanSurface,
        rec,
        modelObserved,
        counterEvidence,
        scope,
        minSustainedDoneRuns,
        existingRef,
      ),
    );
  }

  proposals.push(
    ...buildSubtractionProposals(
      projectId,
      report,
      modelObserved,
      ctx.verifiedRunModels,
      attachedLessons,
      minSustainedDoneRuns,
      counterEvidence,
      scope,
    ),
  );

  proposals.sort((left, right) => {
    const kindDiff = KIND_RANK[left.kind] - KIND_RANK[right.kind];
    if (kindDiff !== 0) return kindDiff;
    const sevDiff = SEVERITY_RANK[left.severity] - SEVERITY_RANK[right.severity];
    if (sevDiff !== 0) return sevDiff;
    const keyDiff = compareAscii(proposalSortKey(left), proposalSortKey(right));
    if (keyDiff !== 0) return keyDiff;
    return compareAscii(left.proposalId, right.proposalId);
  });

  return deepFreeze({
    format: "af-retro-proposals/1" as const,
    projectId,
    sourceFormat: "af-retro/1" as const,
    readOnly: true as const,
    llmCallsUsed: 0 as const,
    runsAnalyzed: report.runs_analyzed,
    modelObserved,
    metricsSummary,
    observationsSummary,
    judgmentHeld: false,
    holdReasons: [],
    maxAllowedStage: "proposed" as const,
    mutatesRunInput: false as const,
    mutatesLedger: false as const,
    mutatesTreatmentDigest: false as const,
    mutatesEvalCriteria: false as const,
    proposals,
  });
}

export function evaluateRetroProposalReview(
  rawInput: RetroProposalReviewInput,
): RetroProposalReviewResult {
  const parsed = RetroProposalReviewInputSchema.safeParse(rawInput);
  if (!parsed.success) {
    return Object.freeze({
      proposalId: "",
      allowed: false,
      code: "invalid_review_input",
      resultingStatus: "held_for_evidence",
      maxAllowedStage: "proposed" as const,
      mutatesRunInput: false as const,
      mutatesLedger: false as const,
      mutatesTreatmentDigest: false as const,
      mutatesEvalCriteria: false as const,
      message: `Invalid proposal review input: ${parsed.error.issues[0]?.message ?? "validation failed"}`,
    });
  }
  const input = parsed.data;
  const proposalId = sanitizeLine(input.proposal.proposalId);
  const authorId = sanitizeLine(input.authorId).normalize("NFKC");
  const reviewerId = sanitizeLine(input.reviewerId).normalize("NFKC");
  const baseFlags = {
    proposalId,
    maxAllowedStage: "proposed" as const,
    mutatesRunInput: false as const,
    mutatesLedger: false as const,
    mutatesTreatmentDigest: false as const,
    mutatesEvalCriteria: false as const,
  };

  if (!proposalId || !authorId || !reviewerId) {
    return Object.freeze({
      ...baseFlags,
      allowed: false,
      code: "invalid_reviewer_or_author",
      resultingStatus: "held_for_evidence",
      message: "Proposal review requires non-empty proposalId, authorId, and reviewerId",
    });
  }

  if (authorId.toLowerCase() === reviewerId.toLowerCase()) {
    return Object.freeze({
      ...baseFlags,
      allowed: false,
      code: "self_approval_forbidden",
      resultingStatus: "held_for_evidence",
      message: "Proposal author cannot approve or review their own proposal",
    });
  }

  const targetStage = input.targetStage ?? "proposed";
  if (targetStage !== "proposed") {
    return Object.freeze({
      ...baseFlags,
      allowed: false,
      code: "stage_locked_before_m7_g7",
      resultingStatus: "proposed",
      message: `Stage ${targetStage} is forbidden before M7/G7 runner isolation and separate approval`,
    });
  }

  if (input.confirmedDeviceClass !== input.proposal.deviceClass) {
    return Object.freeze({
      ...baseFlags,
      allowed: false,
      code: "device_class_confirmation_mismatch",
      resultingStatus: "held_for_evidence",
      message: "Non-author reviewer must confirm matching A/J/B/unknown surface classification",
    });
  }

  if (
    (input.proposal.deviceClass === "A" || input.proposal.deviceClass === "unknown") &&
    input.decision === "approve_draft"
  ) {
    return Object.freeze({
      ...baseFlags,
      allowed: false,
      code: "class_a_or_unknown_must_route_to_defect",
      resultingStatus: "routed_to_defect",
      message: "Class A or unclassified proposals must be routed to defect or design-change review",
    });
  }

  if (
    input.proposal.deviceClass === "J" &&
    input.decision === "approve_draft" &&
    input.intent === "apply_candidate"
  ) {
    return Object.freeze({
      ...baseFlags,
      allowed: false,
      code: "class_j_text_proposal_only",
      resultingStatus: "proposed",
      message: "Class J verifier/judge surfaces allow text proposals only",
    });
  }

  const resultingStatus =
    input.decision === "reject"
      ? "rejected"
      : input.decision === "route_to_defect"
        ? "routed_to_defect"
        : input.decision === "request_more_evidence"
          ? "held_for_evidence"
          : "proposed";

  return Object.freeze({
    ...baseFlags,
    allowed: true,
    code: "review_recorded",
    resultingStatus,
    message: "Non-author human review recorded without mutating run inputs or ledger",
  });
}

function sanitizeSafeIdentifier(raw: string, fieldName: string): string {
  const cleaned = sanitizeLine(raw);
  if (!cleaned || cleaned !== raw.trim()) {
    throw new RetroProposalError(
      "invalid_incident_cohort",
      `Field ${fieldName} contains disallowed control or bidi characters`,
    );
  }
  return cleaned;
}

export function linkIncidentCohortToStartedRuns(
  rawInput: IncidentCohortLinkageInput,
): IncidentCohortLinkageReport {
  const parsed = IncidentCohortLinkageInputSchema.safeParse(rawInput);
  if (!parsed.success) {
    throw new RetroProposalError(
      "invalid_incident_cohort",
      `Invalid incident cohort linkage input: ${parsed.error.issues[0]?.message ?? "validation failed"}`,
    );
  }
  const input = parsed.data;
  const projectId = input.projectId.trim();
  if (!PROJECT_ID_RE.test(projectId) || projectId.includes("..")) {
    throw new RetroProposalError(
      "invalid_project_id",
      `Invalid projectId for incident cohort linkage: ${input.projectId}`,
    );
  }
  if (input.startedRuns.length !== input.totalStartedRuns) {
    throw new RetroProposalError(
      "incomplete_started_run_cohort",
      `Started-run cohort must include all started runs (${input.totalStartedRuns}), not a filtered subset (${input.startedRuns.length})`,
    );
  }

  const runById = new Map<string, (typeof input.startedRuns)[number]>();
  let done = 0;
  let aborted = 0;
  let active = 0;
  for (const run of input.startedRuns) {
    const cleanRunId = sanitizeSafeIdentifier(run.runId, "runId");
    if (runById.has(cleanRunId)) {
      throw new RetroProposalError(
        "duplicate_started_run",
        `Duplicate runId in started-run cohort: ${cleanRunId}`,
      );
    }
    runById.set(cleanRunId, run);
    if (run.status === "done") done += 1;
    else if (run.status === "aborted") aborted += 1;
    else active += 1;
  }

  const seenIncidents = new Set<string>();
  const linkedRunIds = new Set<string>();
  const confirmedIssues = new Set<string>();
  const regressionTests = new Set<string>();
  const linkedPrs = new Set<string>();

  let confirmedRecurrenceCount = 0;
  let misclassifiedOrDuplicateCount = 0;
  let unobservedCount = 0;
  let unconfirmedCount = 0;
  let unmatchedRunIncidentCount = 0;

  for (const incident of input.incidents) {
    const cleanIncidentId = sanitizeSafeIdentifier(incident.incidentId, "incidentId");
    const cleanRunId = sanitizeSafeIdentifier(incident.runId, "incident.runId");
    if (seenIncidents.has(cleanIncidentId)) {
      throw new RetroProposalError(
        "duplicate_incident",
        `Duplicate incidentId in cohort linkage: ${cleanIncidentId}`,
      );
    }
    seenIncidents.add(cleanIncidentId);

    if (!runById.has(cleanRunId)) {
      unmatchedRunIncidentCount += 1;
      continue;
    }

    if (!incident.ownerConfirmed) {
      unconfirmedCount += 1;
      continue;
    }

    linkedRunIds.add(cleanRunId);

    if (incident.classification === "confirmed_recurrence") {
      confirmedRecurrenceCount += 1;
      if (incident.linkedIssueId) {
        confirmedIssues.add(sanitizeSafeIdentifier(incident.linkedIssueId, "linkedIssueId"));
      }
      if (incident.linkedRegressionTestId) {
        regressionTests.add(
          sanitizeSafeIdentifier(incident.linkedRegressionTestId, "linkedRegressionTestId"),
        );
      }
      if (incident.linkedPrId) {
        linkedPrs.add(sanitizeSafeIdentifier(incident.linkedPrId, "linkedPrId"));
      }
    } else if (
      incident.classification === "misclassified" ||
      incident.classification === "duplicate"
    ) {
      misclassifiedOrDuplicateCount += 1;
    } else {
      unobservedCount += 1;
    }
  }

  const verifiedDeployedRunIds = [
    ...new Set(
      (input.deployedSampleRunIds ?? [])
        .map((runId) => sanitizeSafeIdentifier(runId, "deployedSampleRunIds"))
        .filter((runId) => runById.has(runId)),
    ),
  ].sort(compareAscii);

  const effectStatus =
    verifiedDeployedRunIds.length === 0
      ? "unverified_no_deployed_sample"
      : "observed_pending_controlled_eval";

  return deepFreeze({
    format: "af-retro-incident-cohort/1" as const,
    projectId,
    readOnly: true as const,
    startedRunCohort: {
      totalStarted: input.startedRuns.length,
      done,
      aborted,
      active,
      includesNonDoneRuns: aborted > 0 || active > 0,
      linkedRunCount: linkedRunIds.size,
    },
    incidentBreakdown: {
      confirmedRecurrenceCount,
      misclassifiedOrDuplicateCount,
      unobservedCount,
      unconfirmedCount,
      unmatchedRunIncidentCount,
    },
    linkedArtifacts: {
      confirmedIssueCount: confirmedIssues.size,
      regressionTestCount: regressionTests.size,
      prCount: linkedPrs.size,
      countsAreNotEffectProof: true as const,
    },
    deployedSample: {
      deployedRunCount: verifiedDeployedRunIds.length,
      verifiedDeployedRunIds,
    },
    effectStatus,
    effectVerified: false as const,
    effectDeclared: false as const,
    maxAllowedStage: "proposed" as const,
    mutatesRunInput: false as const,
    mutatesLedger: false as const,
    mutatesTreatmentDigest: false as const,
    mutatesEvalCriteria: false as const,
  });
}

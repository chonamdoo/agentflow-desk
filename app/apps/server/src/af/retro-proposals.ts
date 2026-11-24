import { createHash } from "node:crypto";
import {
  type AfRetroRecommendation,
  type AfRetroReport,
  AfRetroReportSchema,
  type AttachedLxLesson,
  AttachedLxLessonSchema,
  type GateFirstProposal,
  type LxExperienceDraftProposal,
  type RetroInboxProposal,
  type RetroProposalContext,
  RetroProposalError,
  type RetroProposalProjection,
  type RetroRecommendationSeverity,
  SAFE_LESSON_ID_RE,
  type SubtractLxSkillProposal,
} from "./retro-proposal-types";

export {
  type AfRetroRecommendation,
  AfRetroRecommendationSchema,
  type AfRetroReport,
  AfRetroReportSchema,
  type AttachedLxLesson,
  AttachedLxLessonSchema,
  type GateFirstProposal,
  type LxExperienceDraftProposal,
  RETRO_DEVICE_CLASSES,
  RETRO_PROPOSAL_KINDS,
  RETRO_RECOMMENDATION_SEVERITIES,
  type RetroDeviceClass,
  type RetroInboxProposal,
  type RetroProposalContext,
  RetroProposalError,
  type RetroProposalKind,
  type RetroProposalProjection,
  type RetroRecommendationSeverity,
  SAFE_LESSON_ID_RE,
  type SubtractLxSkillProposal,
} from "./retro-proposal-types";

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
  gate_first_note: 0,
  lx_experience_draft: 1,
  subtract_lx_skill: 2,
});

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

function buildGateFirstProposal(
  projectId: string,
  cleanCategory: string,
  cleanCode: string,
  rec: AfRetroRecommendation,
): GateFirstProposal {
  const cleanEvidence = sanitizeLine(rec.evidence);
  const cleanAction = sanitizeLine(rec.action);
  const proposalId = `prop_${shortHash(`gate|${projectId}|${cleanCode}|${cleanEvidence}`)}`;
  return Object.freeze({
    proposalId,
    kind: "gate_first_note",
    deviceClass: "J",
    severity: rec.severity,
    category: cleanCategory,
    recommendationCode: cleanCode,
    title: `Gate-First (Class J): ${cleanCode}`,
    gateSuggestion: `Prefer deterministic lint/verify/profile gate before adding prompt guidance: ${cleanAction}`,
    evidence: cleanEvidence,
    requiresHumanApproval: true,
    autoApplied: false,
    mutatesLedger: false,
    provenance: "ledger",
  });
}

function buildExperienceDraftProposal(
  projectId: string,
  cleanCategory: string,
  cleanCode: string,
  rec: AfRetroRecommendation,
  modelObserved: string | null,
  minSustainedDoneRuns: number,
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
    `- **remove_when:** ${removeWhen}`,
    `- **model_observed:** ${modelLabel}`,
  ].join("\n");
  const proposalId = `prop_${shortHash(`lx_draft|${projectId}|${lessonId}|${cleanEvidence}`)}`;

  return Object.freeze({
    proposalId,
    kind: "lx_experience_draft",
    deviceClass: "B",
    severity: rec.severity,
    category: cleanCategory,
    recommendationCode: cleanCode,
    lessonId,
    targetLessonPath,
    cue,
    lesson,
    evidence: cleanEvidence,
    removeWhen,
    modelObserved,
    modelObservedUnknown: modelObserved === null,
    experienceMarkdown,
    requiresHumanApproval: true,
    autoApplied: false,
    mutatesLedger: false,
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
    const rawRunModel = run.model_observed !== undefined ? run.model_observed : contextRunModel;
    const runModel = typeof rawRunModel === "string" ? normalizeModelId(rawRunModel) : null;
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
    const proposalId = `prop_${shortHash(`subtract|${projectId}|${lesson.lessonId}|${currentModelLower}`)}`;
    proposals.push(
      Object.freeze({
        proposalId,
        kind: "subtract_lx_skill",
        deviceClass: "B",
        severity: "low",
        category: lesson.category,
        lessonId: lesson.lessonId,
        attachedAtModel: lesson.attachedAtModel,
        currentModelObserved: modelObserved,
        sustainedDoneRuns: report.outcomes.done,
        evidence,
        suggestedHumanCommand: `af skill detach ${lesson.lessonId}`,
        requiresHumanApproval: true,
        autoApplied: false,
        mutatesLedger: false,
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
  const modelObserved = normalizeModelId(ctx.modelObserved);
  const report = parseReportInput(input);

  const proposals: RetroInboxProposal[] = [];
  const seenRecommendationKeys = new Set<string>();

  for (const rec of report.recommendations) {
    const cleanCategory = sanitizeLine(rec.category).toLowerCase();
    const cleanCode = sanitizeLine(rec.code);
    const dedupKey = `${cleanCategory}:${cleanCode}`;
    if (seenRecommendationKeys.has(dedupKey)) continue;
    seenRecommendationKeys.add(dedupKey);

    if (GATE_FIRST_CATEGORIES.has(cleanCategory)) {
      proposals.push(buildGateFirstProposal(projectId, cleanCategory, cleanCode, rec));
    }
    proposals.push(
      buildExperienceDraftProposal(
        projectId,
        cleanCategory,
        cleanCode,
        rec,
        modelObserved,
        minSustainedDoneRuns,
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
    runsAnalyzed: report.runs_analyzed,
    modelObserved,
    proposals,
  });
}

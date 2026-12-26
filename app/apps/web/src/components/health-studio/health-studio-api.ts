import { z } from "zod";
import { ApiRequestError, serverOrigin } from "@/lib/api";
import { MESSAGES, type MessageKey } from "@/lib/i18n";
import {
  describeErrorCode,
  describeRequestError,
  deviceRefusal,
  type Translate,
} from "@/lib/request-error";

export type HealthWindowDays = 7 | 14 | 30 | 90;
export const DEFAULT_HEALTH_WINDOW_DAYS: HealthWindowDays = 7;
export const HEALTH_WINDOW_OPTIONS: readonly HealthWindowDays[] = [7, 14, 30, 90];

export const BotHealthStatusSchema = z.enum(["healthy", "degraded", "failing", "idle"]);
export type BotHealthStatus = z.infer<typeof BotHealthStatusSchema>;

export const BotHealthEntrySchema = z.object({
  botId: z.string(),
  slug: z.string(),
  displayName: z.string(),
  state: z.string(),
  pinnedSkillCount: z.number(),
  totalAssistantMessages: z.number(),
  doneCount: z.number(),
  failedCount: z.number(),
  openCount: z.number(),
  successRate: z.number().nullable(),
  usageTurns: z.number(),
  inputTokens: z.number(),
  cacheReadTokens: z.number(),
  cacheWriteTokens: z.number(),
  cacheHitRatio: z.number().nullable(),
  estimatedCostUsd: z.number(),
  healthStatus: BotHealthStatusSchema,
});
export type BotHealthEntry = z.infer<typeof BotHealthEntrySchema>;

export const SkillHealthEntrySchema = z.object({
  skillId: z.string(),
  pinnedBotCount: z.number(),
  bundledPresent: z.boolean(),
  activeBots: z.array(z.string()),
  healthyBots: z.number(),
  failingBots: z.number(),
  sampleCount: z.number().optional(),
  activationCount: z.number().optional(),
});
export type SkillHealthEntry = z.infer<typeof SkillHealthEntrySchema>;

export const BotSkillHealthTotalsSchema = z.object({
  windowDays: z.number(),
  totalBots: z.number(),
  healthyBots: z.number(),
  degradedBots: z.number(),
  failingBots: z.number(),
  idleBots: z.number(),
  totalPinnedSkills: z.number(),
  openOrphanedMessages: z.number(),
  overallCacheHitRatio: z.number().nullable(),
});
export type BotSkillHealthTotals = z.infer<typeof BotSkillHealthTotalsSchema>;

export const BotSkillHealthSummarySchema = z.object({
  schemaVersion: z.string(),
  generatedAt: z.string(),
  windowDays: z.number(),
  bundledSkillCount: z.number(),
  summary: BotSkillHealthTotalsSchema,
  bots: z.array(BotHealthEntrySchema),
  skills: z.array(SkillHealthEntrySchema),
});
export type BotSkillHealthSummary = z.infer<typeof BotSkillHealthSummarySchema>;

export const ReproSurfaceSchema = z.enum(["web", "gpui", "ios", "android", "api"]);
export type ReproSurface = z.infer<typeof ReproSurfaceSchema>;

export const IncidentSeveritySchema = z.enum(["critical", "high", "medium", "low"]);
export type IncidentSeverity = z.infer<typeof IncidentSeveritySchema>;

export const ReproApprovalStatusSchema = z.enum([
  "awaiting_owner_approval",
  "approved_for_sandbox",
  "rejected",
]);
export type ReproApprovalStatus = z.infer<typeof ReproApprovalStatusSchema>;

export const ParsedIncidentSignalsSchema = z.object({
  httpStatuses: z.array(z.number()),
  errorClasses: z.array(z.string()),
  routes: z.array(z.string()),
  selectors: z.array(z.string()),
  candidateRefs: z.array(z.string()),
  featureMapJourneys: z.array(z.string()),
});
export type ParsedIncidentSignals = z.infer<typeof ParsedIncidentSignalsSchema>;

export const ReproStepSpecSchema = z.object({
  stepIndex: z.number(),
  id: z.string(),
  title: z.string(),
  tool: z.string(),
  targetRef: z.string().nullable(),
  actionSummary: z.string(),
  readOnly: z.boolean(),
  requiresApproval: z.boolean(),
  maxDurationSec: z.number(),
});
export type ReproStepSpec = z.infer<typeof ReproStepSpecSchema>;

export const ReproEvidenceReceiptSchema = z.object({
  specSha256: z.string(),
  redactionApplied: z.boolean(),
  redactedFieldCount: z.number(),
  paidLlmCalls: z.number(),
  autoMutate: z.boolean(),
  notAfRunDone: z.boolean(),
  verifiedScope: z.array(z.string()),
  unverifiedScope: z.array(z.string()),
});
export type ReproEvidenceReceipt = z.infer<typeof ReproEvidenceReceiptSchema>;

const ReproLeaseSchema = z.object({
  projectId: z.string(),
  commitSha: z.string(),
  targetNodeId: z.string().nullable(),
  deviceId: z.string().nullable(),
  generation: z.number(),
  attemptState: z.string().nullable(),
});

const ReproExecutionResultSchema = z.object({
  outcome: z.string(),
  verdict: z.string().nullable(),
  code: z.string().nullable(),
});

const ReproCleanupReceiptSchema = z.object({ cleanedAt: z.string() });

export const OncallReproPlanSchema = z.object({
  schemaVersion: z.string(),
  planId: z.string(),
  createdAt: z.string(),
  updatedAt: z.string(),
  title: z.string(),
  incidentSummary: z.string(),
  surface: ReproSurfaceSchema,
  severity: IncidentSeveritySchema,
  baselineRef: z.string(),
  targetRef: z.string(),
  affectedRoute: z.string().nullable(),
  targetUrl: z.string().nullable(),
  executionMode: z.string(),
  approvalStatus: ReproApprovalStatusSchema,
  decisionActor: z.string().nullable(),
  decisionReason: z.string().nullable(),
  decidedAt: z.string().nullable(),
  signals: ParsedIncidentSignalsSchema,
  steps: z.array(ReproStepSpecSchema),
  evidenceReceipt: ReproEvidenceReceiptSchema,
  activeLease: ReproLeaseSchema.optional(),
  executionResult: ReproExecutionResultSchema.optional(),
  cleanupReceipt: ReproCleanupReceiptSchema.optional(),
});
export type OncallReproPlan = z.infer<typeof OncallReproPlanSchema>;

export const OncallReproRunsResponseSchema = z.object({
  schemaVersion: z.string(),
  generatedAt: z.string(),
  total: z.number(),
  awaitingApproval: z.number(),
  approved: z.number(),
  rejected: z.number(),
  runs: z.array(OncallReproPlanSchema),
});
export type OncallReproRunsResponse = z.infer<typeof OncallReproRunsResponseSchema>;

export const OncallReproPlanEnvelopeSchema = z.object({
  plan: OncallReproPlanSchema,
});

export interface CreateReproPlanInput {
  readonly title: string;
  readonly incidentSummary: string;
  readonly errorLog?: string;
  readonly surface?: ReproSurface;
  readonly baselineRef?: string;
  readonly targetRef?: string;
  readonly affectedRoute?: string;
  readonly targetUrl?: string;
}

export const HillClimbRoundSummarySchema = z.object({
  roundNumber: z.number(),
  candidateLabel: z.string(),
  incumbentScore: z.number(),
  candidateScore: z.number(),
  scoreDelta: z.number(),
  accepted: z.boolean(),
  reason: z.string(),
  estimatedCostUsd: z.number(),
});
export type HillClimbRoundSummary = z.infer<typeof HillClimbRoundSummarySchema>;

export const HillClimbRunSummarySchema = z.object({
  runId: z.string(),
  skillId: z.string(),
  skillVersion: z.string(),
  verdict: z.string(),
  baselineScore: z.number(),
  bestScore: z.number(),
  skillLift: z.number(),
  roundsExecuted: z.number(),
  maxRounds: z.number(),
  hardMaxRoundsCap: z.number(),
  cumulativeRoundsUsed: z.number(),
  paidLlmCalls: z.number(),
  benchmarkSha256: z.string().nullable(),
  blindAbWinner: z.string().nullable(),
  requiresOwnerApprovalToSwapPin: z.boolean(),
  updatedAt: z.string().nullable(),
  rounds: z.array(HillClimbRoundSummarySchema),
});
export type HillClimbRunSummary = z.infer<typeof HillClimbRunSummarySchema>;

export const HillClimbRunsResponseSchema = z.object({
  schemaVersion: z.string(),
  generatedAt: z.string(),
  hardMaxRoundsCap: z.number(),
  offlineLayerZeroDefault: z.boolean(),
  totalRuns: z.number(),
  passingRuns: z.number(),
  escalatedRuns: z.number(),
  runs: z.array(HillClimbRunSummarySchema),
});
export type HillClimbRunsResponse = z.infer<typeof HillClimbRunsResponseSchema>;

export interface StartHillClimbInput {
  readonly skillId?: string;
  readonly skillPath?: string;
  readonly benchmarkPath?: string;
  readonly sealPath?: string;
  readonly tracesPath?: string;
  readonly candidatePaths?: readonly string[];
  readonly maxRounds?: number;
}

const StartHillClimbResponseSchema = z.object({
  run: HillClimbRunSummarySchema,
  exitCode: z.number(),
});
export type StartHillClimbResponse = z.infer<typeof StartHillClimbResponseSchema>;

export function normalizeHillClimbVerdict(raw: string): string {
  const trimmed = raw.trim();
  switch (trimmed.toLowerCase()) {
    case "pass":
      return "PASS";
    case "improved":
      return "IMPROVED";
    case "discarded":
      return "DISCARDED";
    case "escalate_step_back":
      return "ESCALATE_STEP_BACK";
    case "blocked_arch_or_ci_gap":
    case "blocked_arch_gap":
      return "BLOCKED_ARCH_GAP";
    case "benchmark_tampered":
      return "BENCHMARK_TAMPERED";
    case "budget_exceeded":
      return "BUDGET_EXCEEDED";
    default:
      return trimmed;
  }
}

const ApiErrorEnvelopeSchema = z.object({
  error: z
    .object({
      code: z.string().optional(),
      message: z.string().optional(),
    })
    .optional(),
});

export function translateStudioErrorMessage(
  code: string | undefined,
  status: number,
  t: Translate,
): string {
  const key = `studio.err.${code}`;
  if (Object.hasOwn(MESSAGES.en, key)) return t(key as MessageKey);
  if (status === 401) return t("studio.err.unauthorized");
  if (status === 403) return t("studio.err.forbidden");
  return describeErrorCode(code, t);
}

export function describeStudioError(error: unknown, t: Translate): string {
  return error instanceof ApiRequestError && error.status !== 0
    ? (deviceRefusal(error) ?? translateStudioErrorMessage(error.code, error.status, t))
    : describeRequestError(error, t);
}

const JSON_HEADERS = { "content-type": "application/json" };

async function requestStudio<T>(
  path: string,
  schema: z.ZodType<T>,
  init?: RequestInit,
): Promise<T> {
  const res = await fetch(`${serverOrigin}/api${path}`, {
    credentials: "include",
    ...init,
  }).catch((): never => {
    throw new ApiRequestError(0, "network", "network");
  });
  const raw: unknown = await res.json().catch(() => null);
  if (!res.ok) {
    const envelope = ApiErrorEnvelopeSchema.safeParse(raw);
    const refused = envelope.success ? envelope.data.error : undefined;
    const code = refused?.code ?? "http_error";
    throw new ApiRequestError(res.status, code, refused?.message ?? code, { response: res });
  }
  const parsed = schema.safeParse(raw);
  if (!parsed.success) {
    throw new ApiRequestError(res.status, "invalid_response", "invalid_response");
  }
  return parsed.data;
}

export async function fetchBotSkillHealthSummary(
  days: HealthWindowDays = DEFAULT_HEALTH_WINDOW_DAYS,
): Promise<BotSkillHealthSummary> {
  return requestStudio(`/bots/health-summary?days=${days}`, BotSkillHealthSummarySchema);
}

export async function fetchOncallReproRuns(limit = 50): Promise<OncallReproRunsResponse> {
  return requestStudio(`/oncall/repro-runs?limit=${limit}`, OncallReproRunsResponseSchema);
}

export async function createOncallReproPlan(input: CreateReproPlanInput): Promise<OncallReproPlan> {
  const data = await requestStudio("/oncall/repro-plan", OncallReproPlanEnvelopeSchema, {
    method: "POST",
    headers: JSON_HEADERS,
    body: JSON.stringify(input),
  });
  return data.plan;
}

export async function decideOncallReproRun(
  planId: string,
  decision: "approve" | "reject",
  reason?: string,
): Promise<OncallReproPlan> {
  const data = await requestStudio(
    `/oncall/repro-runs/${encodeURIComponent(planId)}/decision`,
    OncallReproPlanEnvelopeSchema,
    {
      method: "POST",
      headers: JSON_HEADERS,
      body: JSON.stringify({
        decision,
        ...(reason?.trim() ? { reason: reason.trim() } : {}),
      }),
    },
  );
  return data.plan;
}

export function isReproAttemptOpen(plan: OncallReproPlan): boolean {
  return (
    !plan.cleanupReceipt &&
    ["queued", "leased", "running"].includes(plan.activeLease?.attemptState ?? "")
  );
}

export async function startOncallReproRun(
  planId: string,
  input: {
    readonly nodeId: string;
    readonly projectId: string;
    readonly forceReassign?: true;
  },
): Promise<OncallReproPlan> {
  const data = await requestStudio(
    `/oncall/repro-runs/${encodeURIComponent(planId)}/lease`,
    OncallReproPlanEnvelopeSchema,
    { method: "POST", headers: JSON_HEADERS, body: JSON.stringify(input) },
  );
  return data.plan;
}

export async function cleanupOncallReproRun(planId: string): Promise<OncallReproPlan> {
  const data = await requestStudio(
    `/oncall/repro-runs/${encodeURIComponent(planId)}/cleanup`,
    OncallReproPlanEnvelopeSchema,
    { method: "POST", headers: JSON_HEADERS, body: JSON.stringify({}) },
  );
  return data.plan;
}

export async function fetchHillClimbRuns(limit = 50): Promise<HillClimbRunsResponse> {
  return requestStudio(`/bots/hill-climb-runs?limit=${limit}`, HillClimbRunsResponseSchema);
}

export async function startHillClimbRun(
  input: StartHillClimbInput,
): Promise<StartHillClimbResponse> {
  return requestStudio("/bots/hill-climb-runs", StartHillClimbResponseSchema, {
    method: "POST",
    headers: JSON_HEADERS,
    body: JSON.stringify(input),
  });
}

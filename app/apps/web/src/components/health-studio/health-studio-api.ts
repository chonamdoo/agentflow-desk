import { z } from "zod";
import { serverOrigin } from "@/lib/api";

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

const USER_ERROR_MESSAGES_KO: Readonly<Record<string, string>> = {
  capability_unavailable: "현재 확장 기능이 비활성화되어 온콜 자동 재현을 사용할 수 없습니다.",
  host_boot_hold: "호스트가 대기 잠금 상태입니다. 잠금을 해제한 뒤 다시 시도해 주세요.",
  owner_approval_required:
    "데스크톱 소유자 세션에서만 승인, 거절, 재현 실행과 정리, 스킬 개선 실행을 처리할 수 있습니다.",
  repro_not_approved: "승인된 재현 계획만 실행할 수 있습니다.",
  plan_already_cleaned: "정리한 계획은 다시 실행할 수 없습니다. 새 계획을 만들어 주세요.",
  lease_already_active: "이미 실행 중인 재현이 있습니다. 새로고침해 상태를 확인해 주세요.",
  repro_already_completed: "이 계획은 재현 결과가 이미 나왔습니다. 새 계획을 만들어 주세요.",
  qa_request_not_active: "실행 요청이 닫혀 다시 실행할 수 없습니다. 새 계획을 만들어 주세요.",
  repro_ref_unresolved: "고른 프로젝트 저장소에서 비교 대상 커밋을 찾지 못했습니다.",
  repro_project_mismatch: "처음 실행한 프로젝트와 다릅니다. 같은 프로젝트로 다시 실행해 주세요.",
  repro_platform_mismatch: "처음 실행한 플랫폼과 다릅니다. 새 계획을 만들어 주세요.",
  qa_node_unauthorized: "등록되지 않은 QA 노드입니다. 노드 목록을 새로고침해 주세요.",
  qa_node_revoked: "사용이 끝난 QA 노드입니다. 다른 노드를 골라 주세요.",
  qa_node_scope_mismatch: "이 QA 노드는 고른 프로젝트나 플랫폼을 맡지 않습니다.",
  qa_db_unavailable:
    "QA 저장소를 쓸 수 없어 아무것도 바꾸지 않았습니다. 잠시 후 다시 시도해 주세요.",
  qa_request_id_conflict: "같은 이름의 QA 요청이 이미 있습니다. 새 계획을 만들어 주세요.",
  invalid_node_id: "QA 노드 ID 형식이 올바르지 않습니다.",
  invalid_project_id: "프로젝트 ID 형식이 올바르지 않습니다.",
  invalid_git_ref: "기준 커밋 또는 비교 대상 이름 형식이 올바르지 않습니다.",
  invalid_target_url:
    "허용되지 않거나 올바르지 않은 URL입니다. 로컬 또는 공개 http/https 주소만 입력해 주세요.",
  empty_incident: "장애 제목, 요약, 오류 로그 중 하나 이상을 입력해 주세요.",
  payload_too_large:
    "입력 내용이 허용 크기(32KB)를 넘었습니다. 핵심 로그만 추려 다시 입력해 주세요.",
  already_decided: "이미 승인 또는 거절 처리가 끝난 계획입니다.",
  plan_not_found: "요청한 재현 계획을 찾지 못했습니다. 새로고침해 목록을 확인해 주세요.",
  invalid_plan_id: "재현 계획 ID 형식이 올바르지 않습니다.",
  repro_queue_full: "승인 대기 중인 계획이 최대치에 도달했습니다. 기존 계획을 먼저 처리해 주세요.",
  invalid_window_days: "집계 기간은 1일에서 90일 사이로 선택해 주세요.",
  invalid_limit: "조회 개수 설정이 올바르지 않습니다.",
  invalid_json: "요청 데이터 형식이 올바르지 않습니다.",
  invalid_request: "요청 입력값이 올바르지 않습니다. 입력 내용을 확인한 뒤 다시 시도해 주세요.",
  method_not_allowed: "지원하지 않는 요청 방식입니다.",
  secret_redaction_failed: "민감 정보가 남아 있어 안전을 위해 요청을 차단했습니다.",
  skill_eval_runner_unavailable:
    "오프라인 스킬 평가 실행 파일을 찾지 못했습니다. 서버 설치 구성을 확인해 주세요.",
  missing_hill_climb_inputs:
    "스킬 파일과 봉인된 기준 파일 경로를 모두 지정해야 시험을 실행할 수 있습니다.",
  offline_layer_zero_required:
    "스킬 자동 개선은 유료 호출이 없는 오프라인 기본 모드로만 실행할 수 있습니다.",
  invalid_max_rounds: "반복 횟수는 1회에서 3회 사이로만 지정할 수 있습니다.",
  invalid_candidates: "후보 스킬 경로는 최대 3개까지 비어 있지 않은 문자열로 입력해 주세요.",
  invalid_skill_id: "스킬 ID에 사용할 수 없는 문자가 들어 있습니다.",
  invalid_skill_path: "스킬 파일 경로 형식이 올바르지 않습니다.",
  invalid_seal_path: "기준 봉인 파일 경로 형식이 올바르지 않습니다.",
  invalid_traces_path: "실행 추적 파일 경로 형식이 올바르지 않습니다.",
  hill_climb_read_failed:
    "스킬 개선 시험 기록을 읽지 못했습니다. 데이터 폴더 상태를 확인해 주세요.",
  hill_climb_exec_failed:
    "스킬 개선 시험 실행 중 오류가 발생했습니다. 입력 파일을 확인한 뒤 다시 시도해 주세요.",
  path_escape: "허용된 작업 폴더 바깥 경로에는 접근할 수 없습니다.",
  symlink_rejected: "보안을 위해 심볼릭 링크 경로는 허용되지 않습니다.",
  task_join_failed: "요청 처리 중 내부 작업이 중단되었습니다. 잠시 후 다시 시도해 주세요.",
  unauthorized: "인증이 필요합니다. 데스크톱에서 다시 연결해 주세요.",
  forbidden: "이 작업을 수행할 권한이 없습니다.",
};

export function translateStudioErrorMessage(code: string | undefined, status: number): string {
  const mapped = code ? USER_ERROR_MESSAGES_KO[code] : undefined;
  if (mapped) {
    return mapped;
  }
  if (status === 401) {
    return (
      USER_ERROR_MESSAGES_KO.unauthorized ?? "인증이 필요합니다. 데스크톱에서 다시 연결해 주세요."
    );
  }
  if (status === 403) {
    return USER_ERROR_MESSAGES_KO.forbidden ?? "이 작업을 수행할 권한이 없습니다.";
  }
  if (status >= 500) {
    return "서버에서 요청을 처리하지 못했습니다. 잠시 후 다시 시도해 주세요.";
  }
  return "요청을 처리하지 못했습니다. 입력 내용을 확인한 뒤 다시 시도해 주세요.";
}

async function readApiJson<T>(res: Response, schema: z.ZodType<T>): Promise<T> {
  const raw: unknown = await res.json().catch(() => null);
  if (!res.ok) {
    const errParsed = ApiErrorEnvelopeSchema.safeParse(raw);
    const code = errParsed.success ? errParsed.data.error?.code : undefined;
    throw new Error(translateStudioErrorMessage(code, res.status));
  }
  const parsed = schema.safeParse(raw);
  if (!parsed.success) {
    throw new Error("서버 응답 형식이 올바르지 않습니다.");
  }
  return parsed.data;
}

export async function fetchBotSkillHealthSummary(
  days: HealthWindowDays = DEFAULT_HEALTH_WINDOW_DAYS,
): Promise<BotSkillHealthSummary> {
  const res = await fetch(`${serverOrigin}/api/bots/health-summary?days=${days}`, {
    credentials: "include",
  });
  return readApiJson(res, BotSkillHealthSummarySchema);
}

export async function fetchOncallReproRuns(limit = 50): Promise<OncallReproRunsResponse> {
  const res = await fetch(`${serverOrigin}/api/oncall/repro-runs?limit=${limit}`, {
    credentials: "include",
  });
  return readApiJson(res, OncallReproRunsResponseSchema);
}

export async function createOncallReproPlan(input: CreateReproPlanInput): Promise<OncallReproPlan> {
  const res = await fetch(`${serverOrigin}/api/oncall/repro-plan`, {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
  const data = await readApiJson(res, OncallReproPlanEnvelopeSchema);
  return data.plan;
}

export async function decideOncallReproRun(
  planId: string,
  decision: "approve" | "reject",
  reason?: string,
): Promise<OncallReproPlan> {
  const res = await fetch(
    `${serverOrigin}/api/oncall/repro-runs/${encodeURIComponent(planId)}/decision`,
    {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        decision,
        ...(reason?.trim() ? { reason: reason.trim() } : {}),
      }),
    },
  );
  const data = await readApiJson(res, OncallReproPlanEnvelopeSchema);
  return data.plan;
}

export function isReproAttemptOpen(plan: OncallReproPlan): boolean {
  return (
    !plan.cleanupReceipt &&
    ["queued", "leased", "running"].includes(plan.activeLease?.attemptState ?? "")
  );
}

async function postReproRun(
  planId: string,
  action: "lease" | "cleanup",
  body: object,
): Promise<OncallReproPlan> {
  const res = await fetch(
    `${serverOrigin}/api/oncall/repro-runs/${encodeURIComponent(planId)}/${action}`,
    {
      method: "POST",
      credentials: "include",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    },
  );
  const data = await readApiJson(res, OncallReproPlanEnvelopeSchema);
  return data.plan;
}

export function startOncallReproRun(
  planId: string,
  input: {
    readonly nodeId: string;
    readonly projectId: string;
    readonly forceReassign?: true;
  },
): Promise<OncallReproPlan> {
  return postReproRun(planId, "lease", input);
}

export function cleanupOncallReproRun(planId: string): Promise<OncallReproPlan> {
  return postReproRun(planId, "cleanup", {});
}

export async function fetchHillClimbRuns(limit = 50): Promise<HillClimbRunsResponse> {
  const res = await fetch(`${serverOrigin}/api/bots/hill-climb-runs?limit=${limit}`, {
    credentials: "include",
  });
  return readApiJson(res, HillClimbRunsResponseSchema);
}

export async function startHillClimbRun(
  input: StartHillClimbInput,
): Promise<StartHillClimbResponse> {
  const res = await fetch(`${serverOrigin}/api/bots/hill-climb-runs`, {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
  return readApiJson(res, StartHillClimbResponseSchema);
}

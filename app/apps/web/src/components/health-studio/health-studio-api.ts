import { serverOrigin } from "@/lib/api";

export type HealthWindowDays = 7 | 14 | 30 | 90;
export const DEFAULT_HEALTH_WINDOW_DAYS: HealthWindowDays = 7;
export const HEALTH_WINDOW_OPTIONS: readonly HealthWindowDays[] = [7, 14, 30, 90];

export type BotHealthStatus = "healthy" | "degraded" | "failing" | "idle";

export interface BotHealthEntry {
  readonly botId: string;
  readonly slug: string;
  readonly displayName: string;
  readonly state: string;
  readonly pinnedSkillCount: number;
  readonly totalAssistantMessages: number;
  readonly doneCount: number;
  readonly failedCount: number;
  readonly openCount: number;
  readonly successRate: number | null;
  readonly usageTurns: number;
  readonly inputTokens: number;
  readonly cacheReadTokens: number;
  readonly cacheWriteTokens: number;
  readonly cacheHitRatio: number | null;
  readonly estimatedCostUsd: number;
  readonly healthStatus: BotHealthStatus;
}

export interface SkillHealthEntry {
  readonly skillId: string;
  readonly pinnedBotCount: number;
  readonly bundledPresent: boolean;
  readonly activeBots: readonly string[];
  readonly healthyBots: number;
  readonly failingBots: number;
}

export interface BotSkillHealthTotals {
  readonly windowDays: number;
  readonly totalBots: number;
  readonly healthyBots: number;
  readonly degradedBots: number;
  readonly failingBots: number;
  readonly idleBots: number;
  readonly totalPinnedSkills: number;
  readonly openOrphanedMessages: number;
  readonly overallCacheHitRatio: number | null;
}

export interface BotSkillHealthSummary {
  readonly schemaVersion: string;
  readonly generatedAt: string;
  readonly windowDays: number;
  readonly bundledSkillCount: number;
  readonly summary: BotSkillHealthTotals;
  readonly bots: readonly BotHealthEntry[];
  readonly skills: readonly SkillHealthEntry[];
}

export type ReproSurface = "web" | "gpui" | "ios" | "android" | "api";
export type IncidentSeverity = "critical" | "high" | "medium" | "low";
export type ReproApprovalStatus = "awaiting_owner_approval" | "approved_for_sandbox" | "rejected";

export interface ParsedIncidentSignals {
  readonly httpStatuses: readonly number[];
  readonly errorClasses: readonly string[];
  readonly routes: readonly string[];
  readonly selectors: readonly string[];
  readonly candidateRefs: readonly string[];
  readonly featureMapJourneys: readonly string[];
}

export interface ReproStepSpec {
  readonly stepIndex: number;
  readonly id: string;
  readonly title: string;
  readonly tool: string;
  readonly targetRef: string | null;
  readonly actionSummary: string;
  readonly readOnly: boolean;
  readonly requiresApproval: boolean;
  readonly maxDurationSec: number;
}

export interface ReproEvidenceReceipt {
  readonly specSha256: string;
  readonly redactionApplied: boolean;
  readonly redactedFieldCount: number;
  readonly paidLlmCalls: number;
  readonly autoMutate: boolean;
  readonly notAfRunDone: boolean;
  readonly verifiedScope: readonly string[];
  readonly unverifiedScope: readonly string[];
}

export interface OncallReproPlan {
  readonly schemaVersion: string;
  readonly planId: string;
  readonly createdAt: string;
  readonly updatedAt: string;
  readonly title: string;
  readonly incidentSummary: string;
  readonly surface: ReproSurface;
  readonly severity: IncidentSeverity;
  readonly baselineRef: string;
  readonly targetRef: string;
  readonly affectedRoute: string | null;
  readonly targetUrl: string | null;
  readonly executionMode: string;
  readonly approvalStatus: ReproApprovalStatus;
  readonly decisionActor: string | null;
  readonly decisionReason: string | null;
  readonly decidedAt: string | null;
  readonly signals: ParsedIncidentSignals;
  readonly steps: readonly ReproStepSpec[];
  readonly evidenceReceipt: ReproEvidenceReceipt;
}

export interface OncallReproRunsResponse {
  readonly schemaVersion: string;
  readonly generatedAt: string;
  readonly total: number;
  readonly awaitingApproval: number;
  readonly approved: number;
  readonly rejected: number;
  readonly runs: readonly OncallReproPlan[];
}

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

export interface HillClimbRoundSummary {
  readonly roundNumber: number;
  readonly candidateLabel: string;
  readonly incumbentScore: number;
  readonly candidateScore: number;
  readonly scoreDelta: number;
  readonly accepted: boolean;
  readonly reason: string;
  readonly estimatedCostUsd: number;
}

export interface HillClimbRunSummary {
  readonly runId: string;
  readonly skillId: string;
  readonly skillVersion: string;
  readonly verdict: string;
  readonly baselineScore: number;
  readonly bestScore: number;
  readonly skillLift: number;
  readonly roundsExecuted: number;
  readonly maxRounds: number;
  readonly hardMaxRoundsCap: number;
  readonly cumulativeRoundsUsed: number;
  readonly paidLlmCalls: number;
  readonly benchmarkSha256: string | null;
  readonly blindAbWinner: string | null;
  readonly requiresOwnerApprovalToSwapPin: boolean;
  readonly updatedAt: string | null;
  readonly rounds: readonly HillClimbRoundSummary[];
}

export interface HillClimbRunsResponse {
  readonly schemaVersion: string;
  readonly generatedAt: string;
  readonly hardMaxRoundsCap: number;
  readonly offlineLayerZeroDefault: boolean;
  readonly totalRuns: number;
  readonly passingRuns: number;
  readonly escalatedRuns: number;
  readonly runs: readonly HillClimbRunSummary[];
}

const USER_ERROR_MESSAGES_KO: Readonly<Record<string, string>> = {
  capability_unavailable: "현재 확장 기능이 비활성화되어 온콜 자동 재현을 사용할 수 없습니다.",
  host_boot_hold: "호스트가 대기 잠금 상태입니다. 잠금을 해제한 뒤 다시 시도해 주세요.",
  owner_approval_required: "데스크톱 소유자 세션에서만 재현 계획을 승인하거나 거절할 수 있습니다.",
  invalid_git_ref: "기준 커밋 또는 비교 대상 이름 형식이 올바르지 않습니다.",
  invalid_target_url:
    "허용되지 않거나 올바르지 않은 URL입니다. 로컬 또는 공개 http/https 주소만 입력해 주세요.",
  empty_incident: "장애 제목, 요약, 오류 로그 중 하나 이상을 입력해 주세요.",
  payload_too_large:
    "입력 내용이 허용 크기(32KB)를 넘었습니다. 핵심 로그만 추려 다시 입력해 주세요.",
  already_decided: "이미 승인 또는 거절 처리가 끝난 계획입니다.",
  plan_not_found: "요청한 재현 계획을 찾지 못했습니다. 새로고침해 목록을 확인해 주세요.",
  repro_queue_full: "승인 대기 중인 계획이 최대치에 도달했습니다. 기존 계획을 먼저 처리해 주세요.",
  invalid_window_days: "집계 기간은 1일에서 90일 사이로 선택해 주세요.",
  invalid_limit: "조회 개수 설정이 올바르지 않습니다.",
  invalid_json: "요청 데이터 형식이 올바르지 않습니다.",
  secret_redaction_failed: "민감 정보가 남아 있어 안전을 위해 요청을 차단했습니다.",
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

async function readApiJson<T>(res: Response): Promise<T> {
  const payload = (await res.json().catch(() => null)) as
    | (T & { readonly error?: { readonly code?: string; readonly message?: string } })
    | null;
  if (!res.ok) {
    throw new Error(translateStudioErrorMessage(payload?.error?.code, res.status));
  }
  if (payload === null) {
    throw new Error("서버 응답 형식이 올바르지 않습니다.");
  }
  return payload;
}

export async function fetchBotSkillHealthSummary(
  days: HealthWindowDays = DEFAULT_HEALTH_WINDOW_DAYS,
): Promise<BotSkillHealthSummary> {
  const res = await fetch(`${serverOrigin}/api/bots/health-summary?days=${days}`, {
    credentials: "include",
  });
  return readApiJson<BotSkillHealthSummary>(res);
}

export async function fetchOncallReproRuns(limit = 50): Promise<OncallReproRunsResponse> {
  const res = await fetch(`${serverOrigin}/api/oncall/repro-runs?limit=${limit}`, {
    credentials: "include",
  });
  return readApiJson<OncallReproRunsResponse>(res);
}

export async function createOncallReproPlan(input: CreateReproPlanInput): Promise<OncallReproPlan> {
  const res = await fetch(`${serverOrigin}/api/oncall/repro-plan`, {
    method: "POST",
    credentials: "include",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
  const data = await readApiJson<{ readonly plan: OncallReproPlan }>(res);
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
  const data = await readApiJson<{ readonly plan: OncallReproPlan }>(res);
  return data.plan;
}

export async function fetchHillClimbRuns(limit = 50): Promise<HillClimbRunsResponse> {
  const res = await fetch(`${serverOrigin}/api/bots/hill-climb-runs?limit=${limit}`, {
    credentials: "include",
  });
  return readApiJson<HillClimbRunsResponse>(res);
}

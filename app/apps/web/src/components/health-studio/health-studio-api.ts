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

async function readApiJson<T>(res: Response): Promise<T> {
  const payload = (await res.json().catch(() => null)) as
    | (T & { readonly error?: { readonly code?: string; readonly message?: string } })
    | null;
  if (!res.ok) {
    const code = payload?.error?.code;
    const message = payload?.error?.message ?? `요청이 실패했습니다 (${res.status})`;
    throw new Error(code ? `${code}: ${message}` : message);
  }
  if (payload === null) {
    throw new Error("서버 응답 형식이 올바르지 않습니다");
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
  const res = await fetch(`${serverOrigin}/api/oncall/hill-climb-runs?limit=${limit}`, {
    credentials: "include",
  });
  return readApiJson<HillClimbRunsResponse>(res);
}

import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type BotSkillHealthSummary,
  HealthStudioPage,
  type HillClimbRunsResponse,
  type OncallReproPlan,
  type OncallReproRunsResponse,
} from "@/components/health-studio";
import { renderWithClient } from "./utils";

const SAMPLE_HEALTH_7D: BotSkillHealthSummary = {
  schemaVersion: "bot-skill-health/1",
  generatedAt: "2026-12-03T06:00:00Z",
  windowDays: 7,
  bundledSkillCount: 74,
  summary: {
    windowDays: 7,
    totalBots: 3,
    healthyBots: 1,
    degradedBots: 1,
    failingBots: 1,
    idleBots: 0,
    totalPinnedSkills: 4,
    openOrphanedMessages: 1,
    overallCacheHitRatio: 0.785,
  },
  bots: [
    {
      botId: "bot-alpha",
      slug: "bot-alpha",
      displayName: "알파 봇",
      state: "active",
      pinnedSkillCount: 2,
      totalAssistantMessages: 20,
      doneCount: 19,
      failedCount: 1,
      openCount: 0,
      successRate: 0.95,
      usageTurns: 20,
      inputTokens: 12_000,
      cacheReadTokens: 48_000,
      cacheWriteTokens: 2_000,
      cacheHitRatio: 0.774,
      estimatedCostUsd: 0.42,
      healthStatus: "healthy",
    },
    {
      botId: "bot-beta",
      slug: "bot-beta",
      displayName: "베타 봇",
      state: "active",
      pinnedSkillCount: 1,
      totalAssistantMessages: 10,
      doneCount: 7,
      failedCount: 2,
      openCount: 1,
      successRate: 0.778,
      usageTurns: 10,
      inputTokens: 4_000,
      cacheReadTokens: 16_000,
      cacheWriteTokens: 500,
      cacheHitRatio: 0.78,
      estimatedCostUsd: 0.15,
      healthStatus: "degraded",
    },
    {
      botId: "bot-gamma",
      slug: "bot-gamma",
      displayName: "감마 봇",
      state: "active",
      pinnedSkillCount: 1,
      totalAssistantMessages: 4,
      doneCount: 1,
      failedCount: 3,
      openCount: 0,
      successRate: 0.25,
      usageTurns: 4,
      inputTokens: 1_500,
      cacheReadTokens: 500,
      cacheWriteTokens: 0,
      cacheHitRatio: 0.25,
      estimatedCostUsd: 0.08,
      healthStatus: "failing",
    },
  ],
  skills: [
    {
      skillId: "control-desk",
      pinnedBotCount: 2,
      bundledPresent: true,
      activeBots: ["bot-alpha", "bot-beta"],
      healthyBots: 1,
      failingBots: 0,
    },
    {
      skillId: "custom-local-skill",
      pinnedBotCount: 1,
      bundledPresent: false,
      activeBots: ["bot-gamma"],
      healthyBots: 0,
      failingBots: 1,
    },
  ],
};

const SAMPLE_REPRO_PLAN: OncallReproPlan = {
  schemaVersion: "oncall-repro/1",
  planId: "repro-abc123-11223344",
  createdAt: "2026-12-03T06:10:00Z",
  updatedAt: "2026-12-03T06:10:00Z",
  title: "봇 대화 화면 503 회귀",
  incidentSummary: "main 배포 이후 /bots 화면에서 503 오류가 발생합니다.",
  surface: "web",
  severity: "critical",
  baselineRef: "HEAD~1",
  targetRef: "main",
  affectedRoute: "/bots",
  targetUrl: null,
  executionMode: "read_only_sandbox",
  approvalStatus: "awaiting_owner_approval",
  decisionActor: null,
  decisionReason: null,
  decidedAt: null,
  signals: {
    httpStatuses: [503],
    errorClasses: ["TypeError"],
    routes: ["/bots"],
    selectors: ["testid:bots-page"],
    candidateRefs: ["3d4212576"],
    featureMapJourneys: ["bot_chat"],
  },
  steps: [
    {
      stepIndex: 1,
      id: "desk_doctor_preflight",
      title: "사전 진단 게이트 확인",
      tool: "desk-doctor",
      targetRef: null,
      actionSummary: "격리된 임시 홈·포트에서 desk-doctor --json으로 drivable=true를 확인합니다.",
      readOnly: true,
      requiresApproval: true,
      maxDurationSec: 15,
    },
  ],
  evidenceReceipt: {
    specSha256: "a".repeat(64),
    redactionApplied: true,
    redactedFieldCount: 1,
    paidLlmCalls: 0,
    autoMutate: false,
    notAfRunDone: true,
    verifiedScope: ["incident_parsed_deterministically", "secret_redaction_clean"],
    unverifiedScope: ["live_sandbox_execution_awaiting_owner_approval"],
  },
};

const SAMPLE_HILL_CLIMB: HillClimbRunsResponse = {
  schemaVersion: "hill-climb-summary/1",
  generatedAt: "2026-12-03T06:12:00Z",
  hardMaxRoundsCap: 3,
  offlineLayerZeroDefault: true,
  totalRuns: 1,
  passingRuns: 1,
  escalatedRuns: 0,
  runs: [
    {
      runId: "20261203-control-desk",
      skillId: "control-desk",
      skillVersion: "1.0.1-cand",
      verdict: "PASS",
      baselineScore: 0.65,
      bestScore: 0.92,
      skillLift: 0.27,
      roundsExecuted: 2,
      maxRounds: 3,
      hardMaxRoundsCap: 3,
      cumulativeRoundsUsed: 2,
      paidLlmCalls: 0,
      benchmarkSha256: "b".repeat(64),
      blindAbWinner: "candidate",
      requiresOwnerApprovalToSwapPin: true,
      updatedAt: "2026-12-03T06:00:00Z",
      rounds: [
        {
          roundNumber: 1,
          candidateLabel: "tighten_preflight_guard",
          incumbentScore: 0.65,
          candidateScore: 0.8,
          scoreDelta: 0.15,
          accepted: true,
          reason: "strict_improvement",
          estimatedCostUsd: 0,
        },
        {
          roundNumber: 2,
          candidateLabel: "add_selector_check",
          incumbentScore: 0.8,
          candidateScore: 0.92,
          scoreDelta: 0.12,
          accepted: true,
          reason: "strict_improvement",
          estimatedCostUsd: 0,
        },
      ],
    },
  ],
};

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("Track C Bot/Skill Health & Hill-Climb Studio UI", () => {
  it("loads Track B health summary, switches time window, and filters bots by status", async () => {
    const requestedDays: string[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL) => {
        const url = String(input);
        if (url.includes("/api/bots/health-summary")) {
          const parsed = new URL(url, "http://127.0.0.1");
          const days = parsed.searchParams.get("days") ?? "7";
          requestedDays.push(days);
          return Response.json({
            ...SAMPLE_HEALTH_7D,
            windowDays: Number(days),
            summary: { ...SAMPLE_HEALTH_7D.summary, windowDays: Number(days) },
          });
        }
        if (url.includes("/api/oncall/repro-runs")) {
          const emptyRepro: OncallReproRunsResponse = {
            schemaVersion: "oncall-repro/1",
            generatedAt: "2026-12-03T06:00:00Z",
            total: 0,
            awaitingApproval: 0,
            approved: 0,
            rejected: 0,
            runs: [],
          };
          return Response.json(emptyRepro);
        }
        if (url.includes("/api/oncall/hill-climb-runs")) {
          return Response.json(SAMPLE_HILL_CLIMB);
        }
        return new Response("not found", { status: 404 });
      }),
    );

    renderWithClient(<HealthStudioPage />, undefined, { withRouter: true });

    expect(await screen.findByTestId("health-studio-bot-panel")).toBeTruthy();
    expect(screen.getByTestId("health-stat-total-bots").textContent).toContain("3");
    expect(screen.getByTestId("health-stat-attention-bots").textContent).toContain("2");
    expect(screen.getByTestId("health-bot-card-bot-alpha")).toBeTruthy();
    expect(screen.getByTestId("health-bot-card-bot-gamma")).toBeTruthy();
    expect(screen.getByTestId("health-skill-card-control-desk")).toBeTruthy();
    expect(screen.getByTestId("health-skill-card-custom-local-skill")).toBeTruthy();

    fireEvent.click(screen.getByTestId("health-filter-failing"));
    expect(screen.queryByTestId("health-bot-card-bot-alpha")).toBeNull();
    expect(screen.getByTestId("health-bot-card-bot-gamma")).toBeTruthy();

    fireEvent.click(screen.getByTestId("health-window-30d"));
    await waitFor(() => expect(requestedDays).toContain("30"));
  });

  it("creates an approval-gated on-call repro plan and records owner approval", async () => {
    let plans: OncallReproPlan[] = [];
    const postBodies: Array<{ url: string; body: Record<string, unknown> }> = [];

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        if (url.includes("/api/bots/health-summary")) {
          return Response.json(SAMPLE_HEALTH_7D);
        }
        if (url.includes("/api/oncall/hill-climb-runs")) {
          return Response.json(SAMPLE_HILL_CLIMB);
        }
        if (method === "POST" && url.includes("/api/oncall/repro-plan")) {
          const body = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
          postBodies.push({ url, body });
          plans = [SAMPLE_REPRO_PLAN];
          return Response.json({ plan: SAMPLE_REPRO_PLAN }, { status: 201 });
        }
        if (method === "POST" && url.includes("/decision")) {
          const body = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
          postBodies.push({ url, body });
          const updated: OncallReproPlan = {
            ...SAMPLE_REPRO_PLAN,
            approvalStatus: "approved_for_sandbox",
            decisionActor: "owner",
            decisionReason: typeof body.reason === "string" ? body.reason : null,
            decidedAt: "2026-12-03T06:15:00Z",
          };
          plans = [updated];
          return Response.json({ plan: updated });
        }
        if (url.includes("/api/oncall/repro-runs")) {
          return Response.json({
            schemaVersion: "oncall-repro/1",
            generatedAt: "2026-12-03T06:11:00Z",
            total: plans.length,
            awaitingApproval: plans.filter((p) => p.approvalStatus === "awaiting_owner_approval")
              .length,
            approved: plans.filter((p) => p.approvalStatus === "approved_for_sandbox").length,
            rejected: plans.filter((p) => p.approvalStatus === "rejected").length,
            runs: plans,
          });
        }
        return new Response("not found", { status: 404 });
      }),
    );

    renderWithClient(<HealthStudioPage initialTab="repro" />, undefined, { withRouter: true });

    expect(await screen.findByTestId("oncall-repro-empty")).toBeTruthy();

    fireEvent.change(screen.getByTestId("oncall-repro-title-input"), {
      target: { value: "봇 대화 화면 503 회귀" },
    });
    fireEvent.change(screen.getByTestId("oncall-repro-summary-input"), {
      target: { value: "main 배포 이후 503 오류" },
    });
    fireEvent.submit(screen.getByTestId("oncall-repro-form"));

    expect(await screen.findByTestId("oncall-repro-detail")).toBeTruthy();
    expect(postBodies[0]?.url).toContain("/api/oncall/repro-plan");
    expect(screen.getByTestId("oncall-repro-approval-box")).toBeTruthy();

    fireEvent.change(screen.getByTestId("oncall-repro-decision-reason"), {
      target: { value: "격리 샌드박스 실행 승인" },
    });
    fireEvent.click(screen.getByTestId("oncall-repro-approve-btn"));

    await waitFor(() => {
      expect(screen.queryByTestId("oncall-repro-approval-box")).toBeNull();
    });
    expect(postBodies[1]?.body).toEqual({
      decision: "approve",
      reason: "격리 샌드박스 실행 승인",
    });
  });

  it("renders offline hill-climb runs with MAX_ROUNDS=3 cap and Skill Lift summary", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL) => {
        const url = String(input);
        if (url.includes("/api/bots/health-summary")) {
          return Response.json(SAMPLE_HEALTH_7D);
        }
        if (url.includes("/api/oncall/repro-runs")) {
          return Response.json({
            schemaVersion: "oncall-repro/1",
            generatedAt: "2026-12-03T06:00:00Z",
            total: 0,
            awaitingApproval: 0,
            approved: 0,
            rejected: 0,
            runs: [],
          });
        }
        if (url.includes("/api/oncall/hill-climb-runs")) {
          return Response.json(SAMPLE_HILL_CLIMB);
        }
        return new Response("not found", { status: 404 });
      }),
    );

    renderWithClient(<HealthStudioPage initialTab="hill-climb" />, undefined, { withRouter: true });

    expect(await screen.findByTestId("hill-climb-card-20261203-control-desk")).toBeTruthy();
    expect(screen.getByTestId("hill-climb-stat-cap").textContent).toContain("3회");
    expect(screen.getByText("+27.0%p", { exact: false })).toBeTruthy();
    expect(screen.getByText("후보안 우세", { exact: false })).toBeTruthy();
  });

  it("enforces ADR-0008 SSOT with zero hardcoded hex color literals across health-studio sources", () => {
    const currentDir = dirname(fileURLToPath(import.meta.url));
    const studioDir = join(currentDir, "../src/components/health-studio");
    const files = readdirSync(studioDir).filter(
      (name) => name.endsWith(".ts") || name.endsWith(".tsx"),
    );
    expect(files.length).toBeGreaterThanOrEqual(5);
    const hexPattern = /#[0-9a-fA-F]{3,8}\b/;
    for (const file of files) {
      const content = readFileSync(join(studioDir, file), "utf8");
      expect(content, `${file} must not contain raw hex colors`).not.toMatch(hexPattern);
    }
  });
});

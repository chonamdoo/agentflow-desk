import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { act, cleanup, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  type BotSkillHealthSummary,
  HealthStudioPage,
  type HillClimbRunsResponse,
  normalizeHillClimbVerdict,
  type OncallReproPlan,
  type OncallReproRunsResponse,
  translateStudioErrorMessage,
} from "@/components/health-studio";
import { createMockClient } from "@/lib/api/mock";
import { MESSAGES, translate } from "@/lib/i18n";
import { useLocaleStore } from "@/stores/locale";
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
      sampleCount: 5,
    },
    {
      skillId: "unmeasured-bundled-skill",
      pinnedBotCount: 1,
      bundledPresent: true,
      activeBots: ["bot-alpha"],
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
      actionSummary:
        "격리된 임시 홈과 별도 포트에서 사전 진단을 실행해 서버와 실행 환경이 정상인지 확인합니다.",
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
    verifiedScope: ["incident_parsed_deterministically", "readonly_plan_spec_generated"],
    unverifiedScope: ["live_sandbox_execution_not_run"],
  },
};

const SECOND_REPRO_PLAN: OncallReproPlan = {
  ...SAMPLE_REPRO_PLAN,
  planId: "repro-def456-55667788",
  title: "인박스 승인 목록 지연",
};

const SAMPLE_HILL_CLIMB: HillClimbRunsResponse = {
  schemaVersion: "hill-climb-summary/1",
  generatedAt: "2026-12-03T06:12:00Z",
  hardMaxRoundsCap: 3,
  offlineLayerZeroDefault: true,
  totalRuns: 2,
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
    {
      runId: "20261203-unknown-verdict",
      skillId: "qa-summary",
      skillVersion: "1.0.0",
      verdict: "RAW_INTERNAL_ENUM",
      baselineScore: 0.5,
      bestScore: 0.5,
      skillLift: 0,
      roundsExecuted: 1,
      maxRounds: 3,
      hardMaxRoundsCap: 3,
      cumulativeRoundsUsed: 1,
      paidLlmCalls: 0,
      benchmarkSha256: null,
      blindAbWinner: null,
      requiresOwnerApprovalToSwapPin: true,
      updatedAt: null,
      rounds: [],
    },
  ],
};

beforeEach(() => useLocaleStore.setState({ language: "ko" }));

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
        if (url.includes("/api/bots/hill-climb-runs")) {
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
    expect(screen.getByTestId("health-skill-card-control-desk").textContent).toContain(
      "실행 표본 5회",
    );
    expect(
      screen.getByTestId("health-skill-card-control-desk").querySelector('[data-slot="badge"]')
        ?.textContent,
    ).toBe("안정");
    const unmeasuredCard = screen.getByTestId("health-skill-card-unmeasured-bundled-skill");
    expect(unmeasuredCard.textContent).toContain("실행 표본 미계측");
    expect(unmeasuredCard.querySelector('[data-slot="badge"]')?.textContent).toBe("미계측");
    expect(screen.getByTestId("health-skill-card-custom-local-skill")).toBeTruthy();

    fireEvent.click(screen.getByTestId("health-filter-failing"));
    expect(screen.queryByTestId("health-bot-card-bot-alpha")).toBeNull();
    expect(screen.getByTestId("health-bot-card-bot-gamma")).toBeTruthy();

    fireEvent.click(screen.getByTestId("health-window-30d"));
    await waitFor(() => expect(requestedDays).toContain("30"));
  });

  it("creates an approval-gated repro plan, isolates decision reasons per plan, and preserves input on error", async () => {
    let plans: OncallReproPlan[] = [];
    let failFirstDecision = true;
    const postBodies: Array<{ url: string; body: Record<string, unknown> }> = [];

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        if (url.includes("/api/bots/health-summary")) {
          return Response.json(SAMPLE_HEALTH_7D);
        }
        if (url.includes("/api/bots/hill-climb-runs")) {
          return Response.json(SAMPLE_HILL_CLIMB);
        }
        if (method === "POST" && url.includes("/api/oncall/repro-plan")) {
          const body = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
          postBodies.push({ url, body });
          plans = [SAMPLE_REPRO_PLAN, SECOND_REPRO_PLAN];
          return Response.json({ plan: SAMPLE_REPRO_PLAN }, { status: 201 });
        }
        if (method === "POST" && url.includes("/decision")) {
          const body = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
          postBodies.push({ url, body });
          if (failFirstDecision) {
            failFirstDecision = false;
            return Response.json(
              { error: { code: "owner_approval_required", message: "Forbidden" } },
              { status: 403 },
            );
          }
          const updated: OncallReproPlan = {
            ...SAMPLE_REPRO_PLAN,
            approvalStatus: "approved_for_sandbox",
            decisionActor: "desktop_owner:local",
            decisionReason: typeof body.reason === "string" ? body.reason : null,
            decidedAt: "2026-12-03T06:15:00Z",
          };
          plans = [updated, SECOND_REPRO_PLAN];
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

    const reasonInput = screen.getByTestId("oncall-repro-decision-reason") as HTMLInputElement;
    fireEvent.change(reasonInput, { target: { value: "첫 번째 계획 사유" } });

    fireEvent.click(screen.getByTestId(`oncall-repro-item-${SECOND_REPRO_PLAN.planId}`));
    expect((screen.getByTestId("oncall-repro-decision-reason") as HTMLInputElement).value).toBe("");

    fireEvent.click(screen.getByTestId(`oncall-repro-item-${SAMPLE_REPRO_PLAN.planId}`));
    expect((screen.getByTestId("oncall-repro-decision-reason") as HTMLInputElement).value).toBe(
      "첫 번째 계획 사유",
    );

    fireEvent.click(screen.getByTestId("oncall-repro-approve-btn"));
    expect(await screen.findByRole("alert")).toBeTruthy();
    expect(screen.getByRole("alert").textContent).toContain("데스크톱 소유자 세션에서만");
    expect((screen.getByTestId("oncall-repro-decision-reason") as HTMLInputElement).value).toBe(
      "첫 번째 계획 사유",
    );

    fireEvent.click(screen.getByTestId("oncall-repro-approve-btn"));
    await waitFor(() => {
      expect(screen.queryByTestId("oncall-repro-approval-box")).toBeNull();
    });
    expect(postBodies[2]?.body).toEqual({
      decision: "approve",
      reason: "첫 번째 계획 사유",
    });
  });

  it("renders offline hill-climb runs from /api/bots/hill-climb-runs and hides raw unknown verdict in badge", async () => {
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
        if (url.includes("/api/bots/hill-climb-runs")) {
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

    const unknownCard = screen.getByTestId("hill-climb-card-20261203-unknown-verdict");
    const badge = unknownCard.querySelector('[data-slot="badge"]');
    expect(badge?.textContent).toBe("확인 필요");
  });

  it("validates and triggers POST /api/bots/hill-climb-runs and refreshes hill-climb runs", async () => {
    let hillRuns: HillClimbRunsResponse = {
      ...SAMPLE_HILL_CLIMB,
      totalRuns: 0,
      passingRuns: 0,
      escalatedRuns: 0,
      runs: [],
    };
    const postedPayloads: Array<Record<string, unknown>> = [];

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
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
        if (method === "POST" && url.includes("/api/bots/hill-climb-runs")) {
          const body = JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>;
          postedPayloads.push(body);
          const baseRun = SAMPLE_HILL_CLIMB.runs[0];
          if (!baseRun) {
            throw new Error("missing sample run");
          }
          const createdRun = {
            ...baseRun,
            runId: "20261207-ops-audit-run",
            skillId: String(body.skillId ?? "ops-audit"),
            verdict: "improved",
          };
          hillRuns = {
            ...SAMPLE_HILL_CLIMB,
            totalRuns: 1,
            passingRuns: 1,
            runs: [createdRun],
          };
          return Response.json({ run: createdRun, exitCode: 0 }, { status: 201 });
        }
        if (url.includes("/api/bots/hill-climb-runs")) {
          return Response.json(hillRuns);
        }
        return new Response("not found", { status: 404 });
      }),
    );

    renderWithClient(<HealthStudioPage initialTab="hill-climb" />, undefined, { withRouter: true });

    expect(await screen.findByTestId("hill-climb-empty")).toBeTruthy();

    fireEvent.submit(screen.getByTestId("hill-climb-start-form"));
    expect((await screen.findByTestId("hill-climb-start-error")).textContent).toContain(
      "스킬 ID 또는 스킬 파일 경로",
    );
    expect(postedPayloads.length).toBe(0);

    fireEvent.change(screen.getByTestId("hill-climb-skill-path-input"), {
      target: { value: "skill-eval-loop/inputs/base/SKILL.md" },
    });
    fireEvent.submit(screen.getByTestId("hill-climb-start-form"));
    expect((await screen.findByTestId("hill-climb-start-error")).textContent).toContain(
      "봉인된 기준 파일 경로",
    );
    expect(postedPayloads.length).toBe(0);

    fireEvent.change(screen.getByTestId("hill-climb-skill-id-input"), {
      target: { value: "ops-audit" },
    });
    fireEvent.change(screen.getByTestId("hill-climb-benchmark-path-input"), {
      target: { value: "skill-eval-loop/inputs/bench.json" },
    });
    fireEvent.submit(screen.getByTestId("hill-climb-start-form"));

    expect(await screen.findByTestId("hill-climb-last-run-notice")).toBeTruthy();
    expect(await screen.findByTestId("hill-climb-card-20261207-ops-audit-run")).toBeTruthy();
    expect(
      screen
        .getByTestId("hill-climb-card-20261207-ops-audit-run")
        .querySelector('[data-slot="badge"]')?.textContent,
    ).toBe("점수 개선됨");
    expect(postedPayloads).toEqual([
      {
        skillId: "ops-audit",
        skillPath: "skill-eval-loop/inputs/base/SKILL.md",
        benchmarkPath: "skill-eval-loop/inputs/bench.json",
        maxRounds: 3,
      },
    ]);
  });

  it("preserves hill-climb last-run notice when snapshot capabilities hydrate after submission", async () => {
    const baseClient = createMockClient();
    const initialSnapshot = await baseClient.getSnapshot();
    let resolveSnapshot: (value: typeof initialSnapshot) => void = () => {};
    const snapshotPromise = new Promise<typeof initialSnapshot>((resolve) => {
      resolveSnapshot = resolve;
    });
    const client = {
      ...baseClient,
      getSnapshot: () => snapshotPromise,
    };

    let hillRuns: HillClimbRunsResponse = {
      ...SAMPLE_HILL_CLIMB,
      totalRuns: 0,
      passingRuns: 0,
      escalatedRuns: 0,
      runs: [],
    };
    const fetchMock = vi.fn(async (input: string | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? "GET";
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
      if (method === "POST" && url.includes("/api/bots/hill-climb-runs")) {
        const baseRun = SAMPLE_HILL_CLIMB.runs[0];
        if (!baseRun) {
          throw new Error("missing sample run");
        }
        const createdRun = {
          ...baseRun,
          runId: "20261207-delayed-snapshot-run",
          skillId: "ops-audit",
          verdict: "improved",
        };
        hillRuns = {
          ...SAMPLE_HILL_CLIMB,
          totalRuns: 1,
          passingRuns: 1,
          runs: [createdRun],
        };
        return Response.json({ run: createdRun, exitCode: 0 }, { status: 201 });
      }
      if (url.includes("/api/bots/hill-climb-runs")) {
        return Response.json(hillRuns);
      }
      return new Response("not found", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    renderWithClient(<HealthStudioPage initialTab="hill-climb" />, client, { withRouter: true });
    expect(await screen.findByTestId("hill-climb-empty")).toBeTruthy();

    fireEvent.change(screen.getByTestId("hill-climb-skill-id-input"), {
      target: { value: "ops-audit" },
    });
    fireEvent.change(screen.getByTestId("hill-climb-skill-path-input"), {
      target: { value: "skill-eval-loop/inputs/base/SKILL.md" },
    });
    fireEvent.change(screen.getByTestId("hill-climb-benchmark-path-input"), {
      target: { value: "skill-eval-loop/inputs/bench.json" },
    });
    fireEvent.submit(screen.getByTestId("hill-climb-start-form"));

    expect(await screen.findByTestId("hill-climb-last-run-notice")).toBeTruthy();

    await act(async () => {
      resolveSnapshot(initialSnapshot);
      await snapshotPromise;
    });

    await waitFor(() => {
      expect(
        fetchMock.mock.calls.some(([input]) => String(input).includes("/api/oncall/repro-runs")),
      ).toBe(true);
    });
    expect(screen.getByTestId("hill-climb-last-run-notice")).toBeTruthy();
    expect(screen.getByTestId("hill-climb-card-20261207-delayed-snapshot-run")).toBeTruthy();
  });

  it("skips oncall repro fetches when oncall.repro capability is unavailable", async () => {
    const baseClient = createMockClient();
    const initialSnapshot = await baseClient.getSnapshot();
    const client = {
      ...baseClient,
      getSnapshot: async () => ({
        ...initialSnapshot,
        capabilities: {
          schema: initialSnapshot.capabilities?.schema ?? 1,
          items: {
            ...(initialSnapshot.capabilities?.items ?? {}),
            "oncall.repro": { state: "unavailable" as const, reason: "disabled" as const },
          },
        },
      }),
    };
    const fetchMock = vi.fn(async (input: string | URL) => {
      const url = String(input);
      if (url.includes("/api/bots/health-summary")) {
        return Response.json(SAMPLE_HEALTH_7D);
      }
      if (url.includes("/api/bots/hill-climb-runs")) {
        return Response.json(SAMPLE_HILL_CLIMB);
      }
      return new Response("not found", { status: 404 });
    });
    vi.stubGlobal("fetch", fetchMock);

    renderWithClient(<HealthStudioPage initialTab="repro" />, client, { withRouter: true });
    expect(await screen.findByTestId("health-studio-repro-error")).toBeTruthy();
    expect(screen.getByTestId("health-studio-repro-error").textContent).toContain("비활성화");
    expect(
      fetchMock.mock.calls.some(([input]) => String(input).includes("/api/oncall/repro-runs")),
    ).toBe(false);

    const healthCallsBefore = fetchMock.mock.calls.filter(([input]) =>
      String(input).includes("/api/bots/health-summary"),
    ).length;
    const refreshBtn = screen.getByTestId("health-studio-refresh-btn") as HTMLButtonElement;
    await waitFor(() => expect(refreshBtn.disabled).toBe(false));
    fireEvent.click(refreshBtn);
    await waitFor(() => {
      const healthCallsAfter = fetchMock.mock.calls.filter(([input]) =>
        String(input).includes("/api/bots/health-summary"),
      ).length;
      expect(healthCallsAfter).toBeGreaterThan(healthCallsBefore);
    });
    expect(
      fetchMock.mock.calls.some(([input]) => String(input).includes("/api/oncall/repro-runs")),
    ).toBe(false);
  });

  it("shows load error when oncall repro endpoint is unavailable", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL) => {
        const url = String(input);
        if (url.includes("/api/bots/health-summary")) {
          return Response.json(SAMPLE_HEALTH_7D);
        }
        if (url.includes("/api/oncall/repro-runs")) {
          return Response.json(
            { error: { code: "capability_unavailable", message: "Disabled" } },
            { status: 503 },
          );
        }
        if (url.includes("/api/bots/hill-climb-runs")) {
          return Response.json(SAMPLE_HILL_CLIMB);
        }
        return new Response("not found", { status: 404 });
      }),
    );

    renderWithClient(<HealthStudioPage initialTab="repro" />, undefined, { withRouter: true });
    expect(await screen.findByTestId("health-studio-repro-error")).toBeTruthy();
    expect(screen.getByTestId("health-studio-repro-error").textContent).toContain("비활성화");
  });

  it("normalizes hill-climb verdicts and translates all backend error codes to plain Korean", () => {
    expect(normalizeHillClimbVerdict("pass")).toBe("PASS");
    expect(normalizeHillClimbVerdict("improved")).toBe("IMPROVED");
    expect(normalizeHillClimbVerdict("discarded")).toBe("DISCARDED");
    expect(normalizeHillClimbVerdict("blocked_arch_or_ci_gap")).toBe("BLOCKED_ARCH_GAP");
    expect(normalizeHillClimbVerdict("escalate_step_back")).toBe("ESCALATE_STEP_BACK");

    for (const [code, status, expected] of [
      ["capability_unavailable", 503, "비활성화"],
      ["skill_eval_runner_unavailable", 503, "실행 파일"],
      ["missing_hill_climb_inputs", 400, "스킬 파일"],
      ["offline_layer_zero_required", 400, "오프라인"],
      ["invalid_max_rounds", 400, "1회에서 3회"],
      ["path_escape", 403, "작업 폴더"],
      ["hill_climb_exec_failed", 400, "시험 실행"],
    ] as const) {
      const msg = translateStudioErrorMessage(code, status, (key, params) =>
        translate("ko", key, params),
      );
      expect(msg).not.toContain(code);
      expect(msg).toContain(expected);
    }
  });

  it("has every server error in English without Korean text", () => {
    const codes = Object.keys(MESSAGES.en).filter((key) => key.startsWith("studio.err."));
    expect(codes.length).toBeGreaterThan(40);
    for (const key of codes) {
      const shown = translateStudioErrorMessage(key.slice("studio.err.".length), 400, (k, params) =>
        translate("en", k, params),
      );
      expect(shown).not.toMatch(/[가-힣]|studio\.err|\(/);
    }
  });

  it("rejects malformed backend JSON payloads cleanly via Zod runtime validation", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string | URL) => {
        const url = String(input);
        if (url.includes("/api/bots/health-summary")) {
          return Response.json({ invalid: true });
        }
        if (url.includes("/api/oncall/repro-runs")) {
          return Response.json({ broken: "payload" });
        }
        if (url.includes("/api/bots/hill-climb-runs")) {
          return Response.json({ unexpected: 123 });
        }
        return new Response("not found", { status: 404 });
      }),
    );

    renderWithClient(<HealthStudioPage />, undefined, { withRouter: true });

    expect(await screen.findByTestId("health-studio-bot-error")).toBeTruthy();
    expect(screen.getByTestId("health-studio-bot-error").textContent).toContain(
      "서버 응답 형식이 올바르지 않습니다",
    );
  });

  it("enforces ADR-0008 SSOT across health-studio sources with zero raw hex, color-mix, or raw form tags", () => {
    const currentDir = dirname(fileURLToPath(import.meta.url));
    const studioDir = join(currentDir, "../src/components/health-studio");
    const files = readdirSync(studioDir).filter(
      (name) => name.endsWith(".ts") || name.endsWith(".tsx"),
    );
    expect(files.length).toBeGreaterThanOrEqual(6);
    const hexPattern = /#[0-9a-fA-F]{3,8}\b/;
    const rawFormTagPattern = /<(input|textarea|select)\b/;
    for (const file of files) {
      const content = readFileSync(join(studioDir, file), "utf8");
      expect(content, `${file} must not contain raw hex colors`).not.toMatch(hexPattern);
      expect(content, `${file} must not contain ad-hoc color-mix`).not.toContain("color-mix(");
      expect(content, `${file} must use design-system form primitives`).not.toMatch(
        rawFormTagPattern,
      );
    }
  });
});

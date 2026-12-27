import {
  SkillEvaluationImport,
  SkillEvaluationRequest,
  SkillEvaluationState,
} from "@codeden/contracts";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { SkillEvaluationSettings } from "@/components/settings/skill-evaluation";
import { createMockClient } from "@/lib/api/mock";
import { renderWithClient } from "./utils";

const initial: SkillEvaluationState = {
  revision: 1,
  config: {
    enabled: false,
    providers: ["claude", "codex", "agy"],
    onModel: true,
    onCli: true,
    onSkill: true,
    onFailure: true,
    idleMinutes: 5,
    monthlyLimit: 20,
  },
  canRestore: false,
  used: 0,
  pending: false,
  disabled: false,
  planId: null,
  plan: null,
  history: [],
};
const live = { ...initial, config: { ...initial.config, enabled: true } };
const plan = {
  id: "plan-1",
  projectId: "p1",
  providers: live.config.providers,
  binding: "b".repeat(64),
  skillHash: "a".repeat(64),
  expiresAt: "2099-02-01T00:00:00Z",
};
const planned = { ...live, planId: plan.id, plan };
const cliPlan = {
  ...plan,
  id: "plan-cli-1",
  axis: "cli" as const,
  qaHash: "c".repeat(64),
};
const cliPlanned = { ...live, planId: cliPlan.id, plan: cliPlan };

function buildLegacyRows(providers: SkillEvaluationState["config"]["providers"]) {
  return providers.flatMap((provider) =>
    [0, 1, 2, 3].map((n) => ({
      provider,
      model: "fixed",
      task: (n < 2 ? "simple" : "complex") as "simple" | "complex",
      arm: (n % 2 ? "post" : "pre") as "pre" | "post",
      passed: true,
      tokens: null,
      elapsedMs: 123,
      runId: provider + n,
      inputHash: (n < 2 ? "a" : "b").repeat(64),
      graderHash: "e".repeat(64),
      evidenceHash: (providers.indexOf(provider) * 4 + n).toString(16).repeat(64),
      delivered: true,
      completed: true,
    })),
  );
}

function buildCliRows(
  providers: SkillEvaluationState["config"]["providers"],
  qaHash = cliPlan.qaHash,
) {
  return providers.flatMap((provider, idx) =>
    [0, 1, 2, 3].map((n) => ({
      provider,
      model: "fixed-cli",
      task: (n < 2 ? "simple" : "complex") as "simple" | "complex",
      arm: (n % 2 ? "post" : "pre") as "pre" | "post",
      passed: true,
      tokens: n % 2 ? 320 : 500,
      elapsedMs: n % 2 ? 900 : 1200,
      runId: `cli-${provider}-${n}`,
      inputHash: (n < 2 ? "a" : "b").repeat(64),
      graderHash: "e".repeat(64),
      evidenceHash: (idx * 4 + n).toString(16).repeat(64),
      delivered: true,
      completed: true,
      profile: {
        qaHash,
        cliHash: (idx + 1).toString(16).repeat(64),
        permissionsHash: "d".repeat(64),
        settingsHash: "f".repeat(64),
        checksPassed: true,
        reportMatched: true,
        sideEffects: 0,
        cacheRead: 100,
        cacheWrite: 20,
        toolCalls: 4,
        redirects: 0,
      },
    })),
  );
}

function uploadJson(input: unknown) {
  fireEvent.change(screen.getByLabelText("실측 결과 JSON"), {
    target: {
      files: [{ size: JSON.stringify(input).length, text: async () => JSON.stringify(input) }],
    },
  });
}

const DESCRIPTORS = [
  { id: "claude", displayName: "Claude" },
  { id: "codex", displayName: "Codex" },
  { id: "agy", displayName: "Antigravity" },
];

async function setup(
  state: SkillEvaluationState,
  respond?: (input: SkillEvaluationRequest) => SkillEvaluationState,
  descriptors: Array<{ id: string; displayName?: string }> = DESCRIPTORS,
) {
  const client = createMockClient();
  const snapshot = await client.getSnapshot();
  const projects = ["p1", "p2", "p3"].map((id) => ({
    ...snapshot.projects[0],
    id,
    name: id,
    archivedAt: null,
  }));
  client.getSnapshot = vi.fn().mockResolvedValue({ ...snapshot, projects, providers: descriptors });
  const requests: SkillEvaluationRequest[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, options: RequestInit) => {
      if (url.endsWith("/p3/skill-evaluation"))
        return Response.json(
          { error: { code: "owner_approval_required", message: "owner only" } },
          { status: 403 },
        );
      if (url.endsWith("/p2/skill-evaluation"))
        return Response.json({ ...initial, disabled: true });
      if (!url.endsWith("/p1/skill-evaluation")) return new Response(null, { status: 404 });
      if (options.method === "POST") {
        const input = SkillEvaluationRequest.parse(JSON.parse(String(options.body)));
        requests.push(input);
        return Response.json(respond?.(input) ?? state);
      }
      return Response.json(state);
    }),
  );
  renderWithClient(<SkillEvaluationSettings />, client, { withRouter: true });
  await screen.findByRole("switch", { name: "자동 평가" });
  return requests;
}
afterEach(() => vi.unstubAllGlobals());

it("requires explicit measured-run approval and never displays the plan on another project", async () => {
  const calls = await setup(live, () => ({ ...planned, revision: 2 }));
  fireEvent.click(screen.getByText("실측 계획 승인"));
  expect(screen.getByRole("alertdialog").textContent).toContain("최대 12회");
  fireEvent.click(screen.getByText("취소"));
  expect(calls).toHaveLength(0);
  fireEvent.click(screen.getByText("실측 계획 승인"));
  fireEvent.click(screen.getByText("계획 승인"));
  const download = await screen.findByRole("link", { name: "실측 계획 내보내기" });
  expect(
    JSON.parse(decodeURIComponent(download.getAttribute("href")?.split(",")[1] ?? "")),
  ).toEqual(plan);
  expect(calls).toEqual([{ action: "approve", revision: 1 }]);
  fireEvent.change(screen.getByLabelText("평가 대상 프로젝트"), { target: { value: "p2" } });
  await screen.findByText("서버에서 스킬 평가를 껐습니다.");
  expect(screen.queryByText("실측 계획 내보내기")).toBeNull();
  expect(screen.queryByRole("switch")).toBeNull();
});

it("rejects oversized files, wrong plans and injected actions before sending measurements", async () => {
  const calls = await setup(planned);
  const rows = buildLegacyRows(live.config.providers);
  uploadJson("x".repeat(65537));
  await screen.findByText(/64 KiB/);
  uploadJson({ planId: "other", rows });
  await screen.findByText(/일치하지/);
  uploadJson({ planId: plan.id, rows, action: "approve", revision: 3 });
  await screen.findByText(/JSON 형식/);
  uploadJson({ planId: plan.id, rows: buildCliRows(live.config.providers) });
  await screen.findByText(/일반 스킬 계획에는 CLI 비교/);
  expect(calls).toHaveLength(0);
  uploadJson({ planId: plan.id, rows });
  await waitFor(() =>
    expect(calls).toEqual([{ action: "import", revision: 1, planId: plan.id, rows }]),
  );
});

it("hides the previous project and its plan when owner access is refused", async () => {
  const calls = await setup(planned);
  await screen.findByText("실측 계획 내보내기");
  fireEvent.change(screen.getByLabelText("평가 대상 프로젝트"), { target: { value: "p3" } });
  await screen.findByText(/소유자만 관리/);
  expect(screen.queryByRole("switch")).toBeNull();
  expect(screen.queryByText("실측 계획 내보내기")).toBeNull();
  expect(calls).toHaveLength(0);
});

it("opens a separate CLI profile plan with QA distinction and validates CLI imports", async () => {
  const calls = await setup(live, () => ({ ...cliPlanned, revision: 2 }));
  fireEvent.click(screen.getByText("CLI 경량 비교 계획 승인"));
  const dialog = screen.getByRole("alertdialog");
  expect(dialog.textContent).toContain("QA를 제거하는 실험이 아닙니다");
  expect(dialog.textContent).toContain("최대 12회");
  fireEvent.click(screen.getByText("취소"));
  expect(calls).toHaveLength(0);
  fireEvent.click(screen.getByText("CLI 경량 비교 계획 승인"));
  fireEvent.click(screen.getByText("CLI 비교 계획 승인"));
  const download = await screen.findByRole("link", { name: "CLI 비교 계획 내보내기" });
  expect(
    JSON.parse(decodeURIComponent(download.getAttribute("href")?.split(",")[1] ?? "")),
  ).toEqual(cliPlan);
  expect(calls).toEqual([{ action: "approveprofile", revision: 1 }]);
  expect(screen.getByText(new RegExp(cliPlan.qaHash))).toBeTruthy();

  uploadJson({ planId: cliPlan.id, rows: buildLegacyRows(live.config.providers) });
  await screen.findByText(/profile 필드가 필요/);

  uploadJson({ planId: cliPlan.id, rows: buildCliRows(live.config.providers, "9".repeat(64)) });
  await screen.findByText(/qaHash와 일치하지/);

  const mismatchedCliHash = buildCliRows(live.config.providers).map((r, i) =>
    i === 1 ? { ...r, profile: { ...r.profile, cliHash: "0".repeat(64) } } : r,
  );
  uploadJson({ planId: cliPlan.id, rows: mismatchedCliHash });
  await screen.findByText(/JSON 형식/);

  const withMcp = buildCliRows(live.config.providers).map((r, i) =>
    i === 1
      ? {
          ...r,
          mcp: { skillId: "diagnosing-bugs", skillHash: "a".repeat(64), status: "read" as const },
        }
      : r,
  );
  uploadJson({ planId: cliPlan.id, rows: withMcp });
  await screen.findByText(/JSON 형식/);

  expect(calls).toHaveLength(1);
  const validRows = buildCliRows(live.config.providers);
  uploadJson({ planId: cliPlan.id, rows: validRows });
  await waitFor(() =>
    expect(calls).toEqual([
      { action: "approveprofile", revision: 1 },
      { action: "import", revision: 2, planId: cliPlan.id, rows: validRows },
    ]),
  );
});

it("renders CLI default vs light metrics, warnings, insufficiency, recommendations and legacy summaries", async () => {
  const withHistory: SkillEvaluationState = {
    ...live,
    history: [
      {
        at: "2026-12-26T00:00:00Z",
        reason: "records",
        results: [
          {
            provider: "claude",
            model: "sonnet-fixed",
            axis: "cli",
            decision: "recommend",
            reducedTasks: ["simple"],
            pairs: 16,
            rounds: 2,
            before: {
              passed: 16,
              tokens: 16000,
              elapsedMs: 32000,
              checksPassed: 16,
              reportMatched: 16,
              sideEffects: 0,
              cacheRead: 4200,
              cacheWrite: 800,
              toolCalls: 64,
              redirects: 2,
            },
            after: {
              passed: 16,
              tokens: 10500,
              elapsedMs: 24000,
              checksPassed: 16,
              reportMatched: 16,
              sideEffects: 0,
              cacheRead: 3100,
              cacheWrite: 500,
              toolCalls: 40,
              redirects: 0,
            },
          },
          {
            provider: "codex",
            model: "codex-fixed",
            axis: "cli",
            decision: "regression",
            reducedTasks: [],
            pairs: 4,
            rounds: 1,
            before: {
              passed: 4,
              tokens: 4000,
              elapsedMs: 8000,
              checksPassed: 4,
              reportMatched: 4,
              sideEffects: 0,
              cacheRead: 100,
              cacheWrite: 10,
              toolCalls: 12,
              redirects: 0,
            },
            after: {
              passed: 3,
              tokens: 3000,
              elapsedMs: 7000,
              checksPassed: 3,
              reportMatched: 2,
              sideEffects: 1,
              cacheRead: 80,
              cacheWrite: 10,
              toolCalls: 10,
              redirects: 3,
            },
          },
          {
            provider: "agy",
            model: "agy-fixed",
            axis: "cli",
            decision: "insufficient",
            reducedTasks: [],
            pairs: 2,
            rounds: 0,
            before: null,
            after: null,
          },
          {
            provider: "claude",
            model: "legacy-model",
            decision: "keep",
            reducedTasks: [],
            pairs: 16,
            rounds: 2,
            before: { passed: 16, tokens: 12000, elapsedMs: 20000 },
            after: { passed: 16, tokens: 11800, elapsedMs: 19500 },
          },
        ],
      },
    ],
  };
  await setup(withHistory);
  expect(screen.getByText(/경량 모드 후보 과제 · 단순 과제/)).toBeTruthy();
  expect(screen.getByText(/언제든 네이티브 기본으로 되돌릴 수 있습니다/)).toBeTruthy();
  expect(screen.getAllByText(/양쪽 모두 내장 QA 필수\(QA 제거 아님\)/).length).toBeGreaterThan(0);
  expect(screen.getAllByText(/과제 정답만으로 성공이 아니며/).length).toBeGreaterThan(0);
  expect(
    screen.getByText(/캐시 읽기 4,200 · 캐시 쓰기 800 · 도구 호출 64회 · 사용자 재지시 2회/),
  ).toBeTruthy();
  expect(screen.queryByText(/리다이렉트/)).toBeNull();
  expect(screen.getByText(/필수 검사 미통과 또는 차단된 실행이 포함됐습니다/)).toBeTruthy();
  expect(screen.getByText(/실제 검증 결과와 보고가 불일치한 실행이 포함됐습니다/)).toBeTruthy();
  expect(screen.getByText(/부작용 1건이 감지됐습니다/)).toBeTruthy();
  expect(screen.getByText(/전달·완료 누락 또는 차단된 실행이 있어/)).toBeTruthy();
  expect(screen.getByText(/누락 데이터는 자동 승격하지 않습니다/)).toBeTruthy();
  expect(screen.getByText(/Claude legacy-model/)).toBeTruthy();
  expect(screen.getByText("기존 유지")).toBeTruthy();
});

it("enforces exact additive JSON contracts for CLI profile plans, rows and summaries", () => {
  expect(SkillEvaluationRequest.safeParse({ action: "approveprofile", revision: 0 }).success).toBe(
    true,
  );
  expect(
    SkillEvaluationState.safeParse({
      ...live,
      planId: cliPlan.id,
      plan: { ...plan, axis: "cli" },
    }).success,
  ).toBe(false);
  expect(
    SkillEvaluationState.safeParse({
      ...live,
      planId: plan.id,
      plan: { ...plan, qaHash: "c".repeat(64) },
    }).success,
  ).toBe(false);
  const badRange = buildCliRows(["claude"]).map((r, i) =>
    i === 0 ? { ...r, profile: { ...r.profile, redirects: 1_000_000_001 } } : r,
  );
  expect(SkillEvaluationImport.safeParse({ planId: cliPlan.id, rows: badRange }).success).toBe(
    false,
  );
  const missingPair = buildCliRows(["claude"]).slice(0, 1);
  expect(SkillEvaluationImport.safeParse({ planId: cliPlan.id, rows: missingPair }).success).toBe(
    false,
  );
  const badSummary = {
    ...live,
    history: [
      {
        at: "2026-12-26T00:00:00Z",
        reason: "records",
        results: [
          {
            provider: "claude",
            model: "sonnet",
            axis: "cli",
            mcp: { skillId: "diagnosing-bugs", skillHash: "a".repeat(64), status: "read" },
            decision: "keep",
            reducedTasks: [],
            pairs: 0,
            rounds: 0,
            before: null,
            after: null,
          },
        ],
      },
    ],
  };
  expect(SkillEvaluationState.safeParse(badSummary).success).toBe(false);
});

it("renders unseen fourth providers from snapshot descriptors and falls back to id", async () => {
  const state: SkillEvaluationState = {
    ...live,
    config: { ...live.config, providers: ["kimi", "custom-cli"] },
    history: [
      {
        at: "2026-12-28T00:00:00Z",
        reason: "records",
        results: [
          {
            provider: "kimi",
            model: "kimi-k2",
            decision: "keep",
            reducedTasks: [],
            pairs: 0,
            rounds: 0,
            before: null,
            after: null,
          },
          {
            provider: "custom-cli",
            model: "local-1",
            decision: "unmeasured",
            reducedTasks: [],
            pairs: 0,
            rounds: 0,
            before: null,
            after: null,
          },
        ],
      },
    ],
  };
  await setup(state, undefined, [...DESCRIPTORS, { id: "kimi", displayName: "Kimi CLI" }]);
  expect(screen.getByRole("button", { name: "Kimi CLI" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "custom-cli" })).toBeTruthy();
  expect(screen.getByText(/Kimi CLI kimi-k2/)).toBeTruthy();
  expect(screen.getByText(/custom-cli local-1/)).toBeTruthy();
});

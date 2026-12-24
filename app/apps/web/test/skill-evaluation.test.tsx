import { SkillEvaluationRequest, type SkillEvaluationState } from "@codeden/contracts";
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

async function setup(
  state: SkillEvaluationState,
  respond?: (input: SkillEvaluationRequest) => SkillEvaluationState,
) {
  const client = createMockClient();
  const snapshot = await client.getSnapshot();
  const projects = ["p1", "p2", "p3"].map((id) => ({
    ...snapshot.projects[0],
    id,
    name: id,
    archivedAt: null,
  }));
  client.getSnapshot = vi.fn().mockResolvedValue({ ...snapshot, projects });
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

it("keeps the default off and saves a bounded project policy with no live call", async () => {
  const calls = await setup(initial, (req) =>
    req.action === "save"
      ? { ...live, config: req.config, revision: 2, canRestore: true }
      : initial,
  );
  const toggle = screen.getByRole("switch");
  expect(toggle.getAttribute("aria-checked")).toBe("false");
  expect(screen.queryByText("실측 계획 승인")).toBeNull();
  fireEvent.click(toggle);
  fireEvent.click(screen.getByText("Antigravity"));
  fireEvent.click(screen.getByText("반복 실패"));
  fireEvent.change(screen.getByLabelText("유휴 시간"), { target: { value: "121" } });
  expect(screen.getByRole("button", { name: "설정 저장" }).hasAttribute("disabled")).toBe(true);
  fireEvent.change(screen.getByLabelText("유휴 시간"), { target: { value: "120" } });
  fireEvent.change(screen.getByLabelText("월 평가 한도"), { target: { value: "1" } });
  fireEvent.click(screen.getByRole("button", { name: "설정 저장" }));
  await screen.findByText("실측 계획 승인");
  expect(calls).toEqual([
    {
      revision: 1,
      action: "save",
      config: {
        ...live.config,
        providers: ["claude", "codex"],
        onFailure: false,
        idleMinutes: 120,
        monthlyLimit: 1,
      },
    },
  ]);
  fireEvent.click(screen.getByText("이전 설정 복원"));
  await waitFor(() =>
    expect(screen.getByRole("switch").getAttribute("aria-checked")).toBe("false"),
  );
  expect(calls[1]).toEqual({ action: "restore", revision: 2 });
});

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
  const rows = live.config.providers.flatMap((provider) =>
    [0, 1, 2, 3].map((n) => ({
      provider,
      model: "fixed",
      task: n < 2 ? "simple" : "complex",
      arm: n % 2 ? "post" : "pre",
      passed: true,
      tokens: null,
      elapsedMs: 123,
      runId: provider + n,
      inputHash: (n < 2 ? "a" : "b").repeat(64),
      graderHash: "e".repeat(64),
      evidenceHash: (live.config.providers.indexOf(provider) * 4 + n).toString(16).repeat(64),
      delivered: true,
      completed: true,
    })),
  );
  const submit = (input: unknown) =>
    fireEvent.change(screen.getByLabelText("실측 결과 JSON"), {
      target: {
        files: [{ size: JSON.stringify(input).length, text: async () => JSON.stringify(input) }],
      },
    });
  submit("x".repeat(65537));
  await screen.findByText(/64 KiB/);
  submit({ planId: "other", rows });
  await screen.findByText(/일치하지/);
  submit({ planId: plan.id, rows, action: "approve", revision: 3 });
  await screen.findByText(/JSON 형식/);
  expect(calls).toHaveLength(0);
  submit({ planId: plan.id, rows });
  await waitFor(() =>
    expect(calls).toEqual([{ action: "import", revision: 1, planId: plan.id, rows }]),
  );
});

it("distinguishes missing tokens from zero and links the standalone hill-climb history", async () => {
  const calls = await setup(live, () => ({
    ...live,
    revision: 2,
    used: 20,
    history: [
      {
        at: "2026-12-17T08:00:00Z",
        reason: "manual",
        results: [
          {
            provider: "codex",
            model: "sample",
            decision: "insufficient",
            pairs: 2,
            rounds: 0,
            reducedTasks: [],
            before: { passed: 2, tokens: null, elapsedMs: 100 },
            after: { passed: 1, tokens: 1000, elapsedMs: 1500 },
          },
        ],
      },
    ],
  }));
  fireEvent.click(screen.getByText("기록 재평가"));
  await screen.findByText("근거 부족");
  expect(screen.getByText(/스킬 미적용/).textContent).toContain("2/2 정답 · 토큰 미상 · 0.1초");
  expect(screen.getByText(/스킬 적용/).textContent).toContain("1/2 정답 · 1,000 토큰 · 1.5초");
  expect(screen.getByRole("button", { name: "기록 재평가" }).hasAttribute("disabled")).toBe(true);
  expect(screen.getByText("힐클라이밍 기록 보기").closest("a")?.getAttribute("href")).toBe(
    "/health-studio?tab=hill-climb",
  );
  expect(screen.getByRole("button", { name: "실측 계획 승인" }).hasAttribute("disabled")).toBe(
    true,
  );
  expect(calls).toEqual([{ action: "evaluate", revision: 1 }]);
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

it("displays the proposed task reduction, folds unmeasured models and sends no change", async () => {
  const unmeasured = Array.from({ length: 4 }, (_, i) => ({
    provider: "claude" as const,
    model: `model-${i}`,
    decision: "unmeasured" as const,
    rounds: 0,
    pairs: 0,
    before: null,
    after: null,
    reducedTasks: [],
  }));
  const calls = await setup({
    ...live,
    history: [
      {
        at: "2026-12-17T08:00:00.121212121Z",
        reason: "records",
        results: [
          {
            provider: "claude",
            model: "fixed",
            decision: "recommend",
            rounds: 2,
            pairs: 32,
            reducedTasks: ["simple"],
            before: { passed: 32, tokens: 700, elapsedMs: 1234 },
            after: { passed: 32, tokens: 900, elapsedMs: 1600 },
          },
          ...unmeasured,
        ],
      },
      { at: "2026-12-16T08:00:00Z", reason: "model", results: unmeasured.slice(0, 1) },
    ],
  });
  await screen.findByText("스킬 축소 검토");
  expect(screen.getByText(/축소 검토 대상/).textContent).toContain("단순 과제");
  expect(screen.getByText("미측정 모델 4개").closest("details")?.open).toBe(false);
  expect(screen.getByText("이전 평가 1건").closest("details")?.open).toBe(false);
  expect(calls).toHaveLength(0);
});

it("reserves the final slot for the approved import", async () => {
  await setup({ ...planned, used: 19 });
  await screen.findByText(/마지막 평가/);
  expect(screen.getByRole("button", { name: "기록 재평가" }).hasAttribute("disabled")).toBe(true);
  expect(screen.getByRole("button", { name: "결과 가져오기" }).hasAttribute("disabled")).toBe(
    false,
  );
});

it("distinguishes successful reads from catalog exposure and failed reads", async () => {
  const results = (["listed", "read", "failed"] as const).map((status) => ({
    provider: "claude" as const,
    model: "fixed",
    decision: "insufficient" as const,
    rounds: 0,
    pairs: 1,
    reducedTasks: [],
    before: { passed: 1, tokens: 100, elapsedMs: 900 },
    after: { passed: 1, tokens: 80, elapsedMs: 800 },
    mcp: { skillId: "diagnosing-bugs", skillHash: "a".repeat(64), status },
  }));
  const read = results.find((result) => result.mcp.status === "read");
  if (!read) throw new Error("missing read fixture");
  const otherHash = `${"a".repeat(63)}b`;
  results.push({ ...read, mcp: { ...read.mcp, skillHash: otherHash } });
  await setup({ ...live, history: [{ at: "2026-12-17T08:00:00Z", reason: "records", results }] });
  await screen.findByText(/목차만 제공/);
  const reads = screen.getAllByText(/본문 조회 성공/).map((node) => node.textContent);
  expect(reads).toHaveLength(2);
  expect(reads[0]).toContain("diagnosing-bugs");
  expect(reads[0]).toContain(read.mcp.skillHash);
  expect(reads[1]).toContain(otherHash);
  expect(screen.getByText(/본문 조회 실패/).textContent).toContain("aaaaaaaaaaaa");
  expect(screen.getAllByText("근거 부족")).toHaveLength(4);
  expect(screen.queryByText("스킬 축소 검토")).toBeNull();
});

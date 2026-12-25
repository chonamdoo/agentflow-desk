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

it("hides the previous project and its plan when owner access is refused", async () => {
  const calls = await setup(planned);
  await screen.findByText("실측 계획 내보내기");
  fireEvent.change(screen.getByLabelText("평가 대상 프로젝트"), { target: { value: "p3" } });
  await screen.findByText(/소유자만 관리/);
  expect(screen.queryByRole("switch")).toBeNull();
  expect(screen.queryByText("실측 계획 내보내기")).toBeNull();
  expect(calls).toHaveLength(0);
});

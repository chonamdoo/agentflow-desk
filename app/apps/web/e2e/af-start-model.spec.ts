import { appendFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { discoveredModel, withClaudeDiscovery } from "./support/claude-discovery";
import { startE2eServer } from "./support/server";

test("a discovered Claude model starts a managed worker and Codex keeps its host worker", async ({
  page,
}) => {
  const model = discoveredModel;
  const server = await startE2eServer({
    useAfStub: true,
    env: withClaudeDiscovery,
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const setup = await page.request.post(`${server.url}/api/setup/complete`, {
      headers,
      data: {},
    });
    expect(setup.ok(), await setup.text()).toBe(true);
    const created = await page.request.post(`${server.url}/api/projects`, {
      headers,
      data: { path: server.repo },
    });
    expect(created.ok(), await created.text()).toBe(true);
    const { project } = await created.json();
    const projectId = project.id;
    writeFileSync(
      join(server.afStateDir, "board.json"),
      JSON.stringify({
        schema: "af-board/1",
        projects: [
          {
            id: projectId,
            path: server.repo,
            kit: { version: "0.2.0", capabilities: ["run"], differs_from_machine: false },
            board: { cards: [], runs: [], requests: [], scope: { grade: "A", root: null } },
          },
        ],
      }),
    );
    appendFileSync(join(server.afStateDir, "events.log"), '{"event":"fixture_seeded"}\n');
    const kitDir = join(server.repo, ".git", "agent-flow", "kit");
    mkdirSync(kitDir, { recursive: true });
    writeFileSync(
      join(kitDir, "kit.json"),
      JSON.stringify({ kit: { version: "installed", capabilities: ["afdesk/1"] } }),
    );
    await expect
      .poll(async () => {
        const response = await page.request.get(
          `${server.url}/api/af/compositions?project=${projectId}`,
          { headers },
        );
        return (await response.json()).kit;
      })
      .toEqual({
        version: "installed",
        capabilities: ["afdesk/1"],
        supportsCustomWorkflows: false,
        supportsCustomReportWorkflows: false,
        differsFromMachine: false,
      });
    const compositions = join(server.repo, ".agent-flow", "compositions");
    mkdirSync(compositions, { recursive: true });
    writeFileSync(join(compositions, "team-flow.yaml"), "id: team-flow\nversion: 1\n");
    const refreshed = await page.request.post(`${server.url}/api/providers/claude/refresh-models`, {
      headers,
      data: {},
    });
    expect(refreshed.ok(), await refreshed.text()).toBe(true);
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${projectId}?tab=work`);
    await page.getByTestId("af-action-new-task").click();
    await expect(
      page.getByText("이 프로젝트 엔진 버전에서는 사용자 정의 작업 흐름을 시작할 수 없습니다."),
    ).toBeVisible();
    await expect(page.getByRole("button", { name: "프로젝트 엔진 업데이트" })).toHaveCount(0);
    await expect(page.getByRole("option", { name: /team-flow/ })).toHaveCount(0);
    await expect(page.getByTestId("af-start-flow-chip-team-flow")).toHaveCount(0);
    const provider = page.getByTestId("af-task-provider-select");
    const models = page.getByTestId("af-task-model-select");
    await provider.selectOption("codex");
    await expect(models).toHaveCount(0);
    await expect(page.getByTestId("af-start-codex-model-hidden")).toContainText(
      "codex 관리 모드 비용 미관측",
    );
    await provider.selectOption("claude");
    await models.selectOption(model);
    await expect(page.getByTestId("af-start-managed-notice")).toContainText("제어기");
    const submit = async (title: string) => {
      await page.getByTestId("af-task-title-input").fill(title);
      await page.getByTestId("af-task-desc-input").fill(title);
      const submitted = page.waitForResponse(
        (r) => r.url().endsWith("/api/af/start") && r.request().method() === "POST",
      );
      await page.getByTestId("af-start-dialog-submit").click();
      const result = await submitted;
      expect(result.ok(), await result.text()).toBe(true);
      await expect(page.getByTestId("af-start-dialog")).toBeHidden();
    };
    await submit("Discovered model");
    await page.getByTestId("af-action-new-task").click();
    await provider.selectOption("codex");
    await submit("Host worker");
    const calls = readFileSync(join(server.afStateDir, "af-calls.jsonl"), "utf8")
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line) as { cmd: string; args: string[] });
    const starts = calls.filter((call) => call.cmd === "start").map((call) => call.args);
    expect(starts).toHaveLength(2);
    const [managed, host] = starts;
    expect(managed).toContain("--managed");
    expect(managed?.[managed.indexOf("--model") + 1]).toBe(`worker=claude:${model}`);
    expect(host?.[host.indexOf("--provider") + 1]).toBe("codex");
    expect(host).not.toContain("--managed");
    expect(host).not.toContain("--model");
  } finally {
    await server.stop();
  }
});

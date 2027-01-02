import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { type APIRequestContext, expect, test } from "@playwright/test";
import { withClaudeDiscovery } from "./support/claude-discovery";
import { COMPOSER_EDITOR_SELECTOR, expectComposerValue } from "./support/composer";
import { startProxiedServer } from "./support/proxied-server";
import { startE2eServer } from "./support/server";

interface WorkTaskRowJson {
  id: string;
  ref: string;
  title: string;
  status: string;
  reason: string | null;
  sessionId: string | null;
  canPause: boolean;
  canResume: boolean;
  todo: { done: number; total: number } | null;
}

interface WorkTaskListJson {
  sessionId: string;
  projectId: string;
  tasks: WorkTaskRowJson[];
}

interface SwarmBatchListJson {
  batches: Array<{
    batchId: string;
    planSha: string;
    state: string;
  }>;
}

function pmWorkTasksProvider() {
  return (base: string, env: NodeJS.ProcessEnv) => {
    const directory = join(base, "providers");
    mkdirSync(directory, { recursive: true });
    const binPath = join(directory, "claude");
    const script = [
      `#!${process.execPath}`,
      "(async () => {",
      'const { readFileSync } = await import("node:fs");',
      "const args = process.argv.slice(2);",
      'if (args[0] === "--version") {',
      '  console.log("2.1.353 (Claude Code)");',
      "  return;",
      "}",
      'if (args[0] === "auth" && args[1] === "status") {',
      '  console.log(JSON.stringify({ loggedIn: true, authMethod: "claude.ai", apiProvider: "firstParty", apiKeySource: "none", subscriptionType: "max" }));',
      "  return;",
      "}",
      'const pIdx = args.indexOf("-p");',
      "if (pIdx < 0) return;",
      'const nextArg = args[pIdx + 1] ?? "";',
      'const piped = nextArg === "" || (nextArg.startsWith("--") && !args.includes("--input-format"));',
      'const prompt = piped ? readFileSync(0, "utf8") : nextArg;',
      'const said = prompt.split("\\n[User Message]\\n").at(-1) ?? prompt;',
      "const servers = {};",
      "for (let i = 0; i < args.length; i += 1) {",
      '  if (args[i] !== "--mcp-config" || i + 1 >= args.length) continue;',
      '  const parsed = JSON.parse(readFileSync(args[i + 1], "utf8"));',
      "  Object.assign(servers, parsed.mcpServers ?? {});",
      "}",
      "const callTool = async (server, name, toolArgs) => {",
      "  const response = await fetch(server.url, {",
      '    method: "POST",',
      '    headers: { ...(server.headers ?? {}), "Content-Type": "application/json" },',
      '    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: toolArgs } }),',
      "  });",
      "  const body = await response.json();",
      "  if (!response.ok || body.error || body.result?.isError || body.result?.structuredContent?.ok === false) {",
      "    throw new Error(`${name} failed: ${JSON.stringify(body)}`);",
      "  }",
      "  return body;",
      "};",
      "const sid = `claude-e2e-${process.pid}`;",
      'console.log(JSON.stringify({ type: "system", subtype: "init", session_id: sid }));',
      'let reply = "PM이 확인했어요.";',
      'if (servers.afdesk_pm && said.includes("팀과 재시도 확인")) {',
      '  await callTool(servers.afdesk_pm, "plan_slices", {',
      "    slices: [",
      "      {",
      '        ref: "poster",',
      '        kind: "design",',
      '        title: "포스터 시안",',
      '        task: "포스터 시안 두 가지를 만들어 줘",',
      '        completion: "human_choice",',
      '        provider: "claude",',
      '        model: "claude-sonnet-4-5",',
      "      },",
      "      {",
      '        ref: "copy",',
      '        kind: "ad",',
      '        title: "광고 문구",',
      '        task: "광고 문구 초안을 써 줘",',
      '        completion: "human_approval",',
      '        provider: "claude",',
      '        model: "claude-sonnet-4-5",',
      "      },",
      "    ],",
      "  });",
      '  reply = "포스터와 광고 문구를 독립 작업으로 계획했어요.";',
      '} else if (servers.afdesk_pm && said.includes("나눠서 해 줘")) {',
      '  await callTool(servers.afdesk_pm, "plan_slices", {',
      "    slices: [",
      "      {",
      '        ref: "poster",',
      '        kind: "design",',
      '        title: "포스터 시안",',
      '        task: "포스터 시안 두 가지를 만들어 줘",',
      '        completion: "human_choice",',
      '        provider: "claude",',
      '        model: "claude-sonnet-4-5",',
      "      },",
      "      {",
      '        ref: "copy",',
      '        kind: "ad",',
      '        title: "광고 문구",',
      '        task: "광고 문구 초안을 써 줘",',
      '        completion: "human_approval",',
      '        provider: "claude",',
      '        model: "claude-sonnet-4-5",',
      '        dependsOn: ["poster"],',
      "      },",
      "    ],",
      "  });",
      '  reply = "포스터 시안과 광고 문구 작업을 계획했어요.";',
      '} else if (servers.afdesk_pm && said.includes("담당자와 정한 일정을 확인해 주세요")) {',
      '    const update = "owner_said_in_task=" + JSON.stringify("일정을 금요일로 바꿔 주세요");',
      '    const shared = prompt.split("\\n").some((line) => line.includes("[poster]") && line.includes(update));',
      '    reply = shared ? "포스터 담당에게 요청하신 금요일 일정을 확인했어요." : "담당자 변경이 전달되지 않았어요.";',
      "} else if (servers.afdesk_work_items) {",
      "  const failFlag = process.env.AF_B4_COPY_FAIL_MARKER;",
      '  if (failFlag && (said.includes("광고 문구 초안을 써 줘") || prompt.includes("광고 문구 초안을 써 줘"))) {',
      '    const { existsSync, writeFileSync } = await import("node:fs");',
      "    if (!existsSync(failFlag)) {",
      '      writeFileSync(failFlag, "failed-once");',
      '      console.log(JSON.stringify({ type: "result", subtype: "error", is_error: true, session_id: sid, result: "일시 오류로 실패했어요" }));',
      "      process.exit(1);",
      "    }",
      '    await callTool(servers.afdesk_work_items, "desk_session_work_submit_result", {',
      '      title: "광고 문구 확인",',
      '      summary: "재시도로 문구를 완성했어요",',
      '      content: "완성 문구",',
      '      format: "markdown",',
      "    });",
      '    reply = "광고 문구를 다시 제출했어요.";',
      '  } else if (said.includes("일정을 금요일로 바꿔 주세요")) {',
      '    reply = "금요일 일정으로 반영했어요.";',
      "  } else {",
      '    console.log(JSON.stringify({ type: "assistant", message: { id: `todo-${sid}`, content: [{ type: "tool_use", id: `tu-${sid}`, name: "TodoWrite", input: { todos: [{ content: "배경 색 구성", status: "completed", activeForm: "배경 색 구성" }, { content: "최종 시안 확인", status: "in_progress", activeForm: "최종 시안 확인" }] } }] } }));',
      '    console.log(JSON.stringify({ type: "user", message: { content: [{ type: "tool_result", tool_use_id: `tu-${sid}`, is_error: false, content: "Todos updated" }] } }));',
      '    await callTool(servers.afdesk_work_items, "desk_session_work_submit_result", {',
      '      title: "시안을 골라 주세요",',
      '      summary: "두 가지 색으로 그렸어요",',
      "      options: [",
      '        { title: "따뜻한 색", format: "markdown", content: "따뜻한 안" },',
      '        { title: "차가운 색", format: "markdown", content: "차가운 안" },',
      "      ],",
      "    });",
      '    reply = "두 가지 포스터 시안을 올렸어요.";',
      "  }",
      "}",
      'console.log(JSON.stringify({ type: "assistant", message: { id: `m-${sid}`, content: [{ type: "text", text: reply }] } }));',
      'console.log(JSON.stringify({ type: "result", subtype: "success", session_id: sid, result: reply }));',
      "})().catch((error) => { console.error(error); process.exitCode = 1; });",
    ].join("\n");
    writeFileSync(binPath, `${script}\n`, { mode: 0o755 });
    return {
      ...withClaudeDiscovery(base, env),
      PATH: `${directory}:${env.PATH}`,
      AFDESK_TEST_PROVIDER_BIN: binPath,
    };
  };
}

async function planAndApproveWorkTasks({
  request,
  url,
  headers,
  projectId,
  pmSessionId,
}: {
  request: APIRequestContext;
  url: string;
  headers: Record<string, string>;
  projectId: string;
  pmSessionId: string;
}): Promise<{ poster: WorkTaskRowJson; copy: WorkTaskRowJson }> {
  const sendRes = await request.post(
    `${url}/api/sessions/${encodeURIComponent(pmSessionId)}/messages`,
    {
      headers,
      data: { text: "나눠서 해 줘" },
    },
  );
  expect(sendRes.ok(), await sendRes.text()).toBe(true);

  let batch: { batchId: string; planSha: string; state: string } | undefined;
  await expect
    .poll(
      async () => {
        const res = await request.get(
          `${url}/api/projects/${encodeURIComponent(projectId)}/swarm/batches?state=all`,
          { headers },
        );
        if (!res.ok()) return false;
        const body = (await res.json()) as SwarmBatchListJson;
        batch = body.batches.find((entry) => entry.state === "proposed");
        return Boolean(batch);
      },
      { timeout: 25_000 },
    )
    .toBe(true);

  const beforeRes = await request.get(
    `${url}/api/sessions/${encodeURIComponent(pmSessionId)}/work-tasks`,
    { headers },
  );
  expect(beforeRes.ok(), await beforeRes.text()).toBe(true);
  const before = (await beforeRes.json()) as WorkTaskListJson;
  expect(before.tasks).toHaveLength(2);
  expect(
    before.tasks.every(
      (task) =>
        task.status === "not_started" &&
        task.reason === "plan_not_approved" &&
        task.sessionId === null,
    ),
  ).toBe(true);

  const approveRes = await request.post(
    `${url}/api/projects/${encodeURIComponent(projectId)}/swarm/batches/${encodeURIComponent(batch!.batchId)}/approve`,
    {
      headers,
      data: { planSha: batch!.planSha },
    },
  );
  expect(approveRes.ok(), await approveRes.text()).toBe(true);

  let ready: { poster: WorkTaskRowJson; copy: WorkTaskRowJson } | null = null;
  await expect
    .poll(
      async () => {
        const res = await request.get(
          `${url}/api/sessions/${encodeURIComponent(pmSessionId)}/work-tasks`,
          { headers },
        );
        if (!res.ok()) return false;
        const body = (await res.json()) as WorkTaskListJson;
        const poster = body.tasks.find((task) => task.ref === "poster");
        const copy = body.tasks.find((task) => task.ref === "copy");
        if (
          poster &&
          copy &&
          poster.status === "needs_review" &&
          poster.reason === "result" &&
          poster.sessionId &&
          copy.status === "waiting" &&
          copy.canPause
        ) {
          ready = { poster, copy };
          return true;
        }
        return false;
      },
      { timeout: 25_000 },
    )
    .toBe(true);

  return ready!;
}

test("hides PM work tasks panel and makes zero requests when explicitly disabled", async ({
  page,
}) => {
  const server = await startE2eServer();
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const post = async (path: string, data: object) => {
      const res = await page.request.post(`${server.url}/api${path}`, { headers, data });
      expect(res.ok(), await res.text()).toBe(true);
      return res.json();
    };
    const patch = async (path: string, data: object) => {
      const res = await page.request.patch(`${server.url}/api${path}`, { headers, data });
      expect(res.ok(), await res.text()).toBe(true);
      return res.json();
    };
    await post("/setup/complete", {});
    await patch("/settings", { sessions: { pmWorkTasks: false } });
    const snapCheck = await page.request.get(`${server.url}/api/snapshot`, { headers });
    const snapJson = (await snapCheck.json()) as {
      capabilities?: { items?: Record<string, unknown> };
    };
    expect(snapJson.capabilities?.items?.["sessions.pm_work_tasks"]).toEqual({
      state: "unavailable",
      reason: "disabled",
    });
    const { project } = (await post("/projects", {
      source: { type: "local", path: server.repo },
    })) as { project: { id: string } };
    const { session } = (await post(
      `/orchestration/projects/${encodeURIComponent(project.id)}/pm`,
      {},
    )) as { session: { id: string } };

    const workTaskRequests: string[] = [];
    page.on("request", (req) => {
      if (new URL(req.url()).pathname.includes("/work-tasks")) {
        workTaskRequests.push(req.url());
      }
    });

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.goto(`${server.url}/sessions/${session.id}`);
    await expect(page.getByTestId("pm-work-tasks-panel")).toHaveCount(0);
    await expect(page.getByTestId("pm-work-tasks-toggle")).toHaveCount(0);
    await expect(page.getByTestId("pm-work-tasks-mobile-trigger")).toHaveCount(0);
    expect(workTaskRequests).toEqual([]);
  } finally {
    await server.stop();
  }
});

test("enables PM work tasks by default, switches center session with separate drafts, and supports wide/narrow/mobile layouts", async ({
  page,
}) => {
  const server = await startE2eServer({
    useAfStub: true,
    env: pmWorkTasksProvider(),
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const post = async (path: string, data: object) => {
      const res = await page.request.post(`${server.url}/api${path}`, { headers, data });
      expect(res.ok(), await res.text()).toBe(true);
      return res.json();
    };
    const patch = async (path: string, data: object) => {
      const res = await page.request.patch(`${server.url}/api${path}`, { headers, data });
      expect(res.ok(), await res.text()).toBe(true);
      return res.json();
    };
    await post("/setup/complete", {});
    await patch("/settings", {
      appearance: { language: "ko", theme: "light" },
    });
    const { project } = (await post("/projects", {
      source: { type: "local", path: server.repo },
    })) as { project: { id: string } };
    const pmRes = (await post(`/orchestration/projects/${encodeURIComponent(project.id)}/pm`, {
      provider: "claude",
    })) as { session: { id: string } };
    const pmSessionId = pmRes.session.id;

    const snapCheck = await page.request.get(`${server.url}/api/snapshot`, { headers });
    const snapJson = (await snapCheck.json()) as {
      capabilities?: { items?: Record<string, unknown> };
    };
    expect(snapJson.capabilities?.items?.["sessions.pm_work_tasks"]).toEqual({
      state: "available",
    });

    const { poster, copy } = await planAndApproveWorkTasks({
      request: page.request,
      url: server.url,
      headers,
      projectId: project.id,
      pmSessionId,
    });
    const taskSessionId = poster.sessionId!;

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`${server.url}/sessions/${pmSessionId}`);

    const panel = page.getByTestId("pm-work-tasks-panel");
    await expect(panel).toBeVisible();
    await expect(panel.getByTestId(`pm-work-task-row-${poster.id}`)).toContainText("포스터 시안");
    await expect(panel.getByTestId(`pm-work-task-row-${poster.id}`)).toContainText("할 일 1/2");
    await expect(page.getByTestId(`sidebar-project-task-${taskSessionId}`)).toHaveCount(0);

    await panel.getByTestId("pm-work-tasks-filter-needs_review").click();
    await expect(panel.getByTestId(`pm-work-task-row-${poster.id}`)).toBeVisible();
    await expect(panel.getByTestId(`pm-work-task-row-${copy.id}`)).toHaveCount(0);
    await panel.getByTestId("pm-work-tasks-filter-all").click();
    await expect(panel.getByTestId(`pm-work-task-row-${copy.id}`)).toBeVisible();

    await panel.getByTestId(`pm-work-task-detail-toggle-${poster.id}`).click();
    await expect(panel.getByTestId(`pm-work-task-detail-${poster.id}`)).toContainText(
      "두 가지 색으로 그렸어요",
    );
    await expect(panel.getByTestId("pm-results-total-required")).toContainText("2");
    await expect(panel.getByTestId("pm-results-total-succeeded")).toContainText("0");
    await expect(panel.getByTestId("pm-results-total-failed")).toContainText("0");
    await expect(panel.getByTestId("pm-results-total-deferred")).toContainText("2");
    await expect(panel.getByTestId("pm-results-total-missing")).toContainText("0");
    await expect(panel.getByTestId(`pm-result-skill-evidence-${poster.id}`)).toContainText(
      "미확인",
    );

    const evidenceDir = process.env.AF_EVIDENCE_DIR;
    if (evidenceDir) {
      mkdirSync(evidenceDir, { recursive: true });
      await page.screenshot({ path: join(evidenceDir, "pm-work-tasks-light-1440.png") });
    }
    const overflowLight1440 = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflowLight1440).toBeLessThanOrEqual(0);

    await page.setViewportSize({ width: 900, height: 800 });
    const narrowToggle = page.getByTestId("pm-work-tasks-toggle");
    await expect(narrowToggle).toBeVisible();
    await narrowToggle.click();
    await expect(page.getByTestId("pm-work-tasks-drawer")).toBeVisible();
    await expect(page.getByTestId("pm-work-tasks-panel")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("pm-work-tasks-drawer")).toHaveCount(0);

    await page.setViewportSize({ width: 320, height: 844 });
    const mobileTrigger = page.getByTestId("pm-work-tasks-mobile-trigger");
    await expect(mobileTrigger).toBeVisible();
    const overflowLight320 = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflowLight320).toBeLessThanOrEqual(0);
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "pm-work-tasks-light-320.png") });
    }
    await mobileTrigger.click();
    const mobileSheet = page.getByRole("dialog", { name: "작업 목록" });
    await expect(mobileSheet).toBeVisible();
    await mobileSheet.getByTestId(`pm-work-task-open-${poster.id}`).click();
    await expect(page).toHaveURL(new RegExp(`/sessions/${taskSessionId}$`));
    await expect(page.getByTestId("work-task-back-to-pm")).toBeVisible();
    await expect(page.getByTestId("pm-work-tasks-mobile-trigger")).toBeVisible();
    const overflowMobileTask = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflowMobileTask).toBeLessThanOrEqual(0);
    await page.getByTestId("work-task-back-to-pm").click();
    await expect(page).toHaveURL(new RegExp(`/sessions/${pmSessionId}$`));

    await patch("/settings", { appearance: { language: "ko", theme: "dark" } });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.reload();
    await expect(page.locator("html")).toHaveClass(/dark/);
    const darkPanel = page.getByTestId("pm-work-tasks-panel");
    await expect(darkPanel).toBeVisible();
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "pm-work-tasks-dark-1440.png") });
    }
    await page.setViewportSize({ width: 320, height: 844 });
    await expect(page.getByTestId("pm-work-tasks-mobile-trigger")).toBeVisible();
    const overflowDark320 = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflowDark320).toBeLessThanOrEqual(0);
    if (evidenceDir) {
      await page.screenshot({ path: join(evidenceDir, "pm-work-tasks-dark-320.png") });
    }

    await page.setViewportSize({ width: 1440, height: 900 });
    await darkPanel.getByTestId(`pm-work-task-detail-toggle-${copy.id}`).click();
    await darkPanel.getByTestId(`pm-work-task-pause-${copy.id}`).click();
    await expect(darkPanel.getByTestId(`pm-work-task-status-${copy.id}`)).toHaveText("멈춤");
    await darkPanel.getByTestId(`pm-work-task-resume-${copy.id}`).click();
    await expect(darkPanel.getByTestId(`pm-work-task-pause-${copy.id}`)).toBeVisible();

    const composer = page.locator(COMPOSER_EDITOR_SELECTOR).first();
    await composer.click();
    await composer.fill("PM 초안 보존 확인");
    await expectComposerValue(composer, "PM 초안 보존 확인");

    await darkPanel.getByTestId(`pm-work-task-open-${poster.id}`).click();
    await expect(page).toHaveURL(new RegExp(`/sessions/${taskSessionId}$`));
    await expect(page.getByTestId("work-task-back-to-pm")).toBeVisible();
    await expect(page.getByTestId(`pm-work-task-todos-${poster.id}`)).toContainText("배경 색 구성");
    await expect(page.getByTestId(`pm-task-decision-${poster.id}`)).toContainText(
      "시안을 골라 주세요",
    );
    await expect(darkPanel.getByTestId(`pm-work-task-row-${poster.id}`)).toHaveAttribute(
      "data-active",
      "true",
    );

    const taskComposer = page.locator(COMPOSER_EDITOR_SELECTOR).first();
    await expectComposerValue(taskComposer, "");
    await taskComposer.click();
    await taskComposer.fill("담당 초안 보존 확인");
    await expectComposerValue(taskComposer, "담당 초안 보존 확인");

    await page.getByTestId("work-task-back-to-pm").click();
    await expect(page).toHaveURL(new RegExp(`/sessions/${pmSessionId}$`));
    await expectComposerValue(page.locator(COMPOSER_EDITOR_SELECTOR).first(), "PM 초안 보존 확인");

    await darkPanel.getByTestId(`pm-work-task-open-${poster.id}`).click();
    await expect(page).toHaveURL(new RegExp(`/sessions/${taskSessionId}$`));
    const reopenedTaskComposer = page.locator(COMPOSER_EDITOR_SELECTOR).first();
    await expectComposerValue(reopenedTaskComposer, "담당 초안 보존 확인");

    await reopenedTaskComposer.click();
    await reopenedTaskComposer.fill("일정을 금요일로 바꿔 주세요");
    await reopenedTaskComposer.press("Enter");
    await expect(page.getByText("금요일 일정으로 반영했어요.")).toBeVisible({ timeout: 25_000 });

    await page.getByTestId("work-task-back-to-pm").click();
    await expect(page).toHaveURL(new RegExp(`/sessions/${pmSessionId}$`));
    await expect(page.getByTestId("pm-work-tasks-panel")).toBeVisible();
    await expectComposerValue(composer, "PM 초안 보존 확인");
    await composer.fill("담당자와 정한 일정을 확인해 주세요");
    await composer.press("Enter");
    await expect(page.getByText("포스터 담당에게 요청하신 금요일 일정을 확인했어요.")).toBeVisible({
      timeout: 25_000,
    });

    const listUrl = `**/api/sessions/${pmSessionId}/work-tasks`;
    const detailUrl = `**/api/sessions/${pmSessionId}/work-tasks/${poster.id}`;
    await page.route(listUrl, async (route) => {
      if (route.request().method() !== "GET") {
        await route.continue();
        return;
      }
      const res = await route.fetch();
      const body = (await res.json()) as {
        revision: string;
        tasks: Array<Record<string, unknown>>;
      };
      const earlierTask = {
        ...body.tasks[0],
        id: "old-task-1",
        ref: "old-one",
        batchId: "plan-old",
        sessionId: "old-session-1",
        title: "이전 계획 작업",
        status: "done",
        reason: null,
        request: null,
        startedAt: "2026-12-01T00:00:00Z",
        endedAt: "2026-12-01T00:05:00Z",
      };
      const doneTask = {
        ...body.tasks.find((t) => t.id === poster.id),
        batchId: "plan-cur",
        status: "done",
        reason: null,
        request: null,
        startedAt: "2027-01-01T01:00:00Z",
        endedAt: "2027-01-01T01:05:00Z",
      };
      const failedTask = {
        ...body.tasks.find((t) => t.id === copy.id),
        batchId: "plan-cur",
        status: "failed",
        reason: "withdrawn",
        request: null,
        startedAt: "2027-01-01T01:00:00Z",
        endedAt: "2027-01-01T01:02:00Z",
      };
      await route.fulfill({
        response: res,
        json: {
          ...body,
          revision: `${String(body.revision)}-mixed`,
          tasks: [earlierTask, doneTask, failedTask],
        },
      });
    });
    await page.route(detailUrl, async (route) => {
      await route.fulfill({
        status: 500,
        contentType: "application/json",
        body: JSON.stringify({ error: { code: "internal_error", message: "boom" } }),
      });
    });

    await page.reload();
    const mixedPanel = page.getByTestId("pm-work-tasks-panel");
    await expect(mixedPanel.getByTestId("pm-results-total-required")).toContainText("2");
    await expect(mixedPanel.getByTestId("pm-results-total-succeeded")).toContainText("1");
    await expect(mixedPanel.getByTestId("pm-results-total-failed")).toContainText("1");
    await expect(mixedPanel.getByTestId("pm-results-total-deferred")).toContainText("0");
    await expect(mixedPanel.getByTestId("pm-results-total-missing")).toContainText("0");
    await expect(mixedPanel.getByTestId("pm-results-earlier-plans")).toContainText(
      "성공 1 · 실패 0 · 보류 0 · 누락 0",
    );

    await mixedPanel.getByTestId(`pm-work-task-open-${poster.id}`).click();
    await expect(page).toHaveURL(new RegExp(`/sessions/${taskSessionId}$`));
    await expect(page.getByTestId(`pm-result-detail-error-${poster.id}`)).toBeVisible();
    const failedDetail = page.getByTestId(`pm-result-detail-${poster.id}`);
    await failedDetail.locator("summary").click();
    await expect(failedDetail).toContainText("미확인");
    await expect(failedDetail).not.toContainText("누락");
    await expect(failedDetail).not.toContainText("결과 없음");
    await page.unroute(listUrl);
    await page.unroute(detailUrl);
  } finally {
    await server.stop();
  }
});

test("shows non-coding PM work tasks inside a general project by default", async ({ page }) => {
  const server = await startE2eServer({
    useAfStub: true,
    env: pmWorkTasksProvider(),
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const post = async (path: string, data: object) => {
      const res = await page.request.post(`${server.url}/api${path}`, { headers, data });
      expect(res.ok(), await res.text()).toBe(true);
      return res.json();
    };
    await post("/setup/complete", {});
    const { project } = (await post("/projects/empty", {
      name: "general-e2e",
      parentDir: server.userHome,
      projectMode: "general",
    })) as { project: { id: string } };
    const pmRes = (await post(`/orchestration/projects/${encodeURIComponent(project.id)}/pm`, {
      provider: "claude",
    })) as { session: { id: string } };
    const pmSessionId = pmRes.session.id;

    const { poster } = await planAndApproveWorkTasks({
      request: page.request,
      url: server.url,
      headers,
      projectId: project.id,
      pmSessionId,
    });

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.goto(`${server.url}/sessions/${pmSessionId}`);
    const panel = page.getByTestId("pm-work-tasks-panel");
    await expect(panel).toBeVisible();
    await expect(panel.getByTestId(`pm-work-task-row-${poster.id}`)).toContainText("포스터 시안");
    await expect(panel.locator("a[href*='/pr']")).toHaveCount(0);
  } finally {
    await server.stop();
  }
});

test("#4992 0-task PM team summary, unconfirmed/redacted members, #4782 skill selective-unsupported chip, and #5044 unified swarm slice status + resume", async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await startE2eServer({
    useAfStub: true,
    env: (base, env) => {
      const baseEnv = pmWorkTasksProvider()(base, env);
      return {
        ...baseEnv,
        AF_B4_COPY_FAIL_MARKER: join(base, "copy-failed-once.marker"),
      };
    },
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const post = async (path: string, data: object) => {
      const res = await page.request.post(`${server.url}/api${path}`, { headers, data });
      expect(res.ok(), await res.text()).toBe(true);
      return res.json();
    };
    const patch = async (path: string, data: object) => {
      const res = await page.request.patch(`${server.url}/api${path}`, { headers, data });
      expect(res.ok(), await res.text()).toBe(true);
      return res.json();
    };
    const writeDb = (run: (db: DatabaseSync) => void) => {
      const db = new DatabaseSync(join(server.home, "agentflow.db"));
      try {
        db.exec("PRAGMA busy_timeout = 5000");
        run(db);
      } finally {
        db.close();
      }
    };
    const applyTheme = async (theme: "light" | "dark") => {
      await patch("/settings", { appearance: { language: "ko", theme } });
      await page.evaluate((nextTheme) => {
        window.localStorage.setItem(
          "codeden.theme",
          JSON.stringify({ state: { preference: nextTheme }, version: 0 }),
        );
        document.documentElement.classList.toggle("dark", nextTheme === "dark");
        document.documentElement.dataset.theme = nextTheme;
        document.documentElement.style.colorScheme = nextTheme;
      }, theme);
      await expect
        .poll(() => page.evaluate(() => document.documentElement.classList.contains("dark")))
        .toBe(theme === "dark");
    };

    await post("/setup/complete", {});
    await patch("/settings", { appearance: { language: "ko", theme: "light" } });
    const { project } = (await post("/projects", {
      source: { type: "local", path: server.repo },
    })) as { project: { id: string } };
    const pmRes = (await post(`/orchestration/projects/${encodeURIComponent(project.id)}/pm`, {
      provider: "claude",
    })) as { session: { id: string; rootThreadId: string } };
    const pmSessionId = pmRes.session.id;
    const pmRootThreadId = pmRes.session.rootThreadId;
    const nowIso = new Date().toISOString();

    writeDb((db) => {
      db.prepare(
        `INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at, error)
         VALUES (?, 'turn-pm-team-0', ?, 'failed', ?, ?, ?)`,
      ).run(
        pmSessionId,
        pmRootThreadId,
        nowIso,
        nowIso,
        JSON.stringify({ code: "turn_timeout", message: "시간 상한 도달", retryable: true }),
      );
      const insertItem = db.prepare(
        `INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
         VALUES (?, ?, ?, 'turn-pm-team-0', ?, 'subagent', ?, ?, ?, ?)`,
      );
      insertItem.run(
        pmSessionId,
        "pm-mate-1",
        pmRootThreadId,
        1,
        "completed",
        JSON.stringify({
          id: "pm-mate-1",
          kind: "subagent",
          childThreadId: "child-pm-1",
          description: "시장 조사",
          agentType: "research",
          model: "claude-sonnet-4-5",
          status: "completed",
          summary: "조사 완료",
          stats: { totalTokens: 12000 },
        }),
        nowIso,
        nowIso,
      );
      insertItem.run(
        pmSessionId,
        "pm-mate-2",
        pmRootThreadId,
        2,
        "in_progress",
        JSON.stringify({
          id: "pm-mate-2",
          kind: "subagent",
          childThreadId: "child-pm-2",
          description: "미확인 팀원",
          status: "in_progress",
        }),
        nowIso,
        nowIso,
      );
      db.prepare(
        `INSERT INTO usage_ledger (
           session_id, turn_id, thread_id, project_id, provider, model, role, source,
           input_tokens, output_tokens, ts, updated_at
         ) VALUES (?, 'turn-pm-team-0', ?, ?, 'claude', 'claude-sonnet-4-5', 'pm', 'cli', 600000, 400000, ?, ?)`,
      ).run(pmSessionId, pmRootThreadId, project.id, nowIso, nowIso);
    });

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.setViewportSize({ width: 1280, height: 800 });
    await applyTheme("light");
    await page.goto(`${server.url}/sessions/${pmSessionId}`);

    await expect(page.getByTestId("pm-work-tasks-panel")).toBeVisible();
    await expect(page.getByTestId("pm-team-summary-card")).toBeVisible();
    await expect(page.getByTestId("pm-team-stop-reason")).toContainText("시간 상한 도달");
    await expect(page.getByTestId("pm-team-children-counts")).toContainText("확인할 수 없음 1");
    await expect(page.getByTestId("pm-team-continue-btn")).toHaveText(/이어 하기/);
    await expect(page.getByText(/1\/2 실행 중/)).toHaveCount(0);
    const unconfirmedCard = page.locator('[data-subagent-item-id="pm-mate-2"]');
    await expect(unconfirmedCard).toContainText("확인할 수 없음");
    await expect(unconfirmedCard).not.toContainText("시작하는 중");

    const zeroShotDir = process.env.AF_B4_SCREENSHOT_DIR;
    if (zeroShotDir) {
      mkdirSync(zeroShotDir, { recursive: true });
      for (const [width, height, label] of [
        [1280, 800, "1280x800"],
        [320, 640, "320x640"],
      ] as const) {
        await page.setViewportSize({ width, height });
        for (const theme of ["light", "dark"] as const) {
          await applyTheme(theme);
          if (width < 768) {
            const cardVisible = await page
              .getByTestId("pm-team-summary-card")
              .isVisible()
              .catch(() => false);
            if (!cardVisible) {
              const mobileTrigger = page.getByTestId("pm-work-tasks-mobile-trigger");
              if (await mobileTrigger.isVisible().catch(() => false)) {
                await mobileTrigger.click();
              }
            }
          }
          await expect(page.getByTestId("pm-team-summary-card")).toBeVisible();
          expect(
            await page.evaluate(
              () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
            ),
          ).toBe(true);
          await page.screenshot({
            path: join(zeroShotDir, `pm-team-zero-tasks-${label}-${theme}.png`),
            animations: "disabled",
          });
        }
      }
      await page.setViewportSize({ width: 1280, height: 800 });
      await applyTheme("light");
    }

    const teamResumePromise = page.waitForResponse(
      (r) =>
        new URL(r.url()).pathname ===
          `/api/sessions/${encodeURIComponent(pmSessionId)}/resume-recovery` &&
        r.request().method() === "POST",
    );
    await page.getByTestId("pm-team-continue-btn").click();
    const teamResumeRes = await teamResumePromise;
    expect(teamResumeRes.status()).toBe(200);
    const teamResumeJson = (await teamResumeRes.json()) as { turnId?: string };
    expect(teamResumeJson.turnId).toBeTruthy();
    await expect
      .poll(
        async () => {
          const res = await page.request.get(
            `${server.url}/api/sessions/${encodeURIComponent(pmSessionId)}`,
            { headers },
          );
          if (!res.ok()) return "";
          const body = (await res.json()) as { session: { status: string } };
          return body.session.status;
        },
        { timeout: 15_000 },
      )
      .not.toBe("running");

    const sendRes = await page.request.post(
      `${server.url}/api/sessions/${encodeURIComponent(pmSessionId)}/messages`,
      { headers, data: { text: "팀과 재시도 확인" } },
    );
    expect(sendRes.ok(), await sendRes.text()).toBe(true);

    let batch: { batchId: string; planSha: string; state: string } | undefined;
    await expect
      .poll(
        async () => {
          const res = await page.request.get(
            `${server.url}/api/projects/${encodeURIComponent(project.id)}/swarm/batches?state=all`,
            { headers },
          );
          if (!res.ok()) return false;
          const body = (await res.json()) as SwarmBatchListJson;
          batch = body.batches.find((entry) => entry.state === "proposed");
          return Boolean(batch);
        },
        { timeout: 25_000 },
      )
      .toBe(true);

    const approveRes = await page.request.post(
      `${server.url}/api/projects/${encodeURIComponent(project.id)}/swarm/batches/${encodeURIComponent(batch!.batchId)}/approve`,
      { headers, data: { planSha: batch!.planSha } },
    );
    expect(approveRes.ok(), await approveRes.text()).toBe(true);

    let readyTasks: { poster: WorkTaskRowJson; copy: WorkTaskRowJson } | null = null;
    await expect
      .poll(
        async () => {
          const res = await page.request.get(
            `${server.url}/api/sessions/${encodeURIComponent(pmSessionId)}/work-tasks`,
            { headers },
          );
          if (!res.ok()) return false;
          const body = (await res.json()) as WorkTaskListJson;
          const poster = body.tasks.find((task) => task.ref === "poster");
          const copy = body.tasks.find((task) => task.ref === "copy");
          if (
            poster &&
            copy &&
            poster.status === "needs_review" &&
            poster.reason === "result" &&
            poster.sessionId &&
            copy.status === "failed" &&
            copy.canResume
          ) {
            readyTasks = { poster, copy };
            return true;
          }
          return false;
        },
        { timeout: 30_000 },
      )
      .toBe(true);

    const { poster, copy } = readyTasks!;
    const posterSessionId = poster.sessionId!;

    writeDb((db) => {
      const latestTurn = db
        .prepare(
          `SELECT id, thread_id FROM turns WHERE session_id = ? ORDER BY started_at DESC, rowid DESC LIMIT 1`,
        )
        .get(posterSessionId) as { id: string; thread_id: string } | undefined;
      expect(latestTurn).toBeTruthy();
      const posterThreadId = latestTurn!.thread_id;
      const posterTurnId = latestTurn!.id;

      db.prepare(
        `UPDATE turns SET status = 'failed', error = ? WHERE session_id = ? AND id = ?`,
      ).run(
        JSON.stringify({ code: "turn_timeout", message: "시간 상한 도달", retryable: true }),
        posterSessionId,
        posterTurnId,
      );

      const insertItem = db.prepare(
        `INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, 'subagent', ?, ?, ?, ?)`,
      );
      insertItem.run(
        posterSessionId,
        "mate-price",
        posterThreadId,
        posterTurnId,
        50,
        "completed",
        JSON.stringify({
          id: "mate-price",
          kind: "subagent",
          childThreadId: "child-price",
          description: "가격 조사",
          agentType: "research",
          model: "claude-sonnet-4-5",
          status: "completed",
          summary: "가격 조사 완료 /Users/secret/private-key.txt",
          stats: { totalTokens: 17959 },
        }),
        nowIso,
        nowIso,
      );
      insertItem.run(
        posterSessionId,
        "mate-forum",
        posterThreadId,
        posterTurnId,
        51,
        "in_progress",
        JSON.stringify({
          id: "mate-forum",
          kind: "subagent",
          childThreadId: "child-forum",
          description: "모임 조사",
          status: "in_progress",
        }),
        nowIso,
        nowIso,
      );

      db.prepare(
        `INSERT INTO events (session_id, type, payload, ts)
         VALUES (?, 'provider.model_telemetry', ?, ?)`,
      ).run(
        posterSessionId,
        JSON.stringify({
          scope: "session",
          sessionId: posterSessionId,
          projectId: project.id,
          turnId: posterTurnId,
          skillObservation: {
            schema: 1,
            latestAttemptSeq: 1,
            attempts: [
              {
                attemptSeq: 1,
                attemptOutcome: "completed",
                provider: "claude",
                skillTransport: "unknown",
                promptDispatched: true,
                catalogStatus: "unobservable",
                catalogReason: "skill_transport_unsupported",
                catalog: {
                  status: "unobservable",
                  reasons: ["skill_transport_unsupported"],
                },
              },
            ],
          },
        }),
        nowIso,
      );
    });

    await page.reload();
    await expect(page.getByTestId("swarm-batches-panel")).toBeVisible();
    await expect(page.getByTestId("swarm-slice-status-poster")).toHaveText("확인 필요");
    await expect(page.getByTestId(`pm-work-task-status-${poster.id}`)).toHaveText("확인 필요");
    await expect(page.getByTestId(`pm-work-task-continue-${poster.id}`)).toHaveCount(0);
    await expect(page.getByTestId(`pm-work-task-pause-${poster.id}`)).toHaveCount(0);
    await expect(page.getByTestId("swarm-slice-retry-poster")).toHaveCount(0);

    await page.getByTestId(`pm-work-task-detail-toggle-${poster.id}`).click();
    const detailPanel = page.getByTestId(`pm-work-task-detail-${poster.id}`);
    await expect(detailPanel).toBeVisible();
    await expect(detailPanel.getByTestId(`pm-work-task-continue-${poster.id}`)).toBeVisible();
    await expect(
      detailPanel.getByTestId(`pm-work-task-continue-reason-${poster.id}`),
    ).toBeVisible();
    await expect(detailPanel.getByTestId("pm-team-member-child-forum")).toContainText(
      "확인할 수 없음",
    );
    await expect(detailPanel.getByTestId("pm-team-member-child-price")).toContainText(
      "[경로 숨김]",
    );
    await expect(detailPanel.getByTestId("pm-team-member-child-price")).not.toContainText(
      "/Users/secret/private-key.txt",
    );
    await expect(detailPanel.getByTestId("pm-skill-selective-unsupported")).toContainText(
      "선택형 미지원",
    );
    await expect(detailPanel.getByTestId(`pm-result-evidence-${poster.id}`)).toContainText(
      "지원함",
    );

    const shotDir = process.env.AF_B4_SCREENSHOT_DIR;
    if (shotDir) {
      mkdirSync(shotDir, { recursive: true });
      for (const [width, height, label] of [
        [1280, 800, "1280x800"],
        [320, 640, "320x640"],
      ] as const) {
        await page.setViewportSize({ width, height });
        for (const theme of ["light", "dark"] as const) {
          await applyTheme(theme);
          expect(
            await page.evaluate(
              () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
            ),
          ).toBe(true);
          await page.screenshot({
            path: join(shotDir, `pm-team-swarm-${label}-${theme}.png`),
            animations: "disabled",
          });
        }
      }
      await page.setViewportSize({ width: 1280, height: 800 });
      await applyTheme("light");
    }

    const resumePromise = page.waitForResponse(
      (r) =>
        new URL(r.url()).pathname ===
          `/api/sessions/${encodeURIComponent(pmSessionId)}/work-tasks/${encodeURIComponent(copy.id)}/resume` &&
        r.request().method() === "POST",
    );
    await page.getByTestId("swarm-slice-retry-copy").click();
    const resumeResponse = await resumePromise;
    expect(resumeResponse.status()).toBe(200);

    await expect
      .poll(
        async () => {
          const res = await page.request.get(
            `${server.url}/api/sessions/${encodeURIComponent(pmSessionId)}/work-tasks`,
            { headers },
          );
          if (!res.ok()) return "";
          const body = (await res.json()) as WorkTaskListJson;
          return body.tasks.find((task) => task.ref === "copy")?.status ?? "";
        },
        { timeout: 25_000 },
      )
      .toBe("needs_review");

    await page.reload();
    await expect(page.getByTestId("swarm-batches-panel")).toBeVisible();
    await expect(page.getByTestId("swarm-slice-status-copy")).toHaveText("확인 필요");
    await expect(page.getByTestId("swarm-slice-retry-copy")).toHaveCount(0);
    await expect(page.getByTestId("swarm-batch-retry-failed")).toHaveCount(0);

    const copyDetailRes = await page.request.get(
      `${server.url}/api/sessions/${encodeURIComponent(pmSessionId)}/work-tasks/${encodeURIComponent(copy.id)}`,
      { headers },
    );
    expect(copyDetailRes.ok(), await copyDetailRes.text()).toBe(true);
    const copyDetail = (await copyDetailRes.json()) as {
      task: {
        sessionId: string | null;
        request?: { id?: string; sessionId?: string | null } | null;
      };
    };
    const copyRequestId = copyDetail.task.request?.id;
    const copyReqSessionId = copyDetail.task.request?.sessionId ?? copyDetail.task.sessionId;
    expect(copyRequestId).toBeTruthy();
    expect(copyReqSessionId).toBeTruthy();
    await post(`/sessions/${encodeURIComponent(copyReqSessionId!)}/respond`, {
      requestId: copyRequestId,
      response: { kind: "approval", decision: "allow_once" },
    });

    await expect
      .poll(
        async () => {
          const res = await page.request.get(
            `${server.url}/api/sessions/${encodeURIComponent(pmSessionId)}/work-tasks`,
            { headers },
          );
          if (!res.ok()) return "";
          const body = (await res.json()) as WorkTaskListJson;
          return body.tasks.find((task) => task.ref === "copy")?.status ?? "";
        },
        { timeout: 15_000 },
      )
      .toBe("done");

    await page.goto(`${server.url}/projects/${encodeURIComponent(project.id)}/pm`);
    await expect(page.getByTestId("swarm-batches-panel")).toBeVisible();
    await expect(page.getByTestId("swarm-slice-status-poster")).toHaveText("확인 필요");
    await expect(page.getByTestId("swarm-slice-status-copy")).toHaveText("완료");
    await expect(page.getByTestId("swarm-slice-retry-copy")).toHaveCount(0);
    await expect(page.getByTestId("swarm-batch-retry-failed")).toHaveCount(0);
  } finally {
    await server.stop();
  }
});

test("#5288 (#5231) session agents list (§62): real WS live update, active/past scope, cursor pagination, normal & PM sessions, and mobile:readonly against real server", async ({
  page,
}) => {
  test.setTimeout(150_000);
  const wsAgentFrames: Array<{ sessionId?: string; revision?: string; action?: string }> = [];
  const server = await startProxiedServer(
    {
      useAfStub: true,
      env: (base, env) => {
        const marker = join(base, "copy-ready-marker");
        writeFileSync(marker, "ready");
        return {
          ...pmWorkTasksProvider()(base, env),
          AF_B4_COPY_FAIL_MARKER: marker,
        };
      },
    },
    (ctx) => {
      try {
        const parsed = JSON.parse(ctx.text) as {
          type?: string;
          sessionId?: string;
          revision?: string;
          action?: string;
        };
        if (parsed.type === "session_agents") {
          wsAgentFrames.push(parsed);
        }
      } catch {}
      return undefined;
    },
  );
  const headers = { authorization: `Bearer ${server.token}` };
  const post = async <T>(path: string, data: object): Promise<T> => {
    const res = await page.request.post(`${server.url}/api${path}`, { headers, data });
    expect(res.ok(), `POST ${path} ${res.status()}: ${await res.text()}`).toBe(true);
    return (await res.json()) as T;
  };
  const patch = async <T>(path: string, data: object): Promise<T> => {
    const res = await page.request.patch(`${server.url}/api${path}`, { headers, data });
    expect(res.ok(), `PATCH ${path} ${res.status()}: ${await res.text()}`).toBe(true);
    return (await res.json()) as T;
  };
  const readBodyLuminance = () =>
    page.evaluate(() => {
      const bg = window.getComputedStyle(document.body).backgroundColor;
      const match = bg.match(/\d+/g);
      if (!match || match.length < 3) return { bg, lum: -1 };
      const [r, g, b] = match.slice(0, 3).map(Number);
      return { bg, lum: Math.round(((r ?? 0) + (g ?? 0) + (b ?? 0)) / 3) };
    });
  const applyTheme = async (theme: "light" | "dark") => {
    await patch("/settings", { appearance: { theme, language: "ko" } });
    await expect
      .poll(async () => {
        const { lum } = await readBodyLuminance();
        return theme === "dark" ? lum >= 0 && lum < 80 : lum > 180;
      })
      .toBe(true);
  };
  const writeDb = (fn: (db: DatabaseSync) => void) => {
    const db = new DatabaseSync(join(server.home, "agentflow.db"), { timeout: 10_000 });
    try {
      fn(db);
    } finally {
      db.close();
    }
  };
  try {
    await post("/setup/complete", {});
    await patch("/settings", { appearance: { theme: "light", language: "ko" } });

    const snapRes = await page.request.get(`${server.url}/api/snapshot`, { headers });
    expect(snapRes.ok()).toBe(true);
    const snapJson = (await snapRes.json()) as {
      capabilities?: { items?: Record<string, { state?: string }> };
    };
    expect(snapJson.capabilities?.items?.["sessions.agents"]?.state).toBe("available");

    const { project } = await post<{ project: { id: string } }>("/projects", {
      source: { type: "local", path: server.repo },
    });
    const pmRes = await post<{ session: { id: string } }>(
      `/orchestration/projects/${encodeURIComponent(project.id)}/pm`,
      { provider: "claude" },
    );
    const pmSessionId = pmRes.session.id;

    await post(`/sessions/${encodeURIComponent(pmSessionId)}/messages`, {
      text: "팀과 재시도 확인",
    });

    let batch: { batchId: string; planSha: string; state: string } | undefined;
    await expect
      .poll(
        async () => {
          const res = await page.request.get(
            `${server.url}/api/projects/${encodeURIComponent(project.id)}/swarm/batches?state=all`,
            { headers },
          );
          if (!res.ok()) return false;
          const body = (await res.json()) as SwarmBatchListJson;
          batch = body.batches.find((entry) => entry.state === "proposed");
          return Boolean(batch);
        },
        { timeout: 25_000 },
      )
      .toBe(true);
    if (!batch) throw new Error("expected proposed swarm batch");
    await post(
      `/projects/${encodeURIComponent(project.id)}/swarm/batches/${encodeURIComponent(batch.batchId)}/approve`,
      { planSha: batch.planSha },
    );

    let copyTask: WorkTaskRowJson | undefined;
    await expect
      .poll(
        async () => {
          const res = await page.request.get(
            `${server.url}/api/sessions/${encodeURIComponent(pmSessionId)}/work-tasks`,
            { headers },
          );
          if (!res.ok()) return false;
          const body = (await res.json()) as WorkTaskListJson;
          const poster = body.tasks.find((task) => task.ref === "poster");
          const copy = body.tasks.find((task) => task.ref === "copy");
          if (
            poster &&
            copy &&
            poster.status === "needs_review" &&
            copy.status === "needs_review" &&
            copy.sessionId
          ) {
            copyTask = copy;
            return true;
          }
          return false;
        },
        { timeout: 30_000 },
      )
      .toBe(true);
    if (!copyTask) throw new Error("expected copy work task in needs_review");
    const copy = copyTask;

    await page.goto(server.launchUrl);
    await page.waitForURL((url) => !url.searchParams.has("token"));
    await page.setViewportSize({ width: 1280, height: 800 });
    await applyTheme("light");
    await page.goto(`${server.url}/sessions/${pmSessionId}`);

    const agentsTab = page.getByRole("tab", { name: /에이전트|Agents/ });
    if (!(await agentsTab.isVisible().catch(() => false))) {
      const rightToggle = page.getByRole("button", { name: /오른쪽 패널 토글|Toggle right panel/ });
      if (await rightToggle.isVisible().catch(() => false)) {
        await rightToggle.click();
      }
    }
    await expect(agentsTab).toBeVisible();
    await agentsTab.click();

    const panel = page.getByTestId("session-agents-panel");
    await expect(panel).toBeVisible();
    await expect(panel.getByTestId("session-agents-scope-active")).toContainText("2");
    await expect(panel.getByTestId("session-agents-scope-past")).toContainText("0");
    await expect(panel.getByTestId("session-agents-list")).toContainText("포스터 시안");
    await expect(panel.getByTestId("session-agents-list")).toContainText("광고 문구");

    const shotDir = process.env.AF_B5_SCREENSHOT_DIR;
    if (shotDir) {
      mkdirSync(shotDir, { recursive: true });
      for (const [width, height, label] of [
        [1280, 800, "1280x800"],
        [320, 640, "320x640"],
      ] as const) {
        await page.setViewportSize({ width, height });
        for (const theme of ["light", "dark"] as const) {
          await applyTheme(theme);
          if (width < 768) {
            if (!(await panel.isVisible().catch(() => false))) {
              const titleTrigger = page.getByRole("button", { name: "팀과 재시도 확인" });
              if (await titleTrigger.isVisible().catch(() => false)) {
                await titleTrigger.click();
              } else {
                const mobileTrigger = page.getByTestId("pm-work-tasks-mobile-trigger");
                if (await mobileTrigger.isVisible().catch(() => false)) {
                  await mobileTrigger.click();
                }
              }
              const tab = page.getByRole("tab", { name: /에이전트|Agents/ });
              if (await tab.isVisible().catch(() => false)) {
                await tab.click();
              }
            }
          }
          await expect(panel).toBeVisible();
          expect(
            await page.evaluate(
              () => document.documentElement.scrollWidth <= document.documentElement.clientWidth,
            ),
          ).toBe(true);
          await page.screenshot({
            path: join(shotDir, `b5-agents-${label}-${theme}.png`),
            animations: "disabled",
          });
        }
      }
      await page.setViewportSize({ width: 1280, height: 800 });
      await applyTheme("light");
      if (!(await panel.isVisible().catch(() => false))) {
        const toggle = page.getByRole("button", { name: /오른쪽 패널 토글|Toggle right panel/ });
        if (await toggle.isVisible().catch(() => false)) {
          await toggle.click();
        }
        await page.getByRole("tab", { name: /에이전트|Agents/ }).click();
      }
      await expect(panel).toBeVisible();
    }

    const wsCountBefore = wsAgentFrames.filter((f) => f.sessionId === pmSessionId).length;
    const copyDetailRes = await page.request.get(
      `${server.url}/api/sessions/${encodeURIComponent(pmSessionId)}/work-tasks/${encodeURIComponent(copy.id)}`,
      { headers },
    );
    expect(copyDetailRes.ok(), await copyDetailRes.text()).toBe(true);
    const copyDetail = (await copyDetailRes.json()) as {
      task: {
        sessionId: string | null;
        request?: { id?: string; sessionId?: string | null } | null;
      };
    };
    const copyRequestId = copyDetail.task.request?.id;
    const copyReqSessionId = copyDetail.task.request?.sessionId ?? copyDetail.task.sessionId;
    if (!copyRequestId || !copyReqSessionId) {
      throw new Error("expected copy approval request and session id");
    }

    await post(`/sessions/${encodeURIComponent(copyReqSessionId)}/respond`, {
      requestId: copyRequestId,
      response: { kind: "approval", decision: "allow_once" },
    });

    await expect
      .poll(() => wsAgentFrames.filter((f) => f.sessionId === pmSessionId).length, {
        timeout: 20_000,
      })
      .toBeGreaterThan(wsCountBefore);

    await expect(panel.getByTestId("session-agents-scope-active")).toContainText("1", {
      timeout: 15_000,
    });
    await expect(panel.getByTestId("session-agents-scope-past")).toContainText("1", {
      timeout: 15_000,
    });
    await expect(panel.getByTestId("session-agents-list")).not.toContainText("광고 문구");

    await panel.getByTestId("session-agents-scope-past").click();
    await expect(panel.getByTestId("session-agents-list")).toContainText("광고 문구");
    await expect(panel.getByTestId("session-agents-list")).toContainText("완료");
    const copySessionId = copyDetail.task.sessionId;
    expect(copySessionId).toBeTruthy();
    await panel
      .locator('[data-testid^="session-agent-open-task:"]')
      .filter({ hasText: "광고 문구" })
      .first()
      .click();
    const inlineDetail = panel.getByTestId("session-agent-live-detail");
    await expect(inlineDetail).toBeVisible();
    await expect(inlineDetail).toContainText("광고 문구");
    await inlineDetail.getByTestId("session-agent-detail-expand").click();
    await expect(page).toHaveURL(new RegExp(`/sessions/${copySessionId}`));
    await expect(page.getByRole("heading", { name: "광고 문구" })).toBeVisible();

    const ownerAgentsRes = await page.request.get(
      `${server.url}/api/sessions/${encodeURIComponent(pmSessionId)}/agents?scope=active&limit=1`,
      { headers },
    );
    expect(ownerAgentsRes.ok()).toBe(true);
    const ownerAgentsJson = (await ownerAgentsRes.json()) as {
      items: Array<Record<string, unknown>>;
    };
    expect(ownerAgentsJson.items.length).toBe(1);
    expect("accountLabel" in (ownerAgentsJson.items[0] ?? {})).toBe(true);

    const { code } = await post<{ code: string }>("/network/mobile-pair", {
      scope: "mobile:readonly",
      allowLoopback: true,
    });
    const paired = await post<{ sessionToken: string; scope: string; boundHost: string }>(
      "/auth/pair/exchange",
      {
        code,
        deviceName: "b5-agents-ro",
        scope: "mobile:readonly",
      },
    );
    expect(paired.scope).toBe("mobile:readonly");
    const roAgentsRes = await fetch(
      `http://${paired.boundHost}/api/sessions/${encodeURIComponent(pmSessionId)}/agents?scope=active`,
      { headers: { authorization: `Bearer ${paired.sessionToken}` } },
    );
    expect(roAgentsRes.status).toBe(200);
    const roAgentsJson = (await roAgentsRes.json()) as {
      items: Array<Record<string, unknown>>;
    };
    expect(roAgentsJson.items.length).toBe(1);
    expect("accountLabel" in (roAgentsJson.items[0] ?? {})).toBe(false);

    const unauthRes = await fetch(
      `${server.url}/api/sessions/${encodeURIComponent(pmSessionId)}/agents`,
    );
    expect(unauthRes.status).toBe(401);

    const missingRes = await page.request.get(
      `${server.url}/api/sessions/does-not-exist-b5/agents`,
      { headers },
    );
    expect(missingRes.status()).toBe(404);

    const normalStarted = await post<{ session?: { id: string }; sessionId?: string }>(
      "/sessions",
      {
        projectId: project.id,
        provider: "claude",
        role: "agent",
        purpose: "일반 대화 에이전트 페이지네이션",
        input: { text: "일반 대화 시작" },
      },
    );
    const normalSid = normalStarted.session?.id ?? normalStarted.sessionId ?? "";
    expect(normalSid).toBeTruthy();
    await expect
      .poll(
        async () => {
          const res = await page.request.get(`${server.url}/api/sessions/${normalSid}`, {
            headers,
          });
          if (!res.ok()) return "";
          const body = (await res.json()) as { session: { status: string } };
          return body.session.status;
        },
        { timeout: 20_000 },
      )
      .toBe("idle");

    writeDb((db) => {
      const turn = db
        .prepare(
          `SELECT id, thread_id FROM turns WHERE session_id = ? ORDER BY started_at DESC, rowid DESC LIMIT 1`,
        )
        .get(normalSid) as { id: string; thread_id: string } | undefined;
      if (!turn) throw new Error("expected turn for normal session");
      const insertItem = db.prepare(
        `INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, 'subagent', 'completed', ?, ?, ?)`,
      );
      for (let i = 1; i <= 51; i += 1) {
        const ts = new Date(Date.now() - i * 1000).toISOString();
        insertItem.run(
          normalSid,
          `b5-sub-${i}`,
          turn.thread_id,
          turn.id,
          100 + i,
          JSON.stringify({
            id: `b5-sub-${i}`,
            kind: "subagent",
            childThreadId: `b5-child-${i}`,
            description: `일반 팀원 #${i}`,
            agentType: "worker",
            model: "claude-sonnet-4-5",
            status: "completed",
          }),
          ts,
          ts,
        );
      }
    });

    const page1Res = await page.request.get(
      `${server.url}/api/sessions/${encodeURIComponent(normalSid)}/agents?scope=past&limit=50`,
      { headers },
    );
    expect(page1Res.ok()).toBe(true);
    const page1Json = (await page1Res.json()) as {
      taskCounts: unknown;
      items: unknown[];
      nextCursor: string | null;
    };
    expect(page1Json.taskCounts).toBeNull();
    expect(page1Json.items).toHaveLength(50);
    expect(page1Json.nextCursor).toBeTruthy();

    const invalidCursorRes = await page.request.get(
      `${server.url}/api/sessions/${encodeURIComponent(normalSid)}/agents?scope=past&cursor=not-a-valid-cursor`,
      { headers },
    );
    expect(invalidCursorRes.status()).toBe(400);

    await page.goto(`${server.url}/sessions/${normalSid}`, { waitUntil: "networkidle" });
    const normalAgentsTab = page.getByRole("tab", { name: /^(?:에이전트|Agents)$/ });
    const toggle = page.getByRole("button", { name: /오른쪽 패널 토글|Toggle right panel/ });
    await expect(toggle).toBeVisible();
    if ((await toggle.getAttribute("aria-expanded")) !== "true") {
      const overviewAgentsBtn = page.getByTestId("overview-agents-open-tab");
      if (await overviewAgentsBtn.isVisible().catch(() => false)) {
        await overviewAgentsBtn.click();
      } else {
        await toggle.click();
      }
    }
    await expect(normalAgentsTab).toBeVisible();
    await normalAgentsTab.click();

    const normalPanel = page.getByTestId("session-agents-panel");
    await expect(normalPanel).toBeVisible();
    await expect(normalPanel.getByTestId("session-agents-empty")).toBeVisible();
    await normalPanel.getByTestId("session-agents-scope-past").click();
    await expect(normalPanel.locator('[data-testid^="session-agent-row-"]')).toHaveCount(50);
    const loadMoreBtn = normalPanel.getByTestId("session-agents-load-more");
    await expect(loadMoreBtn).toBeVisible();
    await loadMoreBtn.click();
    await expect(normalPanel.locator('[data-testid^="session-agent-row-"]')).toHaveCount(51);
    await expect(loadMoreBtn).toHaveCount(0);

    const gatedRequests: string[] = [];
    const onReq = (req: { url(): string }) => {
      if (new URL(req.url()).pathname.endsWith("/agents")) {
        gatedRequests.push(req.url());
      }
    };
    const clearCapHook = server.onPageRequest("/api/snapshot", async (ctx) => {
      const upstream = await ctx.forward();
      const body = upstream.json<{
        capabilities?: { items?: Record<string, unknown> };
      }>();
      const items = { ...(body.capabilities?.items ?? {}) };
      delete items["sessions.agents"];
      return {
        status: upstream.status,
        json: {
          ...body,
          capabilities: {
            ...(body.capabilities ?? { schema: 1 }),
            items,
          },
        },
      };
    });
    page.on("request", onReq);
    try {
      await page.goto(`${server.url}/sessions/${normalSid}`, { waitUntil: "networkidle" });
      await expect(page.getByRole("tab", { name: /에이전트|Agents/ })).toHaveCount(0);
      expect(gatedRequests).toEqual([]);
    } finally {
      page.off("request", onReq);
      clearCapHook();
    }
  } finally {
    await server.stop();
  }
});

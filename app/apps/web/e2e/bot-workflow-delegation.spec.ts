import { execFileSync } from "node:child_process";
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("workflow delegation progress UI: status distinction, includeDelegation=1, ai/review hidden, and capability-gated delegate_af (#2338)", async ({
  page,
}) => {
  test.setTimeout(90_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const server = await startE2eServer({
    useAfStub: true,
    env: (_base, env) => ({
      ...env,
      AF_STUB_HOST_ID: "0190a1b2-c3d4-7e5f-8a9b-00000000f00d",
      AFDESK_DELEGATION_POLL_MS: "150",
    }),
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = `${server.url}/api`;
    const setup = await page.request.post(`${api}/setup/complete`, { headers, data: {} });
    expect(setup.ok()).toBe(true);

    const created = await page.request.post(`${api}/bots`, {
      headers,
      data: { slug: "workflow-delegation-e2e", displayName: "Delegation Bot", role: "editor" },
    });
    expect(created.status()).toBe(201);
    const botId = (await created.json()).bot.botId as string;

    const snapRes = await page.request.get(`${api}/snapshot`, { headers });
    expect(snapRes.ok()).toBe(true);
    const snap = (await snapRes.json()) as {
      capabilities?: { items?: Record<string, { state?: string }> };
    };
    const handoffCapAvailable =
      snap.capabilities?.items?.["bots.workflow_handoff_steps"]?.state === "available";

    const createAsk = await page.request.post(`${api}/bots/${botId}/workflows`, {
      headers,
      data: {
        workflowId: "wf_ask_progress",
        name: "Ask Progress Flow",
        steps: [
          {
            kind: "ask_owner",
            stepName: "ask_1",
            question: "Proceed?",
            inputStateKeys: [],
            outputKey: "answer",
          },
        ],
      },
    });
    expect(createAsk.status()).toBe(201);

    const createAi = await page.request.post(`${api}/bots/${botId}/workflows`, {
      headers,
      data: {
        workflowId: "wf_ai_blocked",
        name: "Unsupported AI Flow",
        steps: [
          {
            kind: "ai",
            stepName: "ai_1",
            goalPrompt: "Summarize",
            inputStateKeys: [],
            outputKey: "summary",
          },
        ],
      },
    });
    expect(createAi.status()).toBe(201);

    const observedRunUrls: string[] = [];
    page.on("request", (req) => {
      const url = new URL(req.url());
      if (url.pathname === "/api/bots/workflows") {
        observedRunUrls.push(url.toString());
      }
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots/${botId}`);
    await expect(page.getByTestId("bot-thread-view")).toBeVisible();

    await page.getByTestId("toggle-inspector-btn").click();
    const panel = page.getByTestId("inspector-disclosure-workflows");
    await panel.locator("summary").click();

    await expect(page.getByTestId("workflow-card-wf_ask_progress")).toBeVisible();
    await expect(page.getByTestId("workflow-run-wf_ai_blocked")).toBeDisabled();

    await page.getByTestId("workflow-create-btn").click();
    const stepKindOptions = await page
      .getByTestId("workflow-add-step-kind")
      .locator("option")
      .evaluateAll((opts) => opts.map((o) => (o as HTMLOptionElement).value));
    expect(stepKindOptions).not.toContain("ai");
    expect(stepKindOptions).not.toContain("review");
    expect(stepKindOptions.includes("delegate_af")).toBe(handoffCapAvailable);

    await panel.getByRole("button", { name: "취소", exact: true }).click();

    await page.getByTestId("workflow-run-wf_ask_progress").click();
    const waitingBadge = panel.locator('[data-status="WAITING_HANDOFF"]').first();
    await expect(waitingBadge).toBeVisible();
    await expect(waitingBadge).toHaveAttribute("data-tone", "needs");
    await expect(waitingBadge).toContainText("승인 대기");

    await panel.getByRole("button", { name: "승인", exact: true }).click();
    const succeededBadge = panel.locator('[data-status="SUCCEEDED"]').first();
    await expect(succeededBadge).toBeVisible();
    await expect(succeededBadge).toHaveAttribute("data-tone", "done");
    await expect(succeededBadge).toContainText("SUCCEEDED");

    expect(observedRunUrls.length).toBeGreaterThan(0);
    expect(observedRunUrls.every((u) => u.includes("includeDelegation=1"))).toBe(true);
  } finally {
    await server.stop();
  }
});

test("real-server delegate_af lifecycle: WAITING_HANDOFF -> RUNNING -> verificationPending -> verified SUCCEEDED (#2338)", async ({
  page,
}) => {
  test.setTimeout(90_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const server = await startE2eServer({
    useAfStub: true,
    env: (_base, env) => ({
      ...env,
      AF_STUB_HOST_ID: "0190a1b2-c3d4-7e5f-8a9b-00000000f00d",
      AFDESK_DELEGATION_POLL_MS: "150",
    }),
  });
  const holdVerifyFile = join(server.afStateDir, "hold-verify");
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const api = `${server.url}/api`;
    const setup = await page.request.post(`${api}/setup/complete`, { headers, data: {} });
    expect(setup.ok()).toBe(true);

    const snapRes = await page.request.get(`${api}/snapshot`, { headers });
    expect(snapRes.ok()).toBe(true);
    const snap = (await snapRes.json()) as {
      capabilities?: { items?: Record<string, { state?: string }> };
    };
    expect(snap.capabilities?.items?.["bots.workflow_handoff_steps"]?.state).toBe("available");

    const projRes = await page.request.post(`${api}/projects`, {
      headers,
      data: { name: "Demo Repo", path: server.repo },
    });
    expect(projRes.ok()).toBe(true);
    const project = (await projRes.json()).project as { id: string };

    execFileSync(server.afBin, ["project", "add", server.repo], {
      cwd: server.home,
      encoding: "utf8",
      env: { ...process.env, AGENT_FLOW_STATE_ROOT: server.afStateDir },
    });
    const boardFile = join(server.afStateDir, "board.json");
    const seededBoard = JSON.parse(readFileSync(boardFile, "utf8")) as {
      projects: Array<{
        id: string;
        path: string;
        board: { runs: Array<Record<string, unknown>> };
      }>;
    };
    const seededProj = seededBoard.projects.find((p) => p.path === server.repo);
    if (seededProj) {
      seededProj.id = project.id;
      writeFileSync(boardFile, JSON.stringify(seededBoard));
    }
    const afProjectId = project.id;

    const botRes = await page.request.post(`${api}/bots`, {
      headers,
      data: {
        slug: "workflow-delegate-real",
        displayName: "Delegate Real Bot",
        role: "editor",
      },
    });
    expect(botRes.status()).toBe(201);
    const botId = (await botRes.json()).bot.botId as string;

    const createFlow = await page.request.post(`${api}/bots/${botId}/workflows`, {
      headers,
      data: {
        workflowId: "wf_delegate_real",
        name: "Real Delegate Flow",
        steps: [
          {
            kind: "delegate_af",
            stepName: "code_step",
            repoId: afProjectId,
            taskSummary: "Add release note line to README",
            inputStateKeys: [],
            outputKey: "delegate_out",
            approvalLabel: "코딩 위임 실행 승인",
          },
        ],
      },
    });
    expect(createFlow.status()).toBe(201);

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/bots/${botId}`);
    await expect(page.getByTestId("bot-thread-view")).toBeVisible();

    await page.getByTestId("toggle-inspector-btn").click();
    const panel = page.getByTestId("inspector-disclosure-workflows");
    await panel.locator("summary").click();
    await expect(page.getByTestId("workflow-card-wf_delegate_real")).toBeVisible();

    await page.getByTestId("workflow-run-wf_delegate_real").click();
    const waitingBadge = panel.locator('[data-status="WAITING_HANDOFF"]').first();
    await expect(waitingBadge).toBeVisible();
    await expect(waitingBadge).toHaveAttribute("data-tone", "needs");
    await expect(waitingBadge).toContainText("승인 대기");
    await expect(panel).toContainText("wf_delegate_real (0/1)");

    await panel.getByRole("button", { name: "승인", exact: true }).click();

    const runningBadge = panel.locator('[data-status="RUNNING"]').first();
    await expect(runningBadge).toBeVisible();
    await expect(runningBadge).toHaveAttribute("data-tone", "running");
    await expect(runningBadge).not.toHaveAttribute("data-tone", "done");
    await expect(panel).toContainText("wf_delegate_real (0/1)");

    await expect
      .poll(() => {
        const board = JSON.parse(readFileSync(boardFile, "utf8")) as {
          projects: Array<{ id: string; board: { runs: Array<{ run: string; desired: string }> } }>;
        };
        const proj = board.projects.find((p) => p.id === afProjectId);
        return proj?.board.runs.length ?? 0;
      })
      .toBeGreaterThan(0);

    const baseOid = execFileSync("git", ["rev-parse", "HEAD"], {
      cwd: server.repo,
      encoding: "utf8",
    }).trim();
    writeFileSync(join(server.repo, "README.md"), "# Demo repo\n\nVerified delegation update.\n");
    execFileSync("git", ["add", "README.md"], { cwd: server.repo, stdio: "ignore" });
    execFileSync("git", ["commit", "-m", "Delegated update"], {
      cwd: server.repo,
      stdio: "ignore",
    });
    const headSha = execFileSync("git", ["rev-parse", "HEAD"], {
      cwd: server.repo,
      encoding: "utf8",
    }).trim();

    writeFileSync(holdVerifyFile, "1");
    const liveBoard = JSON.parse(readFileSync(boardFile, "utf8")) as {
      projects: Array<{
        id: string;
        board: {
          cards: Array<Record<string, unknown>>;
          runs: Array<Record<string, unknown>>;
        };
      }>;
    };
    const targetProj = liveBoard.projects.find((p) => p.id === afProjectId);
    expect(targetProj).toBeTruthy();
    const afRun = targetProj?.board.runs[0];
    expect(afRun).toBeTruthy();
    if (afRun) {
      afRun.desired = "done";
      afRun.card_state = "DONE";
      afRun.summary_base_oid = baseOid;
      afRun.summary_sha = headSha;
      afRun.summary_verify = [{ name: "e2e-check", ok: true }];
    }
    writeFileSync(boardFile, JSON.stringify(liveBoard));

    await expect
      .poll(
        async () => {
          const res = await page.request.get(
            `${api}/bots/workflows?botId=${encodeURIComponent(botId)}&includeDelegation=1`,
            { headers },
          );
          const body = (await res.json()) as {
            workflows: Array<{
              workflowId: string;
              delegation?: { verificationPending?: boolean };
            }>;
          };
          return (
            body.workflows.find((w) => w.workflowId === "wf_delegate_real")?.delegation
              ?.verificationPending ?? false
          );
        },
        { timeout: 20_000 },
      )
      .toBe(true);

    await panel.getByRole("button", { name: "단계 보기", exact: true }).first().click();
    await expect(runningBadge).toHaveAttribute("data-tone", "needs", { timeout: 10_000 });
    await expect(runningBadge).toContainText("코딩 완료 검증 대기");
    await expect(panel).toContainText("wf_delegate_real (0/1)");

    rmSync(holdVerifyFile, { force: true });

    const succeededBadge = panel.locator('[data-status="SUCCEEDED"]').first();
    await expect(succeededBadge).toBeVisible({ timeout: 20_000 });
    await expect(succeededBadge).toHaveAttribute("data-tone", "done");
    await expect(succeededBadge).toContainText("코딩 검증 완료");
    await expect(panel).toContainText("wf_delegate_real (1/1)");

    const runsRes = await page.request.get(
      `${api}/bots/workflows?botId=${encodeURIComponent(botId)}&includeDelegation=1`,
      { headers },
    );
    expect(runsRes.ok()).toBe(true);
    const runsBody = (await runsRes.json()) as {
      workflows: Array<{
        workflowId: string;
        status: string;
        completedSteps: number;
        verifiedStepIndexes?: number[];
      }>;
    };
    const verifiedRun = runsBody.workflows.find((w) => w.workflowId === "wf_delegate_real");
    expect(verifiedRun?.status).toBe("SUCCEEDED");
    expect(verifiedRun?.completedSteps).toBe(1);
    expect(verifiedRun?.verifiedStepIndexes).toEqual([0]);
  } finally {
    rmSync(holdVerifyFile, { force: true });
    await server.stop();
  }
});

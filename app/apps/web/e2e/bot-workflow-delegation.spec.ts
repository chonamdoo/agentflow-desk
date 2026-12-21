import { expect, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

test("workflow delegation progress UI: status distinction, includeDelegation=1, ai/review hidden, and capability-gated delegate_af (#2338)", async ({
  page,
}) => {
  test.setTimeout(90_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const server = await startE2eServer({ useAfStub: true });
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

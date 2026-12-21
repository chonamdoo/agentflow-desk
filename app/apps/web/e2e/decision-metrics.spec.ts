import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const DECISION_BLOCK = {
  kind: "choice_list",
  title: "Metrics E2E choice",
  content: {
    options: [
      {
        id: "opt-a",
        title: "Option A",
        impact: [
          {
            text: "README first line",
            evidence: [{ kind: "file_line", path: "README.md", line: 1 }],
          },
        ],
      },
      { id: "opt-b", title: "Option B", subtitle: "No change" },
    ],
  },
};

const REPLY_TEXT = `Pick one option.\n\`\`\`a2ui\n${JSON.stringify(DECISION_BLOCK)}\n\`\`\``;

function writeDecisionMetricsProviderBin(base: string): string {
  const scriptPath = join(base, "decision-metrics-provider.mjs");
  const script = `
const args = process.argv.slice(2);
const text = ${JSON.stringify(REPLY_TEXT)};
if (args.includes("exec")) {
  process.stdout.write(JSON.stringify({ type: "thread.started", thread_id: "e2e-dm-thread" }) + "\\n");
  process.stdout.write(JSON.stringify({ type: "item.completed", item: { id: "m1", type: "agent_message", text } }) + "\\n");
  process.stdout.write(JSON.stringify({ type: "turn.completed", usage: { input_tokens: 1, output_tokens: 1 } }) + "\\n");
} else {
  process.stdout.write(JSON.stringify({ type: "result", subtype: "success", session_id: "e2e-dm-session", result: text }) + "\\n");
}
`;
  writeFileSync(scriptPath, script, "utf8");
  const wrapperPath = join(base, "decision-metrics-provider");
  const escaped = [process.execPath, scriptPath]
    .map((arg) => `'${arg.replaceAll("'", "'\\''")}'`)
    .join(" ");
  writeFileSync(wrapperPath, `#!/bin/sh\nexec ${escaped} "$@"\n`, { mode: 0o755 });
  return wrapperPath;
}

async function seedDecisionCardSession(page: Page, server: E2eServer): Promise<string> {
  const headers = { authorization: `Bearer ${server.token}` };
  const setup = await page.request.post(`${server.url}/api/setup/complete`, {
    headers,
    data: {},
  });
  expect(setup.ok()).toBe(true);
  const projRes = await page.request.post(`${server.url}/api/projects`, {
    headers,
    data: { source: { type: "local", path: server.repo } },
  });
  expect(projRes.ok()).toBe(true);
  const { project } = (await projRes.json()) as { project: { id: string } };
  const sessRes = await page.request.post(`${server.url}/api/sessions`, {
    headers,
    data: {
      projectId: project.id,
      provider: "codex",
      purpose: "Decision metrics e2e",
      input: { text: "Create decision card" },
    },
  });
  expect(sessRes.ok()).toBe(true);
  const { sessionId } = (await sessRes.json()) as { sessionId: string };
  return sessionId;
}

test("decision metrics UI opens from real decision card, reflects live aggregation, and validates queries", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({
    env: (base, env) => ({
      ...env,
      AFDESK_TEST: "1",
      AFDESK_TEST_PROVIDER_BIN: writeDecisionMetricsProviderBin(base),
    }),
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const baseline = await page.request.get(`${server.url}/api/decision-metrics/summary`, {
      headers,
    });
    expect(baseline.status()).toBe(200);
    expect(await baseline.json()).toMatchObject({
      cardCount: 0,
      unverifiedPerCard: null,
      commandOutputRatio: null,
      recommendedMatchRate: null,
    });

    const badSurface = await page.request.get(
      `${server.url}/api/decision-metrics/summary?surface=invalid`,
      { headers },
    );
    expect(badSurface.status()).toBe(400);
    expect((await badSurface.json()).error?.code).toBe("invalid_surface");

    const badSince = await page.request.get(
      `${server.url}/api/decision-metrics/summary?since=not-a-number`,
      { headers },
    );
    expect(badSince.status()).toBe(400);
    expect((await badSince.json()).error?.code).toBe("invalid_since");

    await page.goto(server.launchUrl);
    const sessionId = await seedDecisionCardSession(page, server);
    await page.goto(`${server.url}/sessions/${sessionId}`);

    const card = page.getByTestId("session-inline-decision");
    await expect(card).toBeVisible({ timeout: 30_000 });
    const trigger = card.getByTestId("decision-metrics-trigger");
    await expect(trigger).toBeVisible();
    await trigger.click();

    const dialog = page.getByTestId("decision-metrics-dialog");
    await expect(dialog).toBeVisible();
    await expect(dialog.getByTestId("decision-metrics-card-count")).toContainText(/[1-9]/);
    await expect(dialog.getByTestId("decision-metrics-recommended-match")).toContainText(
      /No data|측정값 없음/,
    );
  } finally {
    await server.stop();
  }
});

test("decision metrics UI shows disabled notice and stops repeat requests when AFDESK_B_OFF=1", async ({
  page,
}) => {
  test.setTimeout(90_000);
  const server = await startE2eServer({
    env: (base, env) => ({
      ...env,
      AFDESK_TEST: "1",
      AFDESK_B_OFF: "1",
      AFDESK_TEST_PROVIDER_BIN: writeDecisionMetricsProviderBin(base),
    }),
  });
  try {
    const headers = { authorization: `Bearer ${server.token}` };
    const apiRes = await page.request.get(`${server.url}/api/decision-metrics/summary`, {
      headers,
    });
    expect(apiRes.status()).toBe(404);
    expect((await apiRes.json()).error?.code).toBe("decision_metrics_disabled");

    const uiMetricsCalls: number[] = [];
    page.on("response", (res) => {
      if (new URL(res.url()).pathname === "/api/decision-metrics/summary") {
        uiMetricsCalls.push(res.status());
      }
    });

    await page.goto(server.launchUrl);
    const sessionId = await seedDecisionCardSession(page, server);
    await page.goto(`${server.url}/sessions/${sessionId}`);

    const card = page.getByTestId("session-inline-decision");
    await expect(card).toBeVisible({ timeout: 30_000 });
    await card.getByTestId("decision-metrics-trigger").click();

    const dialog = page.getByTestId("decision-metrics-dialog");
    await expect(dialog.getByTestId("decision-metrics-disabled")).toBeVisible();
    await expect(dialog.getByTestId("decision-metrics-surface-session")).toBeDisabled();
    expect(uiMetricsCalls).toEqual([404]);
  } finally {
    await server.stop();
  }
});

import { chmodSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const WINDOW_MS = 1_500;
const LOAD_FAILED = /워크플로우를 새로 불러오지 못했습니다/;
const evidence = (name: string) =>
  process.env.AF_EVIDENCE_DIR ? { path: join(process.env.AF_EVIDENCE_DIR, name) } : {};

async function openPage(page: Page, server: E2eServer, slugs: string[]) {
  const headers = { authorization: `Bearer ${server.token}` };
  const api = `${server.url}/api`;
  const setup = await page.request.post(`${api}/setup/complete`, { headers, data: {} });
  expect(setup.ok()).toBe(true);
  const ids: string[] = [];
  for (const slug of slugs) {
    const created = await page.request.post(`${api}/bots`, {
      headers,
      data: { slug, displayName: slug, role: "editor" },
    });
    expect(created.status()).toBe(201);
    ids.push((await created.json()).bot.botId);
  }
  const loads: string[] = [];
  page.on("request", (request) => {
    const url = new URL(request.url());
    if (request.method() !== "GET") return;
    if (url.pathname === "/api/bots/workflows") {
      loads.push(`runs ${url.searchParams.get("botId")}`);
    } else {
      const bot = /^\/api\/bots\/([^/]+)\/workflows$/.exec(url.pathname)?.[1];
      if (bot) loads.push(`definitions ${bot}`);
    }
  });
  await page.goto(server.launchUrl);
  await page.goto(`${server.url}/bots/${ids[0]}`);
  await expect(page.getByTestId("bot-thread-view")).toBeVisible();
  return {
    api,
    headers,
    ids,
    loadsDuring: async (action: () => Promise<unknown>) => {
      loads.length = 0;
      await action();
      await expect.poll(() => loads.length).toBeGreaterThan(0);
      await page.waitForTimeout(WINDOW_MS);
      return [...loads].sort();
    },
    loadsWhile: async (action: () => Promise<unknown>) => {
      loads.length = 0;
      await action();
      await page.waitForTimeout(WINDOW_MS);
      return [...loads];
    },
  };
}

const once = (botId: string | undefined) => [`definitions ${botId}`, `runs ${botId}`];

test("the settings panel loads workflows once per opening and once per change", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const server = await startE2eServer({ useAfStub: true });
  try {
    const { api, headers, ids, loadsDuring, loadsWhile } = await openPage(page, server, [
      "workflow-first",
      "workflow-second",
    ]);
    const [first, second] = ids;
    const toggle = page.getByTestId("toggle-inspector-btn");
    const panel = page.getByTestId("inspector-disclosure-workflows");
    const names = async () => {
      const response = await page.request.get(`${api}/bots/${first}/workflows`, { headers });
      return ((await response.json()).workflows as { name: string }[]).map(({ name }) => name);
    };

    expect(await loadsDuring(() => toggle.click())).toEqual(once(first));
    expect(
      await loadsWhile(() => page.getByTestId("bot-run-prompt-input").pressSequentially("typing")),
    ).toEqual([]);

    await panel.locator("summary").click();
    await page.getByTestId("workflow-create-btn").click();
    await page.getByTestId("workflow-name-input").fill("Made here");
    expect(await loadsDuring(() => page.getByTestId("workflow-save-btn").click())).toEqual(
      once(first),
    );
    await expect(panel.locator("summary")).toHaveText("워크플로우1");
    expect(await names()).toEqual(["Made here"]);

    await panel.getByRole("button", { name: "편집", exact: true }).click();
    await page.getByTestId("workflow-name-input").fill("Edited here");
    expect(await loadsDuring(() => page.getByTestId("workflow-save-btn").click())).toEqual(
      once(first),
    );
    await expect(panel).toContainText("Edited here");
    await panel.screenshot(evidence("workflow-edited.png"));
    expect(await names()).toEqual(["Edited here"]);

    expect(
      await loadsDuring(() => panel.getByRole("button", { name: "삭제", exact: true }).click()),
    ).toEqual(once(first));
    await expect(panel.locator("summary")).toHaveText("워크플로우0");
    expect(await names()).toEqual([]);

    expect(
      await loadsDuring(async () => {
        await page.locator(`a[href="/bots/${second}"]`).first().click();
        await expect(page).toHaveURL(new RegExp(`/bots/${second}$`));
        if (!(await panel.count())) await toggle.click();
      }),
    ).toEqual(once(second));

    await toggle.click();
    await expect(panel).toHaveCount(0);
    expect(await loadsDuring(() => toggle.click())).toEqual(once(second));
  } finally {
    await server.stop();
  }
});

test("a failed workflow load is not retried until the panel opens again", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const server = await startE2eServer({ useAfStub: true });
  try {
    const { ids, loadsDuring, loadsWhile } = await openPage(page, server, ["workflow-failed"]);
    const cdp = await page.context().newCDPSession(page);
    let refused = 0;
    cdp.on("Fetch.requestPaused", ({ requestId }) => {
      refused += 1;
      void cdp.send("Fetch.fulfillRequest", {
        requestId,
        responseCode: 503,
        responseHeaders: [{ name: "content-type", value: "application/json" }],
        body: Buffer.from('{"error":{"code":"synthetic"}}').toString("base64"),
      });
    });
    await cdp.send("Fetch.enable", { patterns: [{ urlPattern: `${server.url}/api/*workflows*` }] });
    const toggle = page.getByTestId("toggle-inspector-btn");
    expect(await loadsDuring(() => toggle.click())).toEqual(once(ids[0]));
    expect(
      await loadsWhile(() => page.getByTestId("bot-run-prompt-input").pressSequentially("typing")),
    ).toEqual([]);
    expect(refused).toBe(2);
    const section = page.getByTestId("inspector-disclosure-workflows");
    const alert = section.getByRole("alert");
    await section.locator("summary").click();
    await expect(alert).toHaveText(LOAD_FAILED);
    await cdp.send("Fetch.disable");
    await toggle.click();
    await expect(page.getByTestId("inspector-disclosure-workflows")).toHaveCount(0);
    expect(await loadsDuring(() => toggle.click())).toEqual(once(ids[0]));
    await section.locator("summary").click();
    await expect(page.getByTestId("workflow-create-btn")).toBeVisible();
    await expect(alert).toHaveCount(0);
  } finally {
    await server.stop();
  }
});

const readyCheck = {
  kind: "check",
  stepName: "ready",
  predicate: { stateKey: "ready", op: "equals", expected: true },
  outputKey: "ready",
};

test("a save that finishes after switching bots leaves the other bot alone", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const server = await startE2eServer({ useAfStub: true });
  try {
    const { api, headers, ids, loadsDuring, loadsWhile } = await openPage(page, server, [
      "workflow-saving",
      "workflow-other",
    ]);
    const [saving, other] = ids;
    for (const [botId, name] of [
      [saving, "Saved flow"],
      [other, "Other flow one"],
      [other, "Other flow two"],
    ]) {
      const created = await page.request.post(`${api}/bots/${botId}/workflows`, {
        headers,
        data: { name, steps: [readyCheck] },
      });
      expect(created.status()).toBe(201);
    }
    const cdp = await page.context().newCDPSession(page);
    const held: string[] = [];
    cdp.on("Fetch.requestPaused", ({ requestId, request }) => {
      if (request.method === "PATCH") held.push(requestId);
      else void cdp.send("Fetch.continueRequest", { requestId });
    });
    await cdp.send("Fetch.enable", {
      patterns: [{ urlPattern: `${server.url}/api/bots/${saving}/workflows/*` }],
    });
    const toggle = page.getByTestId("toggle-inspector-btn");
    const panel = page.getByTestId("inspector-disclosure-workflows");
    const editor = page.getByTestId("workflow-editor-panel");
    await toggle.click();
    await panel.locator("summary").click();
    await panel.getByRole("button", { name: "편집", exact: true }).click();
    await page.getByTestId("workflow-name-input").fill("Saved late");
    await page.getByTestId("workflow-save-btn").click();
    await expect.poll(() => held.length).toBe(1);

    await loadsDuring(async () => {
      await page.locator(`a[href="/bots/${other}"]`).first().click();
      await expect(page).toHaveURL(new RegExp(`/bots/${other}$`));
      if (!(await panel.count())) await toggle.click();
    });
    await expect(panel.locator("summary")).toHaveText("워크플로우2");
    await expect(editor).toHaveCount(0);
    expect(
      await loadsWhile(async () => {
        await cdp.send("Fetch.continueRequest", { requestId: held[0] ?? "" });
        await expect
          .poll(async () => {
            const response = await page.request.get(`${api}/bots/${saving}/workflows`, { headers });
            return (await response.json()).workflows[0].name;
          })
          .toBe("Saved late");
      }),
    ).toEqual([]);
    await expect(panel.locator("summary")).toHaveText("워크플로우2");
    await expect(panel).toContainText("Other flow one");
    await expect(panel).not.toContainText("Saved");
    await expect(page.getByTestId("workflow-save-btn")).toHaveCount(0);
  } finally {
    await server.stop();
  }
});

test("a save that finishes after leaving and coming back reaches the open panel", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  const server = await startE2eServer({ useAfStub: true });
  try {
    const { api, headers, ids, loadsDuring } = await openPage(page, server, [
      "workflow-back",
      "workflow-away",
    ]);
    const [saving, other] = ids;
    const created = await page.request.post(`${api}/bots/${saving}/workflows`, {
      headers,
      data: { name: "Saved flow", steps: [readyCheck] },
    });
    expect(created.status()).toBe(201);
    const cdp = await page.context().newCDPSession(page);
    const held: string[] = [];
    cdp.on("Fetch.requestPaused", ({ requestId, request }) => {
      if (request.method === "PATCH") held.push(requestId);
      else void cdp.send("Fetch.continueRequest", { requestId });
    });
    await cdp.send("Fetch.enable", {
      patterns: [{ urlPattern: `${server.url}/api/bots/${saving}/workflows/*` }],
    });
    const toggle = page.getByTestId("toggle-inspector-btn");
    const panel = page.getByTestId("inspector-disclosure-workflows");
    const go = async (botId: string | undefined) => {
      await page.locator(`a[href="/bots/${botId}"]`).first().click();
      await expect(page).toHaveURL(new RegExp(`/bots/${botId}$`));
      if (!(await panel.count())) await toggle.click();
    };
    await toggle.click();
    await panel.locator("summary").click();
    await panel.getByRole("button", { name: "편집", exact: true }).click();
    await page.getByTestId("workflow-name-input").fill("Saved late");
    await page.getByTestId("workflow-save-btn").click();
    await expect.poll(() => held.length).toBe(1);

    expect(await loadsDuring(() => go(other))).toEqual(once(other));
    expect(await loadsDuring(() => go(saving))).toEqual(once(saving));
    await expect(panel).toContainText("Saved flow");
    expect(
      await loadsDuring(() => cdp.send("Fetch.continueRequest", { requestId: held[0] ?? "" })),
    ).toEqual(once(saving));
    await expect(panel).toContainText("Saved late");
    await expect(panel).not.toContainText("Saved flow");
    await panel.screenshot(evidence("workflow-saved-after-return.png"));
  } finally {
    await server.stop();
  }
});

test("run status reaches its end on screen without polling or reopening", async ({ page }) => {
  test.setTimeout(90_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  let release = "";
  const server = await startE2eServer({
    useAfStub: true,
    env: (base, env) => {
      release = join(base, "release-provider");
      const provider = join(base, "held-provider");
      const result = { type: "result", subtype: "success", session_id: "slow", result: "ok" };
      writeFileSync(
        provider,
        `#!/bin/sh\nwhile [ ! -f '${release}' ]; do sleep 0.1; done\nprintf '%s\\n' '${JSON.stringify(result)}'\n`,
      );
      chmodSync(provider, 0o755);
      return { ...env, AFDESK_TEST_PROVIDER_BIN: provider };
    },
  });
  try {
    const { api, headers, ids, loadsDuring, loadsWhile } = await openPage(page, server, [
      "workflow-runs",
    ]);
    const bot = `${api}/bots/${ids[0]}`;
    const send = async (path: string, data: unknown) => {
      const response = await page.request.post(`${bot}${path}`, { headers, data });
      expect(response.status()).toBe(201);
      return response.json();
    };
    await send("/workflows", { workflowId: "flow_check", name: "Check", steps: [readyCheck] });
    const ask = { kind: "ask_owner", stepName: "ask", question: "Go?", outputKey: "answer" };
    await send("/workflows", {
      workflowId: "flow_ask",
      name: "Ask",
      steps: [readyCheck, { ...ask, inputStateKeys: [] }],
    });
    await send("/workflows", { workflowId: "flow_linked", name: "Linked", steps: [readyCheck] });
    const { routine } = await send("/routines", {
      name: "Linked routine",
      prompt: "go",
      scheduleMode: "off",
      workflowId: "flow_linked",
    });
    const linkedStates = async () => {
      const response = await page.request.get(`${api}/bots/workflows?botId=${ids[0]}`, { headers });
      const runs = (await response.json()).workflows as { workflowId: string; status: string }[];
      return runs.filter((run) => run.workflowId === "flow_linked").map((run) => run.status);
    };
    const toggle = page.getByTestId("toggle-inspector-btn");
    const panel = page.getByTestId("inspector-disclosure-workflows");
    await toggle.click();
    await panel.locator("summary").click();

    await page.getByTestId("workflow-run-flow_check").click();
    await expect(panel).toContainText(/flow_check \(1\/1\)SUCCEEDED/);

    await page.getByTestId("workflow-run-flow_ask").click();
    await expect(panel).toContainText(/flow_ask \(1\/2\)WAITING_HANDOFF/);
    expect(await loadsWhile(() => page.waitForTimeout(5_000))).toEqual([]);
    await panel.getByRole("button", { name: "승인", exact: true }).click();
    await expect(panel).toContainText(/flow_ask \(2\/2\)SUCCEEDED/);

    const perRun = [...once(ids[0]), ...once(ids[0])].sort();
    const routineRun = `/routines/${encodeURIComponent(routine.routineId)}/run`;
    expect(
      await loadsDuring(async () => {
        await send(routineRun, {});
        await expect(panel).toContainText(/flow_linked \(0\/1\)RUNNING/);
        await panel.screenshot(evidence("workflow-run-running.png"));
        writeFileSync(release, "");
        await expect(panel).toContainText(/flow_linked \(1\/1\)SUCCEEDED/);
        await panel.screenshot(evidence("workflow-run-done.png"));
      }),
    ).toEqual(perRun);
    expect(await loadsWhile(() => page.waitForTimeout(5_000))).toEqual([]);

    const cdp = await page.context().newCDPSession(page);
    cdp.on("Fetch.requestPaused", ({ requestId }) => {
      void cdp.send("Fetch.fulfillRequest", { requestId, responseCode: 503, body: "" });
    });
    await cdp.send("Fetch.enable", { patterns: [{ urlPattern: `${server.url}/api/*workflows*` }] });
    expect(
      await loadsDuring(async () => {
        await send(routineRun, {});
        await expect.poll(linkedStates).toEqual(["SUCCEEDED", "SUCCEEDED"]);
      }),
    ).toEqual(perRun);
    await expect(panel.locator("summary")).toHaveText("워크플로우3");
    await expect(page.getByTestId("workflow-card-flow_linked")).toBeAttached();
    await expect(panel).toContainText(/flow_linked \(1\/1\)SUCCEEDED/);
    await expect(panel.getByRole("alert")).toHaveText(LOAD_FAILED);
  } finally {
    await server.stop();
  }
});

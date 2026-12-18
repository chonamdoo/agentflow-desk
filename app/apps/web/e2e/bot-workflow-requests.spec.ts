import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

const WINDOW_MS = 1_500;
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
    await cdp.send("Fetch.disable");
    await toggle.click();
    await expect(page.getByTestId("inspector-disclosure-workflows")).toHaveCount(0);
    expect(await loadsDuring(() => toggle.click())).toEqual(once(ids[0]));
  } finally {
    await server.stop();
  }
});

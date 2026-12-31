import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;

const auth = () => ({ authorization: `Bearer ${server.token}` });

test.beforeAll(async () => {
  test.setTimeout(120_000);
  server = await startE2eServer({ pinPath: true });
});

test.afterAll(async () => {
  await server?.stop();
});

test.beforeEach(async ({ page }) => {
  await page.goto(server.launchUrl);
  const res = await page.request.fetch(`${server.url}/api/setup/complete`, {
    method: "POST",
    headers: auth(),
    data: {},
  });
  expect(res.status()).toBeLessThan(300);
  await setLanguage(page, "ko");
});

async function setLanguage(page: Page, language: "ko" | "en"): Promise<void> {
  const res = await page.request.patch(`${server.url}/api/settings`, {
    headers: auth(),
    data: { appearance: { language } },
  });
  expect(res.status(), await res.text()).toBe(200);
}

async function createBot(page: Page, displayName: string, slug: string): Promise<string> {
  const res = await page.request.post(`${server.url}/api/bots`, {
    headers: auth(),
    data: { displayName, slug, role: "researcher" },
  });
  expect(res.status()).toBe(201);
  return ((await res.json()) as { bot: { botId: string } }).bot.botId;
}

async function createRun(page: Page, botId: string, runId: string, state: string): Promise<void> {
  const res = await page.request.post(`${server.url}/api/bots/${botId}/runs`, {
    headers: auth(),
    data: { runId, domain: "custom", state },
  });
  expect(res.status(), await res.text()).toBe(201);
}

test("work board collapsible panel shows a created bot run and persists after reload", async ({
  page,
}) => {
  const botId = await createBot(page, "Work Board Bot", "work-board-bot");
  await createRun(page, botId, "wb-e2e-run-1", "RUNNING");

  const defaultRes = await page.request.fetch(`${server.url}/api/bots/board`, {
    headers: auth(),
  });
  expect(defaultRes.status()).toBe(200);
  const defaultJson = (await defaultRes.json()) as Record<string, unknown>;
  expect(Array.isArray(defaultJson.items)).toBe(true);
  expect(Array.isArray(defaultJson.bots)).toBe(true);
  expect(Array.isArray(defaultJson.approvals)).toBe(true);
  expect(Array.isArray(defaultJson.rows)).toBe(true);
  expect(typeof defaultJson.epoch).toBe("number");

  const unauthSnapRes = await fetch(`${server.url}/api/bots/board?view=snapshot`);
  expect(unauthSnapRes.status).toBe(401);

  await page.goto(`${server.url}/bots`);
  const toggle = page.getByTestId("work-board-toggle");
  await expect(toggle).toBeVisible();
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  await expect(toggle).toContainText("진행 중 1");

  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
  const row = page.getByTestId("work-board-row-bot:wb-e2e-run-1");
  await expect(row).toBeVisible();
  await expect(row).toContainText("Work Board Bot");

  await page.reload();
  const toggleAfterReload = page.getByTestId("work-board-toggle");
  await expect(toggleAfterReload).toBeVisible();
  await expect(toggleAfterReload).toContainText("진행 중 1");
  await toggleAfterReload.click();
  await expect(page.getByTestId("work-board-row-bot:wb-e2e-run-1")).toBeVisible();

  await setLanguage(page, "en");
  await page.reload();
  await expect(toggleAfterReload).toContainText("In progress 1");
  await toggleAfterReload.click();
  await expect(page.getByTestId("work-board-row-bot:wb-e2e-run-1")).toContainText(
    "Bot work · Running",
  );
  await expect(page.getByTestId("work-board-collapsible")).not.toContainText(/[가-힣]/);
});

test("work board retries a failed load, pages without duplicates and fits both themes", async ({
  page,
}, testInfo) => {
  const botId = await createBot(page, "Paging Bot", "paging-bot");
  for (let index = 0; index < 55; index += 1) {
    await createRun(page, botId, `wb-page-${index}`, "RUNNING");
  }

  let failedLoads = 0;
  page.on("requestfailed", (request) => {
    if (request.url().includes("view=snapshot")) failedLoads += 1;
  });
  await page.goto(`${server.url}/bots`);
  await expect(page.getByTestId("work-board-toggle")).toContainText("진행 중");
  await page.locator('a[href="/inbox"]').first().click();
  await expect(page.getByTestId("inbox-scroll")).toBeVisible();
  await page.context().setOffline(true);
  await page.goBack();
  await page.getByTestId("work-board-toggle").click();
  const errorBanner = page.getByTestId("work-board-error");
  await expect(errorBanner).toContainText("서버에 연결하지 못했습니다");
  await expect(errorBanner).toHaveAttribute("data-part", "note");
  await expect(errorBanner).toHaveAttribute("data-tone", "failed");
  await expect(page.getByTestId("work-board-collapsible")).not.toContainText("0");
  const beforeRetry = failedLoads;
  await page.getByTestId("work-board-retry").click();
  await expect.poll(() => failedLoads).toBeGreaterThan(beforeRetry);
  await expect(page.getByTestId("work-board-error")).toBeVisible();
  await page.context().setOffline(false);
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await expect(page.getByTestId("work-board-error")).toHaveCount(0);

  const rows = page.locator('[data-testid^="work-board-row-bot:"]');
  await expect(rows).toHaveCount(50);
  const board = await page.request.fetch(`${server.url}/api/bots/board?view=snapshot`, {
    headers: auth(),
  });
  const total = ((await board.json()) as { workingCount: number }).workingCount;
  expect(total).toBeGreaterThanOrEqual(55);
  await expect(page.getByTestId("work-board-toggle")).toContainText(`진행 중 ${total}`);
  await expect(page.getByTestId("work-board-tab-in_progress")).toHaveText(`진행 중 (50/${total})`);
  await expect(page.getByTestId("work-board-load-more")).toHaveText("더 보기");
  await expect(page.getByTestId("work-board-row-bot:wb-page-0")).toHaveCount(0);
  await page.getByTestId("work-board-load-more").click();
  await expect(page.getByTestId("work-board-row-bot:wb-page-0")).toBeVisible();
  await expect(page.getByTestId("work-board-load-more")).toHaveCount(0);
  const ids = await rows.evaluateAll((els) => els.map((el) => el.getAttribute("data-testid")));
  expect(new Set(ids).size).toBe(ids.length);
  expect(ids.filter((id) => id?.includes("wb-page-"))).toHaveLength(55);

  await page.reload();
  await page.getByTestId("work-board-toggle").click();
  await expect(rows).toHaveCount(50);
  await page.getByTestId("work-board-load-more").click();
  await expect(page.getByTestId("work-board-row-bot:wb-page-0")).toBeVisible();
  const reloaded = await rows.evaluateAll((els) => els.map((el) => el.getAttribute("data-testid")));
  expect(reloaded).toEqual(ids);

  await createRun(page, botId, "wb-live", "RUNNING");
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await expect(page.getByTestId("work-board-row-bot:wb-live")).toBeVisible();
  await expect(page.getByTestId("work-board-row-bot:wb-page-0")).toBeVisible();

  for (const theme of ["light", "dark"]) {
    await page.evaluate((mode) => {
      document.documentElement.dataset.theme = mode;
      document.documentElement.classList.toggle("dark", mode === "dark");
    }, theme);
    for (const width of [1440, 390, 360, 320]) {
      await page.setViewportSize({ width, height: 900 });
      const panel = page.getByTestId("work-board-panel");
      await expect(panel).toBeVisible();
      const overflow = await panel.evaluate((el) => ({
        panel: el.scrollWidth - el.clientWidth,
        page: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      }));
      expect(overflow.panel).toBeLessThanOrEqual(1);
      expect(overflow.page).toBeLessThanOrEqual(1);
      const colors = await rows.first().evaluate((el) => {
        const colorOf = (selector: string) =>
          getComputedStyle(el.querySelector(selector) as Element).color;
        return { badge: colorOf('[data-slot="badge"]'), title: colorOf("p") };
      });
      expect(colors.badge).toBe(colors.title);
      const targets = [
        page.getByTestId("work-board-toggle"),
        page.getByTestId("work-board-fsm-summary").locator("summary"),
      ];
      if (width < 768) {
        targets.push(
          page.getByTestId("work-board-tab-closed"),
          rows.first().getByRole("button", { name: "봇 보기" }),
        );
      }
      for (const target of targets) {
        expect((await target.boundingBox())?.height).toBeGreaterThanOrEqual(44);
      }
      const header = await page.getByTestId("work-board-toggle").evaluate((el) => ({
        height: el.getBoundingClientRect().height,
        clipped: el.scrollWidth - el.clientWidth,
      }));
      expect(header.height).toBeLessThanOrEqual(45);
      expect(header.clipped).toBeLessThanOrEqual(0);
      await page.getByTestId("bots-content-scroll").evaluate((el) => el.scrollTo({ top: 0 }));
      await page.screenshot({ path: testInfo.outputPath(`work-board-${theme}-${width}.png`) });
    }
  }
});

test("work board tabs and search reach work that is older than the loaded page", async ({
  page,
}) => {
  const botId = await createBot(page, "Filter Bot", "filter-bot");
  await createRun(page, botId, "wb-old-approval", "WAITING_APPROVAL");
  for (let index = 0; index < 51; index += 1) {
    await createRun(page, botId, `wb-newer-${index}`, "RUNNING");
  }
  await page.goto(`${server.url}/bots`);
  await page.getByTestId("work-board-toggle").click();
  await expect(page.getByTestId("work-board-row-bot:wb-newer-50")).toBeVisible();
  const approval = page.getByTestId("work-board-row-bot:wb-old-approval");
  await expect(approval).toHaveCount(0);
  const waitingTab = page.getByTestId("work-board-tab-needs_you");
  await expect(waitingTab).toHaveText("확인 필요 (0/1)");
  await expect(page.getByTestId("work-board-bucket-needs_you")).toContainText(
    "아직 불러오지 않은 작업이 1개 있습니다.",
  );

  await waitingTab.click();
  await expect(approval).toBeVisible();
  await expect(waitingTab).toHaveText("확인 필요 (1)");
  await page.getByTestId("work-board-tab-all").click();
  await expect(page.getByTestId("work-board-row-bot:wb-newer-50")).toBeVisible();
  await expect(approval).toHaveCount(0);

  const search = page.getByLabel("작업 검색");
  await search.fill("old-approval");
  await expect(approval).toBeVisible();
  await search.fill("no-such-work");
  await expect(page.getByTestId("work-board-empty")).toBeVisible();
  await search.fill("");
  await expect(page.getByTestId("work-board-row-bot:wb-newer-50")).toBeVisible();
});

test("work board recovers without losing a run when the server refuses a stale cursor", async ({
  page,
}) => {
  const botId = await createBot(page, "Stale Bot", "stale-bot");
  for (let index = 0; index < 51; index += 1) {
    await createRun(page, botId, `wb-stale-${index}`, "RUNNING");
  }
  await page.goto(`${server.url}/bots`);
  await page.getByTestId("work-board-toggle").click();
  await expect(page.getByTestId("work-board-row-bot:wb-stale-1")).toBeVisible();
  await expect(page.getByTestId("work-board-row-bot:wb-stale-0")).toHaveCount(0);

  let refused = false;
  page.on("response", (response) => {
    if (response.url().includes("cursor=") && response.status() === 409) refused = true;
  });
  const db = new DatabaseSync(join(server.home, "agentflow.db"));
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    db.prepare(
      `INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at)
       SELECT 'wb-stale-new', bot_id, domain, 'chain-stale-new', root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at + 1000
       FROM bot_runs WHERE run_id = 'wb-stale-50'`,
    ).run();
  } finally {
    db.close();
  }
  await expect(page.getByTestId("work-board-row-bot:wb-stale-new")).toHaveCount(0);
  await page.getByTestId("work-board-load-more").click();
  await expect(page.getByTestId("work-board-row-bot:wb-stale-new")).toBeVisible();
  await expect(page.getByTestId("work-board-row-bot:wb-stale-0")).toBeVisible();
  expect(refused).toBe(true);
});

test("work board keeps long titles and the stop notice readable on a phone at 200% text", async ({
  page,
}) => {
  const name = "아주 긴 이름을 가진 작업 봇 ".repeat(6).trim();
  const botId = await createBot(page, name, "long-name-bot");
  await createRun(page, botId, "wb-stopped", "RUNNING");
  const post = async (path: string, data: Record<string, unknown>) => {
    const res = await page.request.post(`${server.url}${path}`, { headers: auth(), data });
    expect(res.status(), await res.text()).toBe(200);
  };
  await post("/api/bots/estop", { active: true });
  await post("/api/bots/estop", { active: false });
  await createRun(page, botId, "wb-held", "RUNNING");
  const paused = await page.request.patch(`${server.url}/api/bots/${botId}`, {
    headers: auth(),
    data: { state: "paused" },
  });
  expect(paused.status(), await paused.text()).toBe(200);

  await page.setViewportSize({ width: 390, height: 900 });
  await page.goto(`${server.url}/bots`);
  await page.evaluate(() => {
    document.documentElement.style.fontSize = "200%";
  });
  await page.getByTestId("work-board-toggle").click();
  const stopped = page.getByTestId("work-board-row-bot:wb-stopped");
  await expect(stopped).toContainText("전체 정지로 중단됨");
  await expect(stopped.getByTestId("stop-reason-estop")).toHaveCount(0);

  const held = page.getByTestId("work-board-row-bot:wb-held");
  const notice = held.getByTestId("stop-reason-human-hold");
  await expect(notice).toBeVisible();
  const noticeWidth = (await notice.boundingBox())?.width ?? 0;
  const textWidth =
    (await notice.getByText("사용자가 이 봇을 멈췄습니다.").boundingBox())?.width ?? 0;
  expect(textWidth / noticeWidth).toBeGreaterThan(0.7);
  const title = await held.locator("p").evaluate((el) => ({
    hidden: el.scrollWidth - el.clientWidth,
    lines: el.clientHeight / Number.parseFloat(getComputedStyle(el).lineHeight),
  }));
  expect(title.hidden).toBeLessThanOrEqual(1);
  expect(title.lines).toBeGreaterThan(1);
});

test("work board stays in view when a long bot chat opens at its end", async ({ page }) => {
  const botId = await createBot(page, "Long Chat Bot", "long-chat-bot");
  for (let index = 0; index < 12; index += 1) {
    await createRun(page, botId, `wb-long-${index}`, "DONE");
  }
  const chat = page.getByTestId("bots-content-scroll");
  const toggle = page.getByTestId("work-board-toggle");
  for (const width of [1440, 390]) {
    await page.setViewportSize({ width, height: 900 });
    await page.goto(`${server.url}/bots/${botId}`);
    await expect.poll(() => chat.evaluate((el) => el.scrollTop)).toBeGreaterThan(200);
    await expect(toggle).toBeInViewport({ ratio: 1 });
    await expect(page.getByTestId("bot-run-form")).toBeInViewport();

    await toggle.click();
    await expect(page.getByTestId("work-board-panel")).toBeInViewport();
    expect((await chat.boundingBox())?.height).toBeGreaterThan(200);
    const summary = page.getByTestId("work-board-fsm-summary");
    await summary.scrollIntoViewIfNeeded();
    await expect(summary).toBeInViewport();
    await expect(toggle).toBeInViewport({ ratio: 1 });
  }
});

test("work board sends no search after its page is left", async ({ page }) => {
  await page.goto(`${server.url}/bots`);
  await page.getByTestId("work-board-toggle").click();
  const searches: string[] = [];
  page.on("request", (request) => {
    if (request.url().includes("search=")) searches.push(request.url());
  });
  await page.getByLabel("작업 검색").fill("first");
  await expect.poll(() => searches.length).toBe(1);
  await page.getByLabel("작업 검색").fill("second");
  await page.evaluate(() => document.querySelector<HTMLElement>('a[href="/inbox"]')?.click());
  await expect(page).toHaveURL(`${server.url}/inbox`);
  await page.waitForTimeout(600);
  expect(searches.filter((url) => url.includes("search=second"))).toEqual([]);
});

test("a stopped bot chat shows the stop number and the work board does not", async ({ page }) => {
  const botId = await createBot(page, "Stop Number Bot", "stop-number-bot");
  await createRun(page, botId, "wb-stop-number", "WAITING_APPROVAL");
  const setStop = async (active: boolean) => {
    const res = await page.request.post(`${server.url}/api/bots/estop`, {
      headers: auth(),
      data: { active },
    });
    expect(res.status(), await res.text()).toBe(200);
  };
  await setStop(true);
  try {
    await page.goto(`${server.url}/bots/${botId}`);
    const chatNotice = page.getByTestId("bot-thread-view").getByTestId("stop-reason-estop");
    await expect(chatNotice).toContainText(/epoch \d+/);
    await page.getByTestId("ambient-actions").click();
    await page.getByTestId("bot-header-board-item").click();
    await expect(page.getByTestId("work-board-panel")).toBeVisible();
    await expect(page.getByTestId("work-board-panel")).not.toContainText("epoch");
  } finally {
    await setStop(false);
  }
});

for (const { name, width } of [
  { name: "phone", width: 390 },
  { name: "desktop", width: 1440 },
]) {
  test(`work board opens the bot of a run on ${name} width`, async ({ page }) => {
    const first = await createBot(page, `First ${name}`, `first-${name}`);
    const target = await createBot(page, `Target ${name}`, `target-${name}`);
    await createRun(page, first, `wb-first-${name}`, "RUNNING");
    await createRun(page, target, `wb-target-${name}`, "RUNNING");
    await page.setViewportSize({ width, height: 900 });
    await page.goto(`${server.url}/bots`);
    await page.getByTestId("work-board-toggle").click();
    await page
      .getByTestId(`work-board-row-bot:wb-target-${name}`)
      .getByRole("button", { name: "봇 보기" })
      .click();
    const thread = page.getByTestId("bot-thread-view");
    await expect(thread).toBeVisible();
    await expect(thread).toContainText(`Target ${name}`);
    await expect(thread).toBeInViewport();
    if (width === 390) await expect(page).toHaveURL(`${server.url}/bots/${target}`);
  });
}

test("inline bot approval header wraps without overlap on 320px width", async ({ page }) => {
  const botId = await createBot(page, "Narrow Approval Bot", "narrow-approval-bot");
  await createRun(page, botId, "wb-narrow-approval", "WAITING_APPROVAL");
  const approvalRes = await page.request.post(
    `${server.url}/api/bots/${encodeURIComponent(botId)}/approvals`,
    {
      headers: auth(),
      data: {
        runId: "wb-narrow-approval",
        stepId: "publish-release",
        actionClass: "write_external",
        tool: "publish_post",
        target: "릴리스 공지 초안 발행",
      },
    },
  );
  expect(approvalRes.status(), await approvalRes.text()).toBeLessThan(300);

  await page.setViewportSize({ width: 320, height: 740 });
  await page.goto(`${server.url}/bots/${botId}`);
  const approvals = page.getByTestId("bot-inline-approvals");
  await expect(approvals).toBeVisible();
  const metrics = await approvals.evaluate((el) => {
    const header = el.firstElementChild;
    const spans = header ? [...header.querySelectorAll("span")] : [];
    return {
      overflowX: document.documentElement.scrollWidth - document.documentElement.clientWidth,
      rects: spans.map((node) => {
        const r = node.getBoundingClientRect();
        return { top: r.top, bottom: r.bottom, left: r.left, right: r.right };
      }),
    };
  });
  expect(metrics.overflowX).toBeLessThanOrEqual(0);
  expect(metrics.rects).toHaveLength(2);
  const [titleRect, hintRect] = metrics.rects;
  expect(titleRect).toBeDefined();
  expect(hintRect).toBeDefined();
  if (!titleRect || !hintRect) throw new Error("Missing inline approval header spans");
  expect(titleRect.bottom).toBeLessThanOrEqual(hintRect.top + 1);
});

test("work board bot filter, draft/review focus and bot grouping work against real server without 320px overflow", async ({
  page,
}) => {
  const alphaId = await createBot(page, "Alpha Filter Bot", "alpha-filter-bot");
  const betaId = await createBot(page, "Beta Filter Bot", "beta-filter-bot");
  await createRun(page, alphaId, "wb-filter-alpha-run-1", "RUNNING");
  await createRun(page, alphaId, "wb-filter-alpha-verify", "VERIFYING");
  await createRun(page, betaId, "wb-filter-beta-approval", "WAITING_APPROVAL");
  await createRun(page, betaId, "wb-filter-beta-done", "DONE");

  const requests: string[] = [];
  const consoleErrors: string[] = [];
  const pageErrors: string[] = [];
  const badResponses: string[] = [];
  page.on("request", (request) => {
    if (request.url().includes("/api/bots/board?view=snapshot")) {
      requests.push(request.url());
    }
  });
  page.on("console", (message) => {
    if (message.type() === "error") consoleErrors.push(message.text());
  });
  page.on("pageerror", (err) => {
    pageErrors.push(err.message);
  });
  page.on("response", (response) => {
    if (response.status() >= 400) {
      badResponses.push(`${response.status()} ${response.url()}`);
    }
  });

  await page.goto(`${server.url}/bots`);
  await page.getByTestId("work-board-toggle").click();
  await expect(page.getByTestId("work-board-group-header-bot-" + alphaId)).toContainText(
    "Alpha Filter Bot",
  );
  await expect(page.getByTestId("work-board-row-bot:wb-filter-alpha-run-1")).toBeVisible();
  await expect(page.getByTestId("work-board-row-bot:wb-filter-beta-approval")).toBeVisible();

  const beforeFocus = requests.length;
  await page.getByTestId("work-board-filter-review-draft").click();
  await expect(page.getByTestId("work-board-filter-review-draft")).toHaveAttribute(
    "aria-pressed",
    "true",
  );
  await expect(page.getByTestId("work-board-row-bot:wb-filter-alpha-verify")).toBeVisible();
  await expect(page.getByTestId("work-board-row-bot:wb-filter-beta-approval")).toBeVisible();
  await expect(page.getByTestId("work-board-row-bot:wb-filter-alpha-run-1")).toHaveCount(0);
  expect(requests.length).toBe(beforeFocus);

  const globalToggleText = await page.getByTestId("work-board-toggle").textContent();
  await page.getByTestId(`work-board-bot-${alphaId}`).click();
  await expect.poll(() => requests.some((url) => url.includes(`botId=${alphaId}`))).toBe(true);
  await expect(page.getByTestId("work-board-row-bot:wb-filter-alpha-verify")).toBeVisible();
  await expect(page.getByTestId("work-board-row-bot:wb-filter-beta-approval")).toHaveCount(0);
  await expect(page.getByTestId(`work-board-group-header-bot-${alphaId}`)).toHaveCount(0);
  expect(await page.getByTestId("work-board-toggle").textContent()).toBe(globalToggleText);

  await page.getByTestId("work-board-filter-review-draft").click();
  await expect(page.getByTestId("work-board-row-bot:wb-filter-alpha-run-1")).toBeVisible();
  await expect(page.getByTestId("work-board-row-bot:wb-filter-alpha-verify")).toBeVisible();
  await expect(page.getByTestId(`work-board-group-header-bot-${alphaId}`)).toHaveCount(0);

  await page.getByTestId("work-board-bot-all").click();
  await expect(page.getByTestId("work-board-row-bot:wb-filter-beta-approval")).toBeVisible();
  await expect(page.getByTestId(`work-board-group-header-bot-${alphaId}`)).toContainText(
    "Alpha Filter Bot",
  );

  for (const theme of ["light", "dark"]) {
    await page.evaluate((mode) => {
      document.documentElement.dataset.theme = mode;
      document.documentElement.classList.toggle("dark", mode === "dark");
    }, theme);
    await page.setViewportSize({ width: 320, height: 900 });
    const panel = page.getByTestId("work-board-panel");
    const overflow = await panel.evaluate((el) => ({
      panel: el.scrollWidth - el.clientWidth,
      page: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    }));
    expect(overflow.panel).toBeLessThanOrEqual(0);
    expect(overflow.page).toBeLessThanOrEqual(0);
  }
  expect(consoleErrors).toEqual([]);
  expect(pageErrors).toEqual([]);
  expect(badResponses).toEqual([]);
});

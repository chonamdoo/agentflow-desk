import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, startE2eServer } from "./support/server";

let server: E2eServer;

const auth = () => ({ authorization: `Bearer ${server.token}` });

async function api<T>(page: Page, method: string, path: string, body?: unknown): Promise<T> {
  const res = await page.request.fetch(`${server.url}/api${path}`, {
    method,
    headers: auth(),
    data: body,
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

async function createBot(
  page: Page,
  displayName: string,
  role: string,
  extra: Record<string, unknown> = {},
): Promise<string> {
  const slug = `nara-${Date.now()}-${Math.floor(Math.random() * 1000)}`;
  const created = await api<{ bot: { botId: string } }>(page, "POST", "/bots", {
    displayName,
    slug,
    role,
    autonomyLevel: 0,
    ...extra,
  });
  return created.bot.botId;
}

async function expectNoHorizontalOverflow(page: Page, label: string) {
  for (const width of [320, 1440] as const) {
    await page.setViewportSize({ width, height: 844 });
    const overflowX = await page.evaluate(
      () => document.documentElement.scrollWidth - window.innerWidth,
    );
    expect(overflowX, `${label} overflowX at ${width}px`).toBeLessThanOrEqual(0);
  }
}

async function expectHeaderHealthy(
  page: Page,
  label: string,
  checkBotTitle: boolean,
  estopActive = false,
) {
  for (const width of [768, 1024, 1280, 1440] as const) {
    await page.setViewportSize({ width, height: 900 });
    await page.waitForTimeout(80);
    const metrics = await page.evaluate((withTitle) => {
      const actions = document.querySelector('[data-testid="ambient-actions"]');
      const statusBar = document.querySelector('[data-testid="bots-status-bar"]');
      const title = withTitle
        ? document.querySelector('[data-testid="bots-page"] header h2')
        : null;
      const ar = actions ? actions.getBoundingClientRect() : null;
      const sr = statusBar ? statusBar.getBoundingClientRect() : null;
      const overlaps =
        ar && sr
          ? ar.left < sr.right - 1 &&
            ar.right > sr.left + 1 &&
            ar.top < sr.bottom - 1 &&
            ar.bottom > sr.top + 1
          : false;
      return {
        hasActions: Boolean(ar && ar.width > 0 && ar.height > 0),
        hasStatusBar: Boolean(sr && sr.width > 0 && sr.height > 0),
        overlaps,
        titleClientWidth: title ? title.clientWidth : null,
        titleScrollWidth: title ? title.scrollWidth : null,
      };
    }, checkBotTitle);
    expect(metrics.hasActions, `${label} actions visible @${width}`).toBe(true);
    expect(metrics.hasStatusBar, `${label} statusBar visible @${width}`).toBe(estopActive);
    expect(metrics.overlaps, `${label} actions/statusBar overlap @${width}`).toBe(false);
    if (checkBotTitle) {
      expect(
        metrics.titleScrollWidth,
        `${label} bot title truncated @${width} (${metrics.titleScrollWidth}/${metrics.titleClientWidth})`,
      ).toBeLessThanOrEqual(metrics.titleClientWidth ?? 0);
    }
    await page.getByTestId("ambient-actions").click();
    await expect(page.getByRole("menu")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("menu")).toHaveCount(0);
  }
}

test.beforeAll(async () => {
  test.setTimeout(120_000);
  server = await startE2eServer({ pinPath: true });
});

test.afterAll(async () => {
  await server?.stop();
});

test("Nara bots flow: list -> pick bot -> chat -> change permission -> back to list with unified header and zero overflow at 320 and 1440", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.goto(server.launchUrl);
  await api(page, "POST", "/setup/complete", {});

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(`${server.url}/bots`, { waitUntil: "networkidle" });
  await expect(page.getByTestId("bot-empty-state")).toBeVisible();
  await expect(page.getByTestId("bot-workspace")).toHaveCount(0);
  await expect(page.getByTestId("bots-attention-section")).toHaveCount(0);
  await expect(page.locator('[data-testid="ambient-bar"]')).toHaveCount(1);

  const primaryButtonsEmpty = await page
    .locator('[data-testid="bots-page"] button[data-variant="default"]')
    .evaluateAll((nodes) => nodes.map((node) => node.getAttribute("data-testid")));
  expect(primaryButtonsEmpty).toEqual(["open-create-bot-btn"]);

  const primaryBotId = await createBot(page, "입금 확인 봇", "안 들어온 돈을 확인해요");
  const pausedBotId = await createBot(page, "동의 확인 봇", "동의서를 확인해요");
  await api(page, "PATCH", `/bots/${encodeURIComponent(pausedBotId)}`, { state: "paused" });

  await page.goto(`${server.url}/bots`, { waitUntil: "networkidle" });
  await expect(page.getByTestId("bots-attention-section")).toBeVisible();
  await expect(page.getByTestId("bots-roster-list")).toBeVisible();
  await expect(page.getByTestId("bots-overview-summary")).toBeVisible();
  await expect(page.getByTestId("bot-workspace")).toHaveCount(0);
  await expect(page.locator('[data-testid="ambient-bar"]')).toHaveCount(1);

  const orderOk = await page.evaluate(() => {
    const a = document.querySelector('[data-testid="bots-attention-section"]');
    const b = document.querySelector('[data-testid="bots-roster-list"]');
    const c = document.querySelector('[data-testid="bots-overview-summary"]');
    if (!a || !b || !c) return false;
    return (
      Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING) &&
      Boolean(b.compareDocumentPosition(c) & Node.DOCUMENT_POSITION_FOLLOWING)
    );
  });
  expect(orderOk).toBe(true);

  const primaryButtonsList = await page
    .locator('[data-testid="bots-page"] button[data-variant="default"]')
    .evaluateAll((nodes) => nodes.map((node) => node.getAttribute("data-testid")));
  expect(primaryButtonsList).toEqual(["open-create-bot-btn"]);

  const listFacePath = await page
    .getByTestId(`bot-list-row-${primaryBotId}`)
    .locator("svg path")
    .first()
    .getAttribute("d");
  await expectNoHorizontalOverflow(page, "bots list");
  await expectHeaderHealthy(page, "bots list normal", false);

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.getByTestId(`bot-list-row-${primaryBotId}`).click();
  await expect(page).toHaveURL(new RegExp(`/bots/${primaryBotId}$`));
  await expect(page.getByTestId("bot-thread-view")).toBeVisible();
  await expect(page.getByTestId("bots-roster-list")).toHaveCount(0);
  await expect(page.getByTestId("bots-overview-summary")).toHaveCount(0);
  await expect(page.getByTestId("open-create-bot-btn")).toHaveCount(0);
  await expect(page.getByTestId("bot-quick-enable-draft-btn")).toHaveCount(0);

  const headerFacePath = await page
    .getByTestId(`bot-header-avatar-${primaryBotId}`)
    .locator("path")
    .first()
    .getAttribute("d");
  expect(headerFacePath).toBe(listFacePath);

  const messageText = `Nara 봇 대화 확인 ${Date.now()}`;
  const promptInput = page.getByTestId("bot-run-prompt-input");
  await promptInput.fill(messageText);
  await Promise.all([
    page.waitForResponse(
      (res) =>
        res.url().includes(`/api/bots/${primaryBotId}/`) &&
        (res.url().endsWith("/messages") || res.url().endsWith("/runs")) &&
        res.request().method() === "POST",
    ),
    page.getByTestId("bot-run-submit-btn").click(),
  ]);
  await expect(page.getByTestId("bot-thread-view")).toContainText(messageText);

  await page.getByTestId("ambient-actions").click();
  await page.getByTestId("toggle-inspector-btn").click();
  const inspector = page.getByTestId("bot-inspector");
  await expect(inspector).toBeVisible();
  await inspector.getByRole("tab", { name: "확인 기준" }).click();

  const quickEnable = inspector.getByTestId("bot-quick-enable-draft-btn");
  await expect(quickEnable).toBeVisible();
  await Promise.all([
    page.waitForResponse(
      (res) =>
        res.url().includes(`/api/bots/${primaryBotId}`) &&
        res.request().method() === "PATCH" &&
        res.status() === 200,
    ),
    quickEnable.click(),
  ]);
  await page.getByTestId("ambient-actions").click();
  await expect(page.getByRole("menuitemradio", { name: "위험할 때만 확인" })).toBeChecked();
  await page.keyboard.press("Escape");

  await expectNoHorizontalOverflow(page, "bot detail");
  await expectHeaderHealthy(page, "bot detail normal", true);

  await api(page, "POST", "/bots/estop", { active: true, reason: "e2e-header-check" });
  await expect(page.getByTestId("ambient-estop-latched")).toBeVisible();
  await expectHeaderHealthy(page, "bot detail estop", true, true);
  await api(page, "POST", "/bots/estop", { active: false, reason: "e2e-header-check-done" });

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.getByTestId("bot-back-to-list-btn").click();
  await expect(page).toHaveURL(/\/bots$/);
  await expect(page.getByTestId("bots-roster-list")).toBeVisible();
  await expect(page.getByTestId("bot-thread-view")).toHaveCount(0);

  await api(page, "POST", "/bots/estop", { active: true, reason: "e2e-list-estop-check" });
  await expect(page.getByTestId("ambient-estop-latched")).toBeVisible();
  await expectHeaderHealthy(page, "bots list estop", false, true);
  await api(page, "POST", "/bots/estop", { active: false, reason: "e2e-list-estop-check-done" });
});

test("T-07 personal assistant one-stop onboarding flow: gallery steps, create modal hint, checklist jumps, zero auto-submit, and 320px/1440px layout", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.goto(server.launchUrl);
  await api(page, "POST", "/setup/complete", {});

  const outboundRuns: string[] = [];
  page.on("request", (req) => {
    if (req.method() !== "POST") return;
    const pathname = new URL(req.url()).pathname;
    if (pathname.endsWith("/messages") || pathname.endsWith("/runs")) {
      outboundRuns.push(pathname);
    }
  });

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(`${server.url}/bots`, { waitUntil: "networkidle" });
  await expect(page.getByTestId("bot-pack-onboarding-steps")).toBeVisible();

  await page.getByTestId("open-create-bot-btn").click();
  const createModal = page.getByTestId("bot-create-modal");
  await expect(createModal).toBeVisible();
  await expect(createModal.getByTestId("bot-create-next-steps-hint")).toBeVisible();

  const botName = `T07 Assistant ${Date.now()}`;
  await createModal.getByLabel("Bot display name").fill(botName);
  await createModal.getByLabel("Bot role").fill("Personal morning briefing assistant");
  await createModal.getByRole("button", { name: "Create Bot" }).click();
  await expect(createModal).toBeHidden();

  const guidance = page.getByTestId("bot-setup-guidance");
  await expect(guidance).toBeVisible();
  await expect(guidance.getByTestId("bot-onboarding-connect-btn")).toBeVisible();
  await expect(guidance.getByTestId("bot-guidance-routines-btn")).toBeVisible();
  await expect(guidance.getByTestId("bot-onboarding-start-chat-btn")).toBeVisible();
  await expect(guidance.locator('button[data-variant="default"]')).toHaveCount(1);

  await expectNoHorizontalOverflow(page, "t07 onboarding card");

  const botUrl = page.url();
  if (process.env.AF_T07_SCREENSHOT_DIR) {
    const dir = process.env.AF_T07_SCREENSHOT_DIR;
    for (const theme of ["light", "dark"] as const) {
      await page.evaluate((t) => {
        document.documentElement.classList.toggle("dark", t === "dark");
        document.documentElement.setAttribute("data-theme", t);
      }, theme);
      for (const width of [320, 1440] as const) {
        await page.setViewportSize({ width, height: 844 });
        await guidance.evaluate((el) => {
          el.scrollIntoView({ block: "start" });
        });
        await page.waitForTimeout(80);
        await page.screenshot({
          path: `${dir}/t07-onboarding-${theme}-${width}.png`,
          fullPage: false,
        });
      }
    }
    await page.setViewportSize({ width: 1440, height: 900 });
  }

  const draftInput = page.getByTestId("bot-run-prompt-input");
  await draftInput.fill("초안 강조 버튼 테스트");
  await expect(guidance.getByTestId("bot-onboarding-start-chat-btn")).toHaveAttribute(
    "data-variant",
    "outline",
  );
  await draftInput.fill("");
  await expect(guidance.getByTestId("bot-onboarding-start-chat-btn")).toHaveAttribute(
    "data-variant",
    "default",
  );

  await guidance.getByTestId("bot-guidance-routines-btn").click();
  await expect(page.getByTestId("inspector-panel-routines")).toBeVisible();
  await expect(page.getByTestId("inspector-panel-routines")).toBeInViewport();
  await page.waitForTimeout(900);
  await expect(page.getByTestId("inspector-panel-routines")).toBeInViewport();
  await expect(guidance.getByTestId("bot-onboarding-start-chat-btn")).toHaveAttribute(
    "data-variant",
    "outline",
  );

  await guidance.getByTestId("bot-onboarding-connect-btn").click();
  await expect(page).toHaveURL(/\/settings\/connections\?tab=channels$/);
  await expect(page.getByTestId("connections-hub")).toBeVisible();

  await page.goto(botUrl, { waitUntil: "networkidle" });
  const returnedGuidance = page.getByTestId("bot-setup-guidance");
  await expect(returnedGuidance).toBeVisible();
  await returnedGuidance.getByTestId("bot-onboarding-start-chat-btn").click();
  await expect(returnedGuidance).toHaveCount(0);
  await expect(page.getByTestId("bot-run-prompt-input")).toBeFocused();
  expect(outboundRuns).toEqual([]);

  await page.reload({ waitUntil: "networkidle" });
  await expect(page.getByTestId("bot-thread-view")).toBeVisible();
  await expect(page.getByTestId("bot-setup-guidance")).toHaveCount(0);

  await page.goto(`${server.url}/bots`, { waitUntil: "networkidle" });
  const researchInstallBtn = page.getByTestId("install-pack-btn-research_watch");
  await researchInstallBtn.scrollIntoViewIfNeeded();
  await researchInstallBtn.click();
  const packModal = page.getByTestId("bot-pack-installer-modal");
  await expect(packModal).toBeVisible();
  await packModal.getByRole("checkbox").check();
  await packModal.getByRole("button", { name: "안전 모드로 추가" }).click();
  await expect(packModal).toBeHidden();

  const packGuidance = page.getByTestId("bot-setup-guidance");
  await expect(packGuidance).toBeVisible();
  await expect(packGuidance).toContainText("매번 확인 모드로 시작했습니다");
  await packGuidance.getByTestId("bot-guidance-routines-btn").click();
  await expect(page.getByTestId("inspector-panel-routines")).toBeVisible();
  await expect(page.getByTestId("inspector-panel-routines")).toBeInViewport();
  await expect(outboundRuns).toEqual([]);
});

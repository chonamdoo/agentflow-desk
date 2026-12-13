import { expect, type Locator, type Page, test } from "@playwright/test";

type Box = { x: number; y: number; width: number; height: number };

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

async function requireBox(locator: Locator, label: string): Promise<Box> {
  await expect(locator, `${label} should be visible`).toBeVisible();
  const box = await locator.boundingBox();
  if (!box) throw new Error(`${label} missing boundingBox`);
  return box;
}

async function api<T>(page: Page, method: string, path: string, body?: unknown): Promise<T> {
  const res = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: body,
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

async function authenticateAndSetup(page: Page): Promise<string> {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
  await page.evaluate(() => {
    localStorage.setItem("codeden.locale", JSON.stringify({ state: { lang: "ko" }, version: 0 }));
    localStorage.removeItem("codeden.layout");
  });
  const repo = env("CODEDEN_E2E_REPO");
  const snap = await api<{ projects: { id: string; path: string }[] }>(page, "GET", "/snapshot");
  const found = snap.projects.find((p) => p.path.toLowerCase() === repo.toLowerCase());
  if (found) return found.id;
  const created = await api<{ project: { id: string } }>(page, "POST", "/projects", {
    source: { type: "local", path: repo },
  });
  return created.project.id;
}

async function createBot(page: Page, displayName: string, role: string): Promise<string> {
  const created = await api<{ bot?: { botId?: string }; botId?: string }>(page, "POST", "/bots", {
    displayName,
    role,
    kind: "assistant",
    autonomyLevel: 1,
  });
  const botId = created.bot?.botId ?? created.botId;
  if (!botId) throw new Error(`missing botId for ${displayName}`);
  return botId;
}

test("web #1042 visual parity: desktop bar/statusbar/starter/session metrics and mobile composer CSS cascade", async ({
  page,
}) => {
  const projectId = await authenticateAndSetup(page);
  const created = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
    projectId,
    role: "agent",
    provider: "codex",
    purpose: "Visual parity check",
    workKey: `task:visual-parity-${Date.now()}`,
  });
  expect(created.status).toBe("started");

  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${projectId}/new`, {
    waitUntil: "networkidle",
  });

  const desktopMetrics = await page.evaluate(() => {
    const bar = document.querySelector('[data-testid="ambient-bar"]');
    const footer = document.querySelector('[data-testid="ambient-footer"]');
    const starterBtn = document.querySelector(".request-example");
    const textarea = document.querySelector(".message-body");
    return {
      bodyFont: getComputedStyle(document.body).fontFamily,
      barPaddingLeft: bar ? getComputedStyle(bar).paddingLeft : null,
      barGap: bar ? getComputedStyle(bar).gap : null,
      barFontSize: bar ? getComputedStyle(bar).fontSize : null,
      footerGap: footer ? getComputedStyle(footer).gap : null,
      starterJustify: starterBtn ? getComputedStyle(starterBtn).justifyContent : null,
      starterTextareaHeight: textarea ? Math.round(textarea.getBoundingClientRect().height) : null,
    };
  });

  expect(desktopMetrics.bodyFont).toContain("Apple SD Gothic Neo");
  expect(desktopMetrics.barPaddingLeft).toBe("12px");
  expect(desktopMetrics.barGap).toBe("5px");
  expect(desktopMetrics.barFontSize).toBe("15px");
  expect(desktopMetrics.footerGap).toBe("8px");
  expect(desktopMetrics.starterJustify).toBe("flex-start");
  expect(desktopMetrics.starterTextareaHeight).toBe(76);

  await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${created.sessionId}`, {
    waitUntil: "networkidle",
  });
  const sessionTextareaBox = await requireBox(
    page.locator(".message-body").first(),
    "session textarea",
  );
  expect(Math.round(sessionTextareaBox.height)).toBe(72);

  await page.setViewportSize({ width: 360, height: 740 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/`, { waitUntil: "networkidle" });
  const mobileTextarea = page.locator(".message-body").first();
  const mobileBox = await requireBox(mobileTextarea, "mobile home textarea");
  expect(mobileBox.height).toBeGreaterThanOrEqual(44);
  const mobileComposerStyle = await page.evaluate(() => {
    const dock = document.querySelector(".message-dock");
    const box = document.querySelector(".message-box");
    const body = document.querySelector(".message-body");
    return {
      dockPaddingLeft: dock ? getComputedStyle(dock).paddingLeft : null,
      boxPaddingTop: box ? getComputedStyle(box).paddingTop : null,
      boxPaddingLeft: box ? getComputedStyle(box).paddingLeft : null,
      boxRowGap: box ? getComputedStyle(box).rowGap : null,
      boxBorderRadius: box ? getComputedStyle(box).borderTopLeftRadius : null,
      bodyMinHeight: body ? getComputedStyle(body).minHeight : null,
      bodyPaddingTop: body ? getComputedStyle(body).paddingTop : null,
    };
  });
  expect(mobileComposerStyle.dockPaddingLeft).toBe("14px");
  expect(mobileComposerStyle.boxPaddingTop).toBe("8px");
  expect(mobileComposerStyle.boxPaddingLeft).toBe("10px");
  expect(mobileComposerStyle.boxRowGap).toBe("6px");
  expect(mobileComposerStyle.boxBorderRadius).toBe("24px");
  expect(mobileComposerStyle.bodyMinHeight).toBe("44px");
  expect(mobileComposerStyle.bodyPaddingTop).toBe("10px");
  await mobileTextarea.click();
  await mobileTextarea.fill("모바일 초안 보존");
  await page.setViewportSize({ width: 768, height: 800 });
  await expect(page.getByTestId("ambient-footer")).toHaveCount(1);
  expect(await page.locator(".message-body").first().inputValue()).toBe("모바일 초안 보존");
});

test("auth-scoped 1:1 bot draft survives 768->767->768 resize, /bots->/bots/:botId navigation, IME, stale failures, and isolates targets/logout", async ({
  page,
}) => {
  await authenticateAndSetup(page);
  const botA = await createBot(page, "딥 드릴", "이슈 분석 · 읽기 전용");
  const botB = await createBot(page, "UI 디자인", "화면 구성과 사용성 검토");

  let botPostCount = 0;
  page.on("request", (req) => {
    if (req.method() === "POST" && /\/api\/bots\/[^/]+\/(messages|runs)/.test(req.url())) {
      botPostCount++;
    }
  });

  await page.setViewportSize({ width: 768, height: 844 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/bots`, { waitUntil: "networkidle" });
  const botPrompt = page.getByTestId("bot-run-prompt-input");
  await expect(botPrompt).toBeVisible();
  const initialSelectedBotId = await page.evaluate(() => {
    const avatar = document.querySelector('[data-testid^="bot-header-avatar-"]');
    const tid = avatar?.getAttribute("data-testid") ?? "";
    return tid.replace("bot-header-avatar-", "") || null;
  });
  const activeBotId = initialSelectedBotId ?? botA;
  const otherBotId = activeBotId === botA ? botB : botA;
  await botPrompt.click();
  await botPrompt.fill("초안 @src/app.tsx ");
  await botPrompt.evaluate((el) => {
    const textarea = el as HTMLTextAreaElement;
    textarea.dispatchEvent(new CompositionEvent("compositionstart", { data: "" }));
    const nextValue = `${textarea.value}한글조합`;
    const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
    setter?.call(textarea, nextValue);
    textarea.setSelectionRange(nextValue.length, nextValue.length);
    textarea.dispatchEvent(new CompositionEvent("compositionupdate", { data: "한글조합" }));
    textarea.dispatchEvent(new CompositionEvent("compositionend", { data: "한글조합" }));
    textarea.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await expect(botPrompt).toHaveValue("초안 @src/app.tsx 한글조합");

  await page.setViewportSize({ width: 767, height: 844 });
  await expect(page.getByTestId("mobile-bots-list")).toBeVisible();
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveCount(0);

  await page.setViewportSize({ width: 768, height: 844 });
  await expect(page.getByTestId("bot-run-prompt-input")).toBeVisible();
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("초안 @src/app.tsx 한글조합");
  const focusedAfterResize = await page.evaluate(
    () => document.activeElement?.getAttribute("data-testid") ?? null,
  );
  expect(focusedAfterResize).toBe("bot-run-prompt-input");
  expect(botPostCount).toBe(0);

  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.getByTestId("mobile-bots-list")).toBeVisible();
  const botARow = page.getByTestId(`mobile-bot-row-${activeBotId}`);
  const botARowBox = await requireBox(botARow, "mobile bot A row");
  expect(botARowBox.height).toBeGreaterThanOrEqual(44);
  await botARow.click();

  await expect(page).toHaveURL(new RegExp(`/bots/${activeBotId}$`));
  await expect(page.getByTestId("mobile-bottom-nav")).toHaveCount(0);
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("초안 @src/app.tsx 한글조합");
  const focusedInDetail = await page.evaluate(
    () => document.activeElement?.getAttribute("data-testid") ?? null,
  );
  expect(focusedInDetail).toBe("bot-run-prompt-input");
  expect(botPostCount).toBe(0);

  const storageLeak = await page.evaluate(() => {
    const dump = [...Object.values(localStorage), ...Object.values(sessionStorage)].join("\n");
    return dump.includes("한글조합");
  });
  expect(storageLeak).toBe(false);

  await page.goto(`${env("CODEDEN_E2E_URL")}/bots/${otherBotId}`, { waitUntil: "networkidle" });
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("");

  await page.setViewportSize({ width: 768, height: 844 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/bots`, { waitUntil: "networkidle" });
  await expect(page.getByTestId("bot-run-prompt-input")).toBeVisible();

  const staleGate = { release: () => {}, intercepted: false };
  await page.route(`**/api/bots/${activeBotId}/messages`, async (route) => {
    if (route.request().method() !== "POST") {
      await route.continue();
      return;
    }
    staleGate.intercepted = true;
    await new Promise<void>((resolve) => {
      staleGate.release = resolve;
    });
    await route.fulfill({
      status: 500,
      contentType: "application/json",
      body: JSON.stringify({ error: { code: "internal", message: "stale failure" } }),
    });
  });

  await page.getByTestId("bot-run-prompt-input").fill("첫 번째 실패 예정 요청");
  await page.getByTestId("bot-run-submit-btn").click();
  await expect.poll(() => staleGate.intercepted).toBe(true);

  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.getByTestId("mobile-bots-list")).toBeVisible();
  await page.getByTestId(`mobile-bot-row-${activeBotId}`).click();
  await expect(page).toHaveURL(new RegExp(`/bots/${activeBotId}$`));

  const detailInput = page.getByTestId("bot-run-prompt-input");
  await expect(detailInput).toBeVisible();
  await expect(detailInput).toHaveValue("");
  await detailInput.fill("새로 작성 중인 다음 초안");
  await expect(detailInput).toHaveValue("새로 작성 중인 다음 초안");

  staleGate.release();
  await page.waitForTimeout(300);
  await expect(detailInput).toHaveValue("새로 작성 중인 다음 초안");

  await page.unroute(`**/api/bots/${activeBotId}/messages`);

  await page.route("**/api/**", async (route) => {
    await route.fulfill({ status: 401, contentType: "application/json", body: "{}" });
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.getByTestId("sidebar-settings-link").click();
  await expect(page.getByTestId("unauthorized")).toBeVisible();

  await page.unroute("**/api/**");
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"), { waitUntil: "networkidle" });
  await page.goto(`${env("CODEDEN_E2E_URL")}/bots/${activeBotId}`, { waitUntil: "networkidle" });
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("");
});

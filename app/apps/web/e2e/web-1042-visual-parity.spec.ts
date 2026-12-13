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

test("web #1042 visual parity: desktop bar/statusbar/starter/session/transcript metrics & mobile bots list without leaked textarea", async ({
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

  const botCreated = await api<{ bot?: { botId?: string }; botId?: string }>(
    page,
    "POST",
    "/bots",
    {
      displayName: "딥 드릴",
      role: "이슈 분석 · 읽기 전용",
      kind: "assistant",
      autonomyLevel: 1,
    },
  );
  const botId = botCreated.bot?.botId ?? botCreated.botId;
  expect(botId).toBeTruthy();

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

  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/bots`, { waitUntil: "networkidle" });
  await expect(page.getByTestId("mobile-bots-list")).toBeVisible();
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveCount(0);
  const botRow = page.getByTestId(`mobile-bot-row-${botId}`);
  const botRowBox = await requireBox(botRow, "mobile bot row");
  expect(botRowBox.height).toBeGreaterThanOrEqual(44);

  await botRow.click();
  await expect(page).toHaveURL(new RegExp(`/bots/${botId}$`));
  await expect(page.getByTestId("mobile-bottom-nav")).toHaveCount(0);
  await expect(page.getByTestId("bot-workspace")).toBeVisible();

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

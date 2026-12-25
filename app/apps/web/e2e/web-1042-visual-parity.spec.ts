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

test("Option A handle-owned 1:1 bot draft survives 768->767->768 resize, /bots->/bots/:botId navigation, IME flush, prevents DOM reuse cross-contamination, and purges on real cookie logout->relogin", async ({
  page,
  context,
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

  await page.setViewportSize({ width: 1280, height: 800 });
  await page.getByTestId("bot-run-prompt-input").evaluate((el) => {
    const textarea = el as HTMLTextAreaElement & { __botDomMarker?: string };
    textarea.__botDomMarker = "botA";
    (window as unknown as { __staleBotATextarea?: HTMLTextAreaElement }).__staleBotATextarea =
      textarea;
    textarea.dispatchEvent(
      new CompositionEvent("compositionstart", { bubbles: true, cancelable: true, data: "" }),
    );
    const nextValue = `${textarea.value}미확정IME`;
    const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
    setter?.call(textarea, nextValue);
    textarea.setSelectionRange(nextValue.length, nextValue.length);
    textarea.dispatchEvent(
      new CompositionEvent("compositionupdate", {
        bubbles: true,
        cancelable: true,
        data: "미확정IME",
      }),
    );
  });

  const otherBotLink = page.locator(`a[href="/bots/${otherBotId}"]`).first();
  await expect(otherBotLink).toBeVisible();
  await otherBotLink.click();
  await expect(page).toHaveURL(new RegExp(`/bots/${otherBotId}$`));
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("");

  const domReuseMarker = await page.getByTestId("bot-run-prompt-input").evaluate((el) => {
    const stale = (window as unknown as { __staleBotATextarea?: HTMLTextAreaElement })
      .__staleBotATextarea;
    if (stale) {
      stale.dispatchEvent(
        new CompositionEvent("compositionend", {
          bubbles: true,
          cancelable: true,
          data: "늦은종료",
        }),
      );
      stale.dispatchEvent(new Event("input", { bubbles: true }));
    }
    return (el as HTMLTextAreaElement & { __botDomMarker?: string }).__botDomMarker ?? null;
  });
  expect(domReuseMarker).toBeNull();
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("");

  const activeBotLink = page.locator(`a[href="/bots/${activeBotId}"]`).first();
  await expect(activeBotLink).toBeVisible();
  await activeBotLink.click();
  await expect(page).toHaveURL(new RegExp(`/bots/${activeBotId}$`));
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue(
    "초안 @src/app.tsx 한글조합미확정IME",
  );
  expect(botPostCount).toBe(0);

  const storageLeak = await page.evaluate(() => {
    const dump = [...Object.values(localStorage), ...Object.values(sessionStorage)].join("\n");
    return dump.includes("한글조합") || dump.includes("미확정IME");
  });
  expect(storageLeak).toBe(false);

  await page.getByTestId("bot-run-prompt-input").evaluate((el) => {
    const textarea = el as HTMLTextAreaElement;
    (window as unknown as { __preLogoutTextarea?: HTMLTextAreaElement }).__preLogoutTextarea =
      textarea;
    textarea.dispatchEvent(
      new CompositionEvent("compositionstart", { bubbles: true, cancelable: true, data: "" }),
    );
    const nextValue = `${textarea.value}로그아웃직전조합`;
    const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")?.set;
    setter?.call(textarea, nextValue);
    textarea.dispatchEvent(
      new CompositionEvent("compositionupdate", {
        bubbles: true,
        cancelable: true,
        data: "로그아웃직전조합",
      }),
    );
  });

  await context.clearCookies();
  await page.getByTestId("sidebar-settings-link").click();
  await expect(
    page.getByTestId("unauthorized").or(page.getByRole("heading", { name: "AgentFlow is locked" })),
  ).toBeVisible();

  await page.evaluate(() => {
    const stale = (window as unknown as { __preLogoutTextarea?: HTMLTextAreaElement })
      .__preLogoutTextarea;
    if (stale) {
      stale.dispatchEvent(
        new CompositionEvent("compositionend", {
          bubbles: true,
          cancelable: true,
          data: "로그아웃후늦은조합",
        }),
      );
      stale.dispatchEvent(new Event("input", { bubbles: true }));
    }
  });

  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"), { waitUntil: "networkidle" });
  await page.goto(`${env("CODEDEN_E2E_URL")}/bots/${activeBotId}`, { waitUntil: "networkidle" });
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("");
  expect(botPostCount).toBe(0);
});

test("bot draft boundary: server revoke-all is not a browser sign-out, cookie loss locks and purges, and an in-document relogin does not reopen the stale draft", async ({
  page,
  context,
}) => {
  await authenticateAndSetup(page);
  const botId = await createBot(page, "경계 봇", "계정 경계 검증");
  let botPostCount = 0;
  page.on("request", (req) => {
    if (req.method() === "POST" && /\/api\/bots\/[^/]+\/(messages|runs)/.test(req.url())) {
      botPostCount++;
    }
  });
  const locked = page
    .getByTestId("unauthorized")
    .or(page.getByRole("heading", { name: "AgentFlow is locked" }));

  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/bots/${botId}`, { waitUntil: "networkidle" });
  const prompt = page.getByTestId("bot-run-prompt-input");
  await prompt.click();
  await prompt.fill("경계 초안 보존");

  await api(page, "DELETE", "/network/devices");
  await page.getByTestId("sidebar-settings-link").click();
  await expect(locked).toHaveCount(0);
  await page.goBack();
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("경계 초안 보존");

  await context.clearCookies();
  await page.locator('a[href="/channels"]').first().click();
  await expect(locked).toBeVisible();

  const relogin = await page.evaluate(async (launchUrl) => {
    const res = await fetch(launchUrl, { credentials: "include", redirect: "follow" });
    return res.status;
  }, env("CODEDEN_E2E_LAUNCH_URL"));
  expect(relogin).toBeLessThan(400);
  expect((await context.cookies()).length).toBeGreaterThan(0);
  await expect(locked).toBeVisible();
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveCount(0);

  await page.goto(`${env("CODEDEN_E2E_URL")}/bots/${botId}`, { waitUntil: "networkidle" });
  await expect(page.getByTestId("bot-run-prompt-input")).toHaveValue("");
  expect(botPostCount).toBe(0);
});

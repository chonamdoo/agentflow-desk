import { expect, type Page, test } from "@playwright/test";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

async function api<T>(page: Page, method: string, path: string, body?: unknown): Promise<T> {
  const res = await page.request.fetch(`${env("CODEDEN_E2E_URL")}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: body,
  });
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

async function ensureProjectId(page: Page): Promise<string> {
  const repo = env("CODEDEN_E2E_REPO");
  const snap = await api<{ projects: { id: string; path: string }[] }>(page, "GET", "/snapshot");
  const norm = (p: string) => p.replaceAll("\\", "/").toLowerCase();
  const found = snap.projects.find((p) => norm(p.path) === norm(repo));
  if (found) return found.id;
  const created = await api<{ project: { id: string } }>(page, "POST", "/projects", {
    source: { type: "local", path: repo },
  });
  return created.project.id;
}

async function expectNoHorizontalScroll(page: Page, label: string) {
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - window.innerWidth,
  );
  expect(overflow, `${label} scrolls horizontally`).toBeLessThanOrEqual(0);
}

async function expectSymmetricPadding(page: Page, testId: string) {
  const metrics = await page.getByTestId(testId).evaluate((el) => {
    const style = getComputedStyle(el);
    return {
      top: Number.parseFloat(style.paddingTop),
      bottom: Number.parseFloat(style.paddingBottom),
    };
  });
  expect(Math.abs(metrics.top - metrics.bottom)).toBeLessThanOrEqual(1.5);
}

let projectId = "";

test.beforeAll(async ({ browser }) => {
  const page = await browser.newPage();
  await api(page, "POST", "/setup/complete", {});
  projectId = await ensureProjectId(page);
  await page.close();
});

test("desktop wide web (1440x900): starters, guide, draft protection, reload recovery, and zero side effects before explicit send", async ({
  browser,
}) => {
  const context = await browser.newContext({
    viewport: { width: 1440, height: 900 },
  });
  const page = await context.newPage();
  const mutations: { method: string; url: string }[] = [];
  const sessionPosts: string[] = [];

  try {
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${projectId}/new`);
    const root = page.getByTestId("new-session");
    await expect(root).toBeVisible();
    await expect(page.getByTestId("new-session-starters-panel")).toBeVisible();

    page.on("request", (req) => {
      const method = req.method();
      const url = req.url();
      if (url.includes("/api/") && ["POST", "PUT", "PATCH", "DELETE"].includes(method)) {
        if (!url.includes("/api/policy/evaluate")) {
          mutations.push({ method, url });
        }
        if (method === "POST" && /\/api\/sessions(\b|\/)/.test(url)) {
          sessionPosts.push(url);
        }
      }
    });

    await expectNoHorizontalScroll(page, "desktop 1440x900 light");
    await expectSymmetricPadding(page, "new-session-starters-panel");
    await expectSymmetricPadding(page, "starter-card-guide");
    await expectSymmetricPadding(page, "starter-card-run_project");

    const gridCols = await page
      .getByTestId("starter-examples-section")
      .locator("div.grid")
      .evaluate((el) => getComputedStyle(el).gridTemplateColumns.split(" ").length);
    expect(gridCols).toBe(3);

    for (const id of [
      "starter-card-guide",
      "starter-card-run_project",
      "starter-card-plan_change",
    ]) {
      const box = await page.getByTestId(id).boundingBox();
      expect(box?.height ?? 0, id).toBeGreaterThanOrEqual(43.5);
    }

    const input = root.locator("textarea").first();
    const inputBox = await input.boundingBox();
    expect(inputBox).not.toBeNull();
    expect((inputBox?.y ?? 0) + (inputBox?.height ?? 0)).toBeLessThanOrEqual(900);

    await page.evaluate(() => {
      document.documentElement.classList.add("dark");
      document.documentElement.setAttribute("data-theme", "dark");
    });
    await expectNoHorizontalScroll(page, "desktop 1440x900 dark");
    await expect(page.getByTestId("new-session-starters-panel")).toBeVisible();

    await page.getByTestId("starter-card-guide").click();
    const guide = page.getByTestId("new-session-guide");
    await expect(guide).toBeVisible();
    await expect(page.getByTestId("starter-guide-at")).toBeVisible();
    await expect(page.getByTestId("starter-guide-slash")).toBeVisible();
    await page.getByTestId("starter-guide-close").click();
    await expect(guide).toBeHidden();
    await expect(page.getByTestId("starter-card-guide")).toBeFocused();

    const runCard = page.getByTestId("starter-card-run_project");
    await runCard.dblclick();
    const filledText = await input.inputValue();
    expect(filledText.length).toBeGreaterThan(20);
    const caretPos = await input.evaluate((el) => ({
      start: (el as HTMLTextAreaElement).selectionStart,
      end: (el as HTMLTextAreaElement).selectionEnd,
      len: (el as HTMLTextAreaElement).value.length,
    }));
    expect(caretPos.start).toBe(caretPos.len);
    expect(caretPos.end).toBe(caretPos.len);
    await expect(page.getByTestId("new-session-starters-collapsed")).toBeVisible();
    expect(mutations).toEqual([]);
    expect(sessionPosts).toEqual([]);

    await page.reload();
    await expect(page.getByTestId("new-session")).toBeVisible();
    await expect(input).toHaveValue(filledText);
    await expect(page.getByTestId("new-session-starters-collapsed")).toBeVisible();

    await page.getByTestId("starter-reopen").click();
    await page.getByTestId("starter-card-plan_change").click();
    const overwriteDialog = page.getByTestId("starter-overwrite-dialog");
    await expect(overwriteDialog).toBeVisible();
    await expect(input).toHaveValue(filledText);
    await page.getByTestId("starter-overwrite-append").click();
    const appendedText = await input.inputValue();
    expect(appendedText).toContain(filledText);
    expect(appendedText.length).toBeGreaterThan(filledText.length);

    await page.getByTestId("starter-undo-replace").click();
    await expect(input).toHaveValue(filledText);
    await expect(page.getByTestId("new-session-starters-collapsed")).toBeVisible();

    await context.setOffline(true);
    await page.getByTestId("starter-collapsed-guide").click();
    await expect(page.getByTestId("new-session-guide")).toBeVisible();
    await page.getByTestId("starter-guide-close").click();
    await context.setOffline(false);

    expect(mutations).toEqual([]);
    expect(sessionPosts).toEqual([]);

    await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${projectId}/new`);
    await expect(page.getByTestId("new-session")).toBeVisible();
    await expect(input).toHaveValue(filledText);

    await input.fill("Run explicit starter send check");
    await input.press("Enter");
    await expect(page).toHaveURL(/\/sessions\//);
    expect(sessionPosts).toHaveLength(1);
  } finally {
    await context.close();
  }
});

test("touch web (390x844, hasTouch: true): compact priority view, tap targets >= 44px, and zero side effects on tap", async ({
  browser,
}) => {
  const context = await browser.newContext({
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
  });
  const page = await context.newPage();
  const sessionPosts: string[] = [];

  try {
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${projectId}/new`);
    const root = page.getByTestId("new-session");
    await expect(root).toBeVisible();
    await expect(page.getByTestId("new-session-starters-panel")).toBeVisible();

    page.on("request", (req) => {
      if (req.method() === "POST" && /\/api\/sessions(\b|\/)/.test(req.url())) {
        sessionPosts.push(req.url());
      }
    });

    await expectNoHorizontalScroll(page, "touch 390x844 initial");
    await expectSymmetricPadding(page, "new-session-starters-panel");

    const input = root.locator("textarea").first();
    const inputBox = await input.boundingBox();
    expect(inputBox).not.toBeNull();
    expect((inputBox?.y ?? 0) + (inputBox?.height ?? 0)).toBeLessThanOrEqual(844);

    const expandBtn = page.getByTestId("starter-expand-mobile");
    await expect(expandBtn).toBeVisible();
    expect((await expandBtn.boundingBox())?.height ?? 0).toBeGreaterThanOrEqual(43.5);
    await expect(page.getByTestId("starter-card-plan_change")).toBeHidden();

    await expandBtn.tap();
    await expect(page.getByTestId("starter-card-plan_change")).toBeVisible();
    await expectNoHorizontalScroll(page, "touch 390x844 expanded");

    for (const id of [
      "starter-card-guide",
      "starter-card-run_project",
      "starter-card-plan_change",
    ]) {
      const box = await page.getByTestId(id).boundingBox();
      expect(box?.height ?? 0, id).toBeGreaterThanOrEqual(43.5);
    }

    await page.getByTestId("starter-card-guide").tap();
    await expect(page.getByTestId("new-session-guide")).toBeVisible();
    await page.getByTestId("starter-guide-close").tap();
    await expect(page.getByTestId("new-session-guide")).toBeHidden();

    await page.getByTestId("starter-card-run_project").tap();
    expect((await input.inputValue()).length).toBeGreaterThan(20);
    await expect(page.getByTestId("new-session-starters-collapsed")).toBeVisible();
    expect(sessionPosts).toEqual([]);
  } finally {
    await context.close();
  }
});

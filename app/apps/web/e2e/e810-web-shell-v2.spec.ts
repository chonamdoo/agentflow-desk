import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { CODEDEN_VERSION } from "@codeden/contracts";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { expectComposerValue } from "./support/composer";
import { LOST_CONNECTION, startProxiedServer } from "./support/proxied-server";

type Box = { x: number; y: number; width: number; height: number };

async function requireBox(locator: Locator, label: string): Promise<Box> {
  await expect(locator, `${label} should be visible`).toBeVisible();
  const box = await locator.boundingBox();
  if (!box) throw new Error(`${label} missing boundingBox`);
  return box;
}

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

async function authenticateAndCompleteSetup(page: Page): Promise<void> {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
  await page.evaluate(() => {
    localStorage.setItem("codeden.locale", JSON.stringify({ state: { lang: "ko" }, version: 0 }));
    localStorage.removeItem("codeden.layout");
  });
}

async function ensureProject(page: Page): Promise<string> {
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

test("e810 web shell v2: 639/640/767/768px transitions preserve textarea DOM node, focus, draft, Korean IME, and mutually exclusive chrome", async ({
  page,
}) => {
  await authenticateAndCompleteSetup(page);
  await page.setViewportSize({ width: 768, height: 900 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/new`);

  const composer = page.locator("[data-composer-editor]").first();
  await expect(composer).toBeVisible();
  await composer.click();
  await composer.fill("한글 초안 유지 테스트");

  await page.evaluate(() => {
    const el = document.querySelector<HTMLElement>("[data-composer-editor]");
    if (!el) throw new Error("missing composer editor");
    (window as unknown as { __e810Composer?: HTMLElement }).__e810Composer = el;
    el.dispatchEvent(new CompositionEvent("compositionstart", { data: "ㅎ", bubbles: true }));
    el.dispatchEvent(new CompositionEvent("compositionupdate", { data: "한", bubbles: true }));
  });

  for (const width of [599, 600, 767, 768]) {
    await page.setViewportSize({ width, height: 900 });
    if (width < 600) {
      await expect(page.getByTestId("mobile-bottom-nav")).toHaveCount(1);
    } else {
      await expect(page.getByTestId("mobile-bottom-nav")).toHaveCount(0);
    }

    const state = await page.evaluate(() => {
      const current = document.querySelector<HTMLElement>("[data-composer-editor]");
      const saved = (window as unknown as { __e810Composer?: HTMLElement }).__e810Composer;
      const footerCount = document.querySelectorAll('[data-testid="ambient-footer"]').length;
      const mobileNavCount = document.querySelectorAll('[data-testid="mobile-bottom-nav"]').length;
      const topBarCount = document.querySelectorAll('[data-testid="ambient-bar"]').length;
      return {
        sameNode: Boolean(current && saved && current === saved),
        focused: Boolean(current && document.activeElement === current),
        value: current?.textContent ?? "",
        footerCount,
        mobileNavCount,
        topBarCount,
      };
    });

    expect(state.sameNode, `composer editor remounted at ${width}px`).toBe(true);
    expect(state.focused, `focus lost at ${width}px`).toBe(true);
    expect(state.value, `draft lost at ${width}px`).toBe("한글 초안 유지 테스트");
    expect(state.footerCount > 0 && state.mobileNavCount > 0).toBe(false);

    if (width < 600) {
      expect(state.footerCount).toBe(0);
      expect(state.topBarCount).toBe(0);
      expect(state.mobileNavCount).toBe(1);
    } else {
      expect(state.footerCount).toBe(0);
      expect(state.topBarCount).toBe(0);
      expect(state.mobileNavCount).toBe(0);
    }
  }

  await page.evaluate(() => {
    const el = document.querySelector<HTMLElement>("[data-composer-editor]");
    el?.dispatchEvent(new CompositionEvent("compositionend", { data: "한", bubbles: true }));
  });
});

async function expectNoShortcutButtons(box: Locator): Promise<void> {
  await expect(box.locator(".message-shortcuts")).toHaveCount(0);
  await expect(box.getByRole("button", { name: /^@(\s|$)/ })).toHaveCount(0);
  await expect(box.getByRole("button", { name: /^\/(\s|$)/ })).toHaveCount(0);
}

const touchTest = test.extend({ hasTouch: true });

touchTest(
  "composer keeps the draft and its attachment when reopening shortcuts and resizing",
  async ({ page }) => {
    await authenticateAndCompleteSetup(page);
    const projectId = await ensureProject(page);
    const created = await api<{ sessionId: string }>(page, "POST", "/sessions", {
      projectId,
      role: "agent",
      provider: "codex",
      purpose: "입력창 초안 검증",
      workKey: `task:composer-reopen-${Date.now()}`,
    });
    await page.setViewportSize({ width: 1280, height: 800 });
    await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${created.sessionId}`);
    const box = page.locator(".message-box");
    const input = box.locator(".message-body");
    const submit = box.locator("[data-composer-submit]");
    await input.focus();
    await expect(box).toHaveCSS("outline-style", "solid");
    await expect(box).toHaveCSS("border-top-width", "0px");
    await expect(input).toHaveCSS("outline-style", "none");
    await expect(input).toHaveCSS("border-top-width", "0px");
    await input.fill("초안 그대로");
    await box.locator('input[type="file"]').setInputFiles({
      name: "notes.txt",
      mimeType: "text/plain",
      buffer: Buffer.from("유지"),
    });
    await expect(box.getByText("notes.txt", { exact: true })).toBeVisible();
    await expect(submit).toBeEnabled();
    await expectNoShortcutButtons(box);
    await input.focus();
    await input.press("End");
    await input.press("Space");
    for (const [shortcut, expected] of [
      ["@", "초안 그대로 @"],
      ["/", "/초안 그대로 @"],
    ] as const) {
      if (shortcut === "/") await input.press("Home");
      for (let attempt = 0; attempt < 2; attempt++) {
        await input.pressSequentially(shortcut);
        await expect(input).toBeFocused();
        await expect(input).toHaveAttribute("aria-expanded", "true");
        await expectComposerValue(input, expected);
        await input.press("Escape");
        await expect(input).toBeFocused();
        await expect(input).toHaveAttribute("aria-expanded", "false");
        if (attempt === 0) await input.press("Backspace");
      }
    }
    await expect(box.getByText("notes.txt", { exact: true })).toBeVisible();
    const footer = page.locator(".message-footer");
    const outer = await requireBox(box, "composer");
    const strip = await requireBox(footer, "workspace");
    expect(strip.y).toBeCloseTo(outer.y + outer.height, 1);
    expect(strip.width).toBeCloseTo(outer.width, 1);
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(input).toBeFocused();
    await expectComposerValue(input, "/초안 그대로 @");
    await expectNoShortcutButtons(box);
    await expect(submit).toHaveCSS("width", "48px");
    await expect(submit).toHaveCSS("height", "48px");
    for (const width of [360, 390]) {
      await page.setViewportSize({ width, height: 844 });
      const model = box.locator('button[data-composer-picker="model"]');
      await expect(model).toBeVisible();
      expect(
        await model.evaluate((button) => {
          const bounds = button.getBoundingClientRect();
          return Array.from(button.children).every((child) => {
            const rect = child.getBoundingClientRect();
            return rect.width === 0 || (rect.left >= bounds.left && rect.right <= bounds.right);
          });
        }),
      ).toBe(true);
    }
    for (const [lines, height] of [
      [2, 66],
      [4, 116],
      [5, 132],
      [6, 132],
    ] as const) {
      await input.fill(Array(lines).fill("초안").join("\n"));
      await expect
        .poll(() =>
          input.evaluate((el) => Math.round(Number.parseFloat(getComputedStyle(el).height))),
        )
        .toBe(height);
      expect(await input.evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(lines > 4);
    }
    await expect(box.getByText("notes.txt", { exact: true })).toBeVisible();
    await page.screenshot({ path: test.info().outputPath("composer-390.png") });
  },
);

touchTest(
  "phone and tablet navigation follows the viewport and preserves project history",
  async ({ page }) => {
    await authenticateAndCompleteSetup(page);
    const id = await ensureProject(page);
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`${env("CODEDEN_E2E_URL")}/projects`);
    const pill = page.getByTestId("mobile-bottom-nav-pill");
    const projects = page.getByTestId("mobile-tab-projects");
    const conversations = page.getByTestId("mobile-tab-conversations");
    await expect(pill.locator(">a,>button")).toHaveText(["대화", "확인", "프로젝트"]);
    await expect(projects).toHaveAttribute("aria-current", "page");
    for (const tab of [conversations, page.getByTestId("mobile-tab-inbox"), projects]) {
      const box = await requireBox(tab, "mobile tab");
      expect(box.height).toBeGreaterThanOrEqual(44);
      const visibleLabelText = await tab.evaluate((el) => {
        const clone = el.cloneNode(true) as HTMLElement;
        for (const hidden of clone.querySelectorAll(
          ".sr-only, [data-testid='mobile-tab-inbox-count']",
        )) {
          hidden.remove();
        }
        return (clone.textContent ?? "").trim();
      });
      expect(visibleLabelText).toBe("");
    }
    await expect(conversations).toHaveAttribute("aria-label", "대화");
    await expect(projects).toHaveAttribute("aria-label", "프로젝트");
    await expect(page.getByTestId("ambient-footer")).toHaveCount(0);
    await conversations.tap();
    await expect(page).toHaveURL(`${env("CODEDEN_E2E_URL")}/new`);
    await expect(conversations).toHaveAttribute("aria-current", "page");
    await expect(pill).toBeVisible();
    await page.goBack();
    await expect(page).toHaveURL(`${env("CODEDEN_E2E_URL")}/projects`);
    await expect(projects).toHaveAttribute("aria-current", "page");
    await expect(projects).toHaveAttribute("href", "/projects");
    await page.setViewportSize({ width: 1280, height: 800 });
    await expect(pill).toHaveCount(0);
    await expect(page.getByTestId("ambient-footer")).toHaveCount(0);
    await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${id}`);
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(page.getByTestId("mobile-bottom-nav")).toHaveCount(0);
  },
);

test("settings overlay centers on desktop, switches list/detail on narrow screens, and removes usage budget shortcuts", async ({
  page,
}) => {
  await authenticateAndCompleteSetup(page);
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/inbox`);

  const opener = page.locator("a[href^='/settings']").first();
  await expect(opener).toBeVisible();
  const icon = opener.locator("svg").first();
  await icon.click();

  const shell = page.getByTestId("settings-shell");
  await expect(shell).toBeVisible();
  await expect(shell).toHaveAttribute("role", "dialog");
  await expect(shell).toHaveAttribute("data-mode", "overlay");
  await expect(page.getByTestId("settings-scrim")).toBeVisible();
  const box = await requireBox(shell, "settings desktop overlay");
  expect(box.x).toBeGreaterThan(0);
  expect(box.y).toBeGreaterThan(0);
  expect(box.x + box.width).toBeLessThan(1280);
  expect(box.y + box.height).toBeLessThan(800);

  await page.getByTestId("settings-nav-usage").click();
  await expect(page.getByTestId("settings-usage")).toBeVisible();
  await expect(page.getByTestId("settings-usage").getByText("예산 및 알림")).toHaveCount(0);
  await expect(page.getByTestId("settings-usage").getByText("구독 사용량")).toHaveCount(0);

  await page.keyboard.press("Escape");
  await expect(shell).toHaveCount(0);
  await expect(page).toHaveURL(/\/inbox$/);
  await expect(opener).toBeFocused();

  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/settings/general`);
  await expect(shell).toHaveAttribute("data-mode", "fullscreen");
  await expect(page.getByTestId("mobile-bottom-nav")).toHaveCount(0);
  await expect(page.getByTestId("settings-scrim")).toHaveCount(0);
  const mobileBox = await requireBox(shell, "settings mobile fullscreen");
  expect(mobileBox.width).toBe(390);
  expect(mobileBox.height).toBe(844);
  await page.keyboard.press("Escape");
  await expect(shell).toHaveAttribute("data-index-open", "true");
  await page.keyboard.press("Escape");
  await expect(shell).toHaveCount(0);

  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/usage`);
  const usageOverlay = page.getByTestId("usage-overlay");
  await expect(usageOverlay).toBeVisible();
  await expect(usageOverlay.getByRole("button", { name: "한도와 경고" })).toHaveCount(0);
  await expect(usageOverlay.getByRole("button", { name: "어디에 썼나요" })).toBeVisible();
});

test("settings overlay restores the saved language offline and persists a retry across restart", async ({
  browser,
  page,
}) => {
  const server = await startProxiedServer({ legacyFixture: true });
  const headers = () => ({ authorization: `Bearer ${server.token}` });
  const checkServer = async (language: string) => {
    const res = await page.request.get(`${server.directUrl}/api/snapshot`, { headers: headers() });
    expect(res.ok()).toBe(true);
    expect((await res.json()).settings).toMatchObject({
      locale: language,
      appearance: { language },
    });
  };
  const checkDisplay = async (target: Page, lang: "ko" | "en") => {
    const label = lang === "ko" ? "한국어" : "English";
    await expect(
      target.getByTestId("language-selector").getByRole("button", { name: label }),
    ).toHaveAttribute("aria-pressed", "true");
    await expect(target.locator("html")).toHaveAttribute("lang", lang);
    await expect(
      target.getByText(lang === "ko" ? "표시 언어" : "Display language", { exact: true }),
    ).toBeVisible();
    expect(
      await target.evaluate(
        () => JSON.parse(localStorage.getItem("agentflow.locale") ?? "{}").state?.language,
      ),
    ).toBe(lang);
  };
  try {
    const request = page.request;
    const setup = await request.post(`${server.directUrl}/api/setup/complete`, {
      headers: headers(),
      data: {},
    });
    expect(setup.ok()).toBe(true);
    const saved = await request.patch(`${server.directUrl}/api/settings`, {
      headers: headers(),
      data: { appearance: { language: "ko" } },
    });
    expect(saved.ok()).toBe(true);
    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/general`);
    await checkDisplay(page, "ko");
    const en = page.getByTestId("language-selector").getByRole("button", { name: "English" });
    const connect = server.onPageRequest("/api/settings", (ctx) =>
      ctx.method === "PATCH" ? LOST_CONNECTION : undefined,
    );
    await en.click();
    await expect(page.getByText("설정을 저장하지 못했습니다")).toBeVisible();
    await checkDisplay(page, "ko");
    await checkServer("ko");
    connect();
    const committed = page.waitForResponse(
      (r) => r.request().method() === "PATCH" && new URL(r.url()).pathname === "/api/settings",
    );
    await en.click();
    expect((await committed).ok()).toBe(true);
    await checkDisplay(page, "en");
    await checkServer("en");
    for (const restart of [false, true]) {
      if (restart) await server.restart();
      const other = await browser.newPage();
      try {
        await other.goto(server.launchUrl);
        await other.evaluate(() =>
          localStorage.setItem(
            "agentflow.locale",
            JSON.stringify({ state: { language: "ko" }, version: 0 }),
          ),
        );
        await other.goto(`${server.url}/settings/general`);
        await checkDisplay(other, "en");
        await checkServer("en");
      } finally {
        await other.close();
      }
    }
  } finally {
    await server.stop();
  }
});

test("settings overlay verifies about versions, runtime mismatch, lookup failure, deployed notices, and zero external requests (#4748, #4749)", async ({
  browser,
}) => {
  const server = await startProxiedServer({ legacyFixture: true });
  const headers = () => ({ authorization: `Bearer ${server.token}` });
  const context = await browser.newContext({
    viewport: { width: 1280, height: 840 },
    proxy: { server: "http://127.0.0.1:1", bypass: "127.0.0.1,localhost,::1" },
  });
  const externalRequests: string[] = [];
  const unexpectedMutations: string[] = [];
  const page = await context.newPage();
  page.on("request", (req) => {
    try {
      const url = new URL(req.url());
      if (
        (url.protocol === "http:" || url.protocol === "https:") &&
        url.hostname !== "127.0.0.1" &&
        url.hostname !== "localhost" &&
        url.hostname !== "::1"
      ) {
        externalRequests.push(req.url());
      }
      if (
        req.method() !== "GET" &&
        req.method() !== "HEAD" &&
        (url.pathname.startsWith("/api/updates") ||
          url.pathname.startsWith("/api/network") ||
          url.pathname.startsWith("/api/setup"))
      ) {
        unexpectedMutations.push(`${req.method()} ${url.pathname}`);
      }
    } catch {
      return;
    }
  });
  try {
    const setupRes = await context.request.post(`${server.directUrl}/api/setup/complete`, {
      headers: headers(),
      data: {},
    });
    expect(setupRes.ok()).toBe(true);
    const settingsRes = await context.request.patch(`${server.directUrl}/api/settings`, {
      headers: headers(),
      data: { appearance: { language: "ko" } },
    });
    expect(settingsRes.ok()).toBe(true);

    const envRes = await context.request.get(`${server.directUrl}/.well-known/afdesk/environment`);
    expect(envRes.ok()).toBe(true);
    const envBody = (await envRes.json()) as {
      serverVersion: string;
      afVersion: string | null;
      instanceId?: string | null;
    };
    expect(envBody.serverVersion).toBeTruthy();
    expect(envBody.afVersion).toBe("0.1.0");

    const repoNotices = readFileSync(
      resolve(import.meta.dirname, "../../../THIRD_PARTY_NOTICES.txt"),
      "utf8",
    );
    const distNotices = readFileSync(
      resolve(import.meta.dirname, "../dist/THIRD_PARTY_NOTICES.txt"),
      "utf8",
    );
    expect(distNotices).toBe(repoNotices);

    const servedNoticesRes = await context.request.get(
      `${server.directUrl}/THIRD_PARTY_NOTICES.txt`,
      { headers: headers() },
    );
    expect(servedNoticesRes.ok()).toBe(true);
    const servedNotices = await servedNoticesRes.text();
    expect(servedNotices).toBe(repoNotices);

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/settings/about`);

    await expect(page.getByTestId("settings-section-heading")).toHaveText("정보");
    await expect(page.getByTestId("about-primary-version")).toContainText(
      `서버 v${envBody.serverVersion}`,
    );
    await expect(page.getByTestId("about-secondary-version")).toContainText(
      `웹 번들 v${CODEDEN_VERSION}`,
    );
    await expect(page.getByTestId("about-version-row-cli-af")).toContainText("v0.1.0");
    const mismatchVersion = CODEDEN_VERSION === "99.0.0" ? "98.0.0" : "99.0.0";
    const mismatchEnv = server.onPageRequest("/.well-known/afdesk/environment", () => ({
      status: 200,
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        ...envBody,
        serverVersion: mismatchVersion,
        version: mismatchVersion,
      }),
    }));
    await page.goto(`${server.url}/settings/about`);
    await expect(page.getByTestId("about-primary-version")).toContainText(
      `서버 v${mismatchVersion}`,
    );
    await expect(page.getByTestId("about-status-banner")).toContainText(
      "웹 번들과 연결된 서버 버전이 달라요",
    );
    mismatchEnv();
    await page.goto(`${server.url}/settings/about`);
    await expect(page.getByTestId("about-primary-version")).toContainText(
      `서버 v${envBody.serverVersion}`,
    );
    await expect(page.getByTestId("about-privacy-policy-status")).toHaveText("미확인");
    await expect(page.getByTestId("about-help-section")).toContainText("app/SECURITY.md");
    await expect(
      page.getByTestId("settings-about-panel").locator('a[href^="http://"], a[href^="https://"]'),
    ).toHaveCount(0);

    await page.getByTestId("about-open-notices").click();
    await expect(page.getByTestId("about-notices-section")).toBeVisible();
    await expect(page.getByTestId("about-notice-state-badge")).toHaveText(
      `웹 빌드 v${CODEDEN_VERSION}`,
    );
    await page.getByTestId("about-notice-search").fill("react@19");
    await expect(page.getByTestId("about-notice-list")).toContainText("react@19.3.1");
    await page.getByTestId("about-notice-search").fill("serde");
    await expect(page.getByTestId("about-notice-list")).toContainText("serde@1.0.229");
    await page.getByTestId("about-notice-mode-raw").click();
    await expect(page.getByTestId("about-notices-raw")).toContainText("serde@1.0.229");

    await context.setOffline(true);
    await page.getByTestId("about-notice-search").fill("vite@8");
    await expect(page.getByTestId("about-notices-raw")).toContainText("vite@8.3.6");
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("about-open-notices")).toBeFocused();
    await expect(page.getByTestId("about-version-badge-server")).toHaveText("오프라인");
    await expect(page.getByTestId("about-version-row-server")).not.toContainText(
      envBody.serverVersion,
    );
    await expect(page.getByTestId("about-version-row-server")).not.toContainText("최신");
    await context.setOffline(false);

    const dropSetup = server.onPageRequest("/api/setup/status", () => LOST_CONNECTION);
    const dropEnv = server.onPageRequest("/.well-known/afdesk/environment", () => LOST_CONNECTION);
    await page.goto(`${server.url}/settings/about`);
    await expect(page.getByTestId("about-version-row-cli-af")).toContainText("확인 실패");
    await expect(
      page.getByTestId("about-versions-list").getByText("확인 실패").first(),
    ).toBeVisible();
    await expect(
      page.getByTestId("about-versions-list").locator('[data-slot="badge"]', { hasText: "최신" }),
    ).toHaveCount(0);
    dropEnv();
    dropSetup();

    const dropNotice = server.onPageRequest("/THIRD_PARTY_NOTICES.txt", () => ({
      status: 404,
      headers: { "content-type": "text/plain; charset=utf-8" },
      body: "Not found",
    }));
    await page.goto(`${server.url}/settings/about`);
    await page.getByTestId("about-open-notices").click();
    await expect(page.getByTestId("about-notice-missing-empty")).toBeVisible();
    await expect(page.getByTestId("about-notice-state-badge")).toHaveText("파일 없음");
    dropNotice();

    const mismatchNotice = server.onPageRequest("/THIRD_PARTY_NOTICES.txt", () => ({
      status: 200,
      headers: {
        "content-type": "text/plain; charset=utf-8",
        "x-nara-notice-version": "0.0.1-stale",
      },
      body: `${repoNotices}\n- stale-pkg@0.0.1 (MIT)\n`,
    }));
    await page.goto(`${server.url}/settings/about`);
    await page.getByTestId("about-open-notices").click();
    await expect(page.getByTestId("about-notice-state-badge")).toHaveText("버전 불일치");
    mismatchNotice();

    await page.goto(`${server.url}/settings/about`);
    await page.getByTestId("about-go-updates").click();
    await expect(page).toHaveURL(/\/settings\/updates$/);

    await page.goto(`${server.url}/settings/about`);
    await page.getByTestId("about-go-pairing").click();
    await expect(page.getByTestId("about-pairing-section")).toBeVisible();
    await expect(page.getByTestId("about-pairing-empty")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("about-go-pairing")).toBeFocused();
    await page.getByTestId("about-go-pairing").click();
    await page.getByTestId("about-pairing-open-settings").click();
    await expect(page).toHaveURL(/\/settings\/updates$/);

    await page.goto(`${server.url}/settings/about`);
    await page.getByTestId("about-go-setup").click();
    await expect(page.getByTestId("setup-close")).toBeVisible();
    await page.getByTestId("setup-close").click();
    await expect(page.getByTestId("about-go-setup")).toBeFocused();

    await page.getByTestId("about-go-privacy").click();
    await expect(page.getByTestId("privacy-policy-url-status")).toHaveText("미확인");
    await expect(page.getByTestId("settings-privacy-telemetry")).toContainText("app/SECURITY.md");
    await expect(
      page
        .getByTestId("settings-privacy-module")
        .locator('a[href^="http://"], a[href^="https://"]'),
    ).toHaveCount(0);
    await page.getByTestId("privacy-diagnostics-preview-toggle").click();
    await expect(page.getByTestId("privacy-diagnostics-json")).toBeVisible();
    await page.getByTestId("privacy-diagnostics-copy-btn").click();
    await expect(page.getByTestId("privacy-diagnostics-copy-confirm-bar")).toBeVisible();
    await page.getByTestId("privacy-diagnostics-copy-cancel").click();
    await expect(page.getByTestId("privacy-diagnostics-copy-status")).toContainText("취소");
    await page.getByTestId("privacy-go-about").click();
    await expect(page).toHaveURL(/\/settings\/about$/);

    await page.getByTestId("about-go-safety").click();
    await expect(page).toHaveURL(/\/incidents$/);

    expect(unexpectedMutations).toEqual([]);
    expect(externalRequests).toEqual([]);
  } finally {
    await context.close();
    await server.stop();
  }
});

import { expect, type Locator, type Page, test } from "@playwright/test";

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

test("e810 web shell v2: exact 360x740 & 390x844 2-tab geometry, short-viewport keyboard hide, and settings drawer", async ({
  page,
}) => {
  await authenticateAndCompleteSetup(page);

  await page.setViewportSize({ width: 360, height: 740 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/inbox`);

  const nav = page.getByTestId("mobile-bottom-nav");
  const pill = page.getByTestId("mobile-bottom-nav-pill");
  await expect(nav).toBeVisible();
  await expect(pill).toBeVisible();
  await expect(page.getByTestId("ambient-bar")).toHaveCount(0);
  await expect(page.getByTestId("ambient-footer")).toHaveCount(0);
  await expect(page.getByTestId("mobile-tab-settings")).toHaveCount(0);

  const navBox360 = await requireBox(nav, "mobile-bottom-nav@360");
  const pillBox360 = await requireBox(pill, "mobile-bottom-nav-pill@360");
  expect(Math.round(navBox360.x)).toBe(0);
  expect(Math.round(navBox360.y)).toBe(660);
  expect(Math.round(navBox360.width)).toBe(360);
  expect(Math.round(navBox360.height)).toBe(80);
  expect(Math.round(pillBox360.x)).toBe(14);
  expect(Math.round(pillBox360.y)).toBe(660);
  expect(Math.round(pillBox360.width)).toBe(332);
  expect(Math.round(pillBox360.height)).toBe(66);

  const slots360 = await pill.locator("> a, > button").evaluateAll((els) =>
    els.map((el) => {
      const r = el.getBoundingClientRect();
      return {
        testId: el.getAttribute("data-testid"),
        x: Math.round(r.x * 10) / 10,
        y: Math.round(r.y * 10) / 10,
        w: Math.round(r.width * 10) / 10,
        h: Math.round(r.height * 10) / 10,
        radius: getComputedStyle(el).borderRadius,
        ariaCurrent: el.getAttribute("aria-current"),
      };
    }),
  );
  expect(slots360.map((s) => s.testId)).toEqual(["mobile-tab-inbox", "mobile-tab-projects"]);
  expect(slots360.map((s) => [s.x, s.y, s.w, s.h])).toEqual([
    [20, 666, 160, 54],
    [180, 666, 160, 54],
  ]);
  expect(slots360[0]?.ariaCurrent).toBe("page");
  expect(slots360[0]?.radius).toBe("999px");
  const pillRadius = await pill.evaluate((el) => getComputedStyle(el).borderRadius);
  expect(pillRadius).toBe("999px");

  await page.setViewportSize({ width: 360, height: 520 });
  await expect(nav).toBeHidden();

  await page.setViewportSize({ width: 360, height: 740 });
  await expect(nav).toBeVisible();
  const menu = page.getByTestId("mobile-nav-button").first();
  const triggerBox = await requireBox(menu, "open drawer");
  expect(Math.min(triggerBox.width, triggerBox.height)).toBeGreaterThanOrEqual(44);
  await menu.click();
  const drawer = page.getByTestId("mobile-nav");
  await expect(drawer).toBeVisible();
  await expect(drawer).toHaveAttribute("data-e810-shell", "true");
  const searchBox = await requireBox(drawer.getByTestId("sidebar-search-btn"), "search");
  expect(Math.min(searchBox.width, searchBox.height)).toBeGreaterThanOrEqual(44);
  await expect(drawer.getByTestId("sidebar-settings-link")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(drawer).toBeHidden();

  await page.setViewportSize({ width: 390, height: 844 });
  await menu.click();
  await drawer.getByRole("link", { name: "내 봇과 그룹" }).click();
  await expect(page).toHaveURL(/\/bots$/);
  await expect(drawer).toBeHidden();
  await expect(page.getByTestId("mobile-tab-bots")).toHaveCount(0);
  await expect(pill).toBeVisible();

  const navBox390 = await requireBox(nav, "mobile-bottom-nav@390");
  const pillBox390 = await requireBox(pill, "mobile-bottom-nav-pill@390");
  expect(Math.round(navBox390.x)).toBe(0);
  expect(Math.round(navBox390.y)).toBe(764);
  expect(Math.round(navBox390.width)).toBe(390);
  expect(Math.round(navBox390.height)).toBe(80);
  expect(Math.round(pillBox390.x)).toBe(14);
  expect(Math.round(pillBox390.y)).toBe(764);
  expect(Math.round(pillBox390.width)).toBe(362);
  expect(Math.round(pillBox390.height)).toBe(66);

  const slots390 = await pill.locator("> a, > button").evaluateAll((els) =>
    els.map((el) => {
      const r = el.getBoundingClientRect();
      return {
        x: Math.round(r.x * 10) / 10,
        y: Math.round(r.y * 10) / 10,
        w: Math.round(r.width * 10) / 10,
        h: Math.round(r.height * 10) / 10,
        ariaCurrent: el.getAttribute("aria-current"),
      };
    }),
  );
  expect(slots390.map((s) => [s.x, s.y, s.w, s.h])).toEqual([
    [20, 770, 175, 54],
    [195, 770, 175, 54],
  ]);
  expect(slots390.map((s) => s.ariaCurrent)).toEqual([null, null]);
  await page.goBack();
  await expect(page.getByTestId("mobile-tab-inbox")).toHaveAttribute("aria-current", "page");

  await page.setViewportSize({ width: 360, height: 740 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/home`);
  const composer = page.locator("textarea").first();
  await expect(composer).toBeVisible();
  const homePill = await requireBox(pill, "pill@home360");
  const composerBox = await requireBox(composer, "composer@360");
  expect(composerBox.y + composerBox.height).toBeLessThanOrEqual(homePill.y + 1);

  await page.setViewportSize({ width: 360, height: 520 });
  await expect(nav).toBeHidden();
  await expect(composer).toBeVisible();
});

test("e810 web shell v2: 639/640/767/768px transitions preserve textarea DOM node, focus, draft, Korean IME, and mutually exclusive chrome", async ({
  page,
}) => {
  await authenticateAndCompleteSetup(page);
  await page.setViewportSize({ width: 768, height: 900 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/home`);

  const composer = page.locator("textarea").first();
  await expect(composer).toBeVisible();
  await composer.click();
  await composer.fill("한글 초안 유지 테스트");

  await page.evaluate(() => {
    const el = document.querySelector("textarea");
    if (!el) throw new Error("missing textarea");
    (window as unknown as { __e810Composer?: HTMLTextAreaElement }).__e810Composer = el;
    el.dispatchEvent(new CompositionEvent("compositionstart", { data: "ㅎ", bubbles: true }));
    el.dispatchEvent(new CompositionEvent("compositionupdate", { data: "한", bubbles: true }));
  });

  for (const width of [767, 640, 639, 640, 767, 768]) {
    await page.setViewportSize({ width, height: 900 });
    if (width < 768) {
      await expect(page.getByTestId("mobile-bottom-nav")).toHaveCount(1);
    } else {
      await expect(page.getByTestId("ambient-footer")).toHaveCount(1);
    }

    const state = await page.evaluate(() => {
      const current = document.querySelector("textarea");
      const saved = (window as unknown as { __e810Composer?: HTMLTextAreaElement }).__e810Composer;
      const footerCount = document.querySelectorAll('[data-testid="ambient-footer"]').length;
      const mobileNavCount = document.querySelectorAll('[data-testid="mobile-bottom-nav"]').length;
      const topBarCount = document.querySelectorAll('[data-testid="ambient-bar"]').length;
      return {
        sameNode: Boolean(current && saved && current === saved),
        focused: Boolean(current && document.activeElement === current),
        value: current?.value ?? "",
        footerCount,
        mobileNavCount,
        topBarCount,
      };
    });

    expect(state.sameNode, `textarea remounted at ${width}px`).toBe(true);
    expect(state.focused, `focus lost at ${width}px`).toBe(true);
    expect(state.value, `draft lost at ${width}px`).toBe("한글 초안 유지 테스트");
    expect(state.footerCount > 0 && state.mobileNavCount > 0).toBe(false);

    if (width < 768) {
      expect(state.footerCount).toBe(0);
      expect(state.topBarCount).toBe(0);
      expect(state.mobileNavCount).toBe(1);
    } else {
      expect(state.footerCount).toBe(1);
      expect(state.topBarCount).toBe(1);
      expect(state.mobileNavCount).toBe(0);
    }
  }

  await page.evaluate(() => {
    const el = document.querySelector("textarea");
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
    const input = box.locator("textarea.message-body");
    const submit = box.locator("[data-composer-submit]");
    await input.focus();
    await expect(box).toHaveCSS("outline-style", "solid");
    await expect(input).toHaveCSS("outline-style", "none");
    await expect(input).toHaveCSS("border-top-width", "0px");
    await expect(input).toHaveCSS("margin-bottom", "10px");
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
        await expect(input).toHaveValue(expected);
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
    await expect(input).toHaveValue("/초안 그대로 @");
    await expectNoShortcutButtons(box);
    await expect(submit).toHaveCSS("width", "44px");
    await expect(submit).toHaveCSS("height", "44px");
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
      [2, 65],
      [4, 100],
      [5, 125],
      [6, 130],
    ] as const) {
      await input.fill(Array(lines).fill("초안").join("\n"));
      await expect
        .poll(() =>
          input.evaluate((el) => Math.round(Number.parseFloat(getComputedStyle(el).height))),
        )
        .toBe(height);
      expect(await input.evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(lines > 5);
    }
    await expect(box.getByText("notes.txt", { exact: true })).toBeVisible();
    await page.screenshot({ path: test.info().outputPath("composer-390.png") });
  },
);

test("e810 web shell v2: 0 bottom tabs on phone conversation/session/update routes and all 6 desktop route titles", async ({
  page,
}) => {
  await authenticateAndCompleteSetup(page);
  const projectId = await ensureProject(page);
  const purpose = `Shell v2 ${"긴 대화 제목 ".repeat(18)}${Date.now()}`;
  const created = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
    projectId,
    role: "agent",
    provider: "codex",
    purpose,
    workKey: `task:e810-shell-v2-${Date.now()}`,
  });
  expect(created.status).toBe("started");

  const botCreated = await api<{ bot?: { botId?: string }; botId?: string }>(
    page,
    "POST",
    "/bots",
    {
      displayName: "Shell V2 Bot",
      role: "Reviewer",
      kind: "assistant",
      autonomyLevel: 1,
    },
  );
  const botId = botCreated.bot?.botId ?? botCreated.botId;
  expect(botId).toBeTruthy();

  const roomCreated = await api<{ roomId?: string; room?: { roomId?: string } }>(
    page,
    "POST",
    "/bots/rooms",
    {
      name: "Shell V2 Room",
      members: [botId],
      autoRun: false,
    },
  );
  const roomId = roomCreated.roomId ?? roomCreated.room?.roomId;
  expect(roomId).toBeTruthy();

  await page.setViewportSize({ width: 360, height: 740 });
  for (const hiddenRoute of [
    `/sessions/${created.sessionId}`,
    `/bots/${botId}`,
    `/bots?room=${roomId}`,
    "/settings/updates",
  ]) {
    await page.goto(`${env("CODEDEN_E2E_URL")}${hiddenRoute}`);
    await page.waitForLoadState("networkidle");
    await expect(
      page.getByTestId("mobile-bottom-nav"),
      `bottom nav must be absent on ${hiddenRoute}`,
    ).toHaveCount(0);
    await expect(
      page.getByTestId("ambient-footer"),
      `desktop footer must be absent on ${hiddenRoute}`,
    ).toHaveCount(0);
  }

  await page.goto(`${env("CODEDEN_E2E_URL")}/search`);
  await expect(page.getByTestId("mobile-bottom-nav-pill")).toBeVisible();
  const activeCountOnSearch = await page
    .locator('[data-testid="mobile-bottom-nav-pill"] [aria-current="page"]')
    .count();
  expect(activeCountOnSearch).toBe(0);

  await page.setViewportSize({ width: 1280, height: 800 });
  const expectedTitles: ReadonlyArray<readonly [string, string]> = [
    ["/channels", "연결·채널"],
    ["/reports", "사용량"],
    ["/incidents", "안전·진단"],
    ["/think", "생각 / 아이디어"],
    ["/agents", "에이전트 설정"],
    [`/sessions/${created.sessionId}`, purpose],
  ];

  for (const [path, expected] of expectedTitles) {
    await page.goto(`${env("CODEDEN_E2E_URL")}${path}`);
    await expect(page.getByTestId("ambient-route-title")).toHaveText(expected);
  }

  const sidebarBox = await requireBox(page.getByTestId("app-sidebar"), "sidebar@1280");
  expect(sidebarBox.width).toBeCloseTo(243.1875, 2);
  const title = page.getByTestId("ambient-route-title");
  await expect(title).toHaveAttribute("title", purpose);
  expect(await title.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true);
  const actions = page.getByTestId("ambient-actions");
  await actions.click();
  await page.getByTestId("ambient-estop-btn").click();
  const dialog = page.getByTestId("ambient-estop-dialog");
  await dialog.getByTestId("ambient-estop-confirm").click();
  await expect(dialog).toHaveCount(0);
  const status = page.getByTestId("ambient-estop-latched");
  try {
    await expect(status).toBeInViewport({ ratio: 1 });
    const badge = await requireBox(status, "active stop badge");
    const palette = await requireBox(page.getByTestId("ambient-palette-trigger"), "palette");
    expect(badge.x + badge.width).toBeLessThanOrEqual(palette.x);
  } finally {
    await actions.click();
    await page.getByTestId("ambient-estop-btn").click();
    await expect(dialog).toBeVisible();
    await expect(dialog.getByTestId("ambient-estop-step2")).toHaveCount(0);
    await page.getByTestId("ambient-estop-step1").click();
    await page.getByTestId("ambient-estop-step2").click();
    await expect(status).toBeHidden();
  }
});

touchTest(
  "phone and tablet navigation follows the viewport and preserves project history",
  async ({ page }) => {
    await authenticateAndCompleteSetup(page);
    const id = await ensureProject(page);
    await page.setViewportSize({ width: 768, height: 1024 });
    await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${id}`);
    const pill = page.getByTestId("mobile-bottom-nav-pill");
    const projects = page.getByTestId("mobile-tab-projects");
    const bots = page.getByTestId("mobile-tab-bots");
    await expect(pill.locator(">a,>button")).toHaveText(["확인", "프로젝트", "봇"]);
    await expect(projects).toHaveAttribute("aria-current", "page");
    await expect(page.getByTestId("ambient-footer")).toHaveCount(0);
    await bots.tap();
    await expect(page).toHaveURL(/\/bots$/);
    await expect(bots).toHaveAttribute("aria-current", "page");
    await page.setViewportSize({ width: 767, height: 1024 });
    await expect(pill.locator(">a,>button")).toHaveText(["확인", "프로젝트"]);
    await expect(pill.locator('[aria-current="page"]')).toHaveCount(0);
    await page.setViewportSize({ width: 1024, height: 768 });
    await expect(bots).toHaveAttribute("aria-current", "page");
    await expect(bots).toBeInViewport({ ratio: 1 });
    await page.goBack();
    await expect(projects).toHaveAttribute("aria-current", "page");
    await expect(projects).toHaveAttribute("href", `/projects/${id}`);
    await page.setViewportSize({ width: 1280, height: 800 });
    await expect(pill).toHaveCount(0);
    await expect(page.getByTestId("ambient-footer")).toHaveCount(1);
    await expect(page.getByTestId("ambient-bar")).toBeVisible();
  },
);

import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { type Browser, expect, type Page, test } from "@playwright/test";

/**
 * Phone and tablet smoke (§13): the main screens fit without horizontal scroll at 390x844,
 * 820x1180 and 1180x820 on a touch screen, the sidebar is a drawer (or a rail in landscape)
 * and the right panel opens as a sheet. Toasts keep clear of the composer at every size,
 * including a desktop window where the right panel and terminal drawer move it. On a phone
 * the Agents page's config files open at full width.
 */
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

async function projectId(page: Page): Promise<string> {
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

/** No page-level horizontal scroll. */
async function expectNoHorizontalScroll(page: Page, label: string) {
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - window.innerWidth,
  );
  expect(overflow, `${label} scrolls sideways`).toBeLessThanOrEqual(0);
}

const SIZES = [
  { name: "phone", viewport: { width: 390, height: 844 }, isMobile: true, nav: "drawer" },
  {
    name: "tablet portrait",
    viewport: { width: 820, height: 1180 },
    isMobile: false,
    nav: "drawer",
  },
  {
    name: "tablet landscape",
    viewport: { width: 1180, height: 820 },
    isMobile: false,
    nav: "rail",
  },
] as const;

async function openContext(browser: Browser, size: (typeof SIZES)[number]) {
  const context = await browser.newContext({
    viewport: size.viewport,
    isMobile: size.isMobile,
    hasTouch: true,
  });
  const page = await context.newPage();
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  return { context, page };
}

let project = "";
let sessionId = "";

test.beforeAll(async ({ browser }) => {
  const page = await browser.newPage();
  await api(page, "POST", "/setup/complete", {});
  project = await projectId(page);
  const started = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
    projectId: project,
    role: "agent",
    provider: "claude",
    purpose: "Mobile layout smoke",
    workKey: `task:e2e-mobile-layout-${Date.now()}`,
    text: "Say hello from the phone",
  });
  expect(started.status).toBe("started");
  sessionId = started.sessionId;
  await page.close();
});

for (const size of SIZES) {
  test(`main screens fit a ${size.name} (${size.viewport.width}x${size.viewport.height})`, async ({
    browser,
  }) => {
    const { context, page } = await openContext(browser, size);
    try {
      const screens: [string, string][] = [
        ["orchestrator", "/home"],
        ["session", `/sessions/${sessionId}`],
        ["inbox", "/inbox"],
        ["project home", `/projects/${project}`],
        ["automations", `/projects/${project}/automations`],
        ["agents", "/agents?tab=memory&project=global"],
        ["settings", "/settings/network"],
      ];
      for (const [label, path] of screens) {
        await page.goto(`${env("CODEDEN_E2E_URL")}${path}`);
        await page.locator("main").waitFor();
        await page.waitForTimeout(300);
        await expectNoHorizontalScroll(page, label);
      }

      // Navigation: a drawer from the menu button, or the rail expanding into it.
      await page.goto(`${env("CODEDEN_E2E_URL")}/inbox`);
      if (size.nav === "drawer") {
        await page.getByTestId("mobile-nav-button").click();
      } else {
        await expect(page.getByTestId("mobile-nav-button")).toHaveCount(0);
        await page.getByRole("button", { name: /^(Expand sidebar|사이드바 펼치기)$/ }).click();
      }
      const drawer = page.getByTestId("mobile-nav");
      await expect(drawer).toBeVisible();
      await expect(drawer.getByRole("link", { name: /^(Home|홈)$/ })).toHaveCount(0);
      await drawer.getByTestId("sidebar-schedules").click();
      await expect(drawer).toBeHidden();
      await expect(page).toHaveURL(/\/schedules$/);

      await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${sessionId}`);
      await page.getByRole("button", { name: /^(Toggle right panel|오른쪽 패널 토글)$/ }).click();
      const sheet = page.getByTestId("right-sheet");
      await expect(sheet).toBeVisible();
      const box = await sheet.boundingBox();
      if (size.name === "phone") expect(box?.width ?? 0).toBeCloseTo(size.viewport.width, 0);
      await sheet.getByRole("button", { name: "Close panel" }).click();
      await expect(sheet).toBeHidden();

      const sessionTools = page.locator(".message-tools").first();
      const sessionAdd = sessionTools.locator("button.message-attach");
      const sessionInputTools = sessionTools.getByRole("button", {
        name: /^(Input tools|입력 도구)$/,
      });
      await expect(sessionAdd).toHaveCount(1);
      await expect(sessionInputTools).toHaveCount(1);
      await expect(sessionInputTools).toHaveAttribute("aria-haspopup", "menu");
      for (const name of [/^(Toggle right panel|오른쪽 패널 토글)$/, /^(Input tools|입력 도구)$/]) {
        const btnBox = await page.getByRole("button", { name }).boundingBox();
        expect(
          Math.min(btnBox?.width ?? 0, btnBox?.height ?? 0),
          String(name),
        ).toBeGreaterThanOrEqual(43.5);
      }
      await sessionInputTools.click();
      const sessionMenu = page.getByRole("menu");
      await expect(sessionMenu).toBeVisible();
      const sessionAttachItem = sessionMenu.getByRole("menuitem", {
        name: /^(Attach files|파일 첨부)$/,
      });
      await expect(sessionAttachItem).toBeVisible();
      await expect(sessionAttachItem).toBeEnabled();
      await expect(sessionMenu.locator('[data-composer-picker="context"]')).toBeVisible();
      await page.keyboard.press("Escape");
      await expect(sessionMenu).toBeHidden();
      if (size.nav === "drawer") {
        await page.getByTestId("mobile-nav-button").click();
        const projectAction = page
          .getByTestId("mobile-nav")
          .getByTestId(`sidebar-project-new-task-${project}`);
        await expect(projectAction).toBeVisible();
        const opacity = await projectAction.evaluate(
          (el) => getComputedStyle(el.parentElement as Element).opacity,
        );
        expect(opacity).toBe("1");
      }
    } finally {
      await context.close();
    }
  });
}

for (const viewport of [
  { width: 360, height: 740 },
  { width: 390, height: 844 },
]) {
  test(`right panel keeps the active tab visible at ${viewport.width}px by touch and keyboard`, async ({
    browser,
  }) => {
    const context = await browser.newContext({ viewport, isMobile: true, hasTouch: true });
    try {
      const page = await context.newPage();
      await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
      await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${sessionId}`);
      await page
        .getByRole("button", { name: /^(더보기|More)$/ })
        .first()
        .tap();
      await page.getByRole("menuitem", { name: /세션 세부 정보|Session details/ }).tap();

      const sheet = page.getByTestId("right-sheet");
      const tabs = sheet.getByRole("tablist").first();
      const close = sheet.getByRole("button", { name: "Close panel" });
      const details = /^(세부 정보|Details)$/;
      const expectVisible = async (name: RegExp) => {
        const active = tabs.getByRole("tab", { name, selected: true });
        await expect(active.getByText(name)).toBeInViewport({ ratio: 1 });
        await expect(close).toBeInViewport({ ratio: 1 });
        await close.tap({ trial: true });
        await expectNoHorizontalScroll(page, `right panel ${name}`);
      };

      await expectVisible(details);
      const issues = /^(이슈 · PR|Issue \/ PR)$/;
      for (const name of [issues, /^(브라우저|Browser)$/, /^(폴더|Files)$/, /^(변경|Diff)$/]) {
        await tabs.getByRole("tab", { name }).tap();
        await expectVisible(name);
      }
      await tabs.getByRole("tab", { name: issues }).focus();
      await page.keyboard.press("Tab");
      await expect(tabs.getByRole("tab", { name: details })).toBeFocused();
      await page.keyboard.press("Enter");
      await expectVisible(details);
      await close.tap();
      await expect(sheet).toBeHidden();
    } finally {
      await context.close();
    }
  });
}

test("the Agents page's files get the whole screen on a phone", async ({ browser }) => {
  const phone = SIZES[0];
  // A user skill, so the Skills tab has a row with an on/off switch.
  const skill = join(env("CODEDEN_E2E_USER_HOME"), ".claude", "skills", "phone-check");
  mkdirSync(skill, { recursive: true });
  writeFileSync(
    join(skill, "SKILL.md"),
    "---\nname: phone-check\ndescription: Used by the phone layout test\n---\n\nSay hi.\n",
  );
  const { context, page } = await openContext(browser, phone);
  try {
    const agents = (tab: string) =>
      page.goto(`${env("CODEDEN_E2E_URL")}/agents?tab=${tab}&project=global`);
    // Memory, Skills and Subagents share one list + editor view. On a phone the list comes
    // first, and picking a file opens it in the list's place.
    await agents("memory");
    const row = page.locator('[data-config-path$="CLAUDE.md"]').first();
    const editor = page.getByTestId("config-file-editor");
    await row.tap();
    await expect(editor.locator(".cm-content")).toContainText("Keep answers short.");
    await expect(row).toBeHidden();
    const box = (await editor.boundingBox()) ?? { x: 0, y: 0, width: 0, height: 0 };
    // Most of the 390 px screen, not the sliver left beside a fixed-width file list.
    expect(box.width, `editor is ${box.width} px wide`).toBeGreaterThanOrEqual(
      phone.viewport.width * 0.8,
    );
    const editorRight = box.x + box.width;
    for (const name of ["Back to files", "Revert", /^Delete /, "Review & save"]) {
      const button = (await editor.getByRole("button", { name }).boundingBox()) ?? box;
      const right = button.x + button.width;
      expect(right, `${name} ends at ${right}, the editor at ${editorRight}`).toBeLessThanOrEqual(
        editorRight + 0.5,
      );
      expect(Math.min(button.width, button.height), `${name}`).toBeGreaterThanOrEqual(43.5);
    }
    // The whole path shows, not cut off.
    const path = editor.locator("code").first();
    await expect(path).toHaveText(/CLAUDE\.md$/);
    expect(await path.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBe(true);
    // Back, from the keyboard, returns to the list.
    await editor.getByRole("button", { name: "Back to files" }).focus();
    await page.keyboard.press("Enter");
    await expect(row).toBeVisible();
    await expect(editor).toBeHidden();

    await agents("skills");
    const skillRow = page.locator('[data-config-path$="phone-check/SKILL.md"]').first();
    await expect(skillRow).toBeVisible();
    await expectNoHorizontalScroll(page, "agents skills");
    await skillRow.tap();
    await expect(editor.locator(".cm-content")).toContainText("Say hi.");
    await editor.getByRole("button", { name: "Back to files" }).tap();
    await expect(skillRow).toBeVisible();

    // MCP servers and Hooks are single lists: they fit without scrolling sideways.
    for (const tab of ["mcp", "hooks"]) {
      await agents(tab);
      await page.locator("main").waitFor();
      await page.waitForTimeout(300);
      await expectNoHorizontalScroll(page, `agents ${tab}`);
    }
  } finally {
    await context.close();
    rmSync(skill, { recursive: true, force: true });
  }
});

type Box = { x: number; y: number; width: number; height: number };

/** The area two boxes share, in px² (0 when they are apart). */
function overlapArea(a: Box, b: Box): number {
  const w = Math.min(a.x + a.width, b.x + b.width) - Math.max(a.x, b.x);
  const h = Math.min(a.y + a.height, b.y + b.height) - Math.max(a.y, b.y);
  return w > 0 && h > 0 ? w * h : 0;
}

async function permissionToggle(page: Page) {
  const trigger = page.getByRole("button", { name: /^(Permissions|권한)$/ });
  const inputTools = page
    .locator(".message-tools")
    .getByRole("button", { name: /^(Input tools|입력 도구)$/ });
  await expect(page.locator(".message-more")).toHaveCount(0);
  await expect
    .poll(async () => (await trigger.isVisible()) || (await inputTools.isVisible()))
    .toBe(true);
  if (!(await trigger.isVisible()) && (await inputTools.isVisible())) {
    await inputTools.click();
    await page.getByRole("menuitemcheckbox", { name: /^(More|더보기)$/, checked: false }).click();
    await expect(trigger).toBeVisible();
  }
  const supervised = /^(Supervised|승인 후 실행)(?:\s|$)/;
  const target = supervised.test(((await trigger.textContent()) ?? "").trim())
    ? /^(Auto|자동)(?:\s|$)/
    : supervised;
  const item = page.getByTestId("permissions-menu").getByRole("menuitem", { name: target });
  return { trigger, item };
}

for (const size of SIZES) {
  test(`toasts leave the composer clear on a ${size.name}`, async ({ browser }) => {
    const { context, page } = await openContext(browser, size);
    try {
      await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${sessionId}`);
      const message = page.getByLabel(/^(Message|메시지)$/);
      await message.fill("First line\nSecond line\nThird line\nFourth line");
      const { trigger, item } = await permissionToggle(page);
      await trigger.tap();
      await item.tap();
      const toast = page.locator("[data-sonner-toast]").first();
      await expect(toast).toBeVisible();
      await page.waitForTimeout(600);
      const composer = await message.locator("xpath=..").boundingBox();
      const toastBox = await toast.boundingBox();
      expect(composer, "composer box").not.toBeNull();
      expect(toastBox, "toast box").not.toBeNull();
      expect(
        overlapArea(composer as Box, toastBox as Box),
        `toast ${JSON.stringify(toastBox)} covers the composer ${JSON.stringify(composer)}`,
      ).toBe(0);
    } finally {
      await context.close();
    }
  });
}

test("toasts follow the composer as the panel and terminal move it on a desktop", async ({
  browser,
}) => {
  const viewport = { width: 1600, height: 900 };
  const context = await browser.newContext({ viewport });
  const page = await context.newPage();
  try {
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${sessionId}`);
    const composer = page.getByLabel(/^(Message|메시지)$/).locator("xpath=..");
    await composer.waitFor();
    const toast = page.locator('[data-sonner-toast][data-removed="false"]');
    const expectToast = async (where: "in the corner" | "above the composer") => {
      const { trigger, item } = await permissionToggle(page);
      await trigger.click();
      await item.click();
      await expect(toast).toHaveCount(1);
      await expect
        .poll(async () => {
          const c = await composer.boundingBox();
          const t = await toast.boundingBox();
          if (!c || !t) return "missing";
          const bottom = t.y + t.height;
          const gap = c.y - bottom;
          if (overlapArea(c, t) === 0 && Math.abs(bottom - (viewport.height - 24)) <= 1) {
            return "in the corner";
          }
          if (overlapArea(c, t) === 0 && gap >= 0 && gap <= 12) return "above the composer";
          return `toast ${JSON.stringify(t)}, composer ${JSON.stringify(c)}`;
        })
        .toBe(where);
    };
    const panel = page.getByRole("button", { name: /^(Toggle right panel|오른쪽 패널 토글)$/ });
    const at = async () => (await composer.boundingBox()) ?? { x: 0, y: 0, width: 0, height: 0 };
    const start = await at();

    await expectToast("in the corner");
    await panel.click();
    await expect.poll(async () => (await at()).x).toBeGreaterThan(start.x + 100);
    await expectToast("above the composer");
    await panel.click();
    await expect.poll(async () => (await at()).x).toBe(start.x);
    await expectToast("in the corner");
    expect((await at()).width, "the composer kept its size").toBe(start.width);
  } finally {
    await context.close();
  }
});

test("the app can be added to a home screen", async ({ page }) => {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await expect(page.locator('link[rel="manifest"]')).toHaveAttribute(
    "href",
    "/manifest.webmanifest",
  );
  await expect(page.locator('meta[name="apple-mobile-web-app-capable"]')).toHaveAttribute(
    "content",
    "yes",
  );
  // Fetched without the cookie, as browsers do for manifests and icons.
  const manifest = await fetch(`${env("CODEDEN_E2E_URL")}/manifest.webmanifest`);
  expect(manifest.ok).toBe(true);
  const body = (await manifest.json()) as {
    display: string;
    icons: { src: string; purpose: string }[];
  };
  expect(body.display).toBe("standalone");
  expect(body.icons.filter((i) => i.purpose === "maskable")).toHaveLength(2);
  for (const icon of body.icons) {
    const res = await fetch(`${env("CODEDEN_E2E_URL")}${icon.src}`);
    expect(res.headers.get("content-type")).toBe("image/png");
  }
});

test("wide and touch transitions keep navigation, sheets, links, follow-up drafts, and unclipped touch targets (#852)", async ({
  browser,
}) => {
  const context = await browser.newContext({
    viewport: { width: 1280, height: 800 },
    isMobile: false,
    hasTouch: true,
  });
  const page = await context.newPage();
  try {
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${sessionId}`);

    const replyBox = page.getByLabel(/^(Message|메시지)$/);
    await replyBox.fill("c46-session-draft-852");
    await replyBox.focus();

    for (const [label, viewport] of [
      ["wide 1280x800", { width: 1280, height: 800 }],
      ["phone 390x844", { width: 390, height: 844 }],
      ["phone keyboard 390x520", { width: 390, height: 520 }],
      ["compact 360x740", { width: 360, height: 740 }],
      ["wide return 1280x800", { width: 1280, height: 800 }],
    ] as const) {
      await page.setViewportSize(viewport);
      await page.waitForTimeout(150);
      await expect(page).toHaveURL(new RegExp(`/sessions/${sessionId}$`));
      await expect(replyBox).toHaveValue("c46-session-draft-852");
      expect(await replyBox.evaluate((el) => document.activeElement === el), label).toBe(true);
      await expectNoHorizontalScroll(page, label);
    }

    await page.goto(`${env("CODEDEN_E2E_URL")}/inbox`);
    await expect(page).toHaveURL(/\/inbox$/);
    await page.goBack();
    await expect(page).toHaveURL(new RegExp(`/sessions/${sessionId}$`));
    await expect(page.getByLabel(/^(Message|메시지)$/)).toHaveValue("c46-session-draft-852");

    const detailTab = await context.newPage();
    await detailTab.goto(`${env("CODEDEN_E2E_URL")}/sessions/${sessionId}`);
    await expect(detailTab).toHaveURL(new RegExp(`/sessions/${sessionId}$`));
    await expect(detailTab.getByLabel(/^(Message|메시지)$/)).toHaveValue("");
    await detailTab.close();
  } finally {
    await context.close();
  }

  const touchContext = await browser.newContext({
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
  });
  const touchPage = await touchContext.newPage();
  try {
    await touchPage.goto(env("CODEDEN_E2E_LAUNCH_URL"));

    for (const viewport of [
      { width: 390, height: 844 },
      { width: 360, height: 740 },
    ]) {
      await touchPage.setViewportSize(viewport);
      await touchPage.goto(`${env("CODEDEN_E2E_URL")}/projects/${project}`);
      await touchPage.locator("main").waitFor();
      await touchPage.waitForTimeout(250);
      await expectNoHorizontalScroll(touchPage, `project ${viewport.width}x${viewport.height}`);
      const headerAudit = await touchPage.evaluate(() => {
        const vw = window.innerWidth;
        const buttons = [
          ...document.querySelectorAll(
            'header[data-slot="page-header"] a, header[data-slot="page-header"] button',
          ),
        ]
          .map((el) => {
            const r = el.getBoundingClientRect();
            return {
              text: el.textContent?.trim() ?? "",
              width: r.width,
              height: r.height,
              right: r.right,
            };
          })
          .filter((item) => item.width > 0 && item.height > 0);
        return {
          count: buttons.length,
          clipped: buttons.filter((item) => item.right > vw + 0.5),
          under44: buttons.filter((item) => Math.min(item.width, item.height) < 43.5),
        };
      });
      expect(headerAudit.count, `project header controls at ${viewport.width}`).toBeGreaterThan(0);
      expect(headerAudit.clipped, `project header clipped at ${viewport.width}`).toEqual([]);
      expect(headerAudit.under44, `project header under 44px at ${viewport.width}`).toEqual([]);
    }

    await touchPage.setViewportSize({ width: 360, height: 740 });
    await touchPage.goto(`${env("CODEDEN_E2E_URL")}/projects/${project}/new`);
    await expect(touchPage.getByTestId("new-session-starters-panel")).toBeVisible();
    await expect(touchPage.getByTestId("starter-card-guide")).toBeVisible();
    await expect(touchPage.getByTestId("starter-expand-mobile")).toBeVisible();

    const clearance = await touchPage.evaluate(() => {
      const composer = document.querySelector("fieldset[aria-label]")?.getBoundingClientRect();
      const textarea = document
        .querySelector('[data-testid="new-session"] textarea')
        ?.getBoundingClientRect();
      const guide = document
        .querySelector('[data-testid="starter-card-guide"]')
        ?.getBoundingClientRect();
      const expandEl = document.querySelector('[data-testid="starter-expand-mobile"]');
      expandEl?.scrollIntoView({ block: "nearest" });
      const expand = expandEl?.getBoundingClientRect();
      const scroller = document.querySelector('[data-testid="new-session"] > div.overflow-y-auto');
      if (scroller) scroller.scrollTop = scroller.scrollHeight;
      const lastItem = scroller?.firstElementChild?.lastElementChild?.getBoundingClientRect();
      const composerAfter = document.querySelector("fieldset[aria-label]")?.getBoundingClientRect();
      return {
        composerTop: composer?.top ?? 0,
        textareaHeight: textarea?.height ?? 0,
        guideBottom: guide?.bottom ?? 0,
        expandBottom: expand?.bottom ?? 0,
        lastItemBottom: lastItem?.bottom ?? 0,
        composerAfterTop: composerAfter?.top ?? 0,
      };
    });
    expect(clearance.composerTop).toBeGreaterThan(0);
    expect(clearance.textareaHeight).toBeGreaterThanOrEqual(43.5);
    expect(clearance.guideBottom).toBeGreaterThan(0);
    expect(clearance.guideBottom).toBeLessThanOrEqual(clearance.composerTop + 1);
    expect(clearance.expandBottom).toBeGreaterThan(0);
    expect(clearance.composerAfterTop).toBeGreaterThan(0);
    expect(clearance.expandBottom).toBeLessThanOrEqual(clearance.composerAfterTop + 1);
    expect(clearance.lastItemBottom).toBeGreaterThan(0);
    expect(clearance.lastItemBottom).toBeLessThanOrEqual(clearance.composerAfterTop + 1);

    const utilityPreservation = await touchPage.evaluate(() => {
      const host = document.createElement("div");
      host.style.position = "fixed";
      host.style.left = "-9999px";
      const wideBtn = document.createElement("button");
      wideBtn.type = "button";
      wideBtn.setAttribute("data-slot", "button");
      wideBtn.className = "min-w-36";
      wideBtn.textContent = "Ok";
      const hintBtn = document.createElement("button");
      hintBtn.type = "button";
      hintBtn.setAttribute("data-testid", "info-hint");
      hintBtn.className = "inline-flex size-4 items-center justify-center";
      host.append(wideBtn, hintBtn);
      document.body.append(host);
      const wideMinWidth = Number.parseFloat(getComputedStyle(wideBtn).minWidth);
      const hintRect = hintBtn.getBoundingClientRect();
      host.remove();
      return { wideMinWidth, hintWidth: hintRect.width, hintHeight: hintRect.height };
    });
    expect(utilityPreservation.wideMinWidth).toBeGreaterThanOrEqual(143.5);
    expect(utilityPreservation.hintWidth).toBeLessThanOrEqual(20);
    expect(utilityPreservation.hintHeight).toBeLessThanOrEqual(20);
  } finally {
    await touchContext.close();
  }
});

test("the full guide card and opened instructions fit above the composer at 360x740", async ({
  browser,
}) => {
  const context = await browser.newContext({
    viewport: { width: 360, height: 740 },
    isMobile: true,
    hasTouch: true,
  });
  try {
    const page = await context.newPage();
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    const { settings } = await api<{ settings: { appearance: { language: string } } }>(
      page,
      "GET",
      "/snapshot",
    );
    try {
      for (const [language, title] of [
        ["en", "See how it works"],
        ["ko", "사용법 보기"],
      ] as const) {
        await api(page, "PATCH", "/settings", { appearance: { language } });
        await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${project}/new`);
        const card = page.getByTestId("starter-card-guide");
        await expect(card).toContainText(title);
        await page.evaluate(() => document.fonts.ready);
        await expect(card).toBeInViewport({ ratio: 1 });
        await card.tap();
        await expect(page.getByTestId("new-session-guide")).toBeInViewport({ ratio: 1 });
        await page.getByTestId("starter-guide-close").tap();
        await expect(card).toHaveAttribute("aria-expanded", "false");
      }
    } finally {
      await api(page, "PATCH", "/settings", {
        appearance: { language: settings.appearance.language },
      });
    }
  } finally {
    await context.close();
  }
});

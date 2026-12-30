import { mkdirSync } from "node:fs";
import { join } from "node:path";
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

async function ensureProject(page: Page): Promise<{ id: string; name: string }> {
  const repo = env("CODEDEN_E2E_REPO");
  const snap = await api<{ projects: { id: string; name: string; path: string }[] }>(
    page,
    "GET",
    "/snapshot",
  );
  const norm = (p: string) => p.replaceAll("\\", "/").toLowerCase();
  const found = snap.projects.find((p) => norm(p.path) === norm(repo));
  if (found) return { id: found.id, name: found.name };
  const created = await api<{ project: { id: string; name: string } }>(page, "POST", "/projects", {
    source: { type: "local", path: repo },
  });
  return { id: created.project.id, name: created.project.name };
}

function parseRgba(color: string): [number, number, number, number] {
  const match = color.match(/rgba?\((\d+),\s*(\d+),\s*(\d+)(?:,\s*([\d.]+))?\)/);
  if (!match) throw new Error(`unexpected color format: ${color}`);
  return [Number(match[1]), Number(match[2]), Number(match[3]), match[4] ? Number(match[4]) : 1];
}

function isNeutral(color: string): boolean {
  const [r, g, b] = parseRgba(color);
  return Math.max(r, g, b) - Math.min(r, g, b) <= 6;
}

function compositeOver(fg: string, bg: string): string {
  const [fr, fgC, fb, fa] = parseRgba(fg);
  const [br, bgC, bb] = parseRgba(bg);
  const r = Math.round(fr * fa + br * (1 - fa));
  const g = Math.round(fgC * fa + bgC * (1 - fa));
  const b = Math.round(fb * fa + bb * (1 - fa));
  return `rgb(${r}, ${g}, ${b})`;
}

function luminance([r, g, b]: [number, number, number, number]): number {
  const channel = (value: number) => {
    const s = value / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
}

function contrastRatio(fg: string, bg: string): number {
  const l1 = luminance(parseRgba(fg));
  const l2 = luminance(parseRgba(bg));
  const lighter = Math.max(l1, l2);
  const darker = Math.min(l1, l2);
  return (lighter + 0.05) / (darker + 0.05);
}

function saveShotPath(filename: string, fallback: (name: string) => string): string {
  const dir = process.env.NARA_SCREENSHOT_DIR;
  if (dir) {
    mkdirSync(dir, { recursive: true });
    return join(dir, filename);
  }
  return fallback(filename);
}

async function measureHeader(page: Page, expectedTitle: string) {
  return page.evaluate((title) => {
    const chatHeaders = Array.from(document.querySelectorAll('[data-chat-header="true"]'));
    const routeTitles = Array.from(
      document.querySelectorAll('[data-testid="ambient-route-title"]'),
    );
    const topHeader = chatHeaders[0] as HTMLElement | undefined;
    if (!topHeader) throw new Error("missing chat header");

    const titleNodes = Array.from(topHeader.querySelectorAll("h1")).filter((el) =>
      (el.textContent ?? "").includes(title),
    );
    const buttons = Array.from(topHeader.querySelectorAll("button"))
      .map((button) => {
        const rect = button.getBoundingClientRect();
        const style = getComputedStyle(button);
        const padLeft = Number.parseFloat(style.paddingLeft) || 0;
        const padRight = Number.parseFloat(style.paddingRight) || 0;
        const icon = button.querySelector("svg");
        const iconRect = icon?.getBoundingClientRect();
        const effectivePad =
          padLeft > 0 || padRight > 0
            ? Math.min(padLeft, padRight)
            : iconRect && iconRect.width > 0
              ? (rect.width - iconRect.width) / 2
              : 0;
        return {
          label: button.getAttribute("aria-label") || button.textContent?.trim() || "",
          left: rect.left,
          right: rect.right,
          width: rect.width,
          height: rect.height,
          effectivePad,
        };
      })
      .filter((item) => item.width > 0 && item.height > 0)
      .sort((a, b) => a.left - b.left);

    let overlap = false;
    for (let i = 1; i < buttons.length; i += 1) {
      const prev = buttons[i - 1];
      const next = buttons[i];
      if (prev && next && prev.right > next.left + 0.5) overlap = true;
    }

    const headerRect = topHeader.getBoundingClientRect();
    const titleEl = titleNodes[0];
    const titleRect = titleEl?.getBoundingClientRect();
    const titleFontSize = titleEl
      ? Number.parseFloat(getComputedStyle(titleEl).fontSize) || 14
      : 14;
    const estopBadge = topHeader.querySelector('[data-testid="ambient-estop-latched"]');
    const estopBadgeRect = estopBadge?.getBoundingClientRect();

    return {
      chatHeaderCount: chatHeaders.length,
      routeTitleCount: routeTitles.length,
      titleCount: titleNodes.length,
      overflowX: document.documentElement.scrollWidth - window.innerWidth,
      overlap,
      buttons,
      headerRect: {
        top: headerRect.top,
        bottom: headerRect.bottom,
        height: headerRect.height,
      },
      titleRect: titleRect
        ? {
            top: titleRect.top,
            bottom: titleRect.bottom,
            left: titleRect.left,
            width: titleRect.width,
          }
        : null,
      titleFontSize,
      estopBadgeWidth: estopBadgeRect?.width ?? 0,
    };
  }, expectedTitle);
}

test("nara shell and single-row chat header across 320, 390, 1024, 1440", async ({
  page,
}, info) => {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
  await page.evaluate(() => {
    localStorage.clear();
  });

  const project = await ensureProject(page);
  await api(page, "POST", `/orchestration/projects/${project.id}/pm`, {});
  const longTitle = "저장할 때 앱이 죽는 원인을 찾아 줘 — 긴 제목 줄임과 겹침 검증";
  const created = await api<{ sessionId: string }>(page, "POST", "/sessions", {
    projectId: project.id,
    role: "agent",
    provider: "codex",
    purpose: longTitle,
    workKey: `task:nara-shell-header-${Date.now()}`,
  });

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${project.id}`);
  await expect(page.getByTestId("project-tabs")).toBeVisible();
  await expect(page.locator('[data-chat-header="true"]')).toBeVisible();
  await expect(page.getByTestId("ambient-bar")).toHaveCount(1);
  await expect(page.getByTestId("project-title-menu")).toHaveCount(1);
  await expect(page.getByTestId("project-more-btn")).toHaveCount(1);
  await expect(page.locator("[data-opens-stop-all]")).toHaveCount(1);
  await page.getByTestId("project-title-menu").click();
  await expect(page.getByTestId("project-title-menu-list")).toBeVisible();
  await page.evaluate(
    () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))),
  );
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("project-title-menu-list")).toHaveCount(0);

  const readProjectTabsOffset = async () => {
    const tabsBox = await page.getByTestId("project-tabs").boundingBox();
    if (!tabsBox) return null;
    const alertBar = page.locator('[data-part="host-resources-bar"]').first();
    const alertHeight = (await alertBar.isVisible())
      ? ((await alertBar.boundingBox())?.height ?? 0)
      : 0;
    return Math.round((tabsBox.y - alertHeight) * 100) / 100;
  };
  const chatTabsY = await readProjectTabsOffset();

  await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${project.id}?tab=work`);
  await expect(page.getByTestId("project-tabs")).toBeVisible();
  await expect(page.getByTestId("ambient-bar")).toHaveCount(1);
  await expect(page.getByTestId("project-title-menu")).toHaveCount(1);
  await expect(page.getByTestId("project-more-btn")).toHaveCount(1);
  await expect(page.locator("[data-opens-stop-all]")).toHaveCount(1);
  const workTabsY = await readProjectTabsOffset();
  expect(chatTabsY).not.toBeNull();
  expect(chatTabsY ?? 0).toBeGreaterThan(0);
  expect(workTabsY).not.toBeNull();
  expect(workTabsY ?? 0).toBeGreaterThan(0);
  expect(chatTabsY).toBe(workTabsY);

  await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/nonexistent-session-id`);
  await expect(page.getByText("세션을 찾을 수 없습니다.", { exact: true })).toBeVisible();
  await expect(page.getByTestId("ambient-bar")).toHaveCount(0);

  await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${created.sessionId}`);
  const header = page.locator('[data-chat-header="true"]');
  await expect(header).toBeVisible();
  await expect(page.getByTestId("ambient-bar")).toHaveCount(1);
  await expect(page.locator("[data-opens-stop-all]")).toHaveCount(1);

  for (const width of [320, 390, 1024, 1440] as const) {
    await page.setViewportSize({ width, height: 844 });
    await expect(header).toBeVisible();
    if (width <= 700) {
      await expect(page.getByTestId("app-sidebar")).toHaveCount(0);
      await expect(header.getByTestId("mobile-nav-button")).toBeVisible();
    } else {
      await expect(header.getByTestId("mobile-nav-button")).toHaveCount(0);
    }
    await page.evaluate(
      () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))),
    );
    const metrics = await measureHeader(page, longTitle);

    expect(metrics.chatHeaderCount, `single header at ${width}px`).toBe(1);
    expect(metrics.routeTitleCount, `no duplicate ambient title at ${width}px`).toBe(0);
    expect(metrics.titleCount, `single title in header at ${width}px`).toBe(1);
    expect(metrics.overflowX, `zero horizontal overflow at ${width}px`).toBeLessThanOrEqual(0);
    expect(metrics.overlap, `no button overlap at ${width}px`).toBe(false);
    if (!metrics.titleRect) throw new Error(`missing header title at ${width}px`);
    if (width <= 700) {
      const minChars = width >= 390 ? 8 : 5;
      expect(metrics.titleRect.width).toBeGreaterThanOrEqual(minChars * metrics.titleFontSize);
      expect(metrics.titleRect.top).toBeGreaterThanOrEqual(metrics.headerRect.top);
      expect(metrics.titleRect.bottom).toBeLessThanOrEqual(metrics.headerRect.bottom);
      expect(metrics.headerRect.height).toBeLessThanOrEqual(60);
      const titleButton = header.getByRole("button").filter({ has: page.locator("h1") });
      await expect(titleButton).toHaveAttribute("aria-expanded", "false");
      for (const theme of ["dark", "light"] as const) {
        await page.evaluate((nextTheme) => {
          document.documentElement.classList.toggle("dark", nextTheme === "dark");
          document.documentElement.setAttribute("data-theme", nextTheme);
        }, theme);
        await page.screenshot({
          path: saveShotPath(`nara-chat-header-${width}-${theme}.png`, (n) => info.outputPath(n)),
        });
      }

      if (width === 390) {
        await titleButton.click();
        const sheet = page.getByRole("dialog", { name: "Session panel" });
        await expect(sheet).toBeVisible();
        await sheet.getByRole("button", { name: "뒤로" }).click();
        await expect(sheet).toBeHidden();
        await expect(titleButton).toHaveAttribute("aria-expanded", "false");
      }
    } else {
      const name = header.getByText(project.name, { exact: true });
      await expect(name).toBeVisible();
      expect((await name.boundingBox())!.width).toBeGreaterThanOrEqual(32);
    }
    for (const button of metrics.buttons) {
      expect(
        button.effectivePad,
        `button padding >= 8px (${button.label}) at ${width}px`,
      ).toBeGreaterThanOrEqual(7.5);
      if (width < 768) {
        expect(
          button.height,
          `phone touch height >= 44px (${button.label}) at ${width}px`,
        ).toBeGreaterThanOrEqual(44);
      }
    }
  }

  await page.setViewportSize({ width: 1440, height: 900 });
  const hoverTarget = page.locator('[data-testid="app-sidebar"] a[href="/search"]');
  const selectedLink = page.locator(`[data-testid="sidebar-project-task-${created.sessionId}"]`);

  for (const theme of ["light", "dark"] as const) {
    await page.evaluate((nextTheme) => {
      document.documentElement.classList.toggle("dark", nextTheme === "dark");
      document.documentElement.setAttribute("data-theme", nextTheme);
    }, theme);

    await hoverTarget.hover();
    await page.waitForTimeout(200);

    const palette = await page.evaluate((sessionId) => {
      const main = document.querySelector("main");
      const sidebar = document.querySelector('[data-testid="app-sidebar"]');
      const link = document.querySelector(`[data-testid="sidebar-project-task-${sessionId}"]`);
      const row = link?.closest("[data-sidebar-row]") as HTMLElement | null;
      const hover = document.querySelector('[data-testid="app-sidebar"] a[href="/search"]');
      if (!main || !sidebar || !link || !row || !hover) {
        throw new Error("missing shell elements");
      }
      return {
        mainBg: getComputedStyle(main).backgroundColor,
        sidebarBg: getComputedStyle(sidebar).backgroundColor,
        selectedBg: getComputedStyle(row).backgroundColor,
        selectedFg: getComputedStyle(link).color,
        hoverBg: getComputedStyle(hover).backgroundColor,
        hoverFg: getComputedStyle(hover).color,
      };
    }, created.sessionId);

    expect(isNeutral(palette.mainBg), `${theme} mainBg neutral`).toBe(true);
    expect(isNeutral(palette.sidebarBg), `${theme} sidebarBg neutral`).toBe(true);
    expect(isNeutral(palette.selectedBg), `${theme} selectedBg neutral`).toBe(true);
    expect(isNeutral(palette.hoverBg), `${theme} hoverBg neutral`).toBe(true);

    const hoverAlpha = parseRgba(palette.hoverBg)[3];
    const selectedAlpha = parseRgba(palette.selectedBg)[3];
    expect(hoverAlpha, `${theme} hover tint visible`).toBeGreaterThan(0);
    expect(selectedAlpha, `${theme} selected stronger than hover`).toBeGreaterThan(hoverAlpha);
    expect(
      contrastRatio(palette.selectedFg, compositeOver(palette.selectedBg, palette.sidebarBg)),
      `${theme} selected contrast`,
    ).toBeGreaterThanOrEqual(4.5);
    expect(
      contrastRatio(palette.hoverFg, compositeOver(palette.hoverBg, palette.sidebarBg)),
      `${theme} hover contrast`,
    ).toBeGreaterThanOrEqual(4.5);

    await page.keyboard.press("Tab");
    await hoverTarget.focus();
    const rowFocus = await hoverTarget.evaluate((el) => {
      const style = getComputedStyle(el);
      return {
        style: style.outlineStyle,
        width: Number.parseFloat(style.outlineWidth),
        offset: Number.parseFloat(style.outlineOffset),
        color: style.outlineColor,
      };
    });
    expect(rowFocus.style).toBe("solid");
    expect(rowFocus.width).toBeGreaterThan(0);
    expect(rowFocus.width).toBeLessThanOrEqual(2);
    expect(rowFocus.offset).toBeLessThan(0);
    expect(isNeutral(rowFocus.color), `${theme} focus outline neutral`).toBe(true);

    await selectedLink.focus();
    const childFocus = await selectedLink.evaluate((el) => {
      const row = el.closest("[data-sidebar-row]");
      return {
        linkOutlineStyle: getComputedStyle(el).outlineStyle,
        rowOutlineStyle: row ? getComputedStyle(row).outlineStyle : null,
        rowOutlineOffset: row ? Number.parseFloat(getComputedStyle(row).outlineOffset) : 0,
        rowOutlineColor: row ? getComputedStyle(row).outlineColor : "",
      };
    });
    expect(childFocus.linkOutlineStyle).toBe("none");
    expect(childFocus.rowOutlineStyle).toBe("solid");
    expect(childFocus.rowOutlineOffset).toBeLessThan(0);
    expect(isNeutral(childFocus.rowOutlineColor), `${theme} child row focus neutral`).toBe(true);

    await page.screenshot({
      path: saveShotPath(`nara-shell-1440-${theme}.png`, (n) => info.outputPath(n)),
    });
  }

  await header.getByTestId("ambient-actions").click();
  await expect(page.getByTestId("ambient-connection-menu")).toBeVisible();
  await expect(page.getByTestId("ambient-palette-trigger")).toBeVisible();
  await expect(page.getByTestId("ambient-estop-btn")).toBeVisible();
  await page.evaluate(
    () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))),
  );
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("ambient-connection-menu")).toHaveCount(0);

  await header.getByTestId("ambient-actions").click();
  await page.getByTestId("ambient-estop-btn").click();
  const estopDialog = page.getByTestId("ambient-estop-dialog");
  await expect(estopDialog).toBeVisible();
  await estopDialog.getByTestId("ambient-estop-confirm").click();
  await expect(header.getByTestId("ambient-estop-latched")).toBeVisible();

  for (const width of [320, 390] as const) {
    await page.setViewportSize({ width, height: 844 });
    await expect(page.getByTestId("app-sidebar")).toHaveCount(0);
    await expect(header.getByTestId("mobile-nav-button")).toBeVisible();
    await page.evaluate(
      () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))),
    );
    const estopMetrics = await measureHeader(page, longTitle);
    const minChars = width >= 390 ? 8 : 5;
    expect(estopMetrics.overflowX, `estop overflow at ${width}px`).toBeLessThanOrEqual(0);
    expect(estopMetrics.overlap, `estop button overlap at ${width}px`).toBe(false);
    expect(
      estopMetrics.estopBadgeWidth,
      `estop icon-only badge compact at ${width}px`,
    ).toBeLessThanOrEqual(36);
    expect(
      estopMetrics.titleRect?.width ?? 0,
      `estop title width >= ${minChars} chars at ${width}px`,
    ).toBeGreaterThanOrEqual(minChars * estopMetrics.titleFontSize);
    await page.screenshot({
      path: saveShotPath(`nara-chat-header-estop-${width}-dark.png`, (n) => info.outputPath(n)),
    });
  }

  await header.getByTestId("ambient-actions").click();
  await page.getByTestId("ambient-estop-btn").click();
  await page.getByTestId("ambient-estop-step1").click();
  await page.getByTestId("ambient-estop-step2").click();
  await expect(header.getByTestId("ambient-estop-latched")).toHaveCount(0);

  await page.setViewportSize({ width: 1440, height: 900 });
  const panelToggle = header.getByRole("button", {
    name: /^(Toggle right panel|오른쪽 패널 토글)$/,
  });
  await expect(panelToggle).toHaveCount(1);
  const before = await panelToggle.getAttribute("aria-expanded");
  await panelToggle.click();
  await expect(panelToggle).toHaveAttribute("aria-expanded", before === "true" ? "false" : "true");
  await panelToggle.click();

  const heartbeat = page.waitForResponse((res) => res.url().endsWith("/health") && res.ok());
  await page.evaluate(() => window.dispatchEvent(new Event("online")));
  await (await heartbeat).finished();
  await page.context().setOffline(true);
  await expect(page.getByTestId("host-disconnect-banner")).toContainText("연결이 끊겼어요");
  await expect(header.locator("h1")).toContainText(longTitle);
  const banner = page.getByTestId("host-disconnect-banner");
  for (const width of [320, 1440]) {
    await page.setViewportSize({ width, height: 844 });
    for (const part of [
      banner,
      banner.getByText("연결이 끊겼어요"),
      banner.getByTestId("host-disconnect-last"),
      banner.getByRole("button", { name: "다시 연결" }),
    ]) {
      await expect(part).toBeInViewport({ ratio: 1 });
      expect(await part.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
    }
  }
  const shortSizes = [
    { width: 320, height: 480, keyboard: false },
    { width: 360, height: 360, keyboard: true },
    { width: 500, height: 288, keyboard: false },
    { width: 568, height: 320, keyboard: false },
    { width: 667, height: 200, keyboard: true },
    { width: 667, height: 320, keyboard: false },
    { width: 1024, height: 300, keyboard: false },
  ] as const;
  const input = page.locator(".message-body");
  const attach = page.locator(".message-attach");
  const send = page.locator("[data-composer-submit]");
  const assertBannerAndComposerInView = async (
    label: string,
    targetBanner: typeof banner,
    targetHeader: ReturnType<Page["locator"]>,
    size: { width: number; height: number },
    theme: "light" | "dark",
  ) => {
    const bannerBox = await targetBanner.boundingBox();
    const headerBox = await targetHeader.boundingBox();
    expect(
      bannerBox,
      `${label} banner box at ${size.width}x${size.height} ${theme}`,
    ).not.toBeNull();
    expect(
      headerBox,
      `${label} header box at ${size.width}x${size.height} ${theme}`,
    ).not.toBeNull();
    if (bannerBox && headerBox) {
      expect(
        bannerBox.y,
        `${label} banner top at ${size.width}x${size.height} ${theme}`,
      ).toBeGreaterThanOrEqual(-0.5);
      expect(
        bannerBox.y + bannerBox.height,
        `${label} banner bottom <= header top at ${size.width}x${size.height} ${theme}`,
      ).toBeLessThanOrEqual(headerBox.y + 0.5);
      const bannerText = targetBanner.locator("div > span").first();
      const textBox = await bannerText.boundingBox();
      expect(
        textBox,
        `${label} banner text box at ${size.width}x${size.height} ${theme}`,
      ).not.toBeNull();
      if (textBox) {
        expect(textBox.y, `${label} banner text top`).toBeGreaterThanOrEqual(bannerBox.y - 0.5);
        expect(textBox.y + textBox.height, `${label} banner text bottom`).toBeLessThanOrEqual(
          bannerBox.y + bannerBox.height + 0.5,
        );
      }
      expect(
        await bannerText.evaluate((el) => el.scrollHeight - el.clientHeight),
        `${label} banner text height overflow at ${size.width}x${size.height} ${theme}`,
      ).toBeLessThanOrEqual(1);
    }
    for (const [name, locator] of [
      ["input", input],
      ["attach", attach],
      ["send", send],
    ] as const) {
      const box = await locator.boundingBox();
      expect(box, `${label} ${name} box at ${size.width}x${size.height} ${theme}`).not.toBeNull();
      if (box) {
        expect(
          box.y,
          `${label} ${name} top at ${size.width}x${size.height} ${theme}`,
        ).toBeGreaterThanOrEqual(-0.5);
        expect(
          box.y + box.height,
          `${label} ${name} bottom at ${size.width}x${size.height} ${theme}`,
        ).toBeLessThanOrEqual(size.height + 0.5);
      }
    }
    if (size.height <= 380) {
      const htmlOverscrollY = await page.evaluate(
        () => getComputedStyle(document.documentElement).overscrollBehaviorY,
      );
      expect(htmlOverscrollY, `${label} html overscroll-y at ${size.width}x${size.height}`).toBe(
        "none",
      );
    }
    expect(
      await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth),
      `${label} overflowX at ${size.width}x${size.height} ${theme}`,
    ).toBeLessThanOrEqual(0);
  };

  const setVv = async (vvHeight: number | null) => {
    await page.evaluate((nextHeight: number | null) => {
      const win = window as unknown as {
        __e2eVvOrig?: PropertyDescriptor;
        __e2eVv?: {
          height: number;
          offsetTop: number;
          pageTop: number;
          dispatchEvent: (event: Event) => boolean;
        };
      };
      if (nextHeight === null) {
        if (win.__e2eVv) {
          win.__e2eVv.height = window.innerHeight;
          win.__e2eVv.offsetTop = 0;
          win.__e2eVv.pageTop = 0;
          win.__e2eVv.dispatchEvent(new Event("resize"));
        }
        if (win.__e2eVvOrig) {
          Object.defineProperty(window, "visualViewport", win.__e2eVvOrig);
        } else {
          delete (window as unknown as { visualViewport?: unknown }).visualViewport;
        }
        delete win.__e2eVv;
        delete win.__e2eVvOrig;
        window.dispatchEvent(new Event("resize"));
        return;
      }
      if (!win.__e2eVvOrig) {
        win.__e2eVvOrig = Object.getOwnPropertyDescriptor(window, "visualViewport");
      }
      const target = new EventTarget();
      const vv = {
        width: window.innerWidth,
        height: nextHeight,
        offsetLeft: 0,
        offsetTop: 0,
        pageLeft: 0,
        pageTop: 0,
        scale: 1,
        addEventListener: target.addEventListener.bind(target),
        removeEventListener: target.removeEventListener.bind(target),
        dispatchEvent: target.dispatchEvent.bind(target),
      };
      win.__e2eVv = vv;
      Object.defineProperty(window, "visualViewport", {
        configurable: true,
        get: () => vv,
      });
      vv.dispatchEvent(new Event("resize"));
      window.dispatchEvent(new Event("resize"));
    }, vvHeight);
  };

  const setSizeWithOptionalKeyboard = async (size: {
    width: number;
    height: number;
    keyboard: boolean;
  }) => {
    const shell = page.locator('[data-e810-shell="true"]');
    await setVv(null);
    if (size.keyboard) {
      await page.setViewportSize({
        width: size.width,
        height: size.width < 540 ? 640 : 375,
      });
      await setVv(size.height);
      await expect(shell).toHaveAttribute("data-keyboard-open", "true");
    } else {
      await page.setViewportSize({ width: size.width, height: size.height });
    }
    await page.evaluate(
      () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))),
    );
  };

  for (const theme of ["light", "dark"] as const) {
    await page.evaluate((nextTheme) => {
      document.documentElement.classList.toggle("dark", nextTheme === "dark");
      document.documentElement.setAttribute("data-theme", nextTheme);
    }, theme);
    for (const size of shortSizes) {
      await setSizeWithOptionalKeyboard(size);
      await assertBannerAndComposerInView("offline", banner, header, size, theme);
    }
  }
  await setVv(null);
  await page.setViewportSize({ width: 1440, height: 900 });
  const recoveryHeartbeat = page.waitForResponse(
    (res) => res.url().endsWith("/health") && res.ok(),
  );
  await page.context().setOffline(false);
  await page.evaluate(() => window.dispatchEvent(new Event("online")));
  await (await recoveryHeartbeat).finished();
  await expect(banner).toHaveCount(0);

  const draftText = "재인증 초안 보존 확인";
  let sendAttempts = 0;
  await page.route(`**/api/sessions/${created.sessionId}/messages`, async (route) => {
    if (route.request().method() === "POST") {
      sendAttempts += 1;
      await route.fulfill({
        status: 403,
        contentType: "text/plain; charset=UTF-8",
        body: "Forbidden host",
      });
      return;
    }
    await route.continue();
  });

  await input.click();
  await page.keyboard.type(draftText);
  await send.click();
  await expect(banner).toHaveAttribute("data-state", "reauth-required");
  await expect(banner).toContainText("만료");
  await expect(banner.getByTestId("host-disconnect-retry")).toHaveCount(0);
  await expect(banner.locator(".animate-spin")).toHaveCount(0);
  await expect(page.locator("[data-sonner-toast]")).toHaveCount(0);
  await page.waitForTimeout(300);
  expect(sendAttempts, "reauth-required must not auto-retry sends").toBe(1);
  expect(
    await input.evaluate((el) =>
      el instanceof HTMLTextAreaElement || el instanceof HTMLInputElement
        ? el.value
        : (el.getAttribute("data-serialized-value") ?? el.textContent ?? ""),
    ),
  ).toContain(draftText);

  for (const theme of ["light", "dark"] as const) {
    await page.evaluate((nextTheme) => {
      document.documentElement.classList.toggle("dark", nextTheme === "dark");
      document.documentElement.setAttribute("data-theme", nextTheme);
    }, theme);
    for (const size of [
      { width: 667, height: 200, keyboard: true },
      { width: 1024, height: 300, keyboard: false },
    ] as const) {
      await setSizeWithOptionalKeyboard(size);
      await assertBannerAndComposerInView("reauth-session", banner, header, size, theme);
    }
  }
  await setVv(null);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.locator('[data-testid="app-sidebar"] a[href="/new"]').click();
  const startRoot = page.getByTestId("role-chat-start");
  const starters = page.getByTestId("role-chat-starters");
  const startHeader = page
    .getByTestId("new-session-projectless-page")
    .locator('[data-chat-header="true"]');
  await expect(startRoot).toBeVisible();
  await expect(banner).toHaveAttribute("data-state", "reauth-required");
  await expect(page.locator("[data-sonner-toast]")).toHaveCount(0);

  for (const size of [
    { width: 667, height: 200, keyboard: true },
    { width: 1024, height: 300, keyboard: false },
  ] as const) {
    await setSizeWithOptionalKeyboard(size);
    const startersHeight = await starters.evaluate((el) => el.clientHeight);
    expect(
      startersHeight,
      `starters clientHeight at ${size.width}x${size.height}`,
    ).toBeGreaterThanOrEqual(44);
    const firstStarter = starters.locator("button").first();
    if ((await firstStarter.count()) > 0) {
      await firstStarter.click({ trial: true });
    }
    await assertBannerAndComposerInView("reauth-new", banner, startHeader, size, "dark");
  }
  await setVv(null);
  expect(sendAttempts, "navigating to /new must not auto-send").toBe(1);
  await page.unroute(`**/api/sessions/${created.sessionId}/messages`);
  await page.setViewportSize({ width: 1440, height: 900 });
});

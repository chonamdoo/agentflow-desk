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
    const projectButton = topHeader.querySelector('[data-testid="project-title-menu"]');
    const projectBtnRect = projectButton?.getBoundingClientRect();
    const projectText =
      projectButton?.querySelector('[data-project-name="true"]') ??
      projectButton?.querySelector("span");
    const projectRect = projectText?.getBoundingClientRect();
    const projectStatus = projectButton?.querySelector(".chat-head-project-status");
    const projectStatusRect = projectStatus?.getBoundingClientRect();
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
      projectBtnRect: projectBtnRect
        ? {
            top: projectBtnRect.top,
            bottom: projectBtnRect.bottom,
            right: projectBtnRect.right,
            height: projectBtnRect.height,
          }
        : null,
      projectTextRect: projectRect
        ? {
            top: projectRect.top,
            bottom: projectRect.bottom,
            width: projectRect.width,
          }
        : null,
      projectStatusWidth: projectStatusRect?.width ?? 0,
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
  const chatTabsBox = await page.getByTestId("project-tabs").boundingBox();

  await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${project.id}?tab=work`);
  await expect(page.getByTestId("project-tabs")).toBeVisible();
  await expect(page.getByTestId("ambient-bar")).toHaveCount(1);
  await expect(page.getByTestId("project-title-menu")).toHaveCount(1);
  await expect(page.getByTestId("project-more-btn")).toHaveCount(1);
  await expect(page.locator("[data-opens-stop-all]")).toHaveCount(1);
  const workTabsBox = await page.getByTestId("project-tabs").boundingBox();
  expect(chatTabsBox?.y).toBe(workTabsBox?.y);

  await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/nonexistent-session-id`);
  await expect(page.getByTestId("ambient-bar")).toHaveCount(1);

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
    expect(
      metrics.projectTextRect?.width ?? 0,
      `project name >= 4 chars at ${width}px`,
    ).toBeGreaterThanOrEqual(32);

    if (!metrics.titleRect || !metrics.projectBtnRect || !metrics.projectTextRect) {
      throw new Error(`missing header geometry at ${width}px`);
    }

    if (width <= 700) {
      const minChars = width >= 390 ? 8 : 5;
      expect(
        metrics.titleRect.width,
        `phone title width >= ${minChars} chars at ${width}px`,
      ).toBeGreaterThanOrEqual(minChars * metrics.titleFontSize);
      expect(
        metrics.titleRect.bottom,
        `title sits above project line at ${width}px`,
      ).toBeLessThanOrEqual(metrics.projectTextRect.top + 1);
      expect(metrics.titleRect.top, `title inside header top at ${width}px`).toBeGreaterThanOrEqual(
        metrics.headerRect.top - 0.5,
      );
      expect(
        metrics.projectTextRect.bottom,
        `project line inside header bottom at ${width}px`,
      ).toBeLessThanOrEqual(metrics.headerRect.bottom + 0.5);
      expect(metrics.headerRect.height, `single bar height kept at ${width}px`).toBeLessThanOrEqual(
        60,
      );
      expect(
        metrics.projectBtnRect.height,
        `stacked project trigger height >= 44px at ${width}px`,
      ).toBeGreaterThanOrEqual(44);
      expect(
        metrics.projectStatusWidth,
        `status shown on second line at ${width}px`,
      ).toBeGreaterThan(0);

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
        await header.getByTestId("project-title-menu").click();
        await expect(page.getByTestId("project-title-menu-list")).toBeVisible();
        await page.evaluate(
          () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))),
        );
        await page.keyboard.press("Escape");
        await expect(page.getByTestId("project-title-menu-list")).toHaveCount(0);
      }
    } else {
      expect(
        metrics.projectBtnRect.right,
        `wide project switcher sits beside title at ${width}px`,
      ).toBeLessThanOrEqual(metrics.titleRect.left + 12);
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
  const hoverTarget = page.locator('[data-testid="app-sidebar"] a[href="/channels"]');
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
      const hover = document.querySelector('[data-testid="app-sidebar"] a[href="/channels"]');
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

  await header.getByTestId("project-title-menu").click();
  await expect(page.getByTestId("project-title-menu-list")).toBeVisible();
  await page.evaluate(
    () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))),
  );
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("project-title-menu-list")).toHaveCount(0);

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

  await page.context().setOffline(true);
  await expect(page.getByTestId("host-disconnect-banner")).toContainText("연결이 끊겼어요");
  await expect(header.locator("h1")).toContainText(longTitle);
  await page.setViewportSize({ width: 320, height: 844 });
  const clippedWidth = await page
    .getByTestId("host-disconnect-banner")
    .getByText("연결이 끊겼어요")
    .evaluate((el) => el.scrollWidth - el.clientWidth);
  expect(clippedWidth).toBeLessThanOrEqual(0);
  await page.context().setOffline(false);
});

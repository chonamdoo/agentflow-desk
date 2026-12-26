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

test("nara shell and single-row chat header across 320, 390, 1024, 1440", async ({ page }) => {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
  await page.evaluate(() => {
    localStorage.clear();
  });

  const project = await ensureProject(page);
  const longTitle = "저장할 때 앱이 죽는 원인을 찾아 줘 — 긴 제목 줄임과 겹침 검증";
  const created = await api<{ sessionId: string }>(page, "POST", "/sessions", {
    projectId: project.id,
    role: "agent",
    provider: "codex",
    purpose: longTitle,
    workKey: `task:nara-shell-header-${Date.now()}`,
  });

  await page.goto(`${env("CODEDEN_E2E_URL")}/sessions/${created.sessionId}`);
  const header = page.locator('[data-chat-header="true"]');
  await expect(header).toBeVisible();

  for (const width of [320, 390, 1024, 1440] as const) {
    await page.setViewportSize({ width, height: 844 });
    await expect(header).toBeVisible();

    const metrics = await page.evaluate((expectedTitle) => {
      const chatHeaders = Array.from(document.querySelectorAll('[data-chat-header="true"]'));
      const routeTitles = Array.from(
        document.querySelectorAll('[data-testid="ambient-route-title"]'),
      );
      const topHeader = chatHeaders[0] as HTMLElement | undefined;
      if (!topHeader) throw new Error("missing chat header");

      const titleNodes = Array.from(topHeader.querySelectorAll("h1")).filter((el) =>
        (el.textContent ?? "").includes(expectedTitle),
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
      };
    }, longTitle);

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
  await page.evaluate(() => {
    document.documentElement.classList.remove("dark");
    document.documentElement.setAttribute("data-theme", "light");
  });

  const lightColors = await page.evaluate((sessionId) => {
    const main = document.querySelector("main");
    const sidebar = document.querySelector('[data-testid="app-sidebar"]');
    const selectedLink = document.querySelector(
      `[data-testid="sidebar-project-task-${sessionId}"]`,
    );
    const selectedRow = selectedLink?.closest("[data-session-id]") as HTMLElement | null;
    if (!main || !sidebar || !selectedLink || !selectedRow) {
      throw new Error("missing shell elements in light mode");
    }
    return {
      mainBg: getComputedStyle(main).backgroundColor,
      sidebarBg: getComputedStyle(sidebar).backgroundColor,
      selectedBg: getComputedStyle(selectedRow).backgroundColor,
      selectedFg: getComputedStyle(selectedLink).color,
    };
  }, created.sessionId);

  expect(lightColors.mainBg).toBe("rgb(255, 255, 255)");
  expect(lightColors.sidebarBg).toBe("rgb(246, 246, 247)");
  expect(lightColors.selectedBg).toBe("rgba(0, 0, 0, 0.08)");
  expect(
    contrastRatio(
      lightColors.selectedFg,
      compositeOver(lightColors.selectedBg, lightColors.sidebarBg),
    ),
  ).toBeGreaterThanOrEqual(4.5);

  const hoverTarget = page.locator('[data-testid="app-sidebar"] a[href="/channels"]');
  await hoverTarget.hover();
  await page.waitForTimeout(200);
  const lightHoverBg = await hoverTarget.evaluate((el) => getComputedStyle(el).backgroundColor);
  const [lhr, lhg, lhb, lha] = parseRgba(lightHoverBg);
  expect([lhr, lhg, lhb]).toEqual([0, 0, 0]);
  expect(lha).toBeCloseTo(0.045, 2);

  await page.evaluate(() => {
    document.documentElement.classList.add("dark");
    document.documentElement.setAttribute("data-theme", "dark");
  });

  const darkColors = await page.evaluate((sessionId) => {
    const main = document.querySelector("main");
    const sidebar = document.querySelector('[data-testid="app-sidebar"]');
    const selectedLink = document.querySelector(
      `[data-testid="sidebar-project-task-${sessionId}"]`,
    );
    const selectedRow = selectedLink?.closest("[data-session-id]") as HTMLElement | null;
    if (!main || !sidebar || !selectedLink || !selectedRow) {
      throw new Error("missing shell elements in dark mode");
    }
    return {
      mainBg: getComputedStyle(main).backgroundColor,
      sidebarBg: getComputedStyle(sidebar).backgroundColor,
      selectedBg: getComputedStyle(selectedRow).backgroundColor,
      selectedFg: getComputedStyle(selectedLink).color,
    };
  }, created.sessionId);

  expect(darkColors.mainBg).toBe("rgb(13, 13, 14)");
  expect(darkColors.sidebarBg).toBe("rgb(13, 13, 14)");
  expect(darkColors.selectedBg).toBe("rgba(255, 255, 255, 0.1)");
  expect(
    contrastRatio(
      darkColors.selectedFg,
      compositeOver(darkColors.selectedBg, darkColors.sidebarBg),
    ),
  ).toBeGreaterThanOrEqual(4.5);

  await hoverTarget.hover();
  await page.waitForTimeout(200);
  const darkHoverBg = await hoverTarget.evaluate((el) => getComputedStyle(el).backgroundColor);
  const [dhr, dhg, dhb, dha] = parseRgba(darkHoverBg);
  expect([dhr, dhg, dhb]).toEqual([255, 255, 255]);
  expect(dha).toBeCloseTo(0.06, 2);

  await page.keyboard.press("Tab");
  await hoverTarget.focus();
  const focusOutline = await hoverTarget.evaluate((el) => {
    const style = getComputedStyle(el);
    return {
      width: Number.parseFloat(style.outlineWidth),
      offset: Number.parseFloat(style.outlineOffset),
      color: style.outlineColor,
      fg3: getComputedStyle(document.documentElement).getPropertyValue("--fg3").trim(),
    };
  });
  expect(focusOutline.width).toBeGreaterThanOrEqual(1);
  expect(focusOutline.width).toBeLessThanOrEqual(1.5);
  expect(focusOutline.offset).toBe(-focusOutline.width);
  expect(focusOutline.color).toBe("rgb(162, 162, 168)");

  await header.getByTestId("project-title-menu").click();
  await expect(page.getByTestId("project-title-menu-list")).toBeVisible();
  await page.evaluate(
    () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))),
  );
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("project-title-menu-list")).toHaveCount(0);

  const panelToggle = header.getByRole("button", {
    name: /^(Toggle right panel|오른쪽 패널 토글)$/,
  });
  if ((await panelToggle.count()) > 0) {
    const before = await panelToggle.getAttribute("aria-expanded");
    await panelToggle.click();
    await expect(panelToggle).toHaveAttribute(
      "aria-expanded",
      before === "true" ? "false" : "true",
    );
    await panelToggle.click();
  }

  await header.getByTestId("ambient-actions").click();
  await expect(page.getByTestId("ambient-connection-menu")).toBeVisible();
  await expect(page.getByTestId("ambient-palette-trigger")).toBeVisible();
  await expect(page.getByTestId("ambient-estop-btn")).toBeVisible();
  await page.evaluate(
    () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))),
  );
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("project-title-menu-list")).toHaveCount(0);

  await page.context().setOffline(true);
  await expect(page.getByTestId("host-disconnect-banner")).toBeVisible();
  await expect(header.locator("h1")).toContainText(longTitle);
  await page.context().setOffline(false);
});

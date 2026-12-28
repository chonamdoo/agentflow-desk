import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";

function shotPath(filename: string): string | null {
  const dir = process.env.NARA_SCREENSHOT_DIR;
  if (!dir) return null;
  mkdirSync(dir, { recursive: true });
  return join(dir, filename);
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

test("project screen follows Nara order, opens chat, reaches More lock confirm, and avoids horizontal overflow at 320 and 1440", async ({
  page,
}, info) => {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
  await api(page, "PATCH", "/settings", { appearance: { language: "ko" } });
  await page.evaluate(() => {
    localStorage.setItem("codeden.locale", JSON.stringify({ state: { lang: "ko" }, version: 0 }));
    localStorage.removeItem("codeden.layout");
  });

  const project = await ensureProject(page);
  await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${project.id}?tab=work`);
  await expect(page.getByTestId("project-work-view")).toBeVisible();

  const header = page.locator('[data-project-header="true"]');
  await expect(header).toHaveCount(1);
  await expect(header.getByTestId("af-hold-button-cancel-trigger")).toHaveCount(0);
  await expect(page.getByTestId("project-work-section-tabs")).toHaveCount(0);

  const sectionOrder = await page.evaluate(() => {
    const ids = [
      "project-section-pm",
      "project-section-conversations",
      "project-section-work",
      "project-section-assets",
      "project-section-more",
    ];
    return ids.map((id) => {
      const el = document.querySelector(`[data-testid="${id}"]`);
      return el ? Math.round(el.getBoundingClientRect().top) : -1;
    });
  });
  expect(sectionOrder.every((top) => top >= 0)).toBe(true);
  for (let i = 1; i < sectionOrder.length; i += 1) {
    const prev = sectionOrder[i - 1] ?? 0;
    const next = sectionOrder[i] ?? 0;
    expect(next).toBeGreaterThanOrEqual(prev);
  }

  const scrollArea = page.getByTestId("project-work-scroll");
  for (const width of [320, 390, 768, 1024, 1440] as const) {
    await page.setViewportSize({ width, height: width === 1440 ? 900 : 844 });
    await expect(header).toBeVisible();
    await expect(scrollArea).toBeVisible();
    await page.evaluate(
      () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))),
    );
    const metrics = await page.evaluate((projectName) => {
      const headers = Array.from(document.querySelectorAll('[data-project-header="true"]'));
      const topHeader = headers[0] as HTMLElement | undefined;
      const scrollEl = document.querySelector(
        '[data-testid="project-work-scroll"]',
      ) as HTMLElement | null;
      const nameMatches = topHeader
        ? Array.from(topHeader.querySelectorAll('[data-project-name="true"]')).filter(
            (el) => (el.textContent ?? "").trim() === projectName,
          )
        : [];
      const headerButtons = topHeader
        ? Array.from(topHeader.querySelectorAll("button, a"))
            .map((el) => {
              const r = el.getBoundingClientRect();
              return {
                label: el.getAttribute("aria-label") || el.textContent?.trim() || "",
                width: r.width,
                height: r.height,
              };
            })
            .filter((b) => b.width > 0 && b.height > 0)
        : [];
      const cardActions = Array.from(
        document.querySelectorAll(
          '[data-testid="af-action-edit-workflows"], [data-testid="af-action-new-task"]',
        ),
      )
        .map((el) => {
          const r = el.getBoundingClientRect();
          return { id: el.getAttribute("data-testid") || "", height: r.height };
        })
        .filter((b) => b.height > 0);
      return {
        headerCount: headers.length,
        nameCount: nameMatches.length,
        headerHeight: topHeader ? Math.round(topHeader.getBoundingClientRect().height) : 0,
        headerOverflowX: topHeader ? topHeader.scrollWidth - topHeader.clientWidth : -1,
        scrollOverflowX: scrollEl ? scrollEl.scrollWidth - scrollEl.clientWidth : -1,
        headerButtons,
        cardActions,
      };
    }, project.name);

    expect(metrics.headerCount, `single header at ${width}px`).toBe(1);
    expect(metrics.nameCount, `single repo title at ${width}px`).toBe(1);
    expect(metrics.headerOverflowX, `header overflow at ${width}px`).toBeLessThanOrEqual(1);
    expect(metrics.scrollOverflowX, `work scroll overflow at ${width}px`).toBeLessThanOrEqual(1);
    const titleWidth = await header.locator('[data-project-name="true"]').boundingBox();
    expect(titleWidth?.width ?? 0, `project title readable at ${width}px`).toBeGreaterThanOrEqual(
      width <= 320 ? 52 : 64,
    );
    if (width < 768) {
      for (const btn of metrics.headerButtons) {
        expect(
          btn.height,
          `phone header touch height (${btn.label}) at ${width}px`,
        ).toBeGreaterThanOrEqual(44);
      }
      for (const act of metrics.cardActions) {
        expect(
          act.height,
          `phone card action touch height (${act.id}) at ${width}px`,
        ).toBeGreaterThanOrEqual(44);
      }
    }

    const themes =
      width === 320 || width === 1440 ? (["dark", "light"] as const) : (["dark"] as const);
    for (const theme of themes) {
      const path = shotPath(`project-nara-${width}-${theme}.png`);
      if (!path) continue;
      await page.evaluate((nextTheme) => {
        document.documentElement.classList.toggle("dark", nextTheme === "dark");
        document.documentElement.setAttribute("data-theme", nextTheme);
      }, theme);
      await page.evaluate(
        () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))),
      );
      await page.screenshot({ path, animations: "disabled" });
    }
    const rowMetrics = {
      width,
      headerHeight: metrics.headerHeight,
      headerOverflowX: metrics.headerOverflowX,
      scrollOverflowX: metrics.scrollOverflowX,
      minHeaderButtonHeight: Math.round(Math.min(...metrics.headerButtons.map((b) => b.height))),
      minCardActionHeight:
        metrics.cardActions.length > 0
          ? Math.round(Math.min(...metrics.cardActions.map((a) => a.height)))
          : null,
    };
    console.log(`[nara-3330-metrics] ${JSON.stringify(rowMetrics)}`);
    await info.attach(`metrics-${width}`, {
      contentType: "application/json",
      body: JSON.stringify(rowMetrics),
    });
  }

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.evaluate(() => {
    document.documentElement.classList.add("dark");
    document.documentElement.setAttribute("data-theme", "dark");
  });
  await page.getByTestId("project-open-pm-chat").click();
  await expect(page.getByTestId("project-chat-view")).toBeVisible();
  await expect(page.getByTestId("pm-project-context-pill")).toHaveText("무엇을 할까요?");
  await expect(page.getByTestId("ambient-palette-trigger")).toHaveCount(1);

  await page.getByTestId("project-more-btn").click();
  const moreSheet = page.getByTestId("project-more-sheet");
  await expect(moreSheet).toBeVisible();
  await expect(moreSheet.getByTestId("ambient-palette-trigger")).toHaveCount(0);
  await expect(moreSheet.getByRole("link", { name: "기기 · 네트워크 설정" })).toBeVisible();
  await expect(moreSheet.getByRole("link", { name: "연결 · 채널 관리" })).toBeVisible();
  const sheetShot = shotPath("project-nara-more-sheet-1440-dark.png");
  if (sheetShot) {
    await page.screenshot({ path: sheetShot, animations: "disabled" });
  }
  await moreSheet.getByTestId("project-more-hold-cancel").click();

  const holdDialog = page.getByTestId("af-cancel-hold-dialog");
  await expect(holdDialog).toBeVisible();
  await expect(holdDialog).toContainText("저장소 작업 끝내기 · 잠금 확인");
  await expect(holdDialog.getByTestId("af-cancel-hold-confirm")).toBeVisible();
  await holdDialog.getByRole("button", { name: "닫기" }).first().click();
  await expect(holdDialog).toHaveCount(0);
});

test("project modes UI gates cleanly on server projects.modes capability", async ({ page }) => {
  await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
  await api(page, "POST", "/setup/complete", {});
  const snap = await api<{
    capabilities?: { schema?: number; items?: Record<string, { state?: string }> };
  }>(page, "GET", "/snapshot");
  const modesAvailable =
    snap.capabilities?.schema === 1 &&
    snap.capabilities.items?.["projects.modes"]?.state === "available";
  const project = await ensureProject(page);

  await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${project.id}?tab=settings`);
  await expect(page.getByTestId("project-settings-view")).toBeVisible();
  if (modesAvailable) {
    await expect(page.getByRole("button", { name: /코딩/ })).toBeVisible();
  } else {
    await expect(page.getByTestId("project-code-scope-editor")).toHaveCount(0);
  }
});

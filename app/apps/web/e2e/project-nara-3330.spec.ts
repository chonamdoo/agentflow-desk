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
}) => {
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

  for (const width of [320, 390, 1440] as const) {
    await page.setViewportSize({ width, height: width === 1440 ? 900 : 844 });
    await expect(header).toBeVisible();
    await page.evaluate(
      () => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))),
    );
    const metrics = await page.evaluate((projectName) => {
      const headers = Array.from(document.querySelectorAll('[data-project-header="true"]'));
      const topHeader = headers[0] as HTMLElement | undefined;
      const nameMatches = topHeader
        ? Array.from(topHeader.querySelectorAll('[data-project-name="true"]')).filter(
            (el) => (el.textContent ?? "").trim() === projectName,
          )
        : [];
      return {
        headerCount: headers.length,
        nameCount: nameMatches.length,
        overflowX: document.documentElement.scrollWidth - window.innerWidth,
      };
    }, project.name);

    expect(metrics.headerCount, `single header at ${width}px`).toBe(1);
    expect(metrics.nameCount, `single repo title at ${width}px`).toBe(1);
    expect(metrics.overflowX, `zero horizontal overflow at ${width}px`).toBeLessThanOrEqual(0);

    const themes = width === 1440 ? (["dark", "light"] as const) : (["dark"] as const);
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
  }

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.getByTestId("project-open-pm-chat").click();
  await expect(page.getByTestId("project-chat-view")).toBeVisible();
  await expect(page.getByTestId("pm-project-context-pill")).toHaveText("무엇을 할까요?");

  await page.getByTestId("project-more-btn").click();
  const moreSheet = page.getByTestId("project-more-sheet");
  await expect(moreSheet).toBeVisible();
  await moreSheet.getByTestId("project-more-hold-cancel").click();

  const holdDialog = page.getByTestId("af-cancel-hold-dialog");
  await expect(holdDialog).toBeVisible();
  await expect(holdDialog).toContainText("저장소 작업 끝내기 · 잠금 확인");
  await expect(holdDialog.getByTestId("af-cancel-hold-confirm")).toBeVisible();
  await holdDialog.getByRole("button", { name: "닫기" }).first().click();
  await expect(holdDialog).toHaveCount(0);
});

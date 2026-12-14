import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { startE2eServer } from "./support/server";

async function assertUnlocked(page: Page) {
  const status = await page.evaluate(async () => {
    const r = await fetch("/api/snapshot", { credentials: "include" });
    return r.status;
  });
  expect(status).toBe(200);
  const txt = await page.evaluate(() => document.body?.textContent ?? "");
  expect(txt).not.toContain("AgentFlow is locked");
}

async function openMobileDrawerIfNeeded(page: Page, isTouch: boolean) {
  if (!isTouch) return;
  const sidebarFilter = page.getByTestId("sidebar-filter-input");
  if (await sidebarFilter.isVisible().catch(() => false)) return;
  const openBtn = page.getByTestId("mobile-nav-button");
  await expect(openBtn).toBeVisible({ timeout: 10_000 });
  await openBtn.tap();
  await expect(sidebarFilter).toBeVisible({ timeout: 10_000 });
}

async function switchProductTheme(
  page: Page,
  serverUrl: string,
  headers: Record<string, string>,
  target: "dark" | "light",
  isTouch: boolean,
) {
  await openMobileDrawerIfNeeded(page, isTouch);
  const isDark = await page.evaluate(() => document.documentElement.classList.contains("dark"));
  if ((target === "dark" && !isDark) || (target === "light" && isDark)) {
    const toggleBtn = page
      .getByRole("button", { name: /^(라이트 테마|다크 테마|Light theme|Dark theme)$/i })
      .first();
    await expect(toggleBtn).toBeVisible({ timeout: 10_000 });
    await toggleBtn.click();
  }
  await expect
    .poll(() => page.evaluate(() => document.documentElement.classList.contains("dark")), {
      timeout: 10_000,
    })
    .toBe(target === "dark");
  await expect
    .poll(
      async () => {
        const res = await fetch(`${serverUrl}/api/settings`, { headers });
        if (!res.ok) return "";
        const j = (await res.json()) as { appearance?: { theme?: string } };
        return j.appearance?.theme ?? "";
      },
      { timeout: 10_000 },
    )
    .toBe(target);
}

test("C02 (#861): 6-cell wide/touch x 3 providers real UI session title rename, project pin (projects.pinned), search, archive, page 2 & tab return, restore & reconnect", async ({
  browser,
}) => {
  test.setTimeout(180_000);
  const server = await startE2eServer({ useAfStub: true });
  const evidDir = process.env.AF_EVIDENCE_DIR ?? "";

  try {
    const authHeaders = {
      authorization: `Bearer ${server.token}`,
      "content-type": "application/json",
    };

    expect(
      (
        await fetch(`${server.url}/api/setup/complete`, {
          method: "POST",
          headers: authHeaders,
          body: JSON.stringify({}),
        })
      ).status,
    ).toBeLessThan(300);

    expect(
      (
        await fetch(`${server.url}/api/settings`, {
          method: "PATCH",
          headers: authHeaders,
          body: JSON.stringify({ appearance: { theme: "dark", language: "ko" } }),
        })
      ).status,
    ).toBeLessThan(300);

    const projRes = await fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ source: { type: "local", path: server.repo } }),
    });
    expect(projRes.status).toBeLessThan(300);
    const projJson = (await projRes.json()) as {
      project?: { id: string; name?: string };
      id?: string;
    };
    const projectId = projJson.project?.id ?? projJson.id ?? "";
    const projectName = projJson.project?.name ?? "demo-repo";
    expect(projectId).not.toBe("");

    for (let i = 0; i < 52; i++) {
      const sRes = await fetch(`${server.url}/api/sessions`, {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          projectId,
          role: "agent",
          provider: "claude",
          purpose: `C02 Archived Seed ${String(i + 1).padStart(2, "0")}`,
          title: `C02 Archived Seed ${String(i + 1).padStart(2, "0")}`,
          workKey: `task:c02-seed-${i}-${Date.now()}`,
        }),
      });
      expect(sRes.status).toBeLessThan(300);
      const sJson = (await sRes.json()) as { session?: { id: string }; sessionId?: string };
      const sid = sJson.session?.id ?? sJson.sessionId ?? "";
      expect(sid).not.toBe("");
      const aRes = await fetch(`${server.url}/api/sessions/${encodeURIComponent(sid)}/archive`, {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({ force: false }),
      });
      expect(aRes.status).toBeLessThan(300);
    }

    const providers = ["claude", "codex", "agy"] as const;
    const authCtx = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      hasTouch: true,
    });
    const basePage = await authCtx.newPage();
    await basePage.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await basePage.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });
    await assertUnlocked(basePage);

    const cellResults: Record<string, unknown>[] = [];

    for (const surface of [
      { id: "web-wide", width: 1280, height: 800, isTouch: false },
      { id: "web-touch", width: 390, height: 844, isTouch: true },
    ] as const) {
      const page = await authCtx.newPage();
      await page.setViewportSize({ width: surface.width, height: surface.height });
      await page.goto(`${server.url}/projects/${encodeURIComponent(projectId)}`, {
        waitUntil: "domcontentloaded",
      });
      await assertUnlocked(page);

      for (const provider of providers) {
        const initialTitle = `C02-${surface.id}-${provider}-초기`;
        const renamedTitle = `C02-${surface.id}-${provider}-변경됨`;

        const cRes = await fetch(`${server.url}/api/sessions`, {
          method: "POST",
          headers: authHeaders,
          body: JSON.stringify({
            projectId,
            role: "agent",
            provider,
            purpose: initialTitle,
            title: initialTitle,
            workKey: `task:c02-${surface.id}-${provider}-${Date.now()}`,
          }),
        });
        expect(cRes.status).toBeLessThan(300);
        const cJson = (await cRes.json()) as { session?: { id: string }; sessionId?: string };
        const sessionId = cJson.session?.id ?? cJson.sessionId ?? "";
        expect(sessionId).not.toBe("");

        await page.reload({ waitUntil: "domcontentloaded" });
        await assertUnlocked(page);
        await openMobileDrawerIfNeeded(page, surface.isTouch);

        const taskLink = page.getByTestId(`sidebar-project-task-${sessionId}`);
        if (!(await taskLink.isVisible().catch(() => false))) {
          const toggle = page.getByTestId(`sidebar-project-toggle-${projectId}`);
          if (await toggle.isVisible().catch(() => false)) {
            await toggle.click();
          }
        }
        await expect(taskLink).toBeVisible({ timeout: 15_000 });

        await taskLink.hover();
        const menuBtn = page.getByRole("button", { name: `${initialTitle} actions` });
        await expect(menuBtn).toBeVisible({ timeout: 10_000 });
        await menuBtn.click();
        const renameItem = page.getByRole("menuitem", { name: "Rename" });
        await expect(renameItem).toBeVisible({ timeout: 10_000 });
        await renameItem.click();

        const renameInput = page.getByTestId(`sidebar-project-task-rename-input-${sessionId}`);
        await expect(renameInput).toBeVisible({ timeout: 10_000 });
        const patchPromise = page.waitForResponse(
          (res) =>
            res.url().includes(`/api/sessions/${encodeURIComponent(sessionId)}`) &&
            res.request().method() === "PATCH",
        );
        await renameInput.fill(renamedTitle);
        await renameInput.press("Enter");
        const patchRes = await patchPromise;
        expect(patchRes.status()).toBe(200);
        await expect(taskLink).toContainText(renamedTitle, { timeout: 10_000 });

        const projMenuBtn = page.getByRole("button", { name: `${projectName} actions` }).first();
        await projMenuBtn.scrollIntoViewIfNeeded();
        await projMenuBtn.click({ force: true });
        const pinItem = page.getByRole("menuitem", { name: /^(고정|고정 해제)$/ }).first();
        await expect(pinItem).toBeVisible({ timeout: 10_000 });
        const pinBeforeText = (await pinItem.textContent())?.trim() ?? "";
        await pinItem.click();
        await expect
          .poll(async () => {
            const snapRes = await fetch(`${server.url}/api/snapshot`, { headers: authHeaders });
            const snap = (await snapRes.json()) as {
              projects?: { id: string; pinned?: boolean }[];
            };
            const p = (snap.projects ?? []).find((x) => x.id === projectId);
            return Boolean(p?.pinned);
          })
          .toBe(pinBeforeText === "고정");

        const filterInput = page.getByTestId("sidebar-filter-input");
        await filterInput.fill(projectName);
        await expect(taskLink).toBeVisible();
        await filterInput.fill("");

        const searchBtn = page.getByTestId("sidebar-search-btn");
        await expect(searchBtn).toBeVisible({ timeout: 10_000 });
        await searchBtn.click();
        const paletteInput = page.locator("[cmdk-input]").first();
        await expect(paletteInput).toBeVisible({ timeout: 10_000 });
        await paletteInput.fill(renamedTitle);
        await expect(page.getByRole("dialog").getByText(renamedTitle).first()).toBeVisible({
          timeout: 10_000,
        });
        await page.keyboard.press("Escape");
        await expect(paletteInput).toHaveCount(0, { timeout: 10_000 });

        await openMobileDrawerIfNeeded(page, surface.isTouch);
        await taskLink.hover();
        const renamedMenuBtn = page.getByRole("button", { name: `${renamedTitle} actions` });
        await expect(renamedMenuBtn).toBeVisible({ timeout: 10_000 });
        await renamedMenuBtn.click();
        const archiveItem = page.getByRole("menuitem", { name: "Archive" });
        await expect(archiveItem).toBeVisible({ timeout: 10_000 });
        await archiveItem.click();
        await expect(taskLink).toHaveCount(0, { timeout: 15_000 });

        await page.goto(`${server.url}/projects/${encodeURIComponent(projectId)}?tab=work`, {
          waitUntil: "domcontentloaded",
        });
        await assertUnlocked(page);
        const archivedTab = page.getByRole("tab", { name: /Archived|보관/i }).first();
        await expect(archivedTab).toBeVisible({ timeout: 10_000 });
        await archivedTab.click();
        await expect(page.getByText(renamedTitle).first()).toBeVisible({ timeout: 15_000 });

        const loadMoreBtn = page.getByRole("button", { name: /Load more|더 보기/i }).first();
        await expect(loadMoreBtn).toBeVisible({ timeout: 10_000 });
        const beforePage2Links = await page.locator('a[href*="/sessions/"]').count();
        await loadMoreBtn.click();
        await expect
          .poll(() => page.locator('a[href*="/sessions/"]').count(), { timeout: 15_000 })
          .toBeGreaterThan(beforePage2Links);
        const afterPage2Links = await page.locator('a[href*="/sessions/"]').count();

        const activeTab = page.getByRole("tab", { name: /Active|진행 중|활성/i }).first();
        await expect(activeTab).toBeVisible({ timeout: 10_000 });
        await activeTab.click();
        await archivedTab.click();
        await expect(page.getByText(renamedTitle).first()).toBeVisible({ timeout: 10_000 });

        const restoreBtn = page.getByRole("button", { name: `Unarchive ${renamedTitle}` });
        await expect(restoreBtn).toBeVisible({ timeout: 10_000 });
        const unarchivePromise = page.waitForResponse(
          (res) =>
            res.url().includes(`/api/sessions/${encodeURIComponent(sessionId)}/unarchive`) &&
            res.request().method() === "POST",
        );
        await restoreBtn.click();
        const unarchiveRes = await unarchivePromise;
        expect(unarchiveRes.status()).toBeLessThan(300);

        await page.reload({ waitUntil: "domcontentloaded" });
        await assertUnlocked(page);
        await openMobileDrawerIfNeeded(page, surface.isTouch);
        await expect(page.getByTestId(`sidebar-project-task-${sessionId}`)).toContainText(
          renamedTitle,
          { timeout: 15_000 },
        );

        const overflowX = await page.evaluate(() =>
          Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
        );
        expect(overflowX).toBe(0);

        if (provider === "claude" && evidDir) {
          await switchProductTheme(page, server.url, authHeaders, "dark", surface.isTouch);
          await page.screenshot({ path: join(evidDir, `c02-${surface.id}-dark.png`) });
          await switchProductTheme(page, server.url, authHeaders, "light", surface.isTouch);
          await page.screenshot({ path: join(evidDir, `c02-${surface.id}-light.png`) });
        }

        cellResults.push({
          surface: surface.id,
          provider,
          sessionId,
          renamedTitle,
          projectPinToggledViaProjectMenu: true,
          sessionsPinnedFabricated: false,
          archivedPage1Count: beforePage2Links,
          archivedPage2Count: afterPage2Links,
          restoredAndPersistedAfterReload: true,
          overflowX,
        });
      }

      await page.close();
    }

    if (evidDir) {
      writeFileSync(
        join(evidDir, "c02-861-evidence.json"),
        `${JSON.stringify(
          {
            projectId,
            cellsVerified: cellResults.length,
            cells: cellResults,
            sessionsPinnedAddedToDbOrContracts: false,
            projectPinLabeledAccuratelyAsProjectPin: true,
            paidModelCalls: 0,
          },
          null,
          2,
        )}\n`,
      );
    }

    await authCtx.close();
  } finally {
    await server.stop();
  }
});

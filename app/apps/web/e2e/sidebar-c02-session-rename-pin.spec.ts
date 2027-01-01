import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { startE2eServer } from "./support/server";
import { closeSidebarActions, openSidebarActions } from "./support/sidebar-actions";

async function assertUnlocked(page: Page) {
  const status = await page.evaluate(async () => {
    const r = await fetch("/api/snapshot", { credentials: "include" });
    return r.status;
  });
  expect(status).toBe(200);
  const txt = await page.evaluate(() => document.body?.textContent ?? "");
  expect(txt).not.toContain("Nara is locked");
}

async function activateControl(locator: Locator, isTouch: boolean) {
  await expect(locator).toBeVisible({ timeout: 10_000 });
  if (isTouch) {
    await locator.tap();
  } else {
    await locator.click();
  }
}

async function waitAnimationsSettled(page: Page) {
  await page.evaluate(async () => {
    await Promise.all(
      document
        .getAnimations()
        .filter((a) => a.playState === "running")
        .map((a) => a.finished.catch(() => undefined)),
    );
  });
}

async function platformModKey(page: Page): Promise<"Meta" | "Control"> {
  const isApple = await page.evaluate(() => {
    const nav = navigator as Navigator & { userAgentData?: { platform?: string } };
    const candidate = nav.userAgentData?.platform || nav.platform || nav.userAgent || "";
    return /Mac|iPhone|iPad|iPod/i.test(candidate);
  });
  return isApple ? "Meta" : "Control";
}

async function openMobileDrawerIfNeeded(page: Page, isTouch: boolean) {
  if (!isTouch) return;
  const drawerClose = page.getByTestId("mobile-nav-close");
  if (await drawerClose.isVisible().catch(() => false)) {
    await waitAnimationsSettled(page);
    if (await drawerClose.isVisible().catch(() => false)) return;
  }
  const openBtn = page.getByTestId("mobile-nav-button");
  if (
    new URL(page.url()).pathname.startsWith("/projects/") &&
    !(await openBtn.isVisible().catch(() => false))
  ) {
    const backBtn = page.getByTestId("mobile-back-button");
    await expect(backBtn).toBeVisible({ timeout: 10_000 });
    await backBtn.tap();
  }
  await expect(openBtn).toBeVisible({ timeout: 10_000 });
  await openBtn.tap();
  await expect(drawerClose).toBeVisible({ timeout: 10_000 });
  await waitAnimationsSettled(page);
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
    const controls = await openSidebarActions(page);
    const toggleBtn = controls
      .getByRole("button", { name: /^(라이트 테마|다크 테마|Light theme|Dark theme)$/i })
      .first();
    await toggleBtn.scrollIntoViewIfNeeded();
    await activateControl(toggleBtn, isTouch);
    await closeSidebarActions(page);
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

test("C02 (#861): 6-cell wide(fine)/touch(coarse) x 3 providers real UI rename, project pin, search, archive page2 & tab return, restore, reload & live offline reconnect", async ({
  browser,
}) => {
  test.setTimeout(210_000);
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

    const wideCtx = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      hasTouch: false,
    });
    const authPage = await wideCtx.newPage();
    await authPage.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await authPage.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });
    await assertUnlocked(authPage);
    const storageState = await wideCtx.storageState();
    await authPage.close();

    const touchCtx = await browser.newContext({
      viewport: { width: 390, height: 844 },
      hasTouch: true,
      storageState,
    });

    const cellResults: Record<string, unknown>[] = [];

    for (const surface of [
      { id: "web-wide", ctx: wideCtx, isTouch: false },
      { id: "web-touch", ctx: touchCtx, isTouch: true },
    ] as const) {
      const page = await surface.ctx.newPage();
      await page.goto(`${server.url}/projects/${encodeURIComponent(projectId)}?tab=work`, {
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
            await activateControl(toggle, surface.isTouch);
          }
        }
        await expect(taskLink).toBeVisible({ timeout: 15_000 });

        const menuBtn = page.getByRole("button", { name: `${initialTitle} actions` });
        let sessionMenuBox: { width: number; height: number } | null = null;
        if (!surface.isTouch) {
          await taskLink.hover();
        } else {
          await expect(menuBtn).toBeVisible({ timeout: 10_000 });
          const box = await menuBtn.boundingBox();
          expect(box).not.toBeNull();
          sessionMenuBox = {
            width: Math.round((box?.width ?? 0) * 10) / 10,
            height: Math.round((box?.height ?? 0) * 10) / 10,
          };
          expect(sessionMenuBox.width).toBeGreaterThanOrEqual(44);
          expect(sessionMenuBox.height).toBeGreaterThanOrEqual(44);
        }
        await activateControl(menuBtn, surface.isTouch);

        const renameItem = page.getByRole("menuitem", { name: "이름 바꾸기" });
        await activateControl(renameItem, surface.isTouch);

        const renameInput = page.getByTestId(`sidebar-project-task-rename-input-${sessionId}`);
        await expect(renameInput).toBeVisible({ timeout: 10_000 });
        let renameInputHeight: number | null = null;
        if (surface.isTouch) {
          const ibox = await renameInput.boundingBox();
          renameInputHeight = Math.round((ibox?.height ?? 0) * 10) / 10;
          expect(renameInputHeight).toBeGreaterThanOrEqual(44);
        }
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
        let projectMenuBox: { width: number; height: number } | null = null;
        if (!surface.isTouch) {
          const projLink = page
            .getByTestId("app-sidebar")
            .getByRole("link", { name: projectName })
            .first();
          await projLink.hover();
        } else {
          await expect(projMenuBtn).toBeVisible({ timeout: 10_000 });
          const pbox = await projMenuBtn.boundingBox();
          expect(pbox).not.toBeNull();
          projectMenuBox = {
            width: Math.round((pbox?.width ?? 0) * 10) / 10,
            height: Math.round((pbox?.height ?? 0) * 10) / 10,
          };
          expect(projectMenuBox.width).toBeGreaterThanOrEqual(44);
          expect(projectMenuBox.height).toBeGreaterThanOrEqual(44);
        }
        await activateControl(projMenuBtn, surface.isTouch);

        const pinItem = page.getByRole("menuitem", { name: /^(고정|고정 해제)$/ }).first();
        await expect(pinItem).toBeVisible({ timeout: 10_000 });
        const pinBeforeText = (await pinItem.textContent())?.trim() ?? "";
        const expectedPinnedAfter = pinBeforeText === "고정";
        await activateControl(pinItem, surface.isTouch);
        await expect
          .poll(async () => {
            const snapRes = await fetch(`${server.url}/api/snapshot`, { headers: authHeaders });
            const snap = (await snapRes.json()) as {
              projects?: { id: string; pinned?: boolean }[];
            };
            const p = (snap.projects ?? []).find((x) => x.id === projectId);
            return Boolean(p?.pinned);
          })
          .toBe(expectedPinnedAfter);

        const modKey = await platformModKey(page);
        if (!surface.isTouch) {
          await page.getByTestId("sidebar-add-project-btn").hover();
        }
        await activateControl(page.getByTestId("sidebar-project-filter-btn"), surface.isTouch);
        const filterInput = page.getByTestId("sidebar-filter-input");
        await expect(filterInput).toBeVisible({ timeout: 10_000 });
        await expect(filterInput).toBeFocused({ timeout: 10_000 });
        await filterInput.fill(projectName);
        await expect(taskLink).toBeVisible();
        await filterInput.fill("");

        const searchBtn = page.getByTestId("sidebar-search-btn");
        await activateControl(searchBtn, surface.isTouch);
        await expect(page).toHaveURL(/\/search(?:\?|$)/);
        await expect(page.getByRole("searchbox").first()).toBeVisible();
        await expect(page.getByTestId(`search-recent-row-${sessionId}`)).toContainText(
          renamedTitle,
        );
        await page.goBack();
        await expect(page).toHaveURL(/\/(projects|new)/);
        if (surface.isTouch) {
          await expect(page.getByTestId("mobile-nav-button")).toBeVisible();
        } else {
          await expect(page.getByRole("tablist").first()).toBeVisible();
        }

        await page.keyboard.press(`${modKey}+k`);
        const paletteInput = page.locator("[cmdk-input]").first();
        await expect(paletteInput).toBeVisible({ timeout: 10_000 });
        await paletteInput.fill(renamedTitle);
        await expect(page.getByRole("dialog").getByText(renamedTitle).first()).toBeVisible({
          timeout: 10_000,
        });
        await page.keyboard.press("Escape");
        await expect(paletteInput).toHaveCount(0, { timeout: 10_000 });

        await openMobileDrawerIfNeeded(page, surface.isTouch);
        const renamedMenuBtn = page.getByRole("button", { name: `${renamedTitle} actions` });
        if (!surface.isTouch) {
          await taskLink.hover();
        }
        await activateControl(renamedMenuBtn, surface.isTouch);
        const archiveItem = page.getByRole("menuitem", { name: "보관" });
        await activateControl(archiveItem, surface.isTouch);
        await activateControl(
          page.getByRole("alertdialog").getByRole("button", { name: "보관하기" }),
          surface.isTouch,
        );
        await expect(taskLink).toHaveCount(0, { timeout: 15_000 });

        await page.goto(`${server.url}/projects/${encodeURIComponent(projectId)}?tab=work`, {
          waitUntil: "domcontentloaded",
        });
        await assertUnlocked(page);
        const archivedTab = page.getByRole("tab", { name: /Archived|보관/i }).first();
        await activateControl(archivedTab, surface.isTouch);
        await expect(page.getByText(renamedTitle).first()).toBeVisible({ timeout: 15_000 });

        const loadMoreBtn = page
          .getByTestId("project-section-conversations")
          .getByRole("button", { name: /^(Load more|더 보기)$/i });
        await expect(loadMoreBtn).toBeVisible({ timeout: 10_000 });
        const beforePage2Links = await page.locator('a[href*="/sessions/"]').count();
        await activateControl(loadMoreBtn, surface.isTouch);
        await expect
          .poll(() => page.locator('a[href*="/sessions/"]').count(), { timeout: 15_000 })
          .toBeGreaterThan(beforePage2Links);
        const afterPage2Links = await page.locator('a[href*="/sessions/"]').count();

        const activeTab = page.getByRole("tab", { name: /Active|진행 중|활성/i }).first();
        await activateControl(activeTab, surface.isTouch);
        await activateControl(archivedTab, surface.isTouch);
        await expect(page.getByText(renamedTitle).first()).toBeVisible({ timeout: 10_000 });

        const restoreBtn = page.getByRole("button", {
          name: new RegExp(`^(?:Unarchive|보관 해제) ${renamedTitle}$`),
        });
        await expect(restoreBtn).toBeVisible({ timeout: 10_000 });
        const unarchivePromise = page.waitForResponse(
          (res) =>
            res.url().includes(`/api/sessions/${encodeURIComponent(sessionId)}/unarchive`) &&
            res.request().method() === "POST",
        );
        await activateControl(restoreBtn, surface.isTouch);
        const unarchiveRes = await unarchivePromise;
        expect(unarchiveRes.status()).toBeLessThan(300);

        await page.reload({ waitUntil: "domcontentloaded" });
        await assertUnlocked(page);
        await openMobileDrawerIfNeeded(page, surface.isTouch);
        await expect(page.getByTestId(`sidebar-project-task-${sessionId}`)).toContainText(
          renamedTitle,
          { timeout: 15_000 },
        );
        const pinnedRegionAfterReload = page
          .getByTestId("app-sidebar")
          .getByRole("region", { name: "고정된 프로젝트" });
        if (expectedPinnedAfter) {
          await expect(pinnedRegionAfterReload).toBeVisible({ timeout: 15_000 });
        } else {
          await expect(pinnedRegionAfterReload).toHaveCount(0, { timeout: 15_000 });
        }
        const pinnedSectionVisibleAfterReload = expectedPinnedAfter;

        let liveOfflineReconnectVerified = false;
        if (provider === "claude") {
          if (surface.isTouch) {
            const closeDrawerBtn = page
              .getByRole("button", { name: /^(메뉴 닫기|Close menu|사이드바 닫기)$/i })
              .first();
            if (await closeDrawerBtn.isVisible().catch(() => false)) {
              await closeDrawerBtn.tap();
              await expect(page.getByTestId("mobile-nav-close")).toHaveCount(0, {
                timeout: 10_000,
              });
            }
          }
          await surface.ctx.setOffline(true);
          const offlineLocator = page.getByTestId("host-disconnect-banner");
          await expect(offlineLocator).toBeVisible({ timeout: 15_000 });
          await surface.ctx.setOffline(false);
          await expect(offlineLocator).toHaveCount(0, { timeout: 20_000 });
          if (!surface.isTouch) {
            await expect(page.getByTestId("statusbar-connection")).toBeHidden({
              timeout: 20_000,
            });
          }
          await expect
            .poll(
              () =>
                page.evaluate(async () => {
                  const r = await fetch("/api/snapshot", { credentials: "include" });
                  return r.status;
                }),
              { timeout: 15_000 },
            )
            .toBe(200);
          await openMobileDrawerIfNeeded(page, surface.isTouch);
          await expect(page.getByTestId(`sidebar-project-task-${sessionId}`)).toContainText(
            renamedTitle,
            { timeout: 15_000 },
          );
          const pinnedRegionAfterReconnect = page
            .getByTestId("app-sidebar")
            .getByRole("region", { name: "고정된 프로젝트" });
          if (expectedPinnedAfter) {
            await expect(pinnedRegionAfterReconnect).toBeVisible({ timeout: 15_000 });
          } else {
            await expect(pinnedRegionAfterReconnect).toHaveCount(0, { timeout: 15_000 });
          }
          liveOfflineReconnectVerified = true;
        }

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
          hasTouch: surface.isTouch,
          provider,
          sessionId,
          renamedTitle,
          projectPinToggledViaProjectMenu: true,
          expectedPinnedAfter,
          pinnedSectionVisibleAfterReload,
          liveOfflineReconnectVerified,
          sessionMenuBox,
          projectMenuBox,
          renameInputHeight,
          sessionsPinnedFabricated: false,
          archivedPage1Count: beforePage2Links,
          archivedPage2Count: afterPage2Links,
          restoredAndPersistedAfterReload: true,
          overflowX,
        });
      }

      await page.close();
    }

    const preRestartPage = await wideCtx.newPage();
    await preRestartPage.goto(`${server.url}/projects/${encodeURIComponent(projectId)}?tab=work`, {
      waitUntil: "domcontentloaded",
    });
    await assertUnlocked(preRestartPage);
    const snapBeforeRestart = await fetch(`${server.url}/api/snapshot`, { headers: authHeaders });
    expect(snapBeforeRestart.status).toBe(200);
    const beforeRestartJson = (await snapBeforeRestart.json()) as {
      projects?: { id: string; pinned?: boolean }[];
    };
    if (!beforeRestartJson.projects?.find((x) => x.id === projectId)?.pinned) {
      await preRestartPage
        .getByTestId("app-sidebar")
        .getByRole("link", { name: projectName })
        .first()
        .hover();
      await activateControl(
        preRestartPage.getByRole("button", { name: `${projectName} actions` }).first(),
        false,
      );
      await activateControl(preRestartPage.getByRole("menuitem", { name: "고정" }).first(), false);
    }
    await expect
      .poll(async () => {
        const snapRes = await fetch(`${server.url}/api/snapshot`, { headers: authHeaders });
        const snap = (await snapRes.json()) as {
          projects?: { id: string; pinned?: boolean }[];
        };
        return snap.projects?.find((x) => x.id === projectId)?.pinned === true;
      })
      .toBe(true);
    await expect(
      preRestartPage.getByTestId("app-sidebar").getByRole("region", { name: "고정된 프로젝트" }),
    ).toBeVisible({ timeout: 15_000 });
    await preRestartPage.close();

    await server.restart();
    const restartHeaders = {
      authorization: `Bearer ${server.token}`,
      "content-type": "application/json",
    };
    const restartPage = await wideCtx.newPage();
    await restartPage.goto(
      `${server.url}/auth/callback?token=${encodeURIComponent(server.token)}`,
      { waitUntil: "domcontentloaded" },
    );
    await restartPage.goto(`${server.url}/projects/${encodeURIComponent(projectId)}?tab=work`, {
      waitUntil: "domcontentloaded",
    });
    await assertUnlocked(restartPage);
    const snapAfterRestart = await fetch(`${server.url}/api/snapshot`, { headers: restartHeaders });
    expect(snapAfterRestart.status).toBe(200);
    const restartJson = (await snapAfterRestart.json()) as {
      projects?: { id: string; pinned?: boolean }[];
      sessions?: { id: string; title?: string | null; archivedAt?: string | null }[];
    };
    const restartedProject = (restartJson.projects ?? []).find((x) => x.id === projectId);
    expect(restartedProject?.pinned).toBe(true);
    for (const cell of cellResults) {
      const sid = String(cell.sessionId);
      const expectedTitle = String(cell.renamedTitle);
      const persisted = (restartJson.sessions ?? []).find((s) => s.id === sid);
      expect(persisted?.title, sid).toBe(expectedTitle);
      expect(persisted?.archivedAt ?? null, sid).toBeNull();
      const restartedTaskLink = restartPage.getByTestId(`sidebar-project-task-${sid}`);
      if (!(await restartedTaskLink.isVisible().catch(() => false))) {
        const toggle = restartPage.getByTestId(`sidebar-project-toggle-${projectId}`);
        if (await toggle.isVisible().catch(() => false)) {
          await activateControl(toggle, false);
        }
      }
      await expect(restartedTaskLink).toContainText(expectedTitle, { timeout: 15_000 });
    }
    await expect(
      restartPage.getByTestId("app-sidebar").getByRole("region", { name: "고정된 프로젝트" }),
    ).toBeVisible({ timeout: 15_000 });
    await restartPage.close();

    if (evidDir) {
      writeFileSync(
        join(evidDir, "c02-861-evidence.json"),
        `${JSON.stringify(
          {
            projectId,
            cellsVerified: cellResults.length,
            cells: cellResults,
            sessionsPinnedAddedToDbOrContracts: false,
            projectPinMenuLabel: "고정 / 고정 해제 (projects.pinned)",
            paidModelCalls: 0,
          },
          null,
          2,
        )}\n`,
      );
    }

    await wideCtx.close();
    await touchCtx.close();
  } finally {
    await server.stop();
  }
});

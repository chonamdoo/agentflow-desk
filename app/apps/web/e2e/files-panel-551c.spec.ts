import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { startE2eServer } from "./support/server";
import { openSidebarActions } from "./support/sidebar-actions";

async function assertUnlocked(page: Page) {
  const status = await page.evaluate(async () => {
    const r = await fetch("/api/snapshot", { credentials: "include" });
    return r.status;
  });
  expect(status).toBe(200);
  const txt = await page.evaluate(() => document.body?.textContent ?? "");
  expect(txt).not.toContain("AgentFlow is locked");
}

async function switchProductTheme(
  page: Page,
  serverUrl: string,
  headers: Record<string, string>,
  target: "dark" | "light",
) {
  const isDark = await page.evaluate(() => document.documentElement.classList.contains("dark"));
  if ((target === "dark" && !isDark) || (target === "light" && isDark)) {
    const toggleBtn = (await openSidebarActions(page))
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

test("FilesPanel (551C): guards legacy trailing-slash dir rows and opens nested duplicate-basename Korean files on real server in Dark/Light", async ({
  browser,
}) => {
  test.setTimeout(120_000);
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

    const dirA = join(server.repo, "영역가", "하위");
    const dirB = join(server.repo, "영역나", "하위");
    const dirLegacy = join(server.repo, "미추적폴더");
    mkdirSync(dirA, { recursive: true });
    mkdirSync(dirB, { recursive: true });
    mkdirSync(dirLegacy, { recursive: true });
    writeFileSync(join(dirA, "공통명세.md"), "# 영역가 문서\n\n영역가-고유-본문-551C\n", "utf8");
    writeFileSync(join(dirB, "공통명세.md"), "# 영역나 문서\n\n영역나-고유-본문-551C\n", "utf8");
    writeFileSync(join(dirLegacy, "내부메모.txt"), "미추적폴더-내부-파일\n", "utf8");

    const projRes = await fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ source: { type: "local", path: server.repo } }),
    });
    expect(projRes.status).toBeLessThan(300);
    const projJson = (await projRes.json()) as { project?: { id: string }; id?: string };
    const projectId = projJson.project?.id ?? projJson.id ?? "";
    expect(projectId).not.toBe("");

    const sessRes = await fetch(`${server.url}/api/sessions`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        projectId,
        role: "agent",
        provider: "claude",
        purpose: "FilesPanel 551C E2E",
        workKey: `task:files-551c-${Date.now()}`,
      }),
    });
    expect(sessRes.status).toBeLessThan(300);
    const sessJson = (await sessRes.json()) as { session?: { id: string }; sessionId?: string };
    const sessionId = sessJson.session?.id ?? sessJson.sessionId ?? "";
    expect(sessionId).not.toBe("");

    const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const page = await ctx.newPage();
    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });
    await assertUnlocked(page);

    const readFileRequests: string[] = [];
    page.on("request", (req) => {
      if (req.url().includes(`/api/sessions/${encodeURIComponent(sessionId)}/files/content`)) {
        readFileRequests.push(req.url());
      }
    });

    await page.goto(`${server.url}/sessions/${encodeURIComponent(sessionId)}`, {
      waitUntil: "domcontentloaded",
    });
    await assertUnlocked(page);

    await page.keyboard.press("Alt+2");
    const filesTab = page.getByRole("tab", { name: "폴더", exact: true }).first();
    await expect(filesTab).toBeVisible({ timeout: 15_000 });
    await filesTab.click();

    const changedCard = page.getByTestId("changed-files-card");
    await expect(changedCard).toBeVisible({ timeout: 15_000 });

    const rowsInfo = await changedCard.evaluate((card) =>
      Array.from(card.querySelectorAll("button[data-changed-path]")).map((btn) => ({
        path: btn.getAttribute("data-changed-path") ?? "",
        kind: btn.getAttribute("data-changed-kind") ?? "",
        text: (btn.textContent ?? "").trim(),
      })),
    );
    expect(rowsInfo.length).toBeGreaterThanOrEqual(3);
    for (const r of rowsInfo) {
      expect(r.text.length).toBeGreaterThan(1);
      expect(r.path.startsWith('"')).toBe(false);
      expect(/\\[0-7]{3}/.test(r.path)).toBe(false);
    }

    const dirRows = rowsInfo.filter((r) => r.kind === "dir");
    if (dirRows.length > 0) {
      expect(dirRows.length).toBeGreaterThanOrEqual(2);
      for (const d of dirRows) {
        const beforeCount = readFileRequests.length;
        await changedCard.locator(`button[data-changed-path="${d.path}"]`).click();
        await page.waitForTimeout(200);
        expect(readFileRequests.length).toBe(beforeCount);
      }
    } else {
      const fileRowPaths = rowsInfo.filter((r) => r.kind === "file").map((r) => r.path);
      expect(fileRowPaths).toEqual(
        expect.arrayContaining([
          "영역가/하위/공통명세.md",
          "영역나/하위/공통명세.md",
          "미추적폴더/내부메모.txt",
        ]),
      );
    }
    const readFileCountAfterDirClicks = readFileRequests.length;
    expect(readFileCountAfterDirClicks).toBe(0);

    const tree = page.getByTestId("files-tree");
    const verifiedReadPaths: string[] = [];
    const openKoreanDoc = async (
      dirPath: string,
      exactPath: string,
      expectedText: string,
      unexpectedText: string,
    ) => {
      const changedDirBtn = changedCard.locator(`button[data-changed-path="${dirPath}/"]`);
      if (await changedDirBtn.isVisible().catch(() => false)) {
        await changedDirBtn.click();
      }
      const searchInput = page.getByRole("textbox", { name: "파일 찾기" });
      await expect(searchInput).toBeVisible({ timeout: 10_000 });
      await searchInput.fill("공통명세.md");
      const dupBtns = tree.getByRole("button", { name: /공통명세\.md/ });
      await expect.poll(() => dupBtns.count(), { timeout: 10_000 }).toBe(2);

      await searchInput.fill(exactPath);
      const exactBtns = tree.getByRole("button", { name: /공통명세\.md/ });
      await expect.poll(() => exactBtns.count(), { timeout: 10_000 }).toBe(1);

      const contentResponsePromise = page.waitForResponse((res) => {
        if (
          !res.url().includes(`/api/sessions/${encodeURIComponent(sessionId)}/files/content`) ||
          res.request().method() !== "GET"
        ) {
          return false;
        }
        const parsedUrl = new URL(res.url());
        return parsedUrl.searchParams.get("path") === exactPath;
      });
      await exactBtns.first().click();
      const contentRes = await contentResponsePromise;
      expect(contentRes.status()).toBe(200);
      verifiedReadPaths.push(exactPath);

      await expect(page.locator(`[title="${exactPath}"]`).first()).toBeVisible({ timeout: 10_000 });
      await expect(page.getByText(expectedText)).toBeVisible({ timeout: 10_000 });
      await expect(page.getByText(unexpectedText)).toHaveCount(0);

      await searchInput.fill("공통명세.md");
      await expect.poll(() => dupBtns.count(), { timeout: 10_000 }).toBe(2);
    };

    await switchProductTheme(page, server.url, authHeaders, "dark");
    await openKoreanDoc(
      "영역가",
      "영역가/하위/공통명세.md",
      "영역가-고유-본문-551C",
      "영역나-고유-본문-551C",
    );
    const darkOverflowX = await page.evaluate(() =>
      Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
    );
    expect(darkOverflowX).toBe(0);
    if (evidDir) {
      await page.screenshot({ path: join(evidDir, "551c-korean-a-dark.png") });
    }

    await switchProductTheme(page, server.url, authHeaders, "light");
    await openKoreanDoc(
      "영역나",
      "영역나/하위/공통명세.md",
      "영역나-고유-본문-551C",
      "영역가-고유-본문-551C",
    );
    const lightOverflowX = await page.evaluate(() =>
      Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
    );
    expect(lightOverflowX).toBe(0);
    if (evidDir) {
      await page.screenshot({ path: join(evidDir, "551c-korean-b-light.png") });
      writeFileSync(
        join(evidDir, "551c-evidence.json"),
        `${JSON.stringify(
          {
            sessionId,
            projectId,
            changedRowsObserved: rowsInfo,
            legacyDirRowsBlockedFromReadFile: dirRows.map((r) => r.path),
            readFileCountAfterDirClicks,
            totalReadFileRequests: readFileRequests.length,
            verifiedReadPaths,
            koreanNestedDuplicateFilesVerified: [
              "영역가/하위/공통명세.md",
              "영역나/하위/공통명세.md",
            ],
            darkOverflowX,
            lightOverflowX,
            realProductThemeToggleUsed: true,
            paidModelCalls: 0,
          },
          null,
          2,
        )}\n`,
      );
    }

    await ctx.close();
  } finally {
    await server.stop();
  }
});

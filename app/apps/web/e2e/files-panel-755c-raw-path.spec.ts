import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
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

async function waitForAnimationsSettled(page: Page) {
  await page.evaluate(async () => {
    const anims = document.getAnimations();
    await Promise.allSettled(anims.map((a) => a.finished));
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
  });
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
  await waitForAnimationsSettled(page);
}

test("FilesPanel (755C): pathEncoding=raw keeps quoted, plain, Korean, leading-space, and literal-backslash files distinct on click, preview, and attach", async ({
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

    const filesSpec: { relPath: string; body: string; expectedAttachName: string }[] = [
      {
        relPath: '"report.md"',
        body: "# Quoted Report\n\nQUOTED-REPORT-UNIQUE-755C\n",
        expectedAttachName: '"report.md"',
      },
      {
        relPath: "report.md",
        body: "# Plain Report\n\nPLAIN-REPORT-UNIQUE-755C\n",
        expectedAttachName: "report.md",
      },
      {
        relPath: "\\report.md",
        body: "# Leading Backslash Report\n\nLEADING-BACKSLASH-REPORT-UNIQUE-768C\n",
        expectedAttachName: "\\report.md",
      },
      {
        relPath: "영역가/하위/공통명세.md",
        body: "# 한글 중첩\n\nKOREAN-NESTED-UNIQUE-755C\n",
        expectedAttachName: "공통명세.md",
      },
      {
        relPath: " lead.md",
        body: "# Leading Space\n\nLEADING-SPACE-UNIQUE-755C\n",
        expectedAttachName: " lead.md",
      },
      {
        relPath: "back\\slash.txt",
        body: "LITERAL-BACKSLASH-UNIQUE-755C\n",
        expectedAttachName: "back\\slash.txt",
      },
      {
        relPath: "back/slash.txt",
        body: "NESTED-SLASH-UNIQUE-767C\n",
        expectedAttachName: "slash.txt",
      },
    ];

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
        purpose: "FilesPanel 755C Raw Path Integration",
        title: "FilesPanel 755C Raw Path Integration",
        workKey: `task:files-755c-${Date.now()}`,
      }),
    });
    expect(sessRes.status).toBeLessThan(300);
    const sessJson = (await sessRes.json()) as {
      session?: { id: string; worktreePath?: string | null };
      sessionId?: string;
    };
    const sessionId = sessJson.session?.id ?? sessJson.sessionId ?? "";
    expect(sessionId).not.toBe("");

    let targetRoot = sessJson.session?.worktreePath ?? "";
    if (!targetRoot) {
      const snapRes = await fetch(`${server.url}/api/snapshot`, { headers: authHeaders });
      const snapJson = (await snapRes.json()) as {
        sessions?: { id: string; worktreePath?: string | null }[];
      };
      targetRoot = snapJson.sessions?.find((s) => s.id === sessionId)?.worktreePath ?? server.repo;
    }

    mkdirSync(join(targetRoot, "영역가", "하위"), { recursive: true });
    mkdirSync(join(targetRoot, "back"), { recursive: true });
    for (const f of filesSpec) {
      writeFileSync(join(targetRoot, f.relPath), f.body, "utf8");
    }

    const gitRes = await fetch(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/git/status`,
      { headers: authHeaders },
    );
    expect(gitRes.status).toBe(200);
    const gitJson = (await gitRes.json()) as {
      pathEncoding?: string;
      files: { path: string; status: string }[];
    };
    expect(gitJson.pathEncoding).toBe("raw");
    expect(gitJson.files.map((f) => f.path)).toEqual(
      expect.arrayContaining(filesSpec.map((f) => f.relPath)),
    );

    const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const page = await ctx.newPage();
    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });
    await assertUnlocked(page);

    await page.goto(`${server.url}/sessions/${encodeURIComponent(sessionId)}`, {
      waitUntil: "domcontentloaded",
    });
    await assertUnlocked(page);
    await expect(page.getByText(/^(No messages yet|아직 메시지가 없어요)$/)).toBeVisible({
      timeout: 15_000,
    });

    const filesTab = page.getByRole("tab", { name: "폴더", exact: true }).first();
    if (!(await filesTab.isVisible())) {
      await page.keyboard.press("Alt+2");
    }
    await expect(filesTab).toBeVisible({ timeout: 15_000 });
    await filesTab.click();

    const changedCard = page.getByTestId("changed-files-card");
    await expect(changedCard).toBeVisible({ timeout: 15_000 });
    await page.getByRole("button", { name: "변경만" }).click();
    const filesTree = page.getByTestId("files-tree");
    await expect(filesTree).toBeVisible({ timeout: 15_000 });

    const verifiedRows: {
      relPath: string;
      responsePath: string;
      sourceSurface: "changed-files-card" | "files-tree";
      readStatus: number;
      uniqueMarkerVisible: boolean;
      attached: boolean;
    }[] = [];

    for (const f of filesSpec) {
      const marker = f.body.trim().split("\n").at(-1) ?? "";
      const cardRows = changedCard.locator("button[data-changed-path]");
      const cardIndex = await cardRows.evaluateAll(
        (els, expected) => els.findIndex((el) => el.getAttribute("data-changed-path") === expected),
        f.relPath,
      );

      let sourceSurface: "changed-files-card" | "files-tree" = "changed-files-card";
      let clickTarget = cardRows.nth(0);
      if (cardIndex >= 0) {
        clickTarget = cardRows.nth(cardIndex);
        expect(await clickTarget.getAttribute("data-changed-kind")).toBe("file");
      } else {
        sourceSurface = "files-tree";
        const treeButtons = filesTree.locator("button");
        const treeIndex = await treeButtons.evaluateAll(
          (els, expectedLeaf) =>
            els.findIndex(
              (el) => (el.querySelector("span.truncate")?.textContent ?? "") === expectedLeaf,
            ),
          f.expectedAttachName,
        );
        expect(treeIndex).toBeGreaterThanOrEqual(0);
        clickTarget = treeButtons.nth(treeIndex);
      }

      const readPromise = page.waitForResponse((res) => {
        if (
          !res.url().includes(`/api/sessions/${encodeURIComponent(sessionId)}/files/content`) ||
          res.request().method() !== "GET"
        ) {
          return false;
        }
        return new URL(res.url()).searchParams.get("path") === f.relPath;
      });
      await clickTarget.click();
      const readRes = await readPromise;
      expect(readRes.status()).toBe(200);
      const readJson = (await readRes.json()) as { path?: string; content?: string };
      expect(readJson.path).toBe(f.relPath);
      expect(readJson.content ?? "").toContain(marker);
      await expect(page.getByText(marker)).toBeVisible({ timeout: 10_000 });

      const attachBtn = page.getByRole("button", { name: `${f.relPath.trim()} 첨부` });
      await expect(attachBtn).toBeVisible({ timeout: 10_000 });
      await attachBtn.click();
      const removeChipBtn = page.getByRole("button", {
        name: `${f.expectedAttachName.trim()} 제거`,
      });
      await expect(removeChipBtn).toBeVisible({ timeout: 10_000 });

      if (f.relPath === '"report.md"' && evidDir) {
        await switchProductTheme(page, server.url, authHeaders, "dark");
        await page.screenshot({ path: join(evidDir, "755c-quoted-report-dark.png") });
      }
      if (f.relPath === "back\\slash.txt" && evidDir) {
        await switchProductTheme(page, server.url, authHeaders, "light");
        await page.screenshot({ path: join(evidDir, "755c-backslash-light.png") });
      }
      await removeChipBtn.click();
      await expect(removeChipBtn).toHaveCount(0, { timeout: 10_000 });

      verifiedRows.push({
        relPath: f.relPath,
        responsePath: readJson.path ?? "",
        sourceSurface,
        readStatus: readRes.status(),
        uniqueMarkerVisible: true,
        attached: true,
      });
    }

    const overflowX = await page.evaluate(() =>
      Math.max(0, document.documentElement.scrollWidth - window.innerWidth),
    );
    expect(overflowX).toBe(0);

    if (evidDir) {
      writeFileSync(
        join(evidDir, "755c-evidence.json"),
        `${JSON.stringify(
          {
            sessionId,
            projectId,
            serverPathEncoding: gitJson.pathEncoding,
            verifiedRows,
            overflowX,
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

test("FilesPanel (#4630): monorepo subdirectory uses server-verified projectPath for nested same-name file and disables sibling", async ({
  browser,
}) => {
  test.setTimeout(120_000);
  const server = await startE2eServer({ useAfStub: true });
  const tempRoot = mkdtempSync(join(tmpdir(), "af-e2e-4630-"));
  const mono = join(tempRoot, "mono");
  const apiDir = join(mono, "packages", "api");
  const nestedSrcDir = join(apiDir, "packages", "api", "src");
  const siblingSrcDir = join(mono, "packages", "api-v2", "src");

  const runGit = (args: string[]) => {
    execFileSync("git", args, {
      cwd: mono,
      env: {
        ...process.env,
        GIT_AUTHOR_NAME: "t",
        GIT_AUTHOR_EMAIL: "t@example.com",
        GIT_COMMITTER_NAME: "t",
        GIT_COMMITTER_EMAIL: "t@example.com",
      },
      stdio: "pipe",
    });
  };

  try {
    mkdirSync(join(apiDir, "src"), { recursive: true });
    mkdirSync(nestedSrcDir, { recursive: true });
    mkdirSync(siblingSrcDir, { recursive: true });
    runGit(["init", "-b", "main"]);
    writeFileSync(join(apiDir, "src", "lib.rs"), "REAL-API-BASE-4630\n", "utf8");
    writeFileSync(join(apiDir, "src", "info.json"), '{"marker":"REAL-INFO-BASE-4630"}\n', "utf8");
    writeFileSync(join(nestedSrcDir, "lib.rs"), "NESTED-API-BASE-4630\n", "utf8");
    writeFileSync(join(nestedSrcDir, "info.json"), '{"marker":"NESTED-INFO-BASE-4630"}\n', "utf8");
    writeFileSync(join(siblingSrcDir, "lib.rs"), "SIBLING-V2-BASE-4630\n", "utf8");
    runGit(["add", "."]);
    runGit(["commit", "-m", "base"]);

    writeFileSync(join(apiDir, "src", "lib.rs"), "REAL-API-MOD-4630\n", "utf8");
    writeFileSync(join(apiDir, "src", "info.json"), '{"marker":"REAL-INFO-MOD-4630"}\n', "utf8");
    writeFileSync(join(nestedSrcDir, "lib.rs"), "NESTED-API-MOD-4630\n", "utf8");
    writeFileSync(join(nestedSrcDir, "info.json"), '{"marker":"NESTED-INFO-MOD-4630"}\n', "utf8");
    writeFileSync(join(siblingSrcDir, "lib.rs"), "SIBLING-V2-MOD-4630\n", "utf8");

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

    const projRes = await fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ source: { type: "local", path: apiDir } }),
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
        purpose: "FilesPanel 4630 ProjectPath Integration",
        title: "FilesPanel 4630 ProjectPath Integration",
        workKey: `task:files-4630-${Date.now()}`,
      }),
    });
    expect(sessRes.status).toBeLessThan(300);
    const sessJson = (await sessRes.json()) as {
      session?: { id: string };
      sessionId?: string;
    };
    const sessionId = sessJson.session?.id ?? sessJson.sessionId ?? "";
    expect(sessionId).not.toBe("");

    const gitRes = await fetch(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/git/status`,
      { headers: authHeaders },
    );
    expect(gitRes.status).toBe(200);
    const gitJson = (await gitRes.json()) as {
      files: { path: string; sessionPath?: string; projectPath?: string }[];
    };
    const nestedStatus = gitJson.files.find(
      (f) => f.path === "packages/api/packages/api/src/lib.rs",
    );
    const siblingStatus = gitJson.files.find((f) => f.path === "packages/api-v2/src/lib.rs");
    expect(nestedStatus?.sessionPath).toBe("packages/api/src/lib.rs");
    expect(nestedStatus?.projectPath).toBe("packages/api/src/lib.rs");
    expect(siblingStatus?.sessionPath).toBeUndefined();
    expect(siblingStatus?.projectPath).toBeUndefined();

    const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const page = await ctx.newPage();
    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });
    await assertUnlocked(page);

    await page.goto(`${server.url}/sessions/${encodeURIComponent(sessionId)}`, {
      waitUntil: "domcontentloaded",
    });
    await assertUnlocked(page);

    const filesTab = page.getByRole("tab", { name: "폴더", exact: true }).first();
    if (!(await filesTab.isVisible())) {
      await page.keyboard.press("Alt+2");
    }
    await expect(filesTab).toBeVisible({ timeout: 15_000 });
    await filesTab.click();

    const changedCard = page.getByTestId("changed-files-card");
    await expect(changedCard).toBeVisible({ timeout: 15_000 });
    const nestedBtn = changedCard.locator(
      'button[data-changed-path="packages/api/packages/api/src/lib.rs"]',
    );
    const nestedJsonBtn = changedCard.locator(
      'button[data-changed-path="packages/api/packages/api/src/info.json"]',
    );
    const siblingBtn = changedCard.locator(
      'button[data-changed-path="packages/api-v2/src/lib.rs"]',
    );
    await expect(nestedBtn).toBeVisible({ timeout: 10_000 });
    await expect(nestedBtn).toHaveAttribute("data-open-origin", "project");
    await expect(nestedBtn).toHaveAttribute("data-open-path", "packages/api/src/lib.rs");
    await expect(nestedJsonBtn).toHaveAttribute("data-open-origin", "project");
    await expect(nestedJsonBtn).toHaveAttribute("data-open-path", "packages/api/src/info.json");
    await expect(siblingBtn).toBeDisabled();

    const contentPromise = page.waitForResponse((res) => {
      if (
        !res.url().includes(`/api/sessions/${encodeURIComponent(sessionId)}/files/content`) ||
        res.request().method() !== "GET"
      ) {
        return false;
      }
      return new URL(res.url()).searchParams.get("path") === "packages/api/src/lib.rs";
    });
    await nestedBtn.click();
    const contentRes = await contentPromise;
    expect(contentRes.status()).toBe(200);
    await expect(page.getByText("NESTED-API-MOD-4630")).toBeVisible({ timeout: 10_000 });
    await expect(page.getByText("REAL-API-MOD-4630")).toHaveCount(0);

    const metaPromise = page.waitForResponse((res) => {
      if (
        !res.url().includes(`/api/projects/${encodeURIComponent(projectId)}/files/meta`) ||
        res.request().method() !== "GET"
      ) {
        return false;
      }
      return new URL(res.url()).searchParams.get("path") === "packages/api/src/info.json";
    });
    await nestedJsonBtn.click();
    const metaRes = await metaPromise;
    expect(metaRes.status()).toBe(200);
    await expect(page.getByText("NESTED-INFO-MOD-4630")).toBeVisible({ timeout: 10_000 });
    await expect(page.getByText("REAL-INFO-MOD-4630")).toHaveCount(0);

    await ctx.close();
  } finally {
    await server.stop();
    rmSync(tempRoot, { recursive: true, force: true });
  }
});

test("FilesPanel (#4630): separate worktree session opens worktree file via session API", async ({
  browser,
}) => {
  test.setTimeout(120_000);
  const server = await startE2eServer({ useAfStub: true });
  const tempRoot = mkdtempSync(join(tmpdir(), "af-e2e-4630-wt-"));
  const mono = join(tempRoot, "mono");
  const wtDir = join(tempRoot, "wt");

  const runGit = (args: string[]) => {
    execFileSync("git", args, {
      cwd: mono,
      env: {
        ...process.env,
        GIT_AUTHOR_NAME: "t",
        GIT_AUTHOR_EMAIL: "t@example.com",
        GIT_COMMITTER_NAME: "t",
        GIT_COMMITTER_EMAIL: "t@example.com",
      },
      stdio: "pipe",
    });
  };

  try {
    mkdirSync(join(mono, "packages", "api", "src"), { recursive: true });
    runGit(["init", "-b", "main"]);
    writeFileSync(join(mono, "packages", "api", "src", "lib.rs"), "REAL-API-BASE-4630\n", "utf8");
    runGit(["add", "."]);
    runGit(["commit", "-m", "base"]);
    runGit(["worktree", "add", "-b", "wt-4630", wtDir]);

    writeFileSync(join(mono, "packages", "api", "src", "lib.rs"), "REAL-API-MOD-4630\n", "utf8");
    writeFileSync(join(wtDir, "packages", "api", "src", "lib.rs"), "WT-ONLY-MOD-4630\n", "utf8");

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

    const projRes = await fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ source: { type: "local", path: mono } }),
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
        cwd: wtDir,
        worktreePath: wtDir,
        purpose: "FilesPanel 4630 Worktree Integration",
        title: "FilesPanel 4630 Worktree Integration",
        workKey: `task:files-4630-wt-${Date.now()}`,
      }),
    });
    expect(sessRes.status).toBeLessThan(300);
    const sessJson = (await sessRes.json()) as {
      session?: { id: string };
      sessionId?: string;
    };
    const sessionId = sessJson.session?.id ?? sessJson.sessionId ?? "";
    expect(sessionId).not.toBe("");

    const gitRes = await fetch(
      `${server.url}/api/sessions/${encodeURIComponent(sessionId)}/git/status`,
      { headers: authHeaders },
    );
    expect(gitRes.status).toBe(200);
    const gitJson = (await gitRes.json()) as {
      files: { path: string; sessionPath?: string; projectPath?: string }[];
    };
    const wtStatus = gitJson.files.find((f) => f.path === "packages/api/src/lib.rs");
    expect(wtStatus?.sessionPath).toBe("packages/api/src/lib.rs");
    expect(wtStatus?.projectPath).toBeUndefined();

    const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const page = await ctx.newPage();
    const projectFileCalls: string[] = [];
    page.on("request", (req) => {
      if (req.url().includes(`/api/projects/${encodeURIComponent(projectId)}/files/`)) {
        projectFileCalls.push(req.url());
      }
    });
    await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
    await page.waitForURL((u) => !u.pathname.startsWith("/auth/callback"), { timeout: 15_000 });
    await assertUnlocked(page);

    await page.goto(`${server.url}/sessions/${encodeURIComponent(sessionId)}`, {
      waitUntil: "domcontentloaded",
    });
    await assertUnlocked(page);

    const filesTab = page.getByRole("tab", { name: "폴더", exact: true }).first();
    if (!(await filesTab.isVisible())) {
      await page.keyboard.press("Alt+2");
    }
    await expect(filesTab).toBeVisible({ timeout: 15_000 });
    await filesTab.click();

    const changedCard = page.getByTestId("changed-files-card");
    await expect(changedCard).toBeVisible({ timeout: 15_000 });
    const wtBtn = changedCard.locator('button[data-changed-path="packages/api/src/lib.rs"]');
    await expect(wtBtn).toBeVisible({ timeout: 10_000 });
    await expect(wtBtn).toHaveAttribute("data-open-origin", "session");
    await expect(wtBtn).toHaveAttribute("data-open-path", "packages/api/src/lib.rs");

    const contentPromise = page.waitForResponse((res) => {
      if (
        !res.url().includes(`/api/sessions/${encodeURIComponent(sessionId)}/files/content`) ||
        res.request().method() !== "GET"
      ) {
        return false;
      }
      return new URL(res.url()).searchParams.get("path") === "packages/api/src/lib.rs";
    });
    await wtBtn.click();
    const contentRes = await contentPromise;
    expect(contentRes.status()).toBe(200);
    await expect(page.getByText("WT-ONLY-MOD-4630")).toBeVisible({ timeout: 10_000 });
    await expect(page.getByText("REAL-API-MOD-4630")).toHaveCount(0);
    expect(projectFileCalls).toEqual([]);

    await ctx.close();
  } finally {
    await server.stop();
    rmSync(tempRoot, { recursive: true, force: true });
  }
});

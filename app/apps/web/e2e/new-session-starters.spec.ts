import { execFileSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { makeTempRepo, startE2eServer } from "./support/server";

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

async function ensureLocalProjectId(page: Page): Promise<string> {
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

function makeTempGithubRemoteRepo(dir: string): string {
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "README.md"), "# sc2-pending-check\n", "utf8");
  execFileSync("git", ["init", "-b", "main"], { cwd: dir });
  execFileSync("git", ["config", "user.email", "test@example.com"], { cwd: dir });
  execFileSync("git", ["config", "user.name", "Test User"], { cwd: dir });
  execFileSync("git", ["add", "README.md"], { cwd: dir });
  execFileSync("git", ["commit", "-m", "init"], { cwd: dir });
  execFileSync(
    "git",
    ["remote", "add", "origin", "https://github.com/example/sc2-pending-check.git"],
    { cwd: dir },
  );
  return dir;
}

function isSessionDiffReadPath(rawUrl: string): boolean {
  try {
    return /^\/api\/sessions\/[^/]+\/diff$/.test(new URL(rawUrl).pathname);
  } catch {
    return false;
  }
}

async function expectNoHorizontalScroll(page: Page, label: string) {
  const overflow = await page.evaluate(
    () => document.documentElement.scrollWidth - window.innerWidth,
  );
  expect(overflow, `${label} scrolls horizontally`).toBeLessThanOrEqual(0);
}

async function expectSymmetricPadding(page: Page, testId: string) {
  const metrics = await page.getByTestId(testId).evaluate((el) => {
    const style = getComputedStyle(el);
    return {
      top: Number.parseFloat(style.paddingTop),
      bottom: Number.parseFloat(style.paddingBottom),
    };
  });
  expect(Math.abs(metrics.top - metrics.bottom)).toBeLessThanOrEqual(1.5);
}

let localProjectId = "";

test.beforeAll(async ({ browser }) => {
  const page = await browser.newPage();
  await api(page, "POST", "/setup/complete", {});
  localProjectId = await ensureLocalProjectId(page);
  await page.close();
});

test("local project desktop wide web (1440x900): starters, guide, draft/undo protection, policy block, reload recovery, and zero side effects before explicit send", async ({
  browser,
}) => {
  const context = await browser.newContext({
    viewport: { width: 1440, height: 900 },
  });
  const page = await context.newPage();
  const mutations: { method: string; url: string }[] = [];
  const sessionPosts: string[] = [];
  const sessionDiffReads: string[] = [];
  const githubIssueCalls: string[] = [];

  try {
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${localProjectId}/new`);
    const root = page.getByTestId("new-session");
    await expect(root).toBeVisible();
    await expect(page.getByTestId("new-session-starters-panel")).toBeVisible();

    page.on("request", (req) => {
      const method = req.method();
      const url = req.url();
      if (/\/api\/projects\/[^/]+\/github\/(issues|issue|sync)/.test(url)) {
        githubIssueCalls.push(`${method} ${url}`);
      }
      if (url.includes("/api/") && ["POST", "PUT", "PATCH", "DELETE"].includes(method)) {
        if (method === "POST" && isSessionDiffReadPath(url)) {
          sessionDiffReads.push(url);
          return;
        }
        if (!url.includes("/api/policy/evaluate")) {
          mutations.push({ method, url });
        }
        if (method === "POST" && /\/api\/sessions(\b|\/)/.test(url)) {
          sessionPosts.push(url);
        }
      }
    });

    await expectNoHorizontalScroll(page, "desktop 1440x900 light");
    await expectSymmetricPadding(page, "new-session-starters-panel");
    await expectSymmetricPadding(page, "starter-card-guide");
    await expectSymmetricPadding(page, "starter-card-run_project");

    const gridCols = await page
      .getByTestId("starter-examples-grid")
      .evaluate((el) => getComputedStyle(el).gridTemplateColumns.split(" ").length);
    expect(gridCols).toBe(3);

    const readTokenSpacing = () =>
      page.evaluate(() => {
        const panel = document.querySelector('[data-testid="new-session-starters-panel"]');
        const guideCard = document.querySelector('[data-testid="starter-card-guide"]');
        const runCardEl = document.querySelector('[data-testid="starter-card-run_project"]');
        const grid = document.querySelector('[data-testid="starter-examples-grid"]');
        if (!panel || !guideCard || !runCardEl || !grid) return null;
        return {
          panelPadTop: Number.parseFloat(getComputedStyle(panel).paddingTop),
          guidePadTop: Number.parseFloat(getComputedStyle(guideCard).paddingTop),
          runPadTop: Number.parseFloat(getComputedStyle(runCardEl).paddingTop),
          gridRowGap: Number.parseFloat(getComputedStyle(grid).rowGap),
          gridColGap: Number.parseFloat(getComputedStyle(grid).columnGap),
        };
      });

    const baselineSpacing = await readTokenSpacing();
    expect(baselineSpacing).toEqual({
      panelPadTop: 16,
      guidePadTop: 16,
      runPadTop: 16,
      gridRowGap: 12,
      gridColGap: 12,
    });

    await page.evaluate(() => {
      document.documentElement.style.setProperty("--s4u", "22px");
      document.documentElement.style.setProperty("--s3u", "18px");
    });
    try {
      const updatedSpacing = await readTokenSpacing();
      expect(updatedSpacing).toEqual({
        panelPadTop: 22,
        guidePadTop: 22,
        runPadTop: 22,
        gridRowGap: 18,
        gridColGap: 18,
      });
    } finally {
      await page.evaluate(() => {
        document.documentElement.style.removeProperty("--s4u");
        document.documentElement.style.removeProperty("--s3u");
      });
    }

    for (const id of [
      "starter-card-guide",
      "starter-card-run_project",
      "starter-card-plan_change",
    ]) {
      const box = await page.getByTestId(id).boundingBox();
      expect(box?.height ?? 0, id).toBeGreaterThanOrEqual(43.5);
    }

    const input = root.locator("textarea").first();
    const inputBox = await input.boundingBox();
    expect(inputBox).not.toBeNull();
    expect((inputBox?.y ?? 0) + (inputBox?.height ?? 0)).toBeLessThanOrEqual(900);

    await page.evaluate(() => {
      document.documentElement.classList.add("dark");
      document.documentElement.setAttribute("data-theme", "dark");
    });
    await expectNoHorizontalScroll(page, "desktop 1440x900 dark");
    await expect(page.getByTestId("new-session-starters-panel")).toBeVisible();

    await page.getByTestId("starter-card-guide").click();
    const guide = page.getByTestId("new-session-guide");
    await expect(guide).toBeVisible();
    await expect(page.getByTestId("starter-guide-at")).toBeVisible();
    await expect(page.getByTestId("starter-guide-slash")).toBeVisible();
    await page.getByTestId("starter-guide-close").click();
    await expect(guide).toBeHidden();
    await expect(page.getByTestId("starter-card-guide")).toBeFocused();

    const runCard = page.getByTestId("starter-card-run_project");
    await runCard.dblclick();
    const filledText = await input.inputValue();
    expect(filledText.length).toBeGreaterThan(20);
    const caretPos = await input.evaluate((el) => ({
      start: (el as HTMLTextAreaElement).selectionStart,
      end: (el as HTMLTextAreaElement).selectionEnd,
      len: (el as HTMLTextAreaElement).value.length,
    }));
    expect(caretPos.start).toBe(caretPos.len);
    expect(caretPos.end).toBe(caretPos.len);
    await expect(page.getByTestId("new-session-starters-collapsed")).toBeVisible();
    expect(mutations).toEqual([]);
    expect(sessionPosts).toEqual([]);
    expect(githubIssueCalls).toEqual([]);

    await page.reload();
    await expect(page.getByTestId("new-session")).toBeVisible();
    await expect(input).toHaveValue(filledText);
    await expect(page.getByTestId("new-session-starters-collapsed")).toBeVisible();

    await page.getByTestId("starter-reopen").click();
    await page.getByTestId("starter-card-plan_change").click();
    const overwriteDialog = page.getByTestId("starter-overwrite-dialog");
    await expect(overwriteDialog).toBeVisible();
    await expect(input).toHaveValue(filledText);
    await page.getByTestId("starter-overwrite-append").click();
    const appendedText = await input.inputValue();
    expect(appendedText).toContain(filledText);
    expect(appendedText.length).toBeGreaterThan(filledText.length);

    await page.getByTestId("starter-undo-replace").click();
    await expect(input).toHaveValue(filledText);
    await expect(page.getByTestId("new-session-starters-collapsed")).toBeVisible();

    await page.getByTestId("starter-reopen").click();
    await page.getByTestId("starter-card-plan_change").click();
    await page.getByTestId("starter-overwrite-replace").click();
    await expect(page.getByTestId("starter-undo-replace")).toBeVisible();
    await input.fill(`${await input.inputValue()} edited`);
    await expect(page.getByTestId("starter-undo-replace")).toBeHidden();

    const snapBeforePolicy = await api<{
      settings: { providers: { allowlist?: unknown } };
    }>(page, "GET", "/snapshot");
    const originalAllowlist = snapBeforePolicy.settings.providers.allowlist ?? null;
    await api(page, "PATCH", "/settings", {
      providers: {
        allowlist: [{ provider: "codex", model: "unmatched-policy-model", account: "default" }],
      },
    });
    try {
      await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${localProjectId}/new`);
      await expect(page.getByTestId("new-session")).toBeVisible();
      await page.getByTestId("starter-reopen").click();
      const blocked = page.getByTestId("starter-blocked-note");
      await expect(blocked).toBeVisible();
      await expect(blocked).toHaveAttribute("data-block-kind", "policy_blocked");
      await expect(page.getByTestId("starter-card-run_project")).toBeDisabled();
      await expect(page.getByTestId("starter-card-guide")).toBeEnabled();
      await page.getByTestId("starter-card-guide").click();
      await expect(page.getByTestId("new-session-guide")).toBeVisible();
      await page.getByTestId("starter-guide-close").click();

      await input.press("Enter");
      await input.press("Enter");
      expect(sessionPosts).toEqual([]);
    } finally {
      await api(page, "PATCH", "/settings", {
        providers: { allowlist: originalAllowlist },
      });
    }

    await context.setOffline(true);
    const offlineNotice = page.getByTestId("starter-issue-status");
    await expect(offlineNotice).toHaveAttribute("data-issue-status", "offline");
    await expect(offlineNotice).toBeVisible();
    await expect(offlineNotice).toContainText(/오프라인 상태여서|You are offline/i);
    await page.getByTestId("starter-card-guide").click();
    await expect(page.getByTestId("new-session-guide")).toBeInViewport({ ratio: 1 });
    await page.getByTestId("starter-guide-close").click();
    await context.setOffline(false);

    expect(mutations).toEqual([]);
    expect(sessionPosts).toEqual([]);
    expect(sessionDiffReads).toEqual([]);
    expect(githubIssueCalls).toEqual([]);

    await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${localProjectId}/new`);
    await expect(page.getByTestId("new-session")).toBeVisible();
    await input.fill("Run explicit starter send check");
    await input.press("Enter");
    await expect(page).toHaveURL(/\/sessions\//);
    const sessionPath = `/api${new URL(page.url()).pathname}`;
    expect(sessionPosts.map((url) => new URL(url).pathname)).toEqual(["/api/sessions"]);
    expect(sessionDiffReads.every((url) => new URL(url).pathname === `${sessionPath}/diff`)).toBe(
      true,
    );
    expect(githubIssueCalls).toEqual([]);
  } finally {
    await context.close();
  }
});

test("github-kind project reads only starter issues before sync and never posts on suggestion selection", async ({
  browser,
}, testInfo) => {
  const starterIssueCalls: string[] = [];
  const repoDir = makeTempGithubRemoteRepo(testInfo.outputPath("sc2-gh-repo"));
  const context = await browser.newContext({
    viewport: { width: 1440, height: 900 },
  });
  const page = await context.newPage();
  const githubIssueCalls: string[] = [];
  const sessionPosts: string[] = [];
  let createdProjectId: string | null = null;

  try {
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    const created = await api<{ project: { id: string; kind: string } }>(
      page,
      "POST",
      "/projects",
      {
        source: { type: "local", path: repoDir },
      },
    );
    createdProjectId = created.project.id;
    expect(created.project.kind).toBe("github");

    const linkedStart = await api<{ status: string; sessionId: string }>(
      page,
      "POST",
      "/sessions",
      {
        projectId: createdProjectId,
        purpose: "SC2 explicitly linked issue check",
        issue: {
          number: 42,
          url: "https://github.com/example/sc2-pending-check/issues/42",
          title: "Synthetic linked issue for SC1 boundary verification",
        },
      },
    );
    expect(linkedStart.status).toBe("started");

    const snap = await api<{
      sessions: { id: string; projectId: string | null; issue: { number: number } | null }[];
    }>(page, "GET", "/snapshot");
    expect(
      snap.sessions.some(
        (session) =>
          session.id === linkedStart.sessionId &&
          session.projectId === createdProjectId &&
          session.issue?.number === 42,
      ),
    ).toBe(true);

    page.on("request", (req) => {
      const url = req.url();
      if (/\/api\/projects\/[^/]+\/starter-issues/.test(url)) {
        starterIssueCalls.push(req.method());
      }
      if (/\/api\/projects\/[^/]+\/github\/(issues|issue|sync)/.test(url)) {
        githubIssueCalls.push(`${req.method()} ${url}`);
      }
      if (req.method() === "POST" && /\/api\/sessions(\b|\/)/.test(url)) {
        sessionPosts.push(url);
      }
    });

    await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${createdProjectId}/new`);
    await expect(page.getByTestId("new-session")).toBeVisible();
    const status = page.getByTestId("starter-issue-status");
    await expect(status).toBeVisible();
    await expect(status).toHaveAttribute("data-issue-status", "never_synced");
    expect([...new Set(starterIssueCalls)]).toEqual(["GET"]);

    await page.getByTestId("starter-card-guide").click();
    await expect(page.getByTestId("new-session-guide")).toBeVisible();
    await page.getByTestId("starter-guide-close").click();
    await page.getByTestId("starter-card-run_project").click();
    await expect(page.getByTestId("new-session-starters-collapsed")).toBeVisible();

    expect(githubIssueCalls).toEqual([]);
    expect(sessionPosts).toEqual([]);
  } finally {
    if (createdProjectId) {
      const delRes = await page.request.fetch(
        `${env("CODEDEN_E2E_URL")}/api/projects/${createdProjectId}`,
        {
          method: "DELETE",
          headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
        },
      );
      expect(delRes.ok(), `DELETE /projects/${createdProjectId}: ${delRes.status()}`).toBe(true);
      const afterSnap = await api<{ projects: { id: string }[] }>(page, "GET", "/snapshot");
      expect(afterSnap.projects.some((p) => p.id === createdProjectId)).toBe(false);
    }
    await context.close();
    rmSync(repoDir, { recursive: true, force: true });
  }
});

test("local project touch web (390x844, hasTouch: true): compact priority view, tap targets >= 44px, and zero side effects on tap", async ({
  browser,
}) => {
  const context = await browser.newContext({
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
  });
  const page = await context.newPage();
  const sessionPosts: string[] = [];
  const githubIssueCalls: string[] = [];

  try {
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${localProjectId}/new`);
    const root = page.getByTestId("new-session");
    await expect(root).toBeVisible();
    await expect(page.getByTestId("new-session-starters-panel")).toBeVisible();

    page.on("request", (req) => {
      const url = req.url();
      if (/\/api\/projects\/[^/]+\/github\/(issues|issue|sync)/.test(url)) {
        githubIssueCalls.push(`${req.method()} ${url}`);
      }
      if (req.method() === "POST" && /\/api\/sessions(\b|\/)/.test(url)) {
        sessionPosts.push(url);
      }
    });

    await expectNoHorizontalScroll(page, "touch 390x844 initial");
    await expectSymmetricPadding(page, "new-session-starters-panel");

    const input = root.locator("textarea").first();
    const inputBox = await input.boundingBox();
    expect(inputBox).not.toBeNull();
    expect((inputBox?.y ?? 0) + (inputBox?.height ?? 0)).toBeLessThanOrEqual(844);

    const expandBtn = page.getByTestId("starter-expand-mobile");
    await expect(expandBtn).toBeVisible();
    expect((await expandBtn.boundingBox())?.height ?? 0).toBeGreaterThanOrEqual(43.5);
    await expect(page.getByTestId("starter-card-plan_change")).toBeHidden();

    await expandBtn.tap();
    await expect(page.getByTestId("starter-card-plan_change")).toBeVisible();
    await expectNoHorizontalScroll(page, "touch 390x844 expanded");

    for (const id of [
      "starter-card-guide",
      "starter-card-run_project",
      "starter-card-plan_change",
    ]) {
      const box = await page.getByTestId(id).boundingBox();
      expect(box?.height ?? 0, id).toBeGreaterThanOrEqual(43.5);
    }

    await page.getByTestId("starter-card-guide").tap();
    await expect(page.getByTestId("new-session-guide")).toBeInViewport({ ratio: 1 });
    await page.getByTestId("starter-guide-close").tap();
    await expect(page.getByTestId("new-session-guide")).toBeHidden();

    await page.getByTestId("starter-card-run_project").tap();
    expect((await input.inputValue()).length).toBeGreaterThan(20);
    await expect(page.getByTestId("new-session-starters-collapsed")).toBeVisible();
    expect(sessionPosts).toEqual([]);
    expect(githubIssueCalls).toEqual([]);
  } finally {
    await context.close();
  }
});

test("project failed-session link (#1009/#1193): scopes to active project, preserves draft & attachment with 0 POSTs, clears on switch/401, and holds 360px/1280px dark/light bounds", async ({
  browser,
}) => {
  test.setTimeout(90_000);
  const stubRoot = mkdtempSync(join(tmpdir(), "af-1009-fail-stub-"));
  const fakeBin = join(stubRoot, "bin");
  mkdirSync(fakeBin, { recursive: true });
  const stubScript = join(stubRoot, "claude-fail-stub.mjs");
  const stubModePath = join(stubRoot, "stub-mode.txt");
  writeFileSync(stubModePath, "fail", "utf8");
  writeFileSync(
    stubScript,
    `import { readFileSync } from "node:fs";
const args = process.argv.slice(2);
if (args[0] === "--version") { console.log("2.1.300 (Claude Code)"); process.exit(0); }
if (args[0] === "auth") { console.log(JSON.stringify({ loggedIn: true, authMethod: "oauth", email: "qa-stub@example.invalid" })); process.exit(0); }
const mode = readFileSync(${JSON.stringify(stubModePath)}, "utf8").trim();
if (mode === "ok") {
  console.log(JSON.stringify({ type: "assistant", message: { id: "msg-ok-1", role: "assistant", content: [{ type: "text", text: "recovered ok" }] }, session_id: "stub-ok-1" }));
  console.log(JSON.stringify({ type: "result", subtype: "success", is_error: false, result: "recovered ok", session_id: "stub-ok-1" }));
  process.exit(0);
}
console.log(JSON.stringify({ type: "result", subtype: "error_during_execution", is_error: true, result: "Simulated failure for #1009 link verification", session_id: "stub-fail-1" }));
process.exit(1);
`,
    "utf8",
  );
  const claudeBin = join(fakeBin, "claude");
  writeFileSync(
    claudeBin,
    `#!/bin/sh\nexec '${process.execPath.replaceAll("'", "'\\''")}' '${stubScript.replaceAll("'", "'\\''")}' "$@"\n`,
    "utf8",
  );
  chmodSync(claudeBin, 0o755);

  const otherRepoDir = join(stubRoot, "other-repo");
  mkdirSync(otherRepoDir, { recursive: true });
  const otherRepo = makeTempRepo(otherRepoDir);

  const server = await startE2eServer({
    env: (_base, baseEnv) => ({
      ...baseEnv,
      AFDESK_TEST_PROVIDER_BIN: claudeBin,
      AFDESK_DISABLE_LIVE_MODEL_DISCOVERY: "1",
    }),
  });

  const evidenceDir = process.env.AF_1009_EVIDENCE_DIR ?? "";
  if (evidenceDir) mkdirSync(evidenceDir, { recursive: true });

  const srvApi = async <T>(method: string, path: string, body?: unknown): Promise<T> => {
    const headers: Record<string, string> = { authorization: `Bearer ${server.token}` };
    if (body !== undefined) headers["content-type"] = "application/json";
    const res = await fetch(`${server.url}/api${path}`, {
      method,
      headers,
      body: body !== undefined ? JSON.stringify(body) : undefined,
    });
    expect(res.ok, `${method} ${path} -> ${res.status}`).toBe(true);
    return (await res.json()) as T;
  };

  try {
    await srvApi("POST", "/setup/complete", {});
    const { project: projectA } = await srvApi<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const { project: projectB } = await srvApi<{ project: { id: string } }>("POST", "/projects", {
      source: { type: "local", path: otherRepo },
    });

    const created = await srvApi<{ session?: { id: string }; sessionId?: string }>(
      "POST",
      "/sessions",
      {
        projectId: projectA.id,
        role: "agent",
        provider: "claude",
        purpose: "결제 회귀 실패 작업",
        workKey: "task:fail-link-1009",
      },
    );
    const failedSessionId = created.session?.id ?? created.sessionId ?? "";
    expect(failedSessionId).toBeTruthy();

    await srvApi("POST", `/sessions/${failedSessionId}/messages`, {
      text: "trigger deterministic failure",
    });

    await expect
      .poll(
        async () => {
          const detail = await srvApi<{ turns: { status: string }[] }>(
            "GET",
            `/sessions/${failedSessionId}/snapshot?turns=1`,
          );
          return detail.turns.at(-1)?.status;
        },
        { timeout: 15_000 },
      )
      .toBe("failed");

    const measurements: Record<string, unknown> = {};
    for (const theme of ["dark", "light"] as const) {
      await srvApi("PATCH", "/settings", { appearance: { theme, language: "ko" } });
      for (const vp of [
        { name: "1280x800", width: 1280, height: 800, hasTouch: false },
        { name: "360x740", width: 360, height: 740, hasTouch: true },
      ]) {
        const ctx = await browser.newContext({
          viewport: { width: vp.width, height: vp.height },
          hasTouch: vp.hasTouch,
          colorScheme: theme,
          locale: "ko-KR",
        });
        const page = await ctx.newPage();
        try {
          await page.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
          await page.goto(`${server.url}/projects/${projectA.id}/new`, {
            waitUntil: "networkidle",
          });
          const link = page.getByTestId("starter-last-failure-link");
          await expect(link).toBeVisible();
          await expect(link).toHaveAttribute("data-session-id", failedSessionId);
          await expect(link).toHaveAttribute("data-project-id", projectA.id);
          await expect(page.getByTestId("starter-issues-section")).toHaveCount(0);
          await expectNoHorizontalScroll(page, `${theme} ${vp.name}`);
          await expectSymmetricPadding(page, "starter-last-failure-link");
          const box = await link.boundingBox();
          expect(box?.height ?? 0, `${theme} ${vp.name} min height`).toBeGreaterThanOrEqual(43.5);
          measurements[`${theme}-${vp.name}`] = {
            overflowX: await page.evaluate(
              () => document.documentElement.scrollWidth - window.innerWidth,
            ),
            rect: box,
          };
          if (evidenceDir) {
            await link.scrollIntoViewIfNeeded();
            await page.screenshot({
              path: join(evidenceDir, `failed-link-${theme}-${vp.name}.png`),
              animations: "disabled",
            });
          }

          if (theme === "dark" && vp.name === "1280x800") {
            const sessionPosts: string[] = [];
            const sessionDiffReads: string[] = [];
            page.on("request", (req) => {
              if (req.method() === "POST" && isSessionDiffReadPath(req.url())) {
                sessionDiffReads.push(req.url());
                return;
              }
              if (req.method() === "POST" && /\/api\/sessions(\b|\/)/.test(req.url())) {
                sessionPosts.push(req.url());
              }
            });
            const ta = page.locator("textarea").first();
            await ta.fill("실패 대화 이동 전 유지 초안");
            await page
              .locator('input[type="file"]')
              .first()
              .setInputFiles({
                name: "draft-keep.txt",
                mimeType: "text/plain",
                buffer: Buffer.from("keep-before-nav-1009", "utf8"),
              });
            await expect(page.getByRole("button", { name: "Remove draft-keep.txt" })).toBeVisible();
            await expect(link).toBeVisible();
            expect(sessionPosts).toEqual([]);
            expect(sessionDiffReads).toEqual([]);

            await link.click();
            await page.waitForURL(new RegExp(`/sessions/${failedSessionId}`), { timeout: 10_000 });
            expect(sessionPosts).toEqual([]);
            expect(
              sessionDiffReads.every(
                (url) => new URL(url).pathname === `/api/sessions/${failedSessionId}/diff`,
              ),
            ).toBe(true);

            await page.goto(`${server.url}/projects/${projectA.id}/new`, {
              waitUntil: "networkidle",
            });
            await expect(page.locator("textarea").first()).toHaveValue(
              "실패 대화 이동 전 유지 초안",
            );
            await expect(page.getByRole("button", { name: "Remove draft-keep.txt" })).toBeVisible();

            await page.goto(`${server.url}/projects/${projectB.id}/new`, {
              waitUntil: "networkidle",
            });
            await expect(page.getByTestId("new-session")).toHaveAttribute(
              "data-project-id",
              projectB.id,
            );
            await expect(page.getByTestId("starter-last-failure-link")).toHaveCount(0);

            await page.goto(`${server.url}/projects/${projectA.id}/new`, {
              waitUntil: "networkidle",
            });
            await expect(page.getByTestId("starter-last-failure-link")).toBeVisible();
            await ctx.clearCookies();
            await page.reload({ waitUntil: "domcontentloaded" });
            await expect(page.getByTestId("starter-last-failure-link")).toHaveCount(0);
          }
        } finally {
          await ctx.close();
        }
      }
    }
    writeFileSync(stubModePath, "ok", "utf8");
    await srvApi("POST", `/sessions/${failedSessionId}/messages`, {
      text: "succeed on subsequent turn",
    });
    await expect
      .poll(
        async () => {
          const detail = await srvApi<{ turns: { status: string }[] }>(
            "GET",
            `/sessions/${failedSessionId}/snapshot?turns=1`,
          );
          return detail.turns.at(-1)?.status;
        },
        { timeout: 15_000 },
      )
      .toBe("completed");

    const recoverCtx = await browser.newContext({
      viewport: { width: 1280, height: 800 },
      colorScheme: "dark",
      locale: "ko-KR",
    });
    try {
      const recoverPage = await recoverCtx.newPage();
      await recoverPage.goto(server.launchUrl, { waitUntil: "domcontentloaded" });
      await recoverPage.goto(`${server.url}/projects/${projectA.id}/new`, {
        waitUntil: "networkidle",
      });
      await expect(recoverPage.getByTestId("new-session-starters-panel")).toBeVisible();
      await expect(recoverPage.getByTestId("starter-last-failure-link")).toHaveCount(0);
    } finally {
      await recoverCtx.close();
    }

    if (evidenceDir) {
      writeFileSync(
        join(evidenceDir, "measurements.json"),
        `${JSON.stringify(measurements, null, 2)}\n`,
        "utf8",
      );
    }
  } finally {
    await server.stop();
    rmSync(stubRoot, { recursive: true, force: true });
  }
});

test("github-kind project suppresses starter issues on code -> manuscript material switch, preserves raw draft & attachment across undo, and sends 0 POSTs before explicit send", async ({
  browser,
}, testInfo) => {
  const repoDir = makeTempGithubRemoteRepo(testInfo.outputPath("sc2-gh-materials-repo"));
  mkdirSync(join(repoDir, "src"), { recursive: true });
  mkdirSync(join(repoDir, "docs"), { recursive: true });
  writeFileSync(join(repoDir, "src", "app.ts"), "export const ready = true;\n", "utf8");
  writeFileSync(join(repoDir, "docs", "manuscript.md"), "# 1장 초고\n본문 초안입니다.\n", "utf8");
  execFileSync("git", ["add", "src/app.ts", "docs/manuscript.md"], { cwd: repoDir });
  execFileSync("git", ["commit", "-q", "-m", "add code and manuscript materials"], {
    cwd: repoDir,
  });

  const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  const page = await context.newPage();
  const sessionPosts: string[] = [];
  const githubMutationPosts: string[] = [];
  let createdProjectId: string | null = null;

  try {
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    const created = await api<{ project: { id: string; kind: string } }>(
      page,
      "POST",
      "/projects",
      {
        source: { type: "local", path: repoDir },
      },
    );
    createdProjectId = created.project.id;
    expect(created.project.kind).toBe("github");

    const materialsRes = await api<{
      items: { materialId: string; kind: string; relPath: string }[];
    }>(page, "GET", `/projects/${createdProjectId}/materials?limit=20`);
    const codeMat = materialsRes.items.find((m) => m.relPath === "src/app.ts" && m.kind === "code");
    const docMat = materialsRes.items.find(
      (m) => m.relPath === "docs/manuscript.md" && m.kind === "document",
    );
    expect(codeMat, JSON.stringify(materialsRes.items)).toBeTruthy();
    expect(docMat, JSON.stringify(materialsRes.items)).toBeTruthy();

    page.on("request", (req) => {
      if (req.method() === "POST") {
        if (/\/api\/sessions(\b|\/)/.test(req.url())) {
          sessionPosts.push(req.url());
        }
        if (/\/api\/projects\/[^/]+\/(github|starter-issues)/.test(req.url())) {
          githubMutationPosts.push(req.url());
        }
      }
    });

    await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${createdProjectId}/new`, {
      waitUntil: "networkidle",
    });
    await expect(page.getByTestId("new-session-starters-panel")).toBeVisible();
    await expect(page.getByTestId("starter-issue-status")).toBeVisible();
    await expect(page.getByTestId("new-session-materials")).toBeVisible();

    const ta = page.locator("textarea").first();
    await page.getByTestId(`new-session-materials-select-${codeMat?.materialId}`).click();
    await page.getByTestId("starter-reopen").click();
    await expect(page.getByTestId("new-session-starters-panel")).toBeVisible();
    await expect(page.getByTestId("starter-issue-status")).toBeVisible();

    await ta.fill("");
    await page.getByTestId(`new-session-materials-select-${docMat?.materialId}`).click();
    await page.getByTestId("starter-reopen").click();
    await expect(page.getByTestId("new-session-starters-panel")).toBeVisible();
    await expect(page.getByTestId("starter-issues-section")).toHaveCount(0);
    await expect(page.getByTestId("starter-issue-detail")).toHaveCount(0);
    await expect(page.getByTestId("starter-issue-status")).toHaveCount(0);
    await expect(page.getByTestId("starter-issue-detail-blocked")).toHaveCount(0);

    await ta.fill("원고 초안 메모   ");
    await page
      .locator('input[type="file"]')
      .first()
      .setInputFiles({
        name: "notes.txt",
        mimeType: "text/plain",
        buffer: Buffer.from("raw-attachment-742a", "utf8"),
      });
    await expect(page.getByRole("button", { name: "Remove notes.txt" })).toBeVisible();

    await page.getByTestId("starter-reopen").click();
    await page.getByTestId("starter-card-run_project").click();
    const dialog = page.getByTestId("starter-overwrite-dialog");
    await expect(dialog).toBeVisible();
    await expect(dialog.getByTestId("starter-overwrite-preview")).toHaveText("원고 초안 메모   ");
    await expect(dialog.getByTestId("starter-overwrite-attachments")).toContainText("1");
    await dialog.getByTestId("starter-overwrite-append").click();
    await expect(dialog).toBeHidden();

    const appended = await ta.inputValue();
    expect(appended.startsWith("원고 초안 메모   \n")).toBe(true);
    await expect(page.getByRole("button", { name: "Remove notes.txt" })).toBeVisible();

    await page.getByTestId("starter-undo-replace").click();
    await expect(ta).toHaveValue("원고 초안 메모   ");
    await expect(page.getByRole("button", { name: "Remove notes.txt" })).toBeVisible();

    await ta.fill("");
    await page.getByRole("button", { name: "Remove notes.txt" }).click();
    await page.getByTestId(`new-session-materials-select-${codeMat?.materialId}`).click();
    await page.getByTestId("starter-reopen").click();
    await expect(page.getByTestId("starter-issue-status")).toBeVisible();

    await expectNoHorizontalScroll(page, "github material switch 1440");
    expect(sessionPosts).toEqual([]);
    expect(githubMutationPosts).toEqual([]);
  } finally {
    if (createdProjectId) {
      await api(page, "DELETE", `/projects/${createdProjectId}`).catch(() => {});
    }
    await context.close();
  }
});

test("PM GitHub project hides starter issues on manuscript and event-notes switch, restores on code return, and preserves raw draft/attachment with 0 POSTs", async ({
  browser,
}) => {
  const context = await browser.newContext({
    viewport: { width: 1280, height: 800 },
  });
  const page = await context.newPage();
  const repoDir = makeTempGithubRemoteRepo(
    mkdtempSync(join(tmpdir(), "codeden-e2e-pm-mat-switch-")),
  );
  mkdirSync(join(repoDir, "src"), { recursive: true });
  mkdirSync(join(repoDir, "docs"), { recursive: true });
  mkdirSync(join(repoDir, "notes"), { recursive: true });
  writeFileSync(join(repoDir, "src", "app.ts"), "export const ok = true;\n", "utf8");
  writeFileSync(join(repoDir, "docs", "manuscript.md"), "# 1장 초고\n본문 원고\n", "utf8");
  writeFileSync(join(repoDir, "notes", "event-plan.txt"), "행사 일정: 5월 세미나\n", "utf8");
  execFileSync("git", ["add", "."], { cwd: repoDir });
  execFileSync("git", ["commit", "-m", "add code manuscript and event notes"], { cwd: repoDir });

  let createdProjectId = "";
  const sessionPosts: string[] = [];
  const githubMutationPosts: string[] = [];

  try {
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    const created = await api<{ project: { id: string; kind: string } }>(
      page,
      "POST",
      "/projects",
      {
        source: { type: "local", path: repoDir },
      },
    );
    createdProjectId = created.project.id;
    expect(created.project.kind).toBe("github");

    const materialsRes = await api<{
      items: { materialId: string; kind: string; relPath: string }[];
    }>(page, "GET", `/projects/${createdProjectId}/materials?limit=20`);
    const codeMat = materialsRes.items.find((m) => m.relPath === "src/app.ts" && m.kind === "code");
    const docMat = materialsRes.items.find(
      (m) => m.relPath === "docs/manuscript.md" && m.kind === "document",
    );
    const eventMat = materialsRes.items.find(
      (m) => m.relPath === "notes/event-plan.txt" && m.kind === "notes",
    );
    expect(codeMat, JSON.stringify(materialsRes.items)).toBeTruthy();
    expect(docMat, JSON.stringify(materialsRes.items)).toBeTruthy();
    expect(eventMat, JSON.stringify(materialsRes.items)).toBeTruthy();

    page.on("request", (req) => {
      if (req.method() === "POST") {
        if (/\/api\/(sessions|orchestration|projects\/[^/]+\/pm)(\b|\/)/.test(req.url())) {
          sessionPosts.push(req.url());
        }
        if (/\/api\/projects\/[^/]+\/(github|starter-issues)/.test(req.url())) {
          githubMutationPosts.push(req.url());
        }
      }
    });

    await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${createdProjectId}`, {
      waitUntil: "networkidle",
    });
    await expect(page.getByTestId("pm-d-guide")).toBeVisible();
    await expect(page.getByTestId("pm-starter-issues")).toHaveCount(1);
    await expect(page.getByTestId("pm-materials")).toBeVisible();

    const ta = page.locator("textarea").first();
    await page.getByTestId(`pm-materials-select-${docMat?.materialId}`).click();
    await expect(page.getByTestId("pm-starter-issues")).toHaveCount(0);

    await ta.fill("");
    await page.getByTestId(`pm-materials-select-${eventMat?.materialId}`).click();
    await expect(page.getByTestId("pm-starter-issues")).toHaveCount(0);

    await ta.fill("PM 원고 초안   ");
    await page
      .locator('input[type="file"]')
      .first()
      .setInputFiles({
        name: "pm-notes.txt",
        mimeType: "text/plain",
        buffer: Buffer.from("raw-pm-attachment-775a", "utf8"),
      });
    await expect(page.getByRole("button", { name: "Remove pm-notes.txt" })).toBeVisible();

    await page.getByTestId("pm-starter-writing").click();
    const dialog = page.getByTestId("starter-overwrite-dialog");
    await expect(dialog).toBeVisible();
    await expect(dialog.getByTestId("starter-overwrite-preview")).toHaveText("PM 원고 초안   ");
    await expect(dialog.getByTestId("starter-overwrite-attachments")).toContainText("1");
    await dialog.getByTestId("starter-overwrite-append").click();
    await expect(dialog).toBeHidden();

    const appended = await ta.inputValue();
    expect(appended.startsWith("PM 원고 초안   \n")).toBe(true);
    await expect(page.getByRole("button", { name: "Remove pm-notes.txt" })).toBeVisible();

    await ta.fill("");
    await page.getByRole("button", { name: "Remove pm-notes.txt" }).click();
    await page.getByTestId(`pm-materials-select-${codeMat?.materialId}`).click();
    await expect(page.getByTestId("pm-starter-issues")).toHaveCount(1);

    await expectNoHorizontalScroll(page, "pm github material switch 1280");
    expect(sessionPosts).toEqual([]);
    expect(githubMutationPosts).toEqual([]);
  } finally {
    if (createdProjectId) {
      await api(page, "DELETE", `/projects/${createdProjectId}`).catch(() => {});
    }
    rmSync(repoDir, { recursive: true, force: true });
    await context.close();
  }
});

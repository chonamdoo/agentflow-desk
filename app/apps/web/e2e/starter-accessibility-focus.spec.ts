import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, type Page, test } from "@playwright/test";
import { type E2eServer, makeTempRepo, startE2eServer } from "./support/server";

async function srvApi<T>(
  server: E2eServer,
  method: string,
  path: string,
  body?: unknown,
): Promise<T> {
  const headers: Record<string, string> = { authorization: `Bearer ${server.token}` };
  if (body !== undefined) headers["content-type"] = "application/json";
  const res = await fetch(`${server.url}/api${path}`, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  const text = await res.text();
  expect(res.ok, `${method} ${path} -> ${res.status}: ${text}`).toBe(true);
  return (text.length > 0 ? JSON.parse(text) : undefined) as T;
}

function makeTempGithubRemoteRepo(dir: string, repoSlug: string): string {
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "README.md"), `# ${repoSlug}\n`, "utf8");
  const git = (...args: string[]) => execFileSync("git", args, { cwd: dir, stdio: "ignore" });
  git("init", "-q", "-b", "main");
  git("config", "user.email", "e2e@codeden.test");
  git("config", "user.name", "CodeDen E2E");
  git("add", "README.md");
  git("commit", "-q", "-m", "init");
  git("remote", "add", "origin", `https://github.com/${repoSlug}.git`);
  return dir;
}

function seedSyncedStarterIssue(
  server: E2eServer,
  projectId: string,
  repoSlug: string,
  issueNumber: number,
  title: string,
): void {
  const now = new Date().toISOString();
  const url = `https://github.com/${repoSlug}/issues/${issueNumber}`;
  const db = new DatabaseSync(join(server.home, "agentflow.db"), { timeout: 5_000 });
  try {
    db.prepare(
      "INSERT OR REPLACE INTO github_sync_state (project_id, last_sync_at, last_error, updated_at) VALUES (?, ?, NULL, ?)",
    ).run(projectId, now, now);
    db.prepare(
      "INSERT OR REPLACE INTO github_issues (project_id, number, title, state, url, labels, author, body, comments, created_at, updated_at, closed_at, state_reason, synced_at) VALUES (?, ?, ?, 'open', ?, '[]', 'tester', 'Focus regression check', 1, ?, ?, NULL, NULL, ?)",
    ).run(projectId, issueNumber, title, url, now, now, now);
  } finally {
    db.close();
  }
}

async function waitTwoFrames(page: Page): Promise<void> {
  await page.evaluate(
    () =>
      new Promise<void>((resolve) => {
        requestAnimationFrame(() => {
          requestAnimationFrame(() => resolve());
        });
      }),
  );
}

async function readFocusMarker(page: Page): Promise<string | null> {
  return page.evaluate(() => window.sessionStorage.getItem("agentflow.composer-focus"));
}

async function isCoarsePointer(page: Page): Promise<boolean> {
  return page.evaluate(() => window.matchMedia("(pointer: coarse)").matches);
}

function trackComposerPosts(page: Page): {
  mutationPosts: string[];
  sessionDiffReads: string[];
} {
  const mutationPosts: string[] = [];
  const sessionDiffReads: string[] = [];
  page.on("request", (req) => {
    if (req.method() !== "POST") return;
    const { pathname } = new URL(req.url());
    if (/^\/api\/sessions\/[^/]+\/diff$/.test(pathname)) {
      sessionDiffReads.push(pathname);
      return;
    }
    if (/^\/api\/(sessions|orchestration|projects\/[^/]+\/pm)(?:\/|$)/.test(pathname)) {
      mutationPosts.push(pathname);
    }
  });
  return { mutationPosts, sessionDiffReads };
}

async function assertCoarseExistingSessionReloadFocus({
  page,
  url,
  path,
  draftKey,
  rawDraft,
  assertRoute,
}: {
  page: Page;
  url: string;
  path: string;
  draftKey: string;
  rawDraft: string;
  assertRoute?: () => Promise<void>;
}): Promise<void> {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(`${url}${path}`, { waitUntil: "networkidle" });
  await assertRoute?.();

  const input = page.locator("textarea").first();
  await expect(input).toBeVisible();
  expect(await isCoarsePointer(page)).toBe(true);
  await waitTwoFrames(page);
  await expect(input).not.toBeFocused();

  await input.tap();
  await input.fill(rawDraft);
  await expect(input).toBeFocused();
  await expect(input).toHaveValue(rawDraft);
  expect(await readFocusMarker(page)).toBe(JSON.stringify({ key: draftKey, path }));

  await page.reload({ waitUntil: "networkidle" });
  await assertRoute?.();
  await expect(input).toBeVisible();
  await expect(input).toHaveValue(rawDraft);
  await waitTwoFrames(page);
  await expect(input).toBeFocused();

  await page.setViewportSize({ width: 1280, height: 800 });
  await page.reload({ waitUntil: "networkidle" });
  await assertRoute?.();
  await expect(input).toBeVisible();
  await expect(page.getByTestId("app-sidebar")).toBeVisible();
  await expect(page.getByTestId("mobile-nav-button")).toHaveCount(0);
  expect(await isCoarsePointer(page)).toBe(true);
  await expect(input).toHaveValue(rawDraft);
  await waitTwoFrames(page);
  await expect(input).toBeFocused();

  await input.blur();
  await expect(input).not.toBeFocused();
  expect(await readFocusMarker(page)).toBeNull();

  await page.reload({ waitUntil: "networkidle" });
  await assertRoute?.();
  await expect(input).toBeVisible();
  await expect(input).toHaveValue(rawDraft);
  await waitTwoFrames(page);
  await expect(input).not.toBeFocused();
}

test("new-session starter hide/show toggle preserves keyboard focus and raw draft without posting", async ({
  browser,
}) => {
  const server = await startE2eServer({ legacyFixture: true });
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  const page = await context.newPage();
  const sessionPosts: string[] = [];

  try {
    await srvApi(server, "POST", "/setup/complete", {});
    const { project } = await srvApi<{ project: { id: string } }>(server, "POST", "/projects", {
      source: { type: "local", path: server.repo },
    });

    page.on("request", (req) => {
      if (req.method() === "POST" && /\/api\/sessions(\b|\/)/.test(req.url())) {
        sessionPosts.push(req.url());
      }
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}/new`, { waitUntil: "networkidle" });

    const root = page.getByTestId("new-session");
    await expect(root).toBeVisible();
    await expect(page.getByTestId("new-session-starters-panel")).toBeVisible();

    const input = root.locator("textarea").first();
    await expect(input).toBeFocused();

    const hideBtn = page.getByTestId("starter-hide");
    await hideBtn.focus();
    await hideBtn.press("Enter");
    await expect(page.getByTestId("new-session-starters-collapsed")).toBeVisible();
    const reopenBtn = page.getByTestId("starter-reopen");
    await expect(reopenBtn).toBeFocused();

    await reopenBtn.press("Enter");
    await expect(page.getByTestId("new-session-starters-panel")).toBeVisible();
    await expect(page.getByTestId("starter-hide")).toBeFocused();

    const rawDraft = "보존할 초안 텍스트   ";
    await input.fill(rawDraft);
    await expect(page.getByTestId("new-session-starters-collapsed")).toBeVisible();

    await reopenBtn.focus();
    await reopenBtn.press("Enter");
    await expect(page.getByTestId("new-session-starters-panel")).toBeVisible();
    await expect(page.getByTestId("starter-hide")).toBeFocused();
    await expect(input).toHaveValue(rawDraft);

    await page.getByTestId("starter-hide").press("Enter");
    await expect(page.getByTestId("new-session-starters-collapsed")).toBeVisible();
    await expect(page.getByTestId("starter-reopen")).toBeFocused();
    await expect(input).toHaveValue(rawDraft);

    expect(sessionPosts).toEqual([]);
  } finally {
    await context.close();
    await server.stop();
  }
});

test("PM starter issue detail close restores keyboard focus to triggering view button and preserves draft", async ({
  browser,
}) => {
  const tempRoot = mkdtempSync(join(tmpdir(), "codeden-e2e-pm-focus-1006-"));
  const repoSlug = "example/pm-focus-1006";
  const repoDir = makeTempGithubRemoteRepo(join(tempRoot, "gh-repo"), repoSlug);
  const server = await startE2eServer({ legacyFixture: true });
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  const page = await context.newPage();
  const mutationPosts: string[] = [];

  try {
    await srvApi(server, "POST", "/setup/complete", {});
    const { project } = await srvApi<{ project: { id: string; kind: string } }>(
      server,
      "POST",
      "/projects",
      {
        source: { type: "local", path: repoDir },
      },
    );
    expect(project.kind).toBe("github");

    const linkedStart = await srvApi<{ status: string; sessionId: string }>(
      server,
      "POST",
      "/sessions",
      {
        projectId: project.id,
        purpose: "Linked issue #42 for PM starter focus check",
        issue: {
          number: 42,
          url: `https://github.com/${repoSlug}/issues/42`,
          title: "PM starter issue focus check",
        },
      },
    );
    expect(linkedStart.status).toBe("started");

    seedSyncedStarterIssue(server, project.id, repoSlug, 42, "PM starter issue focus check");

    const seeded = await srvApi<{ status: string; items: { number: number }[] }>(
      server,
      "GET",
      `/projects/${project.id}/starter-issues?limit=3`,
    );
    expect(seeded.status).toBe("ok");
    expect(seeded.items.some((item) => item.number === 42)).toBe(true);

    page.on("request", (req) => {
      if (
        req.method() === "POST" &&
        /\/api\/(sessions|orchestration|projects\/[^/]+\/pm)(\b|\/)/.test(req.url())
      ) {
        mutationPosts.push(req.url());
      }
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}`, { waitUntil: "networkidle" });

    await expect(page.getByTestId("pm-d-guide")).toBeVisible();
    const viewBtn = page.getByTestId("pm-starter-issue-view-42");
    await expect(viewBtn).toBeVisible();

    const input = page.locator("textarea").first();
    const rawDraft = "PM 초안 보존 확인   ";
    await input.fill(rawDraft);

    await viewBtn.focus();
    await viewBtn.press("Enter");
    const detail = page.getByTestId("pm-starter-issue-detail");
    await expect(detail).toBeVisible();
    await expect(viewBtn).toHaveAttribute("aria-expanded", "true");

    const closeBtn = detail.getByRole("button", { name: /상세 닫기|Close details/ });
    await closeBtn.focus();
    await closeBtn.press("Enter");
    await expect(detail).toBeHidden();
    await expect(viewBtn).toHaveAttribute("aria-expanded", "false");
    await expect(viewBtn).toBeFocused();
    await expect(input).toHaveValue(rawDraft);

    const draftBtn = page.getByTestId("pm-starter-issue-draft-42");
    await draftBtn.focus();
    await draftBtn.press("Enter");
    const overwriteDialog = page.getByTestId("starter-overwrite-dialog");
    await expect(overwriteDialog).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(overwriteDialog).toBeHidden();
    await expect(draftBtn).toBeFocused();
    await expect(input).toHaveValue(rawDraft);

    await draftBtn.focus();
    await draftBtn.press("Enter");
    await expect(overwriteDialog).toBeVisible();
    await draftBtn.evaluate((el) => {
      (el as HTMLElement).hidden = true;
    });
    await page.keyboard.press("Escape");
    await expect(overwriteDialog).toBeHidden();
    await waitTwoFrames(page);
    await expect(draftBtn).not.toBeFocused();
    await expect(viewBtn).toBeFocused();
    await expect(input).not.toBeFocused();
    await expect(input).toHaveValue(rawDraft);

    await draftBtn.evaluate((el) => {
      (el as HTMLElement).hidden = false;
    });
    await expect(draftBtn).toBeVisible();
    await draftBtn.focus();
    await draftBtn.press("Enter");
    await expect(overwriteDialog).toBeVisible();
    await draftBtn.evaluate((el) => {
      (el as HTMLButtonElement).disabled = true;
    });
    await viewBtn.evaluate((el) => {
      el.setAttribute("inert", "");
    });
    await page.keyboard.press("Escape");
    await expect(overwriteDialog).toBeHidden();
    await waitTwoFrames(page);
    await expect(draftBtn).not.toBeFocused();
    await expect(viewBtn).not.toBeFocused();
    await expect(input).not.toBeFocused();
    await expect(page.getByTestId("pm-starter-writing")).toBeFocused();
    await expect(input).toHaveValue(rawDraft);

    expect(mutationPosts).toEqual([]);
  } finally {
    await context.close();
    await server.stop();
    rmSync(tempRoot, { recursive: true, force: true });
  }
});

test("narrow coarse-pointer /new avoids automatic keyboard on load and route switch and skips stale hidden triggers", async ({
  browser,
}) => {
  const tempRoot = mkdtempSync(join(tmpdir(), "codeden-e2e-mobile-focus-1006-"));
  const secondRepo = makeTempRepo(tempRoot);
  const server = await startE2eServer({ legacyFixture: true });
  const context = await browser.newContext({
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
  });
  const page = await context.newPage();
  const sessionPosts: string[] = [];

  try {
    await srvApi(server, "POST", "/setup/complete", {});
    const { project: projectA } = await srvApi<{ project: { id: string } }>(
      server,
      "POST",
      "/projects",
      {
        source: { type: "local", path: server.repo },
      },
    );
    const { project: projectB } = await srvApi<{ project: { id: string } }>(
      server,
      "POST",
      "/projects",
      {
        source: { type: "local", path: secondRepo },
      },
    );

    page.on("request", (req) => {
      if (req.method() === "POST" && /\/api\/sessions(\b|\/)/.test(req.url())) {
        sessionPosts.push(req.url());
      }
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${projectA.id}/new`, { waitUntil: "networkidle" });

    const root = page.getByTestId("new-session");
    await expect(root).toBeVisible();
    await expect(page.getByTestId("new-session-starters-panel")).toBeVisible();

    const input = root.locator("textarea").first();
    await waitTwoFrames(page);
    await expect(input).not.toBeFocused();

    await page.getByTestId("starter-card-run_project").tap();
    expect((await input.inputValue()).length).toBeGreaterThan(20);
    await expect(input).toBeFocused();

    await page.locator('[data-testid="project-title-menu"]:visible').tap();
    await page.getByTestId("project-title-menu-list").locator('[data-current="true"]').tap();
    await expect(page).toHaveURL(new RegExp(`/projects/${projectA.id}(\\?.*)?$`));
    const newSessionLink = page.locator(`a[href="/projects/${projectA.id}/new"]`).first();
    await expect(newSessionLink).toBeVisible();
    await newSessionLink.tap();
    await expect(root).toHaveAttribute("data-project-id", projectA.id);
    await waitTwoFrames(page);
    await expect(input).not.toBeFocused();

    await page.goto(`${server.url}/projects/${projectB.id}/new`, { waitUntil: "networkidle" });
    await expect(root).toHaveAttribute("data-project-id", projectB.id);
    await expect(page.getByTestId("new-session-starters-panel")).toBeVisible();
    await waitTwoFrames(page);
    await expect(input).not.toBeFocused();

    const rawDraft = "모바일 초안 보호   ";
    await input.fill(rawDraft);
    await expect(page.getByTestId("new-session-starters-collapsed")).toBeVisible();

    await page.getByTestId("starter-reopen").tap();
    await page.getByTestId("starter-expand-mobile").tap();
    const planCard = page.getByTestId("starter-card-plan_change");
    await expect(planCard).toBeVisible();

    await planCard.tap();
    const overwriteDialog = page.getByTestId("starter-overwrite-dialog");
    await expect(overwriteDialog).toBeVisible();
    await overwriteDialog.getByTestId("starter-overwrite-keep").tap();
    await expect(overwriteDialog).toBeHidden();
    await expect(planCard).toBeFocused();
    await expect(input).not.toBeFocused();
    await expect(input).toHaveValue(rawDraft);

    await planCard.tap();
    await expect(overwriteDialog).toBeVisible();
    await planCard.evaluate((el) => {
      (el as HTMLElement).hidden = true;
    });
    await overwriteDialog.getByTestId("starter-overwrite-keep").tap();
    await expect(overwriteDialog).toBeHidden();
    await waitTwoFrames(page);
    await expect(planCard).not.toBeFocused();
    await expect(input).not.toBeFocused();
    await expect(page.getByTestId("starter-hide")).toBeFocused();
    await expect(input).toHaveValue(rawDraft);

    expect(sessionPosts).toEqual([]);
  } finally {
    await context.close();
    await server.stop();
    rmSync(tempRoot, { recursive: true, force: true });
  }
});

test("coarse-pointer /new reload with typed draft or stale focus marker does not autofocus", async ({
  browser,
}) => {
  const server = await startE2eServer({ legacyFixture: true });
  const context = await browser.newContext({
    viewport: { width: 390, height: 844 },
    isMobile: true,
    hasTouch: true,
  });
  const page = await context.newPage();
  const sessionPosts: string[] = [];

  try {
    await srvApi(server, "POST", "/setup/complete", {});
    const { project } = await srvApi<{ project: { id: string } }>(server, "POST", "/projects", {
      source: { type: "local", path: server.repo },
    });

    page.on("request", (req) => {
      if (req.method() === "POST" && /\/api\/sessions(\b|\/)/.test(req.url())) {
        sessionPosts.push(req.url());
      }
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}/new`, { waitUntil: "networkidle" });

    const root = page.getByTestId("new-session");
    await expect(root).toBeVisible();
    const input = root.locator("textarea").first();
    await waitTwoFrames(page);
    await expect(input).not.toBeFocused();

    const rawDraft = "재로딩 초안 유지   ";
    await input.tap();
    await input.fill(rawDraft);
    await expect(input).toBeFocused();
    await expect(input).toHaveValue(rawDraft);
    expect(
      await page.evaluate(() => window.sessionStorage.getItem("agentflow.composer-focus")),
    ).toBeNull();

    await page.reload({ waitUntil: "networkidle" });
    await expect(root).toBeVisible();
    await expect(input).toHaveValue(rawDraft);
    await waitTwoFrames(page);
    await expect(input).not.toBeFocused();

    await page.evaluate((projectId) => {
      window.sessionStorage.setItem(
        "agentflow.composer-focus",
        JSON.stringify({ key: `new:${projectId}`, path: window.location.pathname }),
      );
    }, project.id);

    await page.reload({ waitUntil: "networkidle" });
    await expect(root).toBeVisible();
    await expect(input).toHaveValue(rawDraft);
    await waitTwoFrames(page);
    await expect(input).not.toBeFocused();
    expect(
      await page.evaluate(() => window.sessionStorage.getItem("agentflow.composer-focus")),
    ).toBeNull();

    expect(sessionPosts).toEqual([]);
  } finally {
    await context.close();
    await server.stop();
  }
});

test("fine-pointer PM role composer saves focus marker and restores focus on reload", async ({
  browser,
}) => {
  const server = await startE2eServer({ legacyFixture: true });
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  const page = await context.newPage();
  const mutationPosts: string[] = [];

  try {
    await srvApi(server, "POST", "/setup/complete", {});
    const { project } = await srvApi<{ project: { id: string } }>(server, "POST", "/projects", {
      source: { type: "local", path: server.repo },
    });

    page.on("request", (req) => {
      if (
        req.method() === "POST" &&
        /\/api\/(sessions|orchestration|projects\/[^/]+\/pm)(\b|\/)/.test(req.url())
      ) {
        mutationPosts.push(req.url());
      }
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}`, { waitUntil: "networkidle" });

    await expect(page.getByTestId("pm-d-guide")).toBeVisible();
    const input = page.locator("textarea").first();
    await waitTwoFrames(page);
    await expect(input).not.toBeFocused();

    const rawDraft = "데스크톱 PM 포커스 복원 확인   ";
    await input.click();
    await input.fill(rawDraft);
    await expect(input).toBeFocused();
    await expect(input).toHaveValue(rawDraft);
    expect(
      await page.evaluate(() => window.sessionStorage.getItem("agentflow.composer-focus")),
    ).toBe(JSON.stringify({ key: `role:pm:${project.id}`, path: `/projects/${project.id}` }));

    await page.reload({ waitUntil: "networkidle" });
    await expect(page.getByTestId("pm-d-guide")).toBeVisible();
    await expect(input).toHaveValue(rawDraft);
    await waitTwoFrames(page);
    await expect(input).toBeFocused();

    await page.getByTestId("pm-starter-writing").focus();
    await expect(input).not.toBeFocused();
    expect(
      await page.evaluate(() => window.sessionStorage.getItem("agentflow.composer-focus")),
    ).toBeNull();

    await page.reload({ waitUntil: "networkidle" });
    await expect(page.getByTestId("pm-d-guide")).toBeVisible();
    await expect(input).toHaveValue(rawDraft);
    await waitTwoFrames(page);
    await expect(input).not.toBeFocused();

    expect(mutationPosts).toEqual([]);
  } finally {
    await context.close();
    await server.stop();
  }
});

test("wide coarse-pointer new-conversation role starts (/ and /pm) suppress mount and reload autofocus even when drawerNav is false", async ({
  browser,
}) => {
  const server = await startE2eServer({ legacyFixture: true });
  const context = await browser.newContext({
    viewport: { width: 1280, height: 800 },
    isMobile: false,
    hasTouch: true,
  });
  const page = await context.newPage();
  const mutationPosts: string[] = [];

  try {
    await srvApi(server, "POST", "/setup/complete", {});
    const { project } = await srvApi<{ project: { id: string } }>(server, "POST", "/projects", {
      source: { type: "local", path: server.repo },
    });

    page.on("request", (req) => {
      if (
        req.method() === "POST" &&
        /\/api\/(sessions|orchestration|projects\/[^/]+\/pm)(\b|\/)/.test(req.url())
      ) {
        mutationPosts.push(req.url());
      }
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/home`, { waitUntil: "networkidle" });

    await expect(page.getByTestId("role-chat-start")).toBeVisible();
    await expect(page.getByTestId("app-sidebar")).toBeVisible();
    await expect(page.getByTestId("mobile-nav-button")).toHaveCount(0);
    expect(await page.evaluate(() => window.matchMedia("(pointer: coarse)").matches)).toBe(true);
    expect(await page.evaluate(() => window.matchMedia("(max-width: 1023.98px)").matches)).toBe(
      false,
    );

    const homeInput = page.locator("textarea").first();
    await expect(homeInput).toBeVisible();
    await waitTwoFrames(page);
    await expect(homeInput).not.toBeFocused();

    const homeDraft = "와이드 터치 오케스트레이터 초안   ";
    await homeInput.tap();
    await homeInput.fill(homeDraft);
    await expect(homeInput).toBeFocused();
    await expect(homeInput).toHaveValue(homeDraft);
    expect(
      await page.evaluate(() => window.sessionStorage.getItem("agentflow.composer-focus")),
    ).toBeNull();

    await page.reload({ waitUntil: "networkidle" });
    await expect(page.getByTestId("role-chat-start")).toBeVisible();
    await expect(homeInput).toHaveValue(homeDraft);
    await waitTwoFrames(page);
    await expect(homeInput).not.toBeFocused();

    await page.evaluate(() => {
      window.sessionStorage.setItem(
        "agentflow.composer-focus",
        JSON.stringify({ key: "role:orchestrator", path: "/home" }),
      );
    });

    await page.reload({ waitUntil: "networkidle" });
    await expect(page.getByTestId("role-chat-start")).toBeVisible();
    await expect(homeInput).toHaveValue(homeDraft);
    await waitTwoFrames(page);
    await expect(homeInput).not.toBeFocused();
    expect(
      await page.evaluate(() => window.sessionStorage.getItem("agentflow.composer-focus")),
    ).toBeNull();

    await page.goto(`${server.url}/projects/${project.id}/pm`, { waitUntil: "networkidle" });
    await expect(page.locator(".pm-workspace")).toBeVisible();
    await expect(page.locator(".pm-intro")).toBeVisible();
    await expect(page.getByTestId("pm-d-guide")).toBeVisible();
    await expect(page.getByTestId("app-sidebar")).toBeVisible();
    await expect(page.getByTestId("mobile-nav-button")).toHaveCount(0);

    const pmInput = page.locator("textarea").first();
    await expect(pmInput).toBeVisible();
    await waitTwoFrames(page);
    await expect(pmInput).not.toBeFocused();

    const pmDraft = "와이드 터치 PM 시작 초안   ";
    await pmInput.tap();
    await pmInput.fill(pmDraft);
    await expect(pmInput).toBeFocused();
    await expect(pmInput).toHaveValue(pmDraft);
    expect(
      await page.evaluate(() => window.sessionStorage.getItem("agentflow.composer-focus")),
    ).toBeNull();

    await page.reload({ waitUntil: "networkidle" });
    await expect(page.locator(".pm-intro")).toBeVisible();
    await expect(pmInput).toHaveValue(pmDraft);
    await waitTwoFrames(page);
    await expect(pmInput).not.toBeFocused();

    await page.evaluate((projectId) => {
      window.sessionStorage.setItem(
        "agentflow.composer-focus",
        JSON.stringify({ key: `role:pm:${projectId}`, path: `/projects/${projectId}/pm` }),
      );
    }, project.id);

    await page.reload({ waitUntil: "networkidle" });
    await expect(page.locator(".pm-intro")).toBeVisible();
    await expect(pmInput).toHaveValue(pmDraft);
    await waitTwoFrames(page);
    await expect(pmInput).not.toBeFocused();
    expect(
      await page.evaluate(() => window.sessionStorage.getItem("agentflow.composer-focus")),
    ).toBeNull();

    expect(mutationPosts).toEqual([]);
  } finally {
    await context.close();
    await server.stop();
  }
});

test("fine-pointer projectStart route /pm restores explicit focus on narrow reload, stays unfocused when never focused or blurred, and autofocuses when wide", async ({
  browser,
}) => {
  const server = await startE2eServer({ legacyFixture: true });
  const context = await browser.newContext({
    viewport: { width: 720, height: 844 },
    isMobile: false,
    hasTouch: false,
  });
  const page = await context.newPage();
  const mutationPosts: string[] = [];

  try {
    await srvApi(server, "POST", "/setup/complete", {});
    const { project } = await srvApi<{ project: { id: string } }>(server, "POST", "/projects", {
      source: { type: "local", path: server.repo },
    });

    page.on("request", (req) => {
      if (
        req.method() === "POST" &&
        /\/api\/(sessions|orchestration|projects\/[^/]+\/pm)(\b|\/)/.test(req.url())
      ) {
        mutationPosts.push(req.url());
      }
    });

    await page.goto(server.launchUrl);
    await page.goto(`${server.url}/projects/${project.id}/pm`, { waitUntil: "networkidle" });

    await expect(page.locator(".pm-workspace")).toBeVisible();
    await expect(page.locator(".pm-intro")).toBeVisible();
    await expect(page.getByTestId("pm-d-guide")).toBeVisible();
    await expect(page.getByTestId("mobile-nav-button")).toBeVisible();
    await expect(page.getByTestId("app-sidebar")).toHaveCount(0);
    expect(await page.evaluate(() => window.matchMedia("(pointer: coarse)").matches)).toBe(false);
    expect(await page.evaluate(() => window.matchMedia("(max-width: 767.98px)").matches)).toBe(
      true,
    );

    const input = page.locator("textarea").first();
    await expect(input).toBeVisible();
    await waitTwoFrames(page);
    await expect(input).not.toBeFocused();
    expect(
      await page.evaluate(() => window.sessionStorage.getItem("agentflow.composer-focus")),
    ).toBeNull();

    await page.reload({ waitUntil: "networkidle" });
    await expect(page.locator(".pm-intro")).toBeVisible();
    await expect(page.getByTestId("mobile-nav-button")).toBeVisible();
    await expect(page.getByTestId("app-sidebar")).toHaveCount(0);
    await waitTwoFrames(page);
    await expect(input).not.toBeFocused();
    expect(
      await page.evaluate(() => window.sessionStorage.getItem("agentflow.composer-focus")),
    ).toBeNull();

    const expectedMarker = JSON.stringify({
      key: `role:pm:${project.id}`,
      path: `/projects/${project.id}/pm`,
    });
    const rawDraft = "좁은 데스크톱 projectStart 초안   ";
    await input.click();
    await input.fill(rawDraft);
    await expect(input).toBeFocused();
    await expect(input).toHaveValue(rawDraft);
    expect(
      await page.evaluate(() => window.sessionStorage.getItem("agentflow.composer-focus")),
    ).toBe(expectedMarker);

    await page.reload({ waitUntil: "networkidle" });
    await expect(page.locator(".pm-intro")).toBeVisible();
    await expect(page.getByTestId("mobile-nav-button")).toBeVisible();
    await expect(page.getByTestId("app-sidebar")).toHaveCount(0);
    await expect(input).toHaveValue(rawDraft);
    await waitTwoFrames(page);
    await expect(input).toBeFocused();
    expect(
      await page.evaluate(() => window.sessionStorage.getItem("agentflow.composer-focus")),
    ).toBe(expectedMarker);

    await input.blur();
    await expect(input).not.toBeFocused();
    expect(
      await page.evaluate(() => window.sessionStorage.getItem("agentflow.composer-focus")),
    ).toBeNull();

    await page.reload({ waitUntil: "networkidle" });
    await expect(page.locator(".pm-intro")).toBeVisible();
    await expect(page.getByTestId("mobile-nav-button")).toBeVisible();
    await expect(page.getByTestId("app-sidebar")).toHaveCount(0);
    await expect(input).toHaveValue(rawDraft);
    await waitTwoFrames(page);
    await expect(input).not.toBeFocused();
    expect(
      await page.evaluate(() => window.sessionStorage.getItem("agentflow.composer-focus")),
    ).toBeNull();

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.reload({ waitUntil: "networkidle" });
    await expect(page.locator(".pm-intro")).toBeVisible();
    await expect(page.getByTestId("app-sidebar")).toBeVisible();
    await expect(page.getByTestId("mobile-nav-button")).toHaveCount(0);
    await expect(input).toHaveValue(rawDraft);
    await waitTwoFrames(page);
    await expect(input).toBeFocused();
    expect(
      await page.evaluate(() => window.sessionStorage.getItem("agentflow.composer-focus")),
    ).toBe(expectedMarker);

    expect(mutationPosts).toEqual([]);
  } finally {
    await context.close();
    await server.stop();
  }
});

test("coarse-pointer existing session restores focus only after explicit focus reload across phone and wide touch", async ({
  browser,
}) => {
  const server = await startE2eServer({ legacyFixture: true });
  const context = await browser.newContext({
    viewport: { width: 1280, height: 800 },
    isMobile: false,
    hasTouch: true,
  });
  const page = await context.newPage();
  const { mutationPosts, sessionDiffReads } = trackComposerPosts(page);

  try {
    await srvApi(server, "POST", "/setup/complete", {});
    const { project } = await srvApi<{ project: { id: string } }>(server, "POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const started = await srvApi<{ status: string; sessionId: string }>(
      server,
      "POST",
      "/sessions",
      {
        projectId: project.id,
        role: "agent",
        provider: "claude",
        purpose: "Touch existing session reload focus check",
      },
    );
    expect(started.status).toBe("started");

    const expectedDiffReadPath = `/api/sessions/${started.sessionId}/diff`;

    await page.goto(server.launchUrl);
    await assertCoarseExistingSessionReloadFocus({
      page,
      url: server.url,
      path: `/sessions/${started.sessionId}`,
      draftKey: started.sessionId,
      rawDraft: "기존 세션 터치 포커스 복원   ",
    });

    expect(mutationPosts).toEqual([]);
    expect(sessionDiffReads.filter((path) => path !== expectedDiffReadPath)).toEqual([]);
  } finally {
    await context.close();
    await server.stop();
  }
});

test("coarse-pointer /projects/:id suppresses reload autofocus before PM session and restores it once PM session exists", async ({
  browser,
}) => {
  const server = await startE2eServer({ legacyFixture: true });
  const context = await browser.newContext({
    viewport: { width: 1280, height: 800 },
    isMobile: false,
    hasTouch: true,
  });
  const page = await context.newPage();
  const { mutationPosts, sessionDiffReads } = trackComposerPosts(page);

  try {
    await srvApi(server, "POST", "/setup/complete", {});
    const { project } = await srvApi<{ project: { id: string } }>(server, "POST", "/projects", {
      source: { type: "local", path: server.repo },
    });
    const projectPath = `/projects/${project.id}`;

    await page.goto(server.launchUrl);
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`${server.url}${projectPath}`, { waitUntil: "networkidle" });

    await expect(page.getByTestId("project-chat-view")).toBeVisible();
    await expect(page.getByTestId("role-chat-start")).toBeVisible();
    await expect(page.getByTestId("pm-d-guide")).toBeVisible();
    expect(await isCoarsePointer(page)).toBe(true);

    const starterInput = page.locator("textarea").first();
    await expect(starterInput).toBeVisible();
    await waitTwoFrames(page);
    await expect(starterInput).not.toBeFocused();

    const starterDraft = "터치 프로젝트 루트 새 PM 초안   ";
    await starterInput.tap();
    await starterInput.fill(starterDraft);
    await expect(starterInput).toBeFocused();
    await expect(starterInput).toHaveValue(starterDraft);
    expect(await readFocusMarker(page)).toBeNull();

    await page.reload({ waitUntil: "networkidle" });
    await expect(page.getByTestId("project-chat-view")).toBeVisible();
    await expect(page.getByTestId("role-chat-start")).toBeVisible();
    await expect(starterInput).toHaveValue(starterDraft);
    await waitTwoFrames(page);
    await expect(starterInput).not.toBeFocused();
    expect(await readFocusMarker(page)).toBeNull();

    await page.setViewportSize({ width: 1280, height: 800 });
    await starterInput.tap();
    await expect(starterInput).toBeFocused();
    expect(await readFocusMarker(page)).toBeNull();

    await page.reload({ waitUntil: "networkidle" });
    await expect(page.getByTestId("role-chat-start")).toBeVisible();
    await expect(page.getByTestId("app-sidebar")).toBeVisible();
    await expect(page.getByTestId("mobile-nav-button")).toHaveCount(0);
    expect(await isCoarsePointer(page)).toBe(true);
    await expect(starterInput).toHaveValue(starterDraft);
    await waitTwoFrames(page);
    await expect(starterInput).not.toBeFocused();
    expect(await readFocusMarker(page)).toBeNull();

    expect(mutationPosts).toEqual([]);
    expect(sessionDiffReads).toEqual([]);

    const ensuredPm = await srvApi<{ session: { id: string } }>(
      server,
      "POST",
      `/orchestration/projects/${project.id}/pm`,
      { provider: "claude" },
    );
    expect(ensuredPm.session.id.length).toBeGreaterThan(0);

    await assertCoarseExistingSessionReloadFocus({
      page,
      url: server.url,
      path: projectPath,
      draftKey: ensuredPm.session.id,
      rawDraft: "기존 PM 세션 터치 포커스 복원   ",
      assertRoute: async () => {
        await expect(page.getByTestId("project-chat-view")).toBeVisible();
        await expect(page.getByTestId("role-chat-start")).toHaveCount(0);
      },
    });

    const expectedDiffReadPath = `/api/sessions/${ensuredPm.session.id}/diff`;
    expect(mutationPosts).toEqual([]);
    expect(sessionDiffReads.filter((path) => path !== expectedDiffReadPath)).toEqual([]);
  } finally {
    await context.close();
    await server.stop();
  }
});

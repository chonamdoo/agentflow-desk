import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";

const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`global setup did not set ${name}`);
  return value;
};

async function apiRaw(page: Page, method: string, path: string, body?: unknown) {
  return page.request.fetch(`${env("CODEDEN_E2E_URL")}/api${path}`, {
    method,
    headers: { authorization: `Bearer ${env("CODEDEN_E2E_TOKEN")}` },
    data: body,
  });
}

async function api<T>(page: Page, method: string, path: string, body?: unknown): Promise<T> {
  const res = await apiRaw(page, method, path, body);
  expect(res.ok(), `${method} ${path}: ${res.status()} ${await res.text()}`).toBe(true);
  return (await res.json()) as T;
}

async function ensureProjectId(page: Page): Promise<string> {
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

function createExternalWorktree(repo: string, label: string): { path: string; branch: string } {
  const parent = mkdtempSync(join(tmpdir(), `af-e2e-ext-wt-${label}-`));
  const worktreePath = join(parent, "wt");
  const branch = `e2e-ext-${label}-${Date.now()}`;
  execFileSync("git", ["worktree", "add", "-b", branch, worktreePath], {
    cwd: repo,
    stdio: "pipe",
  });
  return { path: worktreePath, branch };
}

function cleanupExternalWorktree(repo: string, worktreePath: string, branch: string): void {
  try {
    execFileSync("git", ["worktree", "remove", "--force", worktreePath], {
      cwd: repo,
      stdio: "pipe",
    });
  } catch {}
  try {
    execFileSync("git", ["branch", "-D", branch], { cwd: repo, stdio: "pipe" });
  } catch {}
  try {
    rmSync(worktreePath, { recursive: true, force: true });
  } catch {}
}

test.describe("external worktree preservation and manual removal (#2327)", () => {
  test("preserves externally registered worktree on archive and supports explicit manual removal with zero force archive calls", async ({
    page,
  }) => {
    const repo = env("CODEDEN_E2E_REPO");
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    await api(page, "POST", "/setup/complete");
    const project = await ensureProjectId(page);
    const ext = createExternalWorktree(repo, "preserve");

    try {
      const title = `External worktree session ${Date.now()}`;
      const started = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
        projectId: project,
        role: "agent",
        provider: "codex",
        purpose: title,
        workKey: `task:e2e-ext-wt-${Date.now()}`,
        worktreePath: ext.path,
        owned: true,
        managed: true,
        origin: "desk_created",
        worktreeOrigin: "desk_created",
      });
      expect(started.status).toBe("started");

      const archived = await api<{
        session: { id: string; archivedAt: string | null; worktreeRemovedAt: string | null };
        worktree: { status: string; reason?: string | null; message: string | null };
      }>(page, "POST", `/sessions/${started.sessionId}/archive`, { force: true });

      expect(archived.worktree.status).toBe("skipped_external");
      expect(archived.worktree.reason).toBe("external_origin");
      expect(archived.session.worktreeRemovedAt).toBeNull();
      expect(existsSync(ext.path)).toBe(true);

      const archiveRequests: string[] = [];
      const removalPosts: string[] = [];
      page.on("request", (req) => {
        if (
          req.method() === "POST" &&
          req.url().includes(`/sessions/${started.sessionId}/archive`)
        ) {
          archiveRequests.push(req.postData() ?? "");
        }
        if (
          req.method() === "POST" &&
          req.url().includes(`/sessions/${started.sessionId}/worktree-removal`)
        ) {
          removalPosts.push(req.postData() ?? "");
        }
      });

      await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${project}?tab=work&archived=true`);
      const reviewBtn = page.getByTestId(`review-worktree-removal-${started.sessionId}`);
      await expect(reviewBtn).toBeVisible();
      await reviewBtn.click();

      const dialog = page.getByTestId("worktree-removal-dialog");
      await expect(dialog).toBeVisible();
      await expect(page.getByTestId("worktree-removal-path")).toHaveText(ext.path);

      const submitBtn = page.getByTestId("worktree-removal-submit-btn");
      await expect(submitBtn).toBeDisabled();

      await page.getByTestId("worktree-removal-cancel-btn").click();
      await expect(dialog).toHaveCount(0);
      expect(removalPosts).toHaveLength(0);
      expect(existsSync(ext.path)).toBe(true);

      await reviewBtn.click();
      await expect(dialog).toBeVisible();
      await page.getByTestId("worktree-removal-confirm-checkbox").check();
      await expect(submitBtn).toBeEnabled();
      await submitBtn.click();

      await expect(dialog).toHaveCount(0);
      expect(removalPosts).toHaveLength(1);
      expect(archiveRequests).toHaveLength(0);
      expect(existsSync(ext.path)).toBe(false);

      const branchCheck = execFileSync("git", ["branch", "--list", ext.branch], {
        cwd: repo,
        encoding: "utf8",
      });
      expect(branchCheck.trim()).toContain(ext.branch);

      const secondRemoval = await apiRaw(
        page,
        "GET",
        `/sessions/${started.sessionId}/worktree-removal`,
      );
      expect(secondRemoval.status()).toBe(409);
      const secondPayload = (await secondRemoval.json()) as { error?: { code?: string } };
      expect(secondPayload.error?.code).toBe("worktree_removed");
    } finally {
      cleanupExternalWorktree(repo, ext.path, ext.branch);
    }
  });

  test("rejects manual removal with exact worktree_dirty_files code and preserves files", async ({
    page,
  }) => {
    const repo = env("CODEDEN_E2E_REPO");
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    await api(page, "POST", "/setup/complete");
    const project = await ensureProjectId(page);
    const ext = createExternalWorktree(repo, "dirty");

    try {
      const dirtyFile = join(ext.path, "unsaved-work.txt");
      writeFileSync(dirtyFile, "keep-me\n", "utf8");

      const started = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
        projectId: project,
        role: "agent",
        provider: "codex",
        purpose: `Dirty external worktree ${Date.now()}`,
        workKey: `task:e2e-ext-dirty-${Date.now()}`,
        worktreePath: ext.path,
      });
      expect(started.status).toBe("started");

      await api(page, "POST", `/sessions/${started.sessionId}/archive`, { force: false });

      await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${project}?tab=work&archived=true`);
      await page.getByTestId(`review-worktree-removal-${started.sessionId}`).click();

      await expect(page.getByTestId("worktree-removal-dialog")).toBeVisible();
      await page.getByTestId("worktree-removal-confirm-checkbox").check();

      const responsePromise = page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          res.url().includes(`/sessions/${started.sessionId}/worktree-removal`),
      );
      await page.getByTestId("worktree-removal-submit-btn").click();
      const postRes = await responsePromise;
      expect(postRes.status()).toBe(409);
      const payload = (await postRes.json()) as { error?: { code?: string } };
      expect(payload.error?.code).toBe("worktree_dirty_files");

      await expect(page.getByTestId("worktree-removal-error")).toContainText(
        /(modified or untracked files|커밋되지 않은 변경이나 추적되지 않은 파일)/,
      );
      await expect(page.getByTestId("worktree-removal-submit-btn")).toBeDisabled();
      expect(existsSync(dirtyFile)).toBe(true);
    } finally {
      cleanupExternalWorktree(repo, ext.path, ext.branch);
    }
  });

  test("rejects manual removal with exact worktree_ignored_files code and preserves ignored file", async ({
    page,
  }) => {
    const repo = env("CODEDEN_E2E_REPO");
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    await api(page, "POST", "/setup/complete");
    const project = await ensureProjectId(page);
    const ext = createExternalWorktree(repo, "ignored");

    try {
      writeFileSync(join(ext.path, ".gitignore"), "local-secret.env\n", "utf8");
      execFileSync("git", ["add", ".gitignore"], { cwd: ext.path, stdio: "pipe" });
      execFileSync("git", ["commit", "-m", "ignore local secret"], {
        cwd: ext.path,
        stdio: "pipe",
      });
      const ignoredFile = join(ext.path, "local-secret.env");
      writeFileSync(ignoredFile, "SECRET=keep\n", "utf8");

      const started = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
        projectId: project,
        role: "agent",
        provider: "codex",
        purpose: `Ignored file worktree ${Date.now()}`,
        workKey: `task:e2e-ext-ignored-${Date.now()}`,
        worktreePath: ext.path,
      });
      expect(started.status).toBe("started");

      await api(page, "POST", `/sessions/${started.sessionId}/archive`, { force: false });

      await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${project}?tab=work&archived=true`);
      await page.getByTestId(`review-worktree-removal-${started.sessionId}`).click();

      await expect(page.getByTestId("worktree-removal-dialog")).toBeVisible();
      await page.getByTestId("worktree-removal-confirm-checkbox").check();

      const responsePromise = page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          res.url().includes(`/sessions/${started.sessionId}/worktree-removal`),
      );
      await page.getByTestId("worktree-removal-submit-btn").click();
      const postRes = await responsePromise;
      expect(postRes.status()).toBe(409);
      const payload = (await postRes.json()) as { error?: { code?: string } };
      expect(payload.error?.code).toBe("worktree_ignored_files");

      await expect(page.getByTestId("worktree-removal-error")).toContainText(
        /(ignored files|Git이 무시하는 파일)/,
      );
      await expect(page.getByTestId("worktree-removal-submit-btn")).toBeDisabled();
      expect(existsSync(ignoredFile)).toBe(true);
    } finally {
      cleanupExternalWorktree(repo, ext.path, ext.branch);
    }
  });

  test("rejects manual removal with worktree_identity_mismatch when directory is swapped after preview", async ({
    page,
  }) => {
    const repo = env("CODEDEN_E2E_REPO");
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    await api(page, "POST", "/setup/complete");
    const project = await ensureProjectId(page);
    const ext = createExternalWorktree(repo, "swap");
    const swappedBranch = `e2e-ext-swapped-${Date.now()}`;

    try {
      const started = await api<{ status: string; sessionId: string }>(page, "POST", "/sessions", {
        projectId: project,
        role: "agent",
        provider: "codex",
        purpose: `Swapped worktree ${Date.now()}`,
        workKey: `task:e2e-ext-swap-${Date.now()}`,
        worktreePath: ext.path,
      });
      expect(started.status).toBe("started");

      await api(page, "POST", `/sessions/${started.sessionId}/archive`, { force: false });

      await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${project}?tab=work&archived=true`);
      await page.getByTestId(`review-worktree-removal-${started.sessionId}`).click();
      await expect(page.getByTestId("worktree-removal-path")).toHaveText(ext.path);

      execFileSync("git", ["worktree", "remove", "--force", ext.path], {
        cwd: repo,
        stdio: "pipe",
      });
      execFileSync("git", ["worktree", "add", "-b", swappedBranch, ext.path], {
        cwd: repo,
        stdio: "pipe",
      });
      const markerFile = join(ext.path, "replacement-marker.txt");
      writeFileSync(markerFile, "do-not-delete\n", "utf8");

      await page.getByTestId("worktree-removal-confirm-checkbox").check();
      const responsePromise = page.waitForResponse(
        (res) =>
          res.request().method() === "POST" &&
          res.url().includes(`/sessions/${started.sessionId}/worktree-removal`),
      );
      await page.getByTestId("worktree-removal-submit-btn").click();
      const postRes = await responsePromise;
      expect(postRes.status()).toBe(409);
      const payload = (await postRes.json()) as { error?: { code?: string } };
      expect(payload.error?.code).toBe("worktree_identity_mismatch");

      await expect(page.getByTestId("worktree-removal-error")).toContainText(
        /(path or worktree changed|경로나 워크트리가 변경)/,
      );
      expect(existsSync(markerFile)).toBe(true);
    } finally {
      cleanupExternalWorktree(repo, ext.path, ext.branch);
      try {
        execFileSync("git", ["branch", "-D", swappedBranch], { cwd: repo, stdio: "pipe" });
      } catch {}
    }
  });
});

type ArchiveAnswer = {
  worktree: { status: string; reason: string | null; message: string };
};

async function continueIntoOwnFolder(page: Page, project: string, label: string) {
  const idle = async (id: string) => {
    let worktreePath: string | null = null;
    await expect
      .poll(async () => {
        const answer = await api<{
          session: { status: string; worktreePath: string | null };
        }>(page, "GET", `/sessions/${id}/snapshot`);
        worktreePath = answer.session.worktreePath;
        return answer.session.status;
      })
      .toMatch(/^(idle|completed)$/);
    return worktreePath;
  };
  const source = await api<{ sessionId: string }>(page, "POST", "/sessions", {
    projectId: project,
    role: "agent",
    provider: "codex",
    purpose: `Sidebar ${label} worktree ${Date.now()}`,
    workKey: `task:e2e-${label}-sidebar-${Date.now()}`,
    input: { text: "First request" },
  });
  await idle(source.sessionId);
  const next = await api<{ sessionId: string }>(
    page,
    "POST",
    `/sessions/${source.sessionId}/handoff`,
    { provider: "codex" },
  );
  const worktree = await idle(next.sessionId);
  if (!worktree) throw new Error("the continued chat has no folder of its own");
  const git = (...args: string[]) => execFileSync("git", args, { cwd: worktree, stdio: "pipe" });
  return { sessionId: next.sessionId, worktree, git };
}

async function archiveFromSidebar(page: Page, project: string, sessionId: string) {
  await page.evaluate((id) => {
    const state = { expandedProjects: { [id]: true } };
    localStorage.setItem("codeden.layout", JSON.stringify({ state, version: 0 }));
  }, project);
  await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${project}`);
  const group = page.locator("aside").first().locator(`[data-project-id="${project}"]`);
  await group.getByTestId(`sidebar-project-task-${sessionId}`).hover();
  await group.getByTestId(`sidebar-project-task-delete-${sessionId}`).click();

  const answer = page.waitForResponse((res) =>
    res.url().includes(`/sessions/${sessionId}/archive`),
  );
  await page.getByTestId("confirm-task-delete-btn").click();
  return (await (await answer).json()) as ArchiveAnswer;
}

test.describe("archiving from the sidebar says why the folder stayed (#2596)", () => {
  test("adds the server's cause for a folder with commits no branch holds", async ({ page }) => {
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    await api(page, "POST", "/setup/complete");
    const project = await ensureProjectId(page);
    const { sessionId, worktree, git } = await continueIntoOwnFolder(page, project, "detached");
    git("checkout", "--detach");
    writeFileSync(join(worktree, "only-here.txt"), "kept\n");
    git("add", "only-here.txt");
    git("-c", "user.name=e2e", "-c", "user.email=e2e@example.invalid", "commit", "-m", "only here");

    const body = await archiveFromSidebar(page, project, sessionId);
    expect(body.worktree.reason).toBe("unsafe_worktree");
    expect(body.worktree.message).toContain("detached HEAD");

    const toast = page.locator("[data-sonner-toast]");
    await expect(toast).toContainText(
      /안전상 워크트리 폴더를 보존했습니다\.|The worktree folder was kept/,
    );
    await expect(toast).toContainText(body.worktree.message);
    await expect(toast).toHaveCSS("opacity", "1");
    await page.screenshot({ path: test.info().outputPath("sidebar-detached-folder.png") });
    expect(existsSync(join(worktree, "only-here.txt"))).toBe(true);
  });

  test("matches archive result and disk state across 4 cases when period cleanup is off (#4729)", async ({
    page,
  }) => {
    await page.goto(env("CODEDEN_E2E_LAUNCH_URL"));
    await api(page, "POST", "/setup/complete");
    const project = await ensureProjectId(page);

    const beforeSettings = await api<{ worktrees?: { cleanup?: boolean; afterDays?: number } }>(
      page,
      "GET",
      "/settings",
    );
    const savedWorktrees = {
      cleanup: beforeSettings.worktrees?.cleanup ?? true,
      afterDays: beforeSettings.worktrees?.afterDays ?? 7,
    };
    const cleanupPaths: string[] = [];

    try {
      await api(page, "PATCH", "/settings", {
        worktrees: { cleanup: false, afterDays: 365 },
      });
      const updated = await api<{ worktrees: { cleanup: boolean; afterDays: number } }>(
        page,
        "GET",
        "/settings",
      );
      expect(updated.worktrees).toEqual({ cleanup: false, afterDays: 365 });

      await page.goto(`${env("CODEDEN_E2E_URL")}/settings`);
      await expect(
        page.getByText(
          /대화를 보관하거나 영구 삭제할 때|When archiving or permanently deleting a chat/,
        ),
      ).toBeVisible();
      await expect(
        page.getByText(/보관한 작업 폴더 다시 정리|Re-clean archived work folders/),
      ).toBeVisible();
      await expect(page.getByText(/기간 정리 기준|Period cleanup threshold/)).toBeVisible();
      await expect(
        page.getByRole("textbox", {
          name: /보관 폴더 정리 기준 일수|Days before archived folder cleanup/,
        }),
      ).toBeDisabled();

      const clean = await continueIntoOwnFolder(page, project, "clean-4729");
      cleanupPaths.push(clean.worktree);
      const cleanBody = await archiveFromSidebar(page, project, clean.sessionId);
      expect(cleanBody.worktree.status).toBe("removed");
      expect(existsSync(clean.worktree)).toBe(false);

      await page.goto(`${env("CODEDEN_E2E_URL")}/projects/${project}?tab=work&archived=true`);
      const cleanRow = page.locator(`[data-session-id="${clean.sessionId}"]`);
      await expect(cleanRow).toContainText(/작업 폴더는 정리됨|Work folder removed/);
      await cleanRow.getByRole("button", { name: /^(?:Unarchive|보관 해제)/ }).click();
      await expect(page.locator("[data-sonner-toast]").last()).toContainText(
        /이미 삭제한 작업 폴더는 복원되지 않아요\.|A work folder that was already removed is not restored\./,
      );
      expect(existsSync(clean.worktree)).toBe(false);

      const modified = await continueIntoOwnFolder(page, project, "modified-4729");
      cleanupPaths.push(modified.worktree);
      const trackedFile = join(modified.worktree, "tracked-4729.txt");
      writeFileSync(trackedFile, "before\n", "utf8");
      modified.git("add", "tracked-4729.txt");
      modified.git(
        "-c",
        "user.name=e2e",
        "-c",
        "user.email=e2e@example.invalid",
        "commit",
        "-m",
        "add tracked file",
      );
      const modifiedContent = "after-edit-4729\n";
      writeFileSync(trackedFile, modifiedContent, "utf8");
      const modifiedBody = await archiveFromSidebar(page, project, modified.sessionId);
      expect(modifiedBody.worktree.status).toBe("kept_changes");
      expect(modifiedBody.worktree.reason).toBe("dirty_files");
      expect(existsSync(trackedFile)).toBe(true);
      expect(readFileSync(trackedFile, "utf8")).toBe(modifiedContent);
      await expect(page.locator("[data-sonner-toast]").last()).toContainText(
        /(modified or untracked files|커밋되지 않은 변경이나 추적되지 않은 파일)/,
      );

      const untracked = await continueIntoOwnFolder(page, project, "untracked-4729");
      cleanupPaths.push(untracked.worktree);
      const untrackedFile = join(untracked.worktree, "untracked-4729.txt");
      const untrackedContent = "untracked-keep-4729\n";
      writeFileSync(untrackedFile, untrackedContent, "utf8");
      const untrackedBody = await archiveFromSidebar(page, project, untracked.sessionId);
      expect(untrackedBody.worktree.status).toBe("kept_changes");
      expect(untrackedBody.worktree.reason).toBe("dirty_files");
      expect(existsSync(untrackedFile)).toBe(true);
      expect(readFileSync(untrackedFile, "utf8")).toBe(untrackedContent);
      await expect(page.locator("[data-sonner-toast]").last()).toContainText(
        /(modified or untracked files|커밋되지 않은 변경이나 추적되지 않은 파일)/,
      );

      const ignored = await continueIntoOwnFolder(page, project, "ignored-4729");
      cleanupPaths.push(ignored.worktree);
      writeFileSync(join(ignored.worktree, ".gitignore"), "ignored-4729.local\n", "utf8");
      ignored.git("add", ".gitignore");
      ignored.git(
        "-c",
        "user.name=e2e",
        "-c",
        "user.email=e2e@example.invalid",
        "commit",
        "-m",
        "ignore local file",
      );
      const ignoredFile = join(ignored.worktree, "ignored-4729.local");
      const ignoredContent = "IGNORED_KEEP=4729\n";
      writeFileSync(ignoredFile, ignoredContent, "utf8");
      const ignoredBody = await archiveFromSidebar(page, project, ignored.sessionId);
      expect(ignoredBody.worktree.status).toBe("kept_changes");
      expect(ignoredBody.worktree.reason).toBe("ignored_files");
      expect(existsSync(ignoredFile)).toBe(true);
      expect(readFileSync(ignoredFile, "utf8")).toBe(ignoredContent);
      await expect(page.locator("[data-sonner-toast]").last()).toContainText(
        /(ignored files|Git이 무시하는 파일)/,
      );
    } finally {
      await api(page, "PATCH", "/settings", { worktrees: savedWorktrees });
      const repo = env("CODEDEN_E2E_REPO");
      for (const wt of cleanupPaths) {
        if (!existsSync(wt)) continue;
        try {
          execFileSync("git", ["worktree", "remove", "--force", wt], { cwd: repo, stdio: "pipe" });
        } catch {}
        try {
          rmSync(wt, { recursive: true, force: true });
        } catch {}
      }
    }
  });
});

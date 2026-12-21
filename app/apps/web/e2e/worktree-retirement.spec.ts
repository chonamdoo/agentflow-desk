import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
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
  test("preserves externally registered worktree on archive and supports explicit manual removal from archived list", async ({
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
      expect(existsSync(ext.path)).toBe(true);

      await reviewBtn.click();
      await expect(dialog).toBeVisible();
      await page.getByTestId("worktree-removal-confirm-checkbox").check();
      await expect(submitBtn).toBeEnabled();
      await submitBtn.click();

      await expect(dialog).toHaveCount(0);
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

  test("rejects manual removal when worktree has dirty files and preserves files", async ({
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
      await page.getByTestId("worktree-removal-submit-btn").click();

      await expect(page.getByTestId("worktree-removal-error")).toBeVisible();
      await expect(page.getByTestId("worktree-removal-submit-btn")).toBeDisabled();
      expect(existsSync(dirtyFile)).toBe(true);
    } finally {
      cleanupExternalWorktree(repo, ext.path, ext.branch);
    }
  });
});

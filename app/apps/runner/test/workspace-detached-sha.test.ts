import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { RunnerCommand, type RunnerEvent } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { CommandError } from "../src/errors";
import { currentBranch } from "../src/git/ops";
import { ProcessSupervisor } from "../src/process/supervisor";
import { removeWorkspace } from "../src/workspace/removal";
import { prepareWorkspace } from "../src/workspace/worktree";
import { makeRepo, removeDir, sh, tempDir, write } from "./helpers";

const dirs: string[] = [];
afterEach(() => {
  for (const dir of dirs.splice(0).reverse()) removeDir(dir);
});

function setup(files?: Record<string, string>) {
  const repo = makeRepo(files);
  const home = tempDir("codeden-detached-home-");
  dirs.push(repo, home);
  const events: RunnerEvent[] = [];
  const ctx = {
    home,
    supervisor: new ProcessSupervisor(),
    emit: (e: RunnerEvent) => events.push(e),
  };
  return { repo, home, events, ctx };
}

async function expectCommandError(promise: Promise<unknown>, code: string) {
  let caught: unknown;
  try {
    await promise;
  } catch (error) {
    caught = error;
  }
  expect(caught).toBeInstanceOf(CommandError);
  expect((caught as CommandError).code).toBe(code);
  return caught as CommandError;
}

describe("detached-SHA read-only reviewer worktrees (CodeDen #650)", () => {
  it("allows two concurrent detached-SHA worktrees on a branch already checked out by a builder while keeping named-branch checkout safety", async () => {
    const { repo, home, ctx } = setup({ "app.txt": "base\n" });

    const builder = await prepareWorkspace(
      {
        name: "workspace.prepare",
        sessionId: "builder-650",
        repoPath: repo,
        strategy: "worktree",
        branch: "feat/pr-650",
        projectSlug: "demo",
        setupCommands: [],
      },
      ctx,
    );
    expect(builder.branch).toBe("feat/pr-650");

    write(builder.cwd, "app.txt", "pr-650 change\n");
    sh(builder.cwd, "add", "-A");
    sh(builder.cwd, "commit", "-q", "-m", "pr 650 work");
    const prSha = sh(builder.cwd, "rev-parse", "HEAD");

    const collision = await expectCommandError(
      prepareWorkspace(
        {
          name: "workspace.prepare",
          sessionId: "mutating-collide",
          repoPath: repo,
          strategy: "worktree",
          branch: "feat/pr-650",
          projectSlug: "demo",
          setupCommands: [],
        },
        ctx,
      ),
      "git_failed",
    );
    expect(collision.message).toContain("already");

    const [revA, revB] = await Promise.all([
      prepareWorkspace(
        {
          name: "workspace.prepare",
          sessionId: "reviewer-alpha",
          repoPath: repo,
          strategy: "worktree",
          detachedSha: prSha,
          projectSlug: "demo",
          runProjectSetup: false,
          setupCommands: [],
        },
        ctx,
      ),
      prepareWorkspace(
        {
          name: "workspace.prepare",
          sessionId: "reviewer-beta",
          repoPath: repo,
          strategy: "worktree",
          detachedSha: prSha.slice(0, 10),
          projectSlug: "demo",
          runProjectSetup: false,
          setupCommands: [],
        },
        ctx,
      ),
    ]);

    expect(revA.created).toBe(true);
    expect(revB.created).toBe(true);
    expect(revA.cwd).not.toBe(revB.cwd);
    expect(revA.branch).toBeNull();
    expect(revB.branch).toBeNull();
    expect(revA.detachedSha).toBe(prSha);
    expect(revB.detachedSha).toBe(prSha);
    expect(await currentBranch(revA.cwd)).toBeNull();
    expect(await currentBranch(revB.cwd)).toBeNull();
    expect(sh(revA.cwd, "rev-parse", "HEAD")).toBe(prSha);
    expect(sh(revB.cwd, "rev-parse", "HEAD")).toBe(prSha);
    expect(readFileSync(join(revA.cwd, "app.txt"), "utf8")).toBe("pr-650 change\n");
    expect(readFileSync(join(revB.cwd, "app.txt"), "utf8")).toBe("pr-650 change\n");

    await removeWorkspace({ name: "workspace.remove", repoPath: repo, path: revA.cwd }, home);
    await removeWorkspace({ name: "workspace.remove", repoPath: repo, path: revB.cwd }, home);
    expect(existsSync(revA.cwd)).toBe(false);
    expect(existsSync(revB.cwd)).toBe(false);
    expect(existsSync(builder.cwd)).toBe(true);
    expect(sh(repo, "rev-parse", "refs/heads/feat/pr-650")).toBe(prSha);
  });

  it("reuses a matching detached-SHA worktree idempotently and fails closed on commit or branch mismatch", async () => {
    const { repo, ctx } = setup({ "file.txt": "v1\n" });
    const sha1 = sh(repo, "rev-parse", "HEAD");
    write(repo, "file.txt", "v2\n");
    sh(repo, "add", "-A");
    sh(repo, "commit", "-q", "-m", "v2");
    const sha2 = sh(repo, "rev-parse", "HEAD");

    const first = await prepareWorkspace(
      {
        name: "workspace.prepare",
        sessionId: "review-reuse",
        repoPath: repo,
        strategy: "worktree",
        detachedSha: sha1,
        projectSlug: "demo",
        setupCommands: [],
      },
      ctx,
    );
    expect(first.created).toBe(true);
    expect(first.detachedSha).toBe(sha1);

    const reused = await prepareWorkspace(
      {
        name: "workspace.prepare",
        sessionId: "review-reuse",
        repoPath: repo,
        strategy: "worktree",
        detachedSha: sha1,
        projectSlug: "demo",
        setupCommands: [],
      },
      ctx,
    );
    expect(reused.created).toBe(false);
    expect(reused.cwd).toBe(first.cwd);
    expect(reused.branch).toBeNull();
    expect(reused.detachedSha).toBe(sha1);

    await expectCommandError(
      prepareWorkspace(
        {
          name: "workspace.prepare",
          sessionId: "review-reuse",
          repoPath: repo,
          strategy: "worktree",
          detachedSha: sha2,
          projectSlug: "demo",
          setupCommands: [],
        },
        ctx,
      ),
      "worktree_mismatch",
    );

    const branchWt = await prepareWorkspace(
      {
        name: "workspace.prepare",
        sessionId: "branch-wt",
        repoPath: repo,
        strategy: "worktree",
        branch: "feat/branch-mismatch",
        projectSlug: "demo",
        setupCommands: [],
      },
      ctx,
    );
    await expectCommandError(
      prepareWorkspace(
        {
          name: "workspace.prepare",
          sessionId: "branch-wt",
          repoPath: repo,
          strategy: "worktree",
          path: branchWt.cwd,
          detachedSha: sha2,
          projectSlug: "demo",
          setupCommands: [],
        },
        ctx,
      ),
      "worktree_mismatch",
    );
  });

  it("fetches from origin when detachedSha is not local yet and rejects missing, non-commit, or malformed SHAs", async () => {
    const { repo, ctx } = setup({ "f.txt": "init\n" });
    const bare = tempDir("codeden-detached-origin-");
    const peer = tempDir("codeden-detached-peer-");
    dirs.push(bare, peer);

    sh(bare, "init", "--bare", "-q");
    sh(repo, "remote", "add", "origin", bare);
    sh(repo, "push", "-q", "-u", "origin", "main");

    sh(peer, "clone", "-q", bare, ".");
    sh(peer, "config", "user.name", "Peer");
    sh(peer, "config", "user.email", "peer@example.com");
    sh(peer, "checkout", "-q", "-b", "feat/remote-pr");
    write(peer, "f.txt", "from remote pr\n");
    sh(peer, "add", "-A");
    sh(peer, "commit", "-q", "-m", "remote pr commit");
    sh(peer, "push", "-q", "origin", "feat/remote-pr");
    const remoteSha = sh(peer, "rev-parse", "HEAD");

    const fetched = await prepareWorkspace(
      {
        name: "workspace.prepare",
        sessionId: "review-remote-fetch",
        repoPath: repo,
        strategy: "worktree",
        detachedSha: remoteSha,
        fetch: true,
        projectSlug: "demo",
        setupCommands: [],
      },
      ctx,
    );
    expect(fetched.created).toBe(true);
    expect(fetched.branch).toBeNull();
    expect(fetched.detachedSha).toBe(remoteSha);
    expect(readFileSync(join(fetched.cwd, "f.txt"), "utf8")).toBe("from remote pr\n");

    const blobSha = sh(repo, "rev-parse", "HEAD:f.txt");
    await expectCommandError(
      prepareWorkspace(
        {
          name: "workspace.prepare",
          sessionId: "review-blob",
          repoPath: repo,
          strategy: "worktree",
          detachedSha: blobSha,
          projectSlug: "demo",
          setupCommands: [],
        },
        ctx,
      ),
      "invalid_commit",
    );

    await expectCommandError(
      prepareWorkspace(
        {
          name: "workspace.prepare",
          sessionId: "review-missing",
          repoPath: repo,
          strategy: "worktree",
          detachedSha: "deadbeef".repeat(5),
          projectSlug: "demo",
          setupCommands: [],
        },
        ctx,
      ),
      "invalid_commit",
    );

    await expectCommandError(
      prepareWorkspace(
        {
          name: "workspace.prepare",
          sessionId: "review-flag",
          repoPath: repo,
          strategy: "worktree",
          detachedSha: "--upload-pack=evil",
          projectSlug: "demo",
          setupCommands: [],
        },
        ctx,
      ),
      "bad_request",
    );
  });

  it("enforces contract schema validation for detachedSha combinations", () => {
    const validSha = "a".repeat(40);
    expect(
      RunnerCommand.safeParse({
        name: "workspace.prepare",
        sessionId: "s-1",
        repoPath: "/tmp/repo",
        strategy: "worktree",
        detachedSha: validSha,
      }).success,
    ).toBe(true);

    expect(
      RunnerCommand.safeParse({
        name: "workspace.prepare",
        sessionId: "s-1",
        repoPath: "/tmp/repo",
        strategy: "worktree",
        branch: "feat/x",
        detachedSha: validSha,
      }).success,
    ).toBe(false);

    expect(
      RunnerCommand.safeParse({
        name: "workspace.prepare",
        sessionId: "s-1",
        repoPath: "/tmp/repo",
        strategy: "repo_root",
        detachedSha: validSha,
      }).success,
    ).toBe(false);

    expect(
      RunnerCommand.safeParse({
        name: "workspace.prepare",
        sessionId: "s-1",
        repoPath: "/tmp/repo",
        strategy: "worktree",
        detachedSha: validSha,
        restoreCheckpoint: { sessionId: "s-0", index: 1 },
      }).success,
    ).toBe(false);

    expect(
      RunnerCommand.safeParse({
        name: "workspace.prepare",
        sessionId: "s-1",
        repoPath: "/tmp/repo",
        strategy: "worktree",
        detachedSha: "HEAD~1",
      }).success,
    ).toBe(false);
  });
});

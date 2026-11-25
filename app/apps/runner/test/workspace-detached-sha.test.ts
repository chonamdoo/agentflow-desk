import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { RunnerCommand, RunnerCommandResults, type RunnerEvent } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { CommandError } from "../src/errors";
import { currentBranch } from "../src/git/ops";
import { ProcessSupervisor } from "../src/process/supervisor";
import { removeWorkspace } from "../src/workspace/removal";
import { commonGitDir, withCommonDirLock } from "../src/workspace/repo-lock";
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

function nonMatchingHexPrefix(avoid: readonly string[]): string {
  for (let i = 0; i < 16; i++) {
    const candidate = `${i.toString(16)}abcdef`;
    if (avoid.every((sha) => !sha.toLowerCase().startsWith(candidate))) return candidate;
  }
  return "deadbee";
}

describe("detached-SHA read-only reviewer worktrees (CodeDen #650)", () => {
  it("allows concurrent detached-SHA worktrees on a checked-out branch, preserves named-branch collision, and never deletes branches when removing detached worktrees", async () => {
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
    sh(repo, "branch", "feat/unattached-keep", prSha);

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

    await removeWorkspace(
      {
        name: "workspace.remove",
        repoPath: repo,
        path: revA.cwd,
        deleteBranch: "feat/unattached-keep",
      },
      home,
    );
    await removeWorkspace({ name: "workspace.remove", repoPath: repo, path: revB.cwd }, home);
    expect(existsSync(revA.cwd)).toBe(false);
    expect(existsSync(revB.cwd)).toBe(false);
    expect(existsSync(builder.cwd)).toBe(true);
    expect(sh(repo, "rev-parse", "refs/heads/feat/pr-650")).toBe(prSha);
    expect(sh(repo, "rev-parse", "refs/heads/feat/unattached-keep")).toBe(prSha);
  });

  it("reuses a clean matching detached worktree idempotently and fails closed on commit, branch, or dirty-tree mismatch", async () => {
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

    write(first.cwd, "file.txt", "mutated by reviewer\n");
    await expectCommandError(
      prepareWorkspace(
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
      ),
      "worktree_dirty",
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

  it("ignores hex-named refs that shadow abbreviated SHAs", async () => {
    const { repo, ctx } = setup({ "f.txt": "commit-1\n" });
    const c1 = sh(repo, "rev-parse", "HEAD");
    write(repo, "f.txt", "commit-2\n");
    sh(repo, "add", "-A");
    sh(repo, "commit", "-q", "-m", "commit 2");
    const c2 = sh(repo, "rev-parse", "HEAD");

    const spoofedTag = nonMatchingHexPrefix([c1, c2]);
    sh(repo, "tag", spoofedTag, c1);
    await expectCommandError(
      prepareWorkspace(
        {
          name: "workspace.prepare",
          sessionId: "review-spoof-tag",
          repoPath: repo,
          strategy: "worktree",
          detachedSha: spoofedTag,
          projectSlug: "demo",
          setupCommands: [],
        },
        ctx,
      ),
      "invalid_commit",
    );

    const c2Prefix = c2.slice(0, 7);
    sh(repo, "tag", c2Prefix, c1);
    const resolved = await prepareWorkspace(
      {
        name: "workspace.prepare",
        sessionId: "review-real-prefix",
        repoPath: repo,
        strategy: "worktree",
        detachedSha: c2Prefix,
        projectSlug: "demo",
        setupCommands: [],
      },
      ctx,
    );
    expect(resolved.detachedSha).toBe(c2);
    expect(sh(resolved.cwd, "rev-parse", "HEAD")).toBe(c2);
    expect(readFileSync(join(resolved.cwd, "f.txt"), "utf8")).toBe("commit-2\n");
  });

  it("disables untrusted project setup by default on detached worktrees and requires explicit seenSetups when opted in", async () => {
    const setupCmd = `node -e "require('node:fs').writeFileSync('setup-ran.txt', 'ok')"`;
    const { repo, ctx } = setup({
      "app.txt": "pr\n",
      ".codeden/project.json": JSON.stringify({ setup: [setupCmd] }),
    });
    const sha = sh(repo, "rev-parse", "HEAD");

    const defaultDetached = await prepareWorkspace(
      {
        name: "workspace.prepare",
        sessionId: "review-default-no-setup",
        repoPath: repo,
        strategy: "worktree",
        detachedSha: sha,
        projectSlug: "demo",
        setupCommands: [],
      },
      ctx,
    );
    expect(defaultDetached.setup).toEqual([]);
    expect(defaultDetached.heldSetup).toBeUndefined();
    expect(existsSync(join(defaultDetached.cwd, "setup-ran.txt"))).toBe(false);

    const optInUnseen = await prepareWorkspace(
      {
        name: "workspace.prepare",
        sessionId: "review-opt-in-unseen",
        repoPath: repo,
        strategy: "worktree",
        detachedSha: sha,
        runProjectSetup: true,
        projectSlug: "demo",
        setupCommands: [],
      },
      ctx,
    );
    expect(optInUnseen.setup).toEqual([]);
    expect(optInUnseen.heldSetup?.commands).toEqual([setupCmd]);
    expect(existsSync(join(optInUnseen.cwd, "setup-ran.txt"))).toBe(false);

    const optInSeen = await prepareWorkspace(
      {
        name: "workspace.prepare",
        sessionId: "review-opt-in-seen",
        repoPath: repo,
        strategy: "worktree",
        detachedSha: sha,
        runProjectSetup: true,
        seenSetups: [[setupCmd]],
        projectSlug: "demo",
        setupCommands: [],
      },
      ctx,
    );
    expect(optInSeen.heldSetup).toBeUndefined();
    expect(optInSeen.setup).toHaveLength(1);
    expect(optInSeen.setup?.[0]?.ok).toBe(true);
    expect(readFileSync(join(optInSeen.cwd, "setup-ran.txt"), "utf8")).toBe("ok");
  });

  it("fetches unadvertised fork-PR commits via direct OID fetch, surfaces transport failures, and rejects invalid SHAs", async () => {
    const { repo, ctx } = setup({ "f.txt": "init\n" });
    const bare = tempDir("codeden-detached-origin-");
    const peer = tempDir("codeden-detached-peer-");
    dirs.push(bare, peer);

    sh(bare, "init", "--bare", "-q");
    sh(bare, "config", "uploadpack.allowAnySHA1InWant", "true");
    sh(bare, "config", "uploadpack.allowReachableSHA1InWant", "true");
    sh(repo, "remote", "add", "origin", bare);
    sh(repo, "push", "-q", "-u", "origin", "main");

    sh(peer, "clone", "-q", bare, ".");
    sh(peer, "config", "user.name", "Peer");
    sh(peer, "config", "user.email", "peer@example.com");
    sh(peer, "checkout", "-q", "-b", "fork-pr-650");
    write(peer, "f.txt", "from fork pr ref\n");
    sh(peer, "add", "-A");
    sh(peer, "commit", "-q", "-m", "fork pr commit");
    sh(peer, "push", "-q", "origin", "HEAD:refs/pull/650/head");
    const forkPrSha = sh(peer, "rev-parse", "HEAD");

    sh(repo, "fetch", "--prune", "origin");
    await expectCommandError(
      prepareWorkspace(
        {
          name: "workspace.prepare",
          sessionId: "review-no-fetch",
          repoPath: repo,
          strategy: "worktree",
          detachedSha: forkPrSha,
          fetch: false,
          projectSlug: "demo",
          setupCommands: [],
        },
        ctx,
      ),
      "invalid_commit",
    );

    const fetched = await prepareWorkspace(
      {
        name: "workspace.prepare",
        sessionId: "review-direct-oid-fetch",
        repoPath: repo,
        strategy: "worktree",
        detachedSha: forkPrSha,
        fetch: true,
        projectSlug: "demo",
        setupCommands: [],
      },
      ctx,
    );
    expect(fetched.created).toBe(true);
    expect(fetched.branch).toBeNull();
    expect(fetched.detachedSha).toBe(forkPrSha);
    expect(readFileSync(join(fetched.cwd, "f.txt"), "utf8")).toBe("from fork pr ref\n");

    await expectCommandError(
      prepareWorkspace(
        {
          name: "workspace.prepare",
          sessionId: "review-missing-remote",
          repoPath: repo,
          strategy: "worktree",
          detachedSha: "deadbeef".repeat(5),
          fetch: true,
          projectSlug: "demo",
          setupCommands: [],
        },
        ctx,
      ),
      "invalid_commit",
    );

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

    sh(repo, "remote", "set-url", "origin", join(bare, "does-not-exist.git"));
    await expectCommandError(
      prepareWorkspace(
        {
          name: "workspace.prepare",
          sessionId: "review-broken-origin",
          repoPath: repo,
          strategy: "worktree",
          detachedSha: "feedface".repeat(5),
          fetch: true,
          projectSlug: "demo",
          setupCommands: [],
        },
        ctx,
      ),
      "git_failed",
    );
  });

  it("serializes worktree operations across main repo and linked worktrees via canonical common git dir", async () => {
    const { repo, ctx } = setup({ "a.txt": "1\n" });
    const linked = await prepareWorkspace(
      {
        name: "workspace.prepare",
        sessionId: "linked-owner",
        repoPath: repo,
        strategy: "worktree",
        branch: "feat/linked-lock",
        projectSlug: "demo",
        setupCommands: [],
      },
      ctx,
    );

    expect(await commonGitDir(repo)).toBe(await commonGitDir(linked.cwd));

    const order: string[] = [];
    let active = 0;
    let maxActive = 0;
    const targets = [
      { id: "r1", path: repo },
      { id: "l1", path: linked.cwd },
      { id: "r2", path: repo },
      { id: "l2", path: linked.cwd },
      { id: "r3", path: repo },
      { id: "l3", path: linked.cwd },
    ];

    await Promise.all(
      targets.map(({ id, path }) =>
        withCommonDirLock(path, "worktree", async () => {
          active += 1;
          maxActive = Math.max(maxActive, active);
          order.push(`${id}:start`);
          await commonGitDir(path);
          order.push(`${id}:end`);
          active -= 1;
        }),
      ),
    );

    expect(maxActive).toBe(1);
    expect(order).toHaveLength(targets.length * 2);
    for (let i = 0; i < order.length; i += 2) {
      const started = order[i];
      const ended = order[i + 1];
      expect(started?.endsWith(":start")).toBe(true);
      expect(ended).toBe(`${started?.split(":")[0]}:end`);
    }

    let crossActive = 0;
    let crossMax = 0;
    let markFetchEntered!: () => void;
    let markWorktreeEntered!: () => void;
    const fetchEntered = new Promise<void>((r) => {
      markFetchEntered = r;
    });
    const worktreeEntered = new Promise<void>((r) => {
      markWorktreeEntered = r;
    });
    await Promise.all([
      withCommonDirLock(repo, "fetch", async () => {
        crossActive += 1;
        crossMax = Math.max(crossMax, crossActive);
        markFetchEntered();
        await worktreeEntered;
        crossActive -= 1;
      }),
      withCommonDirLock(linked.cwd, "worktree", async () => {
        crossActive += 1;
        crossMax = Math.max(crossMax, crossActive);
        markWorktreeEntered();
        await fetchEntered;
        crossActive -= 1;
      }),
    ]);
    expect(crossMax).toBe(2);
  });

  it("enforces both contract schemas and runtime guards for invalid detachedSha combinations", async () => {
    const validSha1 = "a".repeat(40);
    const validSha256 = "b".repeat(64);
    expect(
      RunnerCommand.safeParse({
        name: "workspace.prepare",
        sessionId: "s-1",
        repoPath: "/tmp/repo",
        strategy: "worktree",
        detachedSha: validSha1,
      }).success,
    ).toBe(true);

    expect(
      RunnerCommandResults["workspace.prepare"].safeParse({
        cwd: "/tmp/wt",
        branch: null,
        created: true,
        detachedSha: validSha1,
      }).success,
    ).toBe(true);

    expect(
      RunnerCommandResults["workspace.prepare"].safeParse({
        cwd: "/tmp/wt",
        branch: null,
        created: true,
        detachedSha: validSha256,
      }).success,
    ).toBe(true);

    expect(
      RunnerCommandResults["workspace.prepare"].safeParse({
        cwd: "/tmp/wt",
        branch: null,
        created: true,
        detachedSha: "a".repeat(41),
      }).success,
    ).toBe(false);

    expect(
      RunnerCommand.safeParse({
        name: "workspace.prepare",
        sessionId: "s-1",
        repoPath: "/tmp/repo",
        strategy: "worktree",
        branch: "feat/x",
        detachedSha: validSha1,
      }).success,
    ).toBe(false);

    expect(
      RunnerCommand.safeParse({
        name: "workspace.prepare",
        sessionId: "s-1",
        repoPath: "/tmp/repo",
        strategy: "repo_root",
        detachedSha: validSha1,
      }).success,
    ).toBe(false);

    expect(
      RunnerCommand.safeParse({
        name: "workspace.prepare",
        sessionId: "s-1",
        repoPath: "/tmp/repo",
        strategy: "worktree",
        detachedSha: validSha1,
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

    const { repo, ctx } = setup({ "g.txt": "guard\n" });
    const sha = sh(repo, "rev-parse", "HEAD");
    await expectCommandError(
      prepareWorkspace(
        {
          name: "workspace.prepare",
          sessionId: "guard-repo-root",
          repoPath: repo,
          strategy: "repo_root",
          detachedSha: sha,
          setupCommands: [],
        },
        ctx,
      ),
      "bad_request",
    );
    await expectCommandError(
      prepareWorkspace(
        {
          name: "workspace.prepare",
          sessionId: "guard-branch",
          repoPath: repo,
          strategy: "worktree",
          branch: "feat/nope",
          detachedSha: sha,
          setupCommands: [],
        },
        ctx,
      ),
      "bad_request",
    );
    await expectCommandError(
      prepareWorkspace(
        {
          name: "workspace.prepare",
          sessionId: "guard-restore",
          repoPath: repo,
          strategy: "worktree",
          detachedSha: sha,
          restoreCheckpoint: { sessionId: "src-1", index: 0 },
          setupCommands: [],
        },
        ctx,
      ),
      "bad_request",
    );
  });
});

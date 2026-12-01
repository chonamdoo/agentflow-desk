import { execFile, execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { createLocalInspectionWorktreeRunner } from "../../src/bots/p45-wiring/adapters";

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

function initSourceRepo(dir: string): string {
  mkdirSync(dir, { recursive: true });
  execFileSync("git", ["-C", dir, "init", "-b", "main"], { stdio: "pipe" });
  execFileSync("git", ["-C", dir, "config", "user.name", "Test"], { stdio: "pipe" });
  execFileSync("git", ["-C", dir, "config", "user.email", "test@example.com"], { stdio: "pipe" });
  writeFileSync(join(dir, "README.md"), "# demo\n");
  execFileSync("git", ["-C", dir, "add", "."], { stdio: "pipe" });
  execFileSync("git", ["-C", dir, "commit", "-m", "initial"], { stdio: "pipe" });
  return execFileSync("git", ["-C", dir, "rev-parse", "HEAD"], { encoding: "utf8" }).trim();
}

function runRealGit(
  subArgs: readonly string[],
  options: { readonly allowNonZeroExit?: boolean; readonly input?: Buffer } = {},
): Promise<{ readonly stdout: string; readonly stderr: string; readonly exitCode: number }> {
  return new Promise((resolvePromise, rejectPromise) => {
    const child = execFile("git", [...subArgs], { encoding: "utf8" }, (error, stdout, stderr) => {
      if (!error) {
        resolvePromise({ stdout, stderr, exitCode: 0 });
        return;
      }
      const code = typeof error.code === "number" ? error.code : 1;
      if (options.allowNonZeroExit) {
        resolvePromise({ stdout, stderr, exitCode: code });
        return;
      }
      rejectPromise(new Error(`git failed (${code}): ${stderr.trim() || error.message}`));
    });
    if (options.input && child.stdin) {
      child.stdin.end(options.input);
    }
  });
}

afterEach(() => {
  for (const dir of tempDirs.splice(0).reverse()) {
    rmSync(dir, { recursive: true, force: true });
  }
});

describe("P0 inspection worktree cleanup without global git worktree prune", () => {
  it("removes target checkout without invoking git worktree prune and preserves unmounted sibling worktree metadata", async () => {
    const root = makeTempDir("p0-wt-prune-");
    const sourceRepo = join(root, "source");
    const deskHome = join(root, "desk-home");
    const commitSha = initSourceRepo(sourceRepo);

    const gitCalls: string[][] = [];
    const runner = createLocalInspectionWorktreeRunner({
      forbiddenCodingRepoRoots: [sourceRepo],
      execGit: async (args, options) => {
        gitCalls.push([...args]);
        return runRealGit(args, options);
      },
    });

    const sibling = await runner.createLockedCheckout({
      deskHome,
      botId: "bot-safety",
      repoIdSlug: "repo-safety",
      slug: "wt_sibling_keep",
      sourceRepoDir: sourceRepo,
      commitSha,
      lockReason: "sibling-inspection",
    });

    const target = await runner.createLockedCheckout({
      deskHome,
      botId: "bot-safety",
      repoIdSlug: "repo-safety",
      slug: "wt_target_remove",
      sourceRepoDir: sourceRepo,
      commitSha,
      lockReason: "target-inspection",
    });

    execFileSync(
      "git",
      ["-C", sibling.mirrorRepoPath, "worktree", "unlock", sibling.checkoutPath],
      {
        stdio: "pipe",
      },
    );
    rmSync(sibling.checkoutPath, { recursive: true, force: true });
    expect(existsSync(join(sibling.mirrorRepoPath, "worktrees", "wt_sibling_keep"))).toBe(true);

    gitCalls.length = 0;
    const outcome = await runner.removeLockedCheckout({
      deskHome,
      botId: "bot-safety",
      mirrorRepoPath: target.mirrorRepoPath,
      checkoutPath: target.checkoutPath,
      expectedBaseCommitSha: commitSha,
    });

    expect(outcome.removed).toBe(true);
    expect(existsSync(target.checkoutPath)).toBe(false);
    expect(existsSync(join(target.mirrorRepoPath, "worktrees", "wt_target_remove"))).toBe(false);
    expect(existsSync(join(sibling.mirrorRepoPath, "worktrees", "wt_sibling_keep"))).toBe(true);
    expect(gitCalls.some((args) => args.includes("worktree") && args.includes("prune"))).toBe(
      false,
    );

    const worktreeList = execFileSync(
      "git",
      ["-C", target.mirrorRepoPath, "worktree", "list", "--porcelain"],
      {
        encoding: "utf8",
      },
    );
    expect(worktreeList).not.toContain("wt_target_remove");
    expect(worktreeList).toContain("wt_sibling_keep");
  });

  it("cleans residual target directory and target metadata on partial git worktree remove failure without affecting siblings", async () => {
    const root = makeTempDir("p0-wt-partial-");
    const sourceRepo = join(root, "source");
    const deskHome = join(root, "desk-home");
    const commitSha = initSourceRepo(sourceRepo);

    const gitCalls: string[][] = [];
    const runner = createLocalInspectionWorktreeRunner({
      forbiddenCodingRepoRoots: [sourceRepo],
      execGit: async (args, options) => {
        gitCalls.push([...args]);
        if (args.includes("worktree") && args.includes("remove")) {
          return { stdout: "", stderr: "simulated partial worktree remove failure", exitCode: 128 };
        }
        return runRealGit(args, options);
      },
    });

    const sibling = await runner.createLockedCheckout({
      deskHome,
      botId: "bot-partial",
      repoIdSlug: "repo-partial",
      slug: "wt_sibling_intact",
      sourceRepoDir: sourceRepo,
      commitSha,
      lockReason: "sibling-lock",
    });

    const target = await runner.createLockedCheckout({
      deskHome,
      botId: "bot-partial",
      repoIdSlug: "repo-partial",
      slug: "wt_target_partial",
      sourceRepoDir: sourceRepo,
      commitSha,
      lockReason: "target-lock",
    });

    execFileSync(
      "git",
      ["-C", sibling.mirrorRepoPath, "worktree", "unlock", sibling.checkoutPath],
      {
        stdio: "pipe",
      },
    );
    rmSync(sibling.checkoutPath, { recursive: true, force: true });

    gitCalls.length = 0;
    const outcome = await runner.removeLockedCheckout({
      deskHome,
      botId: "bot-partial",
      mirrorRepoPath: target.mirrorRepoPath,
      checkoutPath: target.checkoutPath,
      expectedBaseCommitSha: commitSha,
    });

    expect(outcome.removed).toBe(true);
    expect(existsSync(target.checkoutPath)).toBe(false);
    expect(existsSync(join(target.mirrorRepoPath, "worktrees", "wt_target_partial"))).toBe(false);
    expect(existsSync(join(sibling.mirrorRepoPath, "worktrees", "wt_sibling_intact"))).toBe(true);
    expect(gitCalls.some((args) => args.includes("worktree") && args.includes("prune"))).toBe(
      false,
    );

    const worktreeList = execFileSync(
      "git",
      ["-C", target.mirrorRepoPath, "worktree", "list", "--porcelain"],
      {
        encoding: "utf8",
      },
    );
    expect(worktreeList).not.toContain("wt_target_partial");
    expect(worktreeList).toContain("wt_sibling_intact");
  });

  it("refuses to force-delete a residual checkout that became dirty before git worktree remove fails", async () => {
    const root = makeTempDir("p0-wt-dirty-residual-");
    const sourceRepo = join(root, "source");
    const deskHome = join(root, "desk-home");
    const commitSha = initSourceRepo(sourceRepo);

    let targetCheckoutPath = "";
    const runner = createLocalInspectionWorktreeRunner({
      forbiddenCodingRepoRoots: [sourceRepo],
      execGit: async (args, options) => {
        if (args.includes("worktree") && args.includes("remove") && targetCheckoutPath) {
          writeFileSync(join(targetCheckoutPath, "concurrent-dirty.txt"), "keep me\n");
        }
        return runRealGit(args, options);
      },
    });

    const target = await runner.createLockedCheckout({
      deskHome,
      botId: "bot-dirty-residual",
      repoIdSlug: "repo-dirty-residual",
      slug: "wt_target_dirty",
      sourceRepoDir: sourceRepo,
      commitSha,
      lockReason: "target-lock",
    });
    targetCheckoutPath = target.checkoutPath;

    await expect(
      runner.removeLockedCheckout({
        deskHome,
        botId: "bot-dirty-residual",
        mirrorRepoPath: target.mirrorRepoPath,
        checkoutPath: target.checkoutPath,
        expectedBaseCommitSha: commitSha,
      }),
    ).rejects.toThrow(/E_GIT_EXEC_FAILED/);
    expect(existsSync(join(target.checkoutPath, "concurrent-dirty.txt"))).toBe(true);
    expect(existsSync(join(target.mirrorRepoPath, "worktrees", "wt_target_dirty"))).toBe(true);
  });
});

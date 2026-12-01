import { existsSync, mkdirSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { diffWorkingTree, mergeBase } from "../src/git/diff";
import { diff as gitDiff } from "../src/git/ops";
import { ProcessSupervisor } from "../src/process/supervisor";
import {
  MAX_PENDING_PRUNES,
  pendingPruneGeneration,
  pendingPrunesFile,
  readPendingPruneEntries,
  readPendingPrunes,
  recordPendingPrune,
  retryPendingPrunes,
} from "../src/workspace/pending-prunes";
import { pruneWorktrees, removeWorkspace } from "../src/workspace/removal";
import { emptyTrash } from "../src/workspace/trash";
import { prepareWorkspace } from "../src/workspace/worktree";
import { makeRepo, removeDir, sh, tempDir, write } from "./helpers";

const dirs: string[] = [];
const homes: string[] = [];

afterEach(async () => {
  await Promise.all(homes.splice(0).map((home) => emptyTrash(home)));
  for (const dir of dirs.splice(0).reverse()) removeDir(dir);
});

function setupRepoAndHome(files?: Record<string, string>) {
  const repo = makeRepo(files ?? { "README.md": "# demo\n", ".gitignore": "*.log\n" });
  const home = tempDir("codeden-durability-home-");
  dirs.push(repo, home);
  homes.push(home);
  const ctx = { home, supervisor: new ProcessSupervisor(), emit: () => undefined };
  return { repo, home, ctx };
}

describe("worktree metadata prune durability (#41386)", () => {
  it("persists failed worktree prunes and drains them cleanly once the transient error clears", async () => {
    const { repo, home, ctx } = setupRepoAndHome();
    const wt = await prepareWorkspace(
      {
        name: "workspace.prepare",
        sessionId: "sess-prune-retry",
        repoPath: repo,
        strategy: "worktree",
        projectSlug: "demo",
        setupCommands: [],
      },
      ctx,
    );
    rmSync(wt.cwd, { recursive: true, force: true });

    const firstOk = await pruneWorktrees(repo, {
      home,
      targetPath: wt.cwd,
      runPrune: async () => {
        throw new Error("EBUSY: .git/worktrees lock held");
      },
    });
    expect(firstOk).toBe(false);
    expect(await readPendingPrunes(home)).toEqual([resolve(repo)]);
    if (process.platform !== "win32") {
      expect(statSync(pendingPrunesFile(home)).mode & 0o777).toBe(0o600);
    }

    const stillLocked = await retryPendingPrunes(home, {
      runPrune: async () => {
        throw new Error("EBUSY: still locked");
      },
    });
    expect(stillLocked).toEqual({ pruned: [], remaining: [resolve(repo)] });
    expect(await readPendingPrunes(home)).toEqual([resolve(repo)]);

    const retried = await retryPendingPrunes(home);
    expect(retried).toEqual({ pruned: [resolve(repo)], remaining: [] });
    expect(existsSync(pendingPrunesFile(home))).toBe(false);
    expect(sh(repo, "worktree", "list", "--porcelain")).not.toContain("sess");
  });

  it("drains another repository's pending prune during subsequent removeWorkspace calls", async () => {
    const first = setupRepoAndHome();
    const second = setupRepoAndHome();
    const wt1 = await prepareWorkspace(
      {
        name: "workspace.prepare",
        sessionId: "sess-a",
        repoPath: first.repo,
        strategy: "worktree",
        projectSlug: "demo-a",
        setupCommands: [],
      },
      first.ctx,
    );
    const wt2 = await prepareWorkspace(
      {
        name: "workspace.prepare",
        sessionId: "sess-b",
        repoPath: second.repo,
        strategy: "worktree",
        projectSlug: "demo-b",
        setupCommands: [],
      },
      { ...second.ctx, home: first.home },
    );

    rmSync(wt1.cwd, { recursive: true, force: true });
    await pruneWorktrees(first.repo, {
      home: first.home,
      targetPath: wt1.cwd,
      runPrune: async () => {
        throw new Error("transient lock");
      },
    });
    expect(await readPendingPrunes(first.home)).toEqual([resolve(first.repo)]);

    await removeWorkspace(
      { name: "workspace.remove", repoPath: second.repo, path: wt2.cwd },
      first.home,
    );
    expect(await readPendingPrunes(first.home)).toEqual([]);
    expect(sh(first.repo, "worktree", "list", "--porcelain")).not.toContain("sess");
  });

  it("serializes concurrent recordPendingPrune calls without losing entries", async () => {
    const home = tempDir("codeden-prune-concurrent-home-");
    dirs.push(home);
    homes.push(home);
    const repos = Array.from({ length: 10 }, (_, idx) => {
      const repo = makeRepo({ "README.md": `repo-${idx}\n` });
      dirs.push(repo);
      return resolve(repo);
    });

    await Promise.all(repos.map((repo) => recordPendingPrune(home, repo)));
    const stored = await readPendingPrunes(home);
    expect(stored.sort()).toEqual([...repos].sort());
  });

  it("preserves concurrent recordPendingPrune additions made while retryPendingPrunes is running", async () => {
    const home = tempDir("codeden-prune-race-home-");
    dirs.push(home);
    homes.push(home);
    const repoA = resolve(makeRepo({ "a.txt": "a\n" }));
    const repoB = resolve(makeRepo({ "b.txt": "b\n" }));
    const repoC = resolve(makeRepo({ "c.txt": "c\n" }));
    dirs.push(repoA, repoB, repoC);

    await recordPendingPrune(home, repoA);
    await recordPendingPrune(home, repoB);

    let enteredPruneA!: () => void;
    const pruneAEntered = new Promise<void>((resolveReady) => {
      enteredPruneA = resolveReady;
    });
    let releasePruneA!: () => void;
    const pruneARelease = new Promise<void>((resolveDone) => {
      releasePruneA = resolveDone;
    });

    const retryPromise = retryPendingPrunes(home, {
      runPrune: async (repo) => {
        if (repo === repoA) {
          enteredPruneA();
          await pruneARelease;
          return;
        }
        return;
      },
    });

    await pruneAEntered;
    await recordPendingPrune(home, repoC);
    await recordPendingPrune(home, repoA);
    releasePruneA();

    const result = await retryPromise;
    expect(result.pruned.sort()).toEqual([repoA, repoB].sort());
    expect(result.remaining.sort()).toEqual([repoA, repoC].sort());
    expect((await readPendingPrunes(home)).sort()).toEqual([repoA, repoC].sort());
  });

  it("does not clear a newer pending prune recorded while pruneWorktrees was in flight and evicts generation on clean clear", async () => {
    const home = tempDir("codeden-prune-gen-home-");
    dirs.push(home);
    homes.push(home);
    const repo = resolve(makeRepo({ "a.txt": "a\n" }));
    dirs.push(repo);

    await recordPendingPrune(home, repo);
    expect(pendingPruneGeneration(home, repo)).toBeGreaterThan(0);

    let enteredPrune!: () => void;
    const pruneEntered = new Promise<void>((resolveReady) => {
      enteredPrune = resolveReady;
    });
    let releasePrune!: () => void;
    const pruneRelease = new Promise<void>((resolveDone) => {
      releasePrune = resolveDone;
    });

    const olderPrune = pruneWorktrees(repo, {
      home,
      runPrune: async () => {
        enteredPrune();
        await pruneRelease;
      },
    });

    await pruneEntered;
    await recordPendingPrune(home, repo);
    releasePrune();

    expect(await olderPrune).toBe(true);
    expect(await readPendingPrunes(home)).toEqual([repo]);

    expect(await pruneWorktrees(repo, { home, runPrune: async () => undefined })).toBe(true);
    expect(await readPendingPrunes(home)).toEqual([]);
    expect(pendingPruneGeneration(home, repo)).toBe(0);
  });

  it("quarantines corrupt JSON for recovery, surfaces real IO errors, evicts past cap, and keeps markers until target is absent", async () => {
    const home = tempDir("codeden-prune-corrupt-home-");
    dirs.push(home);
    homes.push(home);
    const repo = resolve(makeRepo({ "a.txt": "a\n" }));
    dirs.push(repo);

    expect(await readPendingPrunes(home)).toEqual([]);

    const file = pendingPrunesFile(home);
    mkdirSync(resolve(home, "wt"), { recursive: true });
    writeFileSync(file, "{ not valid json");

    const logs: string[] = [];
    expect(await readPendingPrunes(home, (msg) => logs.push(msg))).toEqual([]);
    expect(logs.some((msg) => msg.includes("corrupt"))).toBe(true);
    const quarantined = readdirSync(resolve(home, "wt")).filter((name) =>
      name.startsWith(".pending-prunes.json.corrupt."),
    );
    expect(quarantined.length).toBe(1);

    await recordPendingPrune(home, repo);
    expect(await readPendingPrunes(home)).toEqual([repo]);

    rmSync(file, { force: true });
    mkdirSync(file, { recursive: true });
    await expect(readPendingPrunes(home)).rejects.toThrow();
    await expect(recordPendingPrune(home, repo)).rejects.toThrow();

    rmSync(file, { recursive: true, force: true });
    expect(await readPendingPrunes(home)).toEqual([]);

    writeFileSync(file, `${JSON.stringify([repo])}\n`, { mode: 0o600 });
    expect(await readPendingPruneEntries(home)).toEqual([{ repo }]);
    rmSync(file, { force: true });

    const targetPath = resolve(home, "wt", "demo", "sess-keep");
    const listFailed = await pruneWorktrees(repo, {
      home,
      targetPath,
      runPrune: async () => undefined,
      listWorktrees: async () => {
        throw new Error("git worktree list failed");
      },
    });
    expect(listFailed).toBe(false);
    expect(await readPendingPruneEntries(home)).toEqual([{ repo, target: targetPath }]);

    const stillRegistered = await retryPendingPrunes(home, {
      runPrune: async () => undefined,
      listWorktrees: async () => [{ path: targetPath, locked: false }],
    });
    expect(stillRegistered).toEqual({ pruned: [], remaining: [repo] });
    expect(await readPendingPruneEntries(home)).toEqual([{ repo, target: targetPath }]);

    const listStillBroken = await retryPendingPrunes(home, {
      runPrune: async () => undefined,
      listWorktrees: async () => {
        throw new Error("still failing");
      },
    });
    expect(listStillBroken).toEqual({ pruned: [], remaining: [repo] });

    const cleared = await retryPendingPrunes(home, {
      runPrune: async () => undefined,
      listWorktrees: async () => [{ path: repo, locked: false }],
    });
    expect(cleared).toEqual({ pruned: [repo], remaining: [] });
    expect(await readPendingPruneEntries(home)).toEqual([]);

    const targetA = resolve(home, "wt", "demo", "sess-a");
    const targetB = resolve(home, "wt", "demo", "sess-b");
    await recordPendingPrune(home, repo, targetA);
    await recordPendingPrune(home, repo, targetB);
    let pruneCalls = 0;
    let listCalls = 0;
    const grouped = await retryPendingPrunes(home, {
      runPrune: async () => {
        pruneCalls += 1;
      },
      listWorktrees: async () => {
        listCalls += 1;
        return [{ path: targetB, locked: false }];
      },
    });
    expect(pruneCalls).toBe(1);
    expect(listCalls).toBe(1);
    expect(grouped).toEqual({ pruned: [repo], remaining: [repo] });
    expect(await readPendingPruneEntries(home)).toEqual([{ repo, target: targetB }]);
    await retryPendingPrunes(home, {
      runPrune: async () => undefined,
      listWorktrees: async () => [],
    });

    const capHome = tempDir("codeden-prune-cap-home-");
    dirs.push(capHome);
    homes.push(capHome);
    const seedEntries = Array.from({ length: MAX_PENDING_PRUNES }, (_, idx) => ({
      repo: resolve(capHome, `repo-${idx}`),
    }));
    mkdirSync(resolve(capHome, "wt"), { recursive: true });
    writeFileSync(pendingPrunesFile(capHome), `${JSON.stringify(seedEntries)}\n`, { mode: 0o600 });

    const capLogs: string[] = [];
    const newestRepo = resolve(capHome, "repo-newest");
    await recordPendingPrune(capHome, newestRepo, undefined, (msg) => capLogs.push(msg));
    const afterCap = await readPendingPruneEntries(capHome);
    expect(afterCap).toHaveLength(MAX_PENDING_PRUNES);
    expect(afterCap.some((entry) => entry.repo === newestRepo)).toBe(true);
    expect(afterCap.some((entry) => entry.repo === resolve(capHome, "repo-0"))).toBe(false);
    expect(capLogs.some((msg) => msg.includes("evicted oldest entry"))).toBe(true);

    const legacyHome = tempDir("codeden-prune-legacy-home-");
    dirs.push(legacyHome);
    homes.push(legacyHome);
    await recordPendingPrune(legacyHome, repo);
    const legacyLogs: string[] = [];
    const legacyRetried = await retryPendingPrunes(legacyHome, {
      log: (msg) => legacyLogs.push(msg),
    });
    expect(legacyRetried).toEqual({ pruned: [repo], remaining: [] });
    expect(legacyLogs.some((msg) => msg.includes("legacy targetless"))).toBe(true);

    const skipLogs: string[] = [];
    await expect(pruneWorktrees(repo, { log: (msg) => skipLogs.push(msg) })).resolves.toBe(true);
    expect(skipLogs.some((msg) => msg.includes("no targetPath"))).toBe(true);
  });
});

describe("working-tree diff performance and mergeBase reuse (#40268, #40216)", () => {
  it("diffs tracked and untracked files using an empty temp index without writing git objects or leaking temp dirs", async () => {
    const { repo } = setupRepoAndHome({
      "tracked.txt": "line1\n",
      "staged-rm.txt": "keep on disk\n",
      ".gitignore": "*.log\n",
    });
    const tmpBefore = new Set(
      readdirSync(tmpdir()).filter((entry) => entry.startsWith("codeden-untracked-")),
    );

    write(repo, "tracked.txt", "line1\nline2\n");
    write(repo, "brand-new.txt", "hello untracked\n");
    write(repo, "empty-new.txt", "");
    write(repo, "trailing space .txt", "with space\n");
    write(repo, "ignored.log", "ignore me\n");

    const result = await gitDiff({ name: "git.diff", cwd: repo, fromRef: "HEAD" });
    expect(result.files?.map((file) => `${file.status}:${file.path}`).sort()).toEqual([
      "added:brand-new.txt",
      "added:empty-new.txt",
      "added:trailing space .txt",
      "modified:tracked.txt",
    ]);
    expect(result.diff).toContain("+hello untracked");
    expect(result.diff).toContain("+line2");
    expect(result.diff).not.toContain("ignored.log");

    const objectsAfterFirst = sh(repo, "count-objects", "-v");
    write(repo, "second-untracked.txt", "no blob or tree written\n");
    const secondResult = await gitDiff({ name: "git.diff", cwd: repo, fromRef: "HEAD" });
    expect(secondResult.files?.map((file) => file.path)).toContain("second-untracked.txt");
    expect(sh(repo, "count-objects", "-v")).toBe(objectsAfterFirst);
    const tmpAfter = readdirSync(tmpdir()).filter(
      (entry) => entry.startsWith("codeden-untracked-") && !tmpBefore.has(entry),
    );
    expect(tmpAfter).toEqual([]);
  });

  it("falls back cleanly when a file is git rm --cached yet still present on disk", async () => {
    const { repo } = setupRepoAndHome({
      "keep.txt": "one\n",
      "rm-cached.txt": "still here\n",
    });
    sh(repo, "rm", "-q", "--cached", "rm-cached.txt");
    write(repo, "keep.txt", "two\n");

    const result = await gitDiff({ name: "git.diff", cwd: repo, fromRef: "HEAD" });
    expect(result.files).toEqual([
      { path: "keep.txt", status: "modified", additions: 1, deletions: 1, binary: false },
    ]);
  });

  it("reuses merge-base cleanly for triple-dot fromRef comparisons", async () => {
    const { repo } = setupRepoAndHome({ "base.txt": "v1\n" });
    const baseSha = sh(repo, "rev-parse", "HEAD");
    sh(repo, "checkout", "-q", "-b", "feature");
    write(repo, "feature.txt", "feat\n");
    sh(repo, "add", "feature.txt");
    sh(repo, "commit", "-q", "-m", "feat");
    sh(repo, "checkout", "-q", "main");
    write(repo, "main-only.txt", "main\n");
    sh(repo, "add", "main-only.txt");
    sh(repo, "commit", "-q", "-m", "main move");
    sh(repo, "checkout", "-q", "feature");
    write(repo, "untracked.txt", "draft\n");

    expect(await mergeBase(repo, "main", "HEAD")).toBe(baseSha);
    const result = await diffWorkingTree(repo, "main...HEAD");
    expect(result.files.map((file) => `${file.status}:${file.path}`).sort()).toEqual([
      "added:feature.txt",
      "added:untracked.txt",
    ]);
  });
});

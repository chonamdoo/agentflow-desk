import { mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  createCheckpoint,
  diffCheckpoints,
  restoreFiles,
  snapshotTree,
  topLevel,
} from "../src/git/checkpoints";
import { gitOutLine } from "../src/git/exec";
import { removeDir, sh, write } from "./helpers";

const cleanupDirs: string[] = [];

afterEach(() => {
  for (const dir of cleanupDirs.splice(0)) {
    removeDir(dir);
  }
});

function makeTrailingSpaceRepo(): string {
  const parent = mkdtempSync(join(tmpdir(), "codeden-space-parent-"));
  cleanupDirs.push(parent);
  const repoDir = join(parent, "repo-space ");
  mkdirSync(repoDir, { recursive: true });
  sh(repoDir, "init", "-b", "main");
  sh(repoDir, "config", "user.email", "test@codeden.local");
  sh(repoDir, "config", "user.name", "Test");
  write(repoDir, "README.md", "initial\n");
  sh(repoDir, "add", "-A");
  sh(repoDir, "commit", "-q", "-m", "init");
  return repoDir;
}

function listTempIndexEntries(): string[] {
  return readdirSync(tmpdir()).filter((entry) => entry.startsWith("codeden-index-"));
}

describe("git trailing-space paths and checkpoint temp dir cleanup", () => {
  it("preserves trailing spaces in gitOutLine, topLevel, checkpoints, diff, and restore", async () => {
    const repoDir = makeTrailingSpaceRepo();
    const expectedReal = realpathSync(repoDir);
    expect(expectedReal.endsWith(" ")).toBe(true);

    const rawTop = await gitOutLine(repoDir, ["rev-parse", "--show-toplevel"]);
    expect(realpathSync(rawTop)).toBe(expectedReal);
    expect(realpathSync(await topLevel(repoDir))).toBe(expectedReal);

    await createCheckpoint(repoDir, "space-session", 0);
    write(repoDir, "README.md", "updated\n");
    write(repoDir, "extra.txt", "extra\n");
    await createCheckpoint(repoDir, "space-session", 1);

    const { files } = await diffCheckpoints(repoDir, "space-session", 0, 1);
    expect(files.map((f) => f.path).sort()).toEqual(["README.md", "extra.txt"]);

    const restored = await restoreFiles(repoDir, "space-session", 0);
    expect(restored.restored).toEqual(["README.md"]);
    expect(restored.deleted).toEqual(["extra.txt"]);
    expect(readFileSync(join(repoDir, "README.md"), "utf8")).toBe("initial\n");
  });

  it("cleans up private codeden-index temp dirs on both success and failure", async () => {
    const repoDir = makeTrailingSpaceRepo();
    const before = new Set(listTempIndexEntries());

    const tree = await snapshotTree(repoDir, "cleanup-ok");
    expect(tree).toMatch(/^[0-9a-f]{40}$/);

    const nonRepo = mkdtempSync(join(tmpdir(), "codeden-not-git-"));
    cleanupDirs.push(nonRepo);
    await expect(snapshotTree(nonRepo, "cleanup-fail")).rejects.toThrow();

    const after = listTempIndexEntries().filter((entry) => !before.has(entry));
    expect(after).toEqual([]);
  });
});

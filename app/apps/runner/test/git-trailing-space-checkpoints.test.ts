import { randomUUID } from "node:crypto";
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

function listTempIndexEntries(rootDir: string, prefix = "codeden-index-"): string[] {
  return readdirSync(rootDir).filter((entry) => entry.startsWith(prefix));
}

async function withIsolatedTmpDir<T>(fn: (isolatedTmp: string) => Promise<T>): Promise<T> {
  const isolatedTmp = realpathSync(mkdtempSync(join(tmpdir(), "codeden-index-iso-")));
  cleanupDirs.push(isolatedTmp);
  const envKeys = process.platform === "win32" ? (["TEMP", "TMP"] as const) : (["TMPDIR"] as const);
  const previous = envKeys.map((key) => [key, process.env[key]] as const);
  for (const key of envKeys) {
    process.env[key] = isolatedTmp;
  }
  try {
    return await fn(isolatedTmp);
  } finally {
    for (const [key, value] of previous) {
      if (value === undefined) delete process.env[key];
      else process.env[key] = value;
    }
  }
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
    const runTag = `cln-${randomUUID().slice(0, 8)}`;

    await withIsolatedTmpDir(async (isolatedTmp) => {
      const tree = await snapshotTree(repoDir, `${runTag}-ok`);
      expect(tree).toMatch(/^[0-9a-f]{40}$/);

      const nonRepo = mkdtempSync(join(isolatedTmp, "codeden-not-git-"));
      cleanupDirs.push(nonRepo);
      await expect(snapshotTree(nonRepo, `${runTag}-fail`)).rejects.toThrow();

      const after = listTempIndexEntries(isolatedTmp, `codeden-index-${runTag}`);
      expect(after).toEqual([]);
    });
  });
});

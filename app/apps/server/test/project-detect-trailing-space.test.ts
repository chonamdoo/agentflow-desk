import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import type { Exec } from "../src/services/exec";
import { cloneDestination } from "../src/services/projects/clone-destination";
import {
  detectProject,
  matchesExistingGitHubClone,
  sameRealPath,
} from "../src/services/projects/detect";
import { removeTree } from "./support/remove-tree";

const cleanupDirs: string[] = [];

afterEach(async () => {
  for (const dir of cleanupDirs.splice(0)) {
    await removeTree(dir);
  }
});

const realGitExec: Exec = async (command, args) => {
  try {
    const stdout = execFileSync(command, args, {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    });
    return {
      code: 0,
      stdout,
      stderr: "",
      notFound: false,
      timedOut: false,
      path: command,
    };
  } catch (error) {
    const err = error as { status?: number | null; stdout?: string; stderr?: string };
    return {
      code: err.status ?? 1,
      stdout: typeof err.stdout === "string" ? err.stdout : "",
      stderr: typeof err.stderr === "string" ? err.stderr : "",
      notFound: false,
      timedOut: false,
      path: command,
    };
  }
};

function makeTrailingSpaceGitHubRepo(): string {
  const parent = mkdtempSync(join(tmpdir(), "codeden-detect-space-"));
  cleanupDirs.push(parent);
  const repoDir = join(parent, "project-space ");
  mkdirSync(repoDir, { recursive: true });
  execFileSync("git", ["init", "-b", "main"], { cwd: repoDir, stdio: "ignore" });
  execFileSync("git", ["config", "user.email", "test@codeden.local"], {
    cwd: repoDir,
    stdio: "ignore",
  });
  execFileSync("git", ["config", "user.name", "Test"], { cwd: repoDir, stdio: "ignore" });
  execFileSync("git", ["remote", "add", "origin", "https://github.com/acme/demo-space.git"], {
    cwd: repoDir,
    stdio: "ignore",
  });
  writeFileSync(join(repoDir, "README.md"), "space\n");
  execFileSync("git", ["add", "-A"], { cwd: repoDir, stdio: "ignore" });
  execFileSync("git", ["commit", "-q", "-m", "init"], { cwd: repoDir, stdio: "ignore" });
  return repoDir;
}

describe("project detection with trailing-space repository paths", () => {
  it("preserves trailing spaces in detectProject and matchesExistingGitHubClone", async () => {
    const repoDir = makeTrailingSpaceGitHubRepo();
    const realDir = realpathSync(repoDir);
    expect(realDir.endsWith(" ")).toBe(true);

    const detected = await detectProject(realGitExec, repoDir);
    expect(detected.isGitRepo).toBe(true);
    expect(detected.gitRoot).not.toBeNull();
    expect(sameRealPath(detected.gitRoot as string, repoDir)).toBe(true);
    expect(detected.github).toMatchObject({
      owner: "acme",
      repo: "demo-space",
    });

    await expect(
      matchesExistingGitHubClone(realGitExec, repoDir, "https://github.com/acme/demo-space.git"),
    ).resolves.toBe(true);
    await expect(
      cloneDestination(realGitExec, repoDir, "https://github.com/acme/demo-space.git"),
    ).resolves.toBe("reuse");
  });
});

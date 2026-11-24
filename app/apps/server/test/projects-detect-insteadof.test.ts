import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { type Exec, runTool } from "../src/services/exec";
import { detectProject } from "../src/services/projects/detect";
import { removeTree } from "./support/remove-tree";

const dirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  dirs.push(dir);
  return dir;
}

function runGit(cwd: string, ...args: string[]): string {
  return execFileSync("git", ["-C", cwd, ...args], { encoding: "utf8", stdio: "pipe" }).trim();
}

afterEach(async () => {
  for (const dir of dirs.splice(0)) await removeTree(dir);
});

describe("detectProject VCS identity and remote-less guards (#41364, #40277)", () => {
  it("preserves GitHub coordinates when url.*.insteadOf rewrites origin to a mirror", async () => {
    const repoDir = join(makeTempDir("codeden-insteadof-"), "app");
    mkdirSync(repoDir, { recursive: true });
    runGit(repoDir, "init", "-q", "-b", "main");
    runGit(repoDir, "remote", "add", "origin", "https://github.com/octo/desk-app.git");
    runGit(
      repoDir,
      "config",
      "--local",
      "url.https://mirror.internal/gh/.insteadOf",
      "https://github.com/",
    );

    expect(runGit(repoDir, "remote", "get-url", "origin")).toBe(
      "https://mirror.internal/gh/octo/desk-app.git",
    );

    const detected = await detectProject(runTool, repoDir);
    expect(detected.isGitRepo).toBe(true);
    expect(detected.remoteUrl).toBe("https://github.com/octo/desk-app.git");
    expect(detected.github).toEqual({
      owner: "octo",
      repo: "desk-app",
      remoteUrl: "https://github.com/octo/desk-app.git",
      defaultBranch: "main",
    });
  });

  it("still resolves GitHub coordinates when an alias rewrites into github.com via insteadOf", async () => {
    const repoDir = join(makeTempDir("codeden-alias-"), "app");
    mkdirSync(repoDir, { recursive: true });
    runGit(repoDir, "init", "-q", "-b", "main");
    runGit(repoDir, "remote", "add", "origin", "gh:octo/alias-repo.git");
    runGit(repoDir, "config", "--local", "url.https://github.com/.insteadOf", "gh:");

    const detected = await detectProject(runTool, repoDir);
    expect(detected.github).toEqual({
      owner: "octo",
      repo: "alias-repo",
      remoteUrl: "https://github.com/octo/alias-repo.git",
      defaultBranch: "main",
    });
  });

  it("skips origin/HEAD and config probes completely on remote-less local repositories", async () => {
    const repoDir = join(makeTempDir("codeden-remoteless-"), "local-only");
    mkdirSync(repoDir, { recursive: true });
    runGit(repoDir, "init", "-q", "-b", "trunk");

    const calls: string[][] = [];
    const tracingExec: Exec = async (cmd, args, opts) => {
      calls.push([cmd, ...args]);
      return runTool(cmd, args, opts);
    };

    const detected = await detectProject(tracingExec, repoDir);
    expect(detected).toMatchObject({
      isGitRepo: true,
      remoteUrl: null,
      github: null,
      currentBranch: "trunk",
      defaultBranch: "trunk",
    });
    expect(calls.some((args) => args.includes("refs/remotes/origin/HEAD"))).toBe(false);
    expect(calls.some((args) => args.includes("remote.origin.url"))).toBe(false);
  });
});

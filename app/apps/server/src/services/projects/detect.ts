import { existsSync, lstatSync, readFileSync, realpathSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import type { GitHubRepo, PackageManager, ProjectDetection } from "@codeden/contracts";
import { badRequest } from "../errors";
import type { Exec } from "../exec";

/** Remove credentials embedded in URLs (`https://user:token@host`). */
export function redactUrls(text: string): string {
  return text.replace(/(\w+:\/\/)[^@\s/]+@/g, "$1***@");
}

/** `owner/repo` from a GitHub remote URL (https, ssh or scp-style); null for other hosts. */
export function parseGitHubRemote(url: string): { owner: string; repo: string } | null {
  const trimmed = url.trim();
  const patterns = [
    /^https?:\/\/(?:[^@/]+@)?github\.com\/([^/\s]+)\/([^/\s]+?)(?:\.git)?\/?$/i,
    /^git@github\.com:([^/\s]+)\/([^/\s]+?)(?:\.git)?$/i,
    /^ssh:\/\/git@github\.com(?::\d+)?\/([^/\s]+)\/([^/\s]+?)(?:\.git)?\/?$/i,
  ];
  for (const pattern of patterns) {
    const m = pattern.exec(trimmed);
    if (m?.[1] && m[2]) return { owner: m[1], repo: m[2] };
  }
  return null;
}

/**
 * Validate a clone source. Accepts GitHub URLs, `owner/repo` shorthand (expanded to an https
 * GitHub URL) and other git URLs (https, ssh, file). Never anything that git could read as an
 * option.
 */
export function normalizeCloneUrl(input: string): { url: string; name: string } {
  const value = input.trim();
  if (!value || value.startsWith("-") || /\s/.test(value)) {
    throw badRequest("Enter a git URL or owner/repo", "invalid_clone_url");
  }
  if (/^[\w.-]+\/[\w.-]+$/.test(value)) {
    const [owner, repo] = value.split("/") as [string, string];
    const cleanRepo = repo.replace(/\.git$/, "");
    return { url: `https://github.com/${owner}/${cleanRepo}.git`, name: cleanRepo };
  }
  if (!/^(https?:\/\/|ssh:\/\/|git@[\w.-]+:|file:\/\/)/i.test(value)) {
    throw badRequest("Unsupported clone URL", "invalid_clone_url");
  }
  const last = value.replace(/\/+$/, "").split(/[/:]/).at(-1) ?? "";
  const name = last.replace(/\.git$/i, "");
  if (!name) throw badRequest("Cannot work out the repository name", "invalid_clone_url");
  return { url: value, name };
}

/** Package manager from lock files, then `package.json#packageManager`. */
export function detectPackageManager(dir: string): PackageManager | null {
  const locks: Array<[string, PackageManager]> = [
    ["pnpm-lock.yaml", "pnpm"],
    ["bun.lock", "bun"],
    ["bun.lockb", "bun"],
    ["yarn.lock", "yarn"],
    ["package-lock.json", "npm"],
  ];
  for (const [file, pm] of locks) if (existsSync(join(dir, file))) return pm;
  try {
    const pkg = JSON.parse(readFileSync(join(dir, "package.json"), "utf8")) as {
      packageManager?: unknown;
    };
    if (typeof pkg.packageManager === "string") {
      const name = pkg.packageManager.split("@")[0];
      if (name === "pnpm" || name === "npm" || name === "yarn" || name === "bun") return name;
    }
    return "npm";
  } catch {
    return null;
  }
}

/** Worktree setup commands to suggest for a package manager (§14 step 5). */
export function suggestedSetup(pm: PackageManager | null): string[] {
  return pm ? [`${pm} install`] : [];
}

/** True when `path` exists and is a directory. */
export function isDirectory(path: string): boolean {
  try {
    return statSync(path).isDirectory();
  } catch {
    return false;
  }
}

/**
 * Whether two paths name the same folder, following symlinks (macOS `/var` → `/private/var`)
 * and ignoring case on Windows.
 */
export function sameRealPath(a: string, b: string): boolean {
  const real = (p: string) => {
    try {
      return realpathSync.native(p);
    } catch {
      return resolve(p);
    }
  };
  const [x, y] = [real(a), real(b)];
  return process.platform === "win32" ? x.toLowerCase() === y.toLowerCase() : x === y;
}

async function git(
  exec: Exec,
  cwd: string,
  args: string[],
  absentCode?: number,
): Promise<string | null | undefined> {
  const result = await exec("git", ["-C", cwd, ...args], { timeoutMs: 10_000 });
  if (result.timedOut || result.notFound) return undefined;
  if (result.code === 0) return result.stdout.trim() || null;
  return result.code === absentCode ? null : undefined;
}

async function gitLine(
  exec: Exec,
  cwd: string,
  args: string[],
  absentCode = 128,
): Promise<string | null | undefined> {
  const result = await exec("git", ["-C", cwd, ...args], { timeoutMs: 10_000 });
  if (result.timedOut || result.notFound) return undefined;
  if (result.code === 0) return result.stdout.replace(/[\r\n]+$/, "") || null;
  return result.code === absentCode ? null : undefined;
}

async function gitRaw(
  exec: Exec,
  cwd: string,
  args: string[],
  absentCode?: number,
): Promise<string | null | undefined> {
  const result = await exec("git", ["-C", cwd, ...args], { timeoutMs: 10_000 });
  if (result.timedOut || result.notFound) return undefined;
  if (result.code === 0) return result.stdout || null;
  return result.code === absentCode ? null : undefined;
}

export function githubCloneCoordinates(url: string): string | null {
  if (/[\r\n]/.test(url)) return null;
  const repo = parseGitHubRemote(url);
  if (!repo) return null;
  const coordinates = `${repo.owner}/${repo.repo}`;
  if (!/^[\w.-]+\/[\w.-]+$/.test(coordinates) || /(^|\/)\.{1,2}(\/|$)/.test(coordinates)) {
    return null;
  }
  if (!/^git@github\.com:/i.test(url)) {
    const remote = URL.parse(url);
    if (remote?.hostname.toLowerCase() !== "github.com") return null;
    if (remote.pathname.replace(/\/$/, "").replace(/\.git$/i, "") !== `/${coordinates}`) {
      return null;
    }
  }
  return coordinates.toLowerCase();
}

export async function readCheckoutOriginUrls(exec: Exec, folder: string): Promise<string[] | null> {
  if (!lstatSync(join(folder, ".git"), { throwIfNoEntry: false })?.isDirectory()) {
    return null;
  }
  const [root, rawOrigin] = await Promise.all([
    gitLine(exec, folder, ["rev-parse", "--show-toplevel"]),
    gitRaw(exec, folder, ["config", "--local", "--null", "--get-all", "remote.origin.url"], 1),
  ]);
  if (!root || !sameRealPath(root, folder) || rawOrigin === undefined) return null;
  if (rawOrigin === null) return [];
  const values = rawOrigin.split("\0");
  if (values.at(-1) === "") values.pop();
  return values.filter((value) => value.length > 0);
}

export async function matchesExistingGitHubClone(
  exec: Exec,
  folder: string,
  url: string,
): Promise<boolean> {
  const requested = githubCloneCoordinates(url);
  if (!requested) return false;
  const origins = await readCheckoutOriginUrls(exec, folder);
  return origins?.length === 1 && githubCloneCoordinates(origins[0] ?? "") === requested;
}

/** A folder's git root (null: none) and package manager, before any remote or branch is read. */
function baseDetection(dir: string, root: string | null): ProjectDetection {
  const packageManager = detectPackageManager(dir);
  return {
    isGitRepo: root !== null,
    gitRoot: root ? resolve(root) : null,
    remoteUrl: null,
    github: null,
    defaultBranch: null,
    currentBranch: null,
    packageManager,
    suggestedSetupCommands: suggestedSetup(packageManager),
  };
}

/**
 * What `detectProject` finds in a folder that git can't find a checkout for, without running
 * git: there is no `.git` (a folder, or a worktree's file) in it or in any folder above it,
 * which is where git looks. Null when there is one: only git can tell what it is. Only a few
 * file checks, so server start runs it for every project before it serves anything (#454).
 */
export function detectPlainFolder(dir: string): ProjectDetection | null {
  for (let at = resolve(dir); ; ) {
    if (existsSync(join(at, ".git"))) return null;
    const parent = dirname(at);
    if (parent === at) return baseDetection(dir, null);
    at = parent;
  }
}

export interface RegisteredProjectGit {
  github?: GitHubRepo | null;
  defaultBranch?: string | null;
  retry: boolean;
}

async function inspectProject(
  exec: Exec,
  dir: string,
): Promise<{ detected: ProjectDetection; registeredGit?: RegisteredProjectGit }> {
  const root = await gitLine(exec, dir, ["rev-parse", "--show-toplevel"]);
  const base = baseDetection(dir, root ?? null);
  if (!root) return { detected: base };

  const [resolvedRemote, current] = await Promise.all([
    git(exec, dir, ["remote", "get-url", "origin"], 2),
    git(exec, dir, ["symbolic-ref", "--quiet", "--short", "HEAD"], 1),
  ]);
  const resolvedRedacted = resolvedRemote ? redactUrls(resolvedRemote) : null;
  const resolvedGithub = resolvedRedacted ? parseGitHubRemote(resolvedRedacted) : null;
  const probeOriginHead = resolvedRemote !== null;
  const probeConfiguredRemote =
    resolvedRemote !== null && resolvedRemote !== undefined && resolvedGithub === null;
  const [configuredRemote, originHead] = await Promise.all([
    probeConfiguredRemote
      ? git(exec, dir, ["config", "--get", "remote.origin.url"], 1)
      : Promise.resolve(null),
    probeOriginHead
      ? git(exec, dir, ["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"], 1)
      : Promise.resolve(null),
  ]);
  const configuredRedacted = configuredRemote ? redactUrls(configuredRemote) : null;
  const configuredGithub = configuredRedacted ? parseGitHubRemote(configuredRedacted) : null;
  const rawRemote = configuredGithub !== null ? configuredRemote : resolvedRemote;
  const remoteUrl = rawRemote ? redactUrls(rawRemote) : null;
  const defaultBranch = originHead?.replace(/^origin\//, "") ?? current ?? null;
  const gh =
    configuredGithub ?? resolvedGithub ?? (remoteUrl ? parseGitHubRemote(remoteUrl) : null);
  const github =
    gh && remoteUrl ? { ...gh, remoteUrl, defaultBranch: defaultBranch ?? "main" } : null;
  const registeredBranch =
    originHead === undefined || (originHead === null && current === undefined)
      ? undefined
      : defaultBranch;
  return {
    detected: { ...base, remoteUrl, currentBranch: current ?? null, defaultBranch, github },
    registeredGit: {
      github:
        rawRemote === undefined || (github && registeredBranch === undefined) ? undefined : github,
      defaultBranch: registeredBranch,
      retry: !github || originHead === null,
    },
  };
}

/** Inspect a folder: git checkout, remote, GitHub coordinates, branches, package manager. */
export async function detectProject(exec: Exec, dir: string): Promise<ProjectDetection> {
  return (await inspectProject(exec, dir)).detected;
}

export async function detectRegisteredProjectGit(exec: Exec, path: string) {
  const { detected, registeredGit } = await inspectProject(exec, path);
  return detected.gitRoot && sameRealPath(detected.gitRoot, path) ? registeredGit : undefined;
}

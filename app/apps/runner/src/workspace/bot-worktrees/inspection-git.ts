import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, lstatSync, readdirSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { basename, dirname, isAbsolute, join, resolve } from "node:path";
import { promisify } from "node:util";
import {
  type DirtyInspectionResult,
  GitCommitShaSchema,
  type InspectionGitCommand,
  InspectionGitCommandSchema,
  SafeIdentifierSchema,
} from "@codeden/contracts/bots";

const execFileAsync = promisify(execFile);

export const MIN_SUPPORTED_GIT_MAJOR = 2;
export const MIN_SUPPORTED_GIT_MINOR = 36;
const GIT_MAX_BUFFER_BYTES = 64 * 1024 * 1024;
const GIT_EXEC_TIMEOUT_MS = 30_000;

export const HOSTILE_GIT_CONFIG_FLAGS: readonly string[] = [
  "-c",
  "protocol.file.allow=never",
  "-c",
  "core.fsmonitor=",
  "-c",
  "core.hooksPath=/dev/null",
  "-c",
  "diff.external=",
  "-c",
  "core.pager=cat",
  "-c",
  "core.excludesFile=/dev/null",
  "-c",
  "core.ignoreStat=false",
  "-c",
  "core.checkStat=default",
  "-c",
  "core.trustctime=true",
  "-c",
  "log.showSignature=false",
  "--no-replace-objects",
];

export type InspectionGitErrorCode =
  | "E_CODING_COMMON_MUTATION_FORBIDDEN"
  | "E_OUTSIDE_DESK_PRIVATE_ROOT"
  | "E_INVALID_COMMAND"
  | "E_GIT_EXEC_FAILED"
  | "E_GIT_VERSION_UNSUPPORTED";

export class InspectionGitError extends Error {
  readonly code: InspectionGitErrorCode;

  constructor(code: InspectionGitErrorCode, message: string) {
    super(message);
    this.name = "InspectionGitError";
    this.code = code;
  }
}

export function buildHardenedGitEnv(): NodeJS.ProcessEnv {
  const safePath = process.env.PATH ?? "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin";
  return {
    PATH: safePath,
    HOME: "/nonexistent",
    GIT_OPTIONAL_LOCKS: "0",
    GIT_TERMINAL_PROMPT: "0",
    GIT_NO_LAZY_FETCH: "1",
    GIT_CONFIG_NOSYSTEM: "1",
    GIT_ATTR_NOSYSTEM: "1",
    GIT_CONFIG_GLOBAL: "/dev/null",
    LC_ALL: "C",
    LANG: "C",
  };
}

function canonicalizeIfExists(targetPath: string): string {
  const abs = resolve(targetPath);
  if (existsSync(abs)) {
    try {
      return realpathSync.native(abs);
    } catch {
      return abs;
    }
  }
  const parent = dirname(abs);
  if (parent !== abs && existsSync(parent)) {
    try {
      const realParent = realpathSync.native(parent);
      return join(realParent, abs.slice(parent.length).replace(/^[\\/]+/, ""));
    } catch {
      return abs;
    }
  }
  return abs;
}

function isStrictDescendant(parentDir: string, candidatePath: string): boolean {
  const p = canonicalizeIfExists(parentDir).replace(/\\/g, "/").replace(/\/+$/, "");
  const c = canonicalizeIfExists(candidatePath).replace(/\\/g, "/").replace(/\/+$/, "");
  return c !== p && c.startsWith(`${p}/`);
}

function isSameOrDescendant(parentDir: string, candidatePath: string): boolean {
  const p = canonicalizeIfExists(parentDir).replace(/\\/g, "/").replace(/\/+$/, "");
  const c = canonicalizeIfExists(candidatePath).replace(/\\/g, "/").replace(/\/+$/, "");
  return c === p || c.startsWith(`${p}/`);
}

export function deskInspectionReposRoot(deskHome: string, botId: string): string {
  const safeBotId = SafeIdentifierSchema.parse(botId);
  return join(canonicalizeIfExists(deskHome), "bots", safeBotId, "inspection-repos");
}

export function deskInspectionCheckoutsRoot(deskHome: string, botId: string): string {
  const safeBotId = SafeIdentifierSchema.parse(botId);
  return join(canonicalizeIfExists(deskHome), "bots", safeBotId, "inspection-checkouts");
}

export function assertInsideDeskPrivateRoot(
  deskHome: string,
  botId: string,
  kind: "repos" | "checkouts",
  candidatePath: string,
): string {
  const safeBotId = SafeIdentifierSchema.parse(botId);
  const root =
    kind === "repos"
      ? deskInspectionReposRoot(deskHome, safeBotId)
      : deskInspectionCheckoutsRoot(deskHome, safeBotId);
  if (!isAbsolute(candidatePath) || !isStrictDescendant(root, candidatePath)) {
    throw new InspectionGitError(
      "E_OUTSIDE_DESK_PRIVATE_ROOT",
      `Path "${candidatePath}" must reside strictly inside Desk-private ${kind} root "${root}"`,
    );
  }
  return canonicalizeIfExists(candidatePath);
}

export function assertNotCodingCommonRepo(
  targetPath: string,
  forbiddenCodingRepoRoots: readonly string[] = [],
): void {
  for (const codingRoot of forbiddenCodingRepoRoots) {
    if (isSameOrDescendant(codingRoot, targetPath)) {
      throw new InspectionGitError(
        "E_CODING_COMMON_MUTATION_FORBIDDEN",
        `Refusing Desk git mutation targeting coding repository or <common> "${codingRoot}"`,
      );
    }
  }
}

export function parseGitVersion(rawOutput: string): {
  raw: string;
  major: number;
  minor: number;
  supported: boolean;
} {
  const match = /git version (\d+)\.(\d+)/i.exec(rawOutput.trim());
  if (!match?.[1] || !match[2]) {
    return { raw: rawOutput.trim(), major: 0, minor: 0, supported: false };
  }
  const major = Number.parseInt(match[1], 10);
  const minor = Number.parseInt(match[2], 10);
  const supported =
    major > MIN_SUPPORTED_GIT_MAJOR ||
    (major === MIN_SUPPORTED_GIT_MAJOR && minor >= MIN_SUPPORTED_GIT_MINOR);
  return { raw: rawOutput.trim(), major, minor, supported };
}

export interface GitCommandExecutionResult {
  stdout: string;
  stderr: string;
  exitCode: number;
}

export async function execHardenedGit(
  subArgs: readonly string[],
  options: { cwd?: string; input?: Buffer; allowNonZeroExit?: boolean } = {},
): Promise<GitCommandExecutionResult> {
  const fullArgs = [...HOSTILE_GIT_CONFIG_FLAGS, ...subArgs];
  return new Promise<GitCommandExecutionResult>((resolvePromise, rejectPromise) => {
    const child = execFile(
      "git",
      fullArgs,
      {
        cwd: options.cwd,
        env: buildHardenedGitEnv(),
        encoding: "utf8",
        maxBuffer: GIT_MAX_BUFFER_BYTES,
        timeout: GIT_EXEC_TIMEOUT_MS,
      },
      (error, stdout, stderr) => {
        if (!error) {
          resolvePromise({ stdout, stderr, exitCode: 0 });
          return;
        }
        const code = typeof error.code === "number" ? error.code : 1;
        if (options.allowNonZeroExit) {
          resolvePromise({ stdout, stderr, exitCode: code });
          return;
        }
        rejectPromise(
          new InspectionGitError(
            "E_GIT_EXEC_FAILED",
            `Hardened git failed (exit ${code}): ${stderr.trim() || error.message}`,
          ),
        );
      },
    );
    if (options.input && child.stdin) {
      child.stdin.end(options.input);
    }
  });
}

async function execHardenedGitBuffer(
  subArgs: readonly string[],
  options: { cwd?: string; input?: Buffer } = {},
): Promise<Buffer> {
  const fullArgs = [...HOSTILE_GIT_CONFIG_FLAGS, ...subArgs];
  return new Promise<Buffer>((resolvePromise, rejectPromise) => {
    const child = execFile(
      "git",
      fullArgs,
      {
        cwd: options.cwd,
        env: buildHardenedGitEnv(),
        encoding: "buffer",
        maxBuffer: GIT_MAX_BUFFER_BYTES,
        timeout: GIT_EXEC_TIMEOUT_MS,
      },
      (error, stdout, stderr) => {
        if (!error) {
          resolvePromise(stdout);
          return;
        }
        const code = typeof error.code === "number" ? error.code : 1;
        rejectPromise(
          new InspectionGitError(
            "E_GIT_EXEC_FAILED",
            `Hardened git buffer op failed (exit ${code}): ${stderr.toString("utf8").trim() || error.message}`,
          ),
        );
      },
    );
    if (options.input && child.stdin) {
      child.stdin.end(options.input);
    }
  });
}

export async function checkGitVersion(): Promise<{
  raw: string;
  major: number;
  minor: number;
  supported: boolean;
}> {
  const { stdout } = await execFileAsync("git", ["--version"], {
    env: buildHardenedGitEnv(),
    encoding: "utf8",
    timeout: GIT_EXEC_TIMEOUT_MS,
  });
  return parseGitVersion(stdout);
}

export function verifyWorktreeGitdirInsideMirror(
  worktreePath: string,
  mirrorRepoPath: string,
): { ok: true; worktreeGitDir: string; mirrorConfigPath: string } | { ok: false; reason: string } {
  const absWt = canonicalizeIfExists(worktreePath);
  const absMirror = canonicalizeIfExists(mirrorRepoPath);
  const dotGitPath = join(absWt, ".git");
  if (!existsSync(dotGitPath)) {
    return { ok: false, reason: "Missing .git pointer file in inspection checkout" };
  }
  const st = lstatSync(dotGitPath);
  if (st.isSymbolicLink() || !st.isFile()) {
    return { ok: false, reason: "Inspection checkout .git must be a regular pointer file" };
  }
  const content = readFileSync(dotGitPath, "utf8").trim();
  const match = /^gitdir:\s*(.+)$/.exec(content);
  if (!match?.[1]) {
    return { ok: false, reason: "Malformed .git gitdir pointer file" };
  }
  const rawGitDir = resolve(absWt, match[1].trim());
  if (!existsSync(rawGitDir)) {
    return { ok: false, reason: "Resolved gitdir target does not exist" };
  }
  const worktreeGitDir = realpathSync.native(rawGitDir);
  const expectedWorktreesDir = join(absMirror, "worktrees");
  if (!isStrictDescendant(expectedWorktreesDir, worktreeGitDir)) {
    return {
      ok: false,
      reason: `Untrusted gitdir "${worktreeGitDir}" points outside mirror worktrees "${expectedWorktreesDir}"`,
    };
  }
  const commonDirFile = join(worktreeGitDir, "commondir");
  if (!existsSync(commonDirFile)) {
    return { ok: false, reason: "Missing commondir pointer inside worktree gitdir" };
  }
  const commonStat = lstatSync(commonDirFile);
  if (commonStat.isSymbolicLink() || !commonStat.isFile()) {
    return { ok: false, reason: "Worktree commondir pointer must be a regular file" };
  }
  const commonRel = readFileSync(commonDirFile, "utf8").trim();
  const resolvedCommon = canonicalizeIfExists(resolve(worktreeGitDir, commonRel));
  if (resolvedCommon !== absMirror) {
    return {
      ok: false,
      reason: `Worktree commondir "${resolvedCommon}" does not match mirror "${absMirror}"`,
    };
  }
  const mirrorConfigPath = join(absMirror, "config");
  if (!existsSync(mirrorConfigPath)) {
    return { ok: false, reason: "Mirror config file missing" };
  }
  return { ok: true, worktreeGitDir, mirrorConfigPath };
}

function isDotGitMissing(worktreePath: string): boolean {
  const dotGitPath = join(canonicalizeIfExists(worktreePath), ".git");
  try {
    lstatSync(dotGitPath);
    return false;
  } catch (error) {
    return (error as NodeJS.ErrnoException | null)?.code === "ENOENT";
  }
}

function findVerifiedWorktreeGitdirByPath(worktreePath: string, mirrorRepoPath: string): string | null {
  const absWt = canonicalizeIfExists(worktreePath);
  const absMirror = canonicalizeIfExists(mirrorRepoPath);
  const mirrorConfigPath = join(absMirror, "config");
  if (!existsSync(mirrorConfigPath)) {
    return null;
  }
  const worktreesDir = join(absMirror, "worktrees");
  let worktreesStat;
  try {
    worktreesStat = lstatSync(worktreesDir);
  } catch {
    return null;
  }
  if (worktreesStat.isSymbolicLink() || !worktreesStat.isDirectory()) {
    return null;
  }
  const matches: string[] = [];
  for (const entry of readdirSync(worktreesDir, { withFileTypes: true })) {
    if (!entry.isDirectory() || entry.isSymbolicLink()) {
      continue;
    }
    const entryDir = join(worktreesDir, entry.name);
    let entryStat;
    try {
      entryStat = lstatSync(entryDir);
    } catch {
      continue;
    }
    if (entryStat.isSymbolicLink() || !entryStat.isDirectory()) {
      continue;
    }
    let realEntryDir: string;
    try {
      realEntryDir = realpathSync.native(entryDir);
    } catch {
      continue;
    }
    if (!isStrictDescendant(worktreesDir, realEntryDir)) {
      continue;
    }
    const commonDirFile = join(realEntryDir, "commondir");
    let commonStat;
    try {
      commonStat = lstatSync(commonDirFile);
    } catch {
      continue;
    }
    if (commonStat.isSymbolicLink() || !commonStat.isFile()) {
      continue;
    }
    const commonRel = readFileSync(commonDirFile, "utf8").trim();
    if (canonicalizeIfExists(resolve(realEntryDir, commonRel)) !== absMirror) {
      continue;
    }
    const gitdirFile = join(realEntryDir, "gitdir");
    let gitdirStat;
    try {
      gitdirStat = lstatSync(gitdirFile);
    } catch {
      continue;
    }
    if (gitdirStat.isSymbolicLink() || !gitdirStat.isFile()) {
      continue;
    }
    const rawGitdir = readFileSync(gitdirFile, "utf8").trim();
    if (!rawGitdir) {
      continue;
    }
    const resolvedGitdir = isAbsolute(rawGitdir) ? rawGitdir : resolve(realEntryDir, rawGitdir);
    const linkedWorktreePath =
      basename(resolvedGitdir) === ".git" ? dirname(resolvedGitdir) : resolvedGitdir;
    if (canonicalizeIfExists(linkedWorktreePath) === absWt) {
      matches.push(realEntryDir);
    }
  }
  return matches.length === 1 ? (matches[0] ?? null) : null;
}

export function resolveGitConfigPath(repoOrWorktreeDir: string): string | null {
  const absDir = canonicalizeIfExists(repoOrWorktreeDir);
  const directConfig = join(absDir, "config");
  const dotGit = join(absDir, ".git");
  if (existsSync(dotGit)) {
    const st = lstatSync(dotGit);
    if (st.isSymbolicLink()) {
      return null;
    }
    if (st.isDirectory()) {
      const cfg = join(dotGit, "config");
      return existsSync(cfg) ? cfg : null;
    }
    if (st.isFile()) {
      const text = readFileSync(dotGit, "utf8");
      const match = /^gitdir:\s*(.+)$/m.exec(text);
      if (!match?.[1]) {
        return null;
      }
      const gitDir = resolve(absDir, match[1].trim());
      const commonDirFile = join(gitDir, "commondir");
      if (existsSync(commonDirFile)) {
        const commonRel = readFileSync(commonDirFile, "utf8").trim();
        const commonConfig = join(resolve(gitDir, commonRel), "config");
        if (existsSync(commonConfig)) {
          return commonConfig;
        }
      }
      const localConfig = join(gitDir, "config");
      return existsSync(localConfig) ? localConfig : null;
    }
  }
  return existsSync(directConfig) ? directConfig : null;
}

export function hashGitConfigFiles(paths: readonly string[]): string | null {
  const hash = createHash("sha256");
  let hashedCount = 0;
  for (const cfgPath of paths) {
    if (!existsSync(cfgPath)) {
      continue;
    }
    try {
      const bytes = readFileSync(cfgPath);
      hash.update(cfgPath);
      hash.update("\0");
      hash.update(bytes);
      hash.update("\0");
      hashedCount += 1;
    } catch {
      return null;
    }
  }
  return hashedCount > 0 ? hash.digest("hex") : null;
}

export function hashGitConfigFile(repoOrWorktreeDir: string): string | null {
  const cfgPath = resolveGitConfigPath(repoOrWorktreeDir);
  if (!cfgPath) {
    return null;
  }
  return hashGitConfigFiles([cfgPath]);
}

export interface RunInspectionGitOptions {
  deskHome: string;
  botId: string;
  forbiddenCodingRepoRoots?: readonly string[];
}

export async function runInspectionGitCommand(
  mirrorRepoDir: string,
  rawCmd: InspectionGitCommand,
  options: RunInspectionGitOptions,
): Promise<GitCommandExecutionResult> {
  const safeBotId = SafeIdentifierSchema.parse(options.botId);
  const parsed = InspectionGitCommandSchema.safeParse(rawCmd);
  if (!parsed.success) {
    throw new InspectionGitError(
      "E_INVALID_COMMAND",
      `Invalid InspectionGitCommand: ${parsed.error.message}`,
    );
  }
  const cmd = parsed.data;
  const safeMirrorDir = assertInsideDeskPrivateRoot(
    options.deskHome,
    safeBotId,
    "repos",
    mirrorRepoDir,
  );
  assertNotCodingCommonRepo(safeMirrorDir, options.forbiddenCodingRepoRoots);

  switch (cmd.kind) {
    case "init_bare_mirror":
      return execHardenedGit(["init", "--bare", safeMirrorDir]);

    case "transfer_pinned_commit": {
      const revListBuf = await execHardenedGitBuffer([
        "-C",
        cmd.sourceRepoDir,
        "rev-list",
        "--objects",
        cmd.commitSha,
      ]);
      const packBuf = await execHardenedGitBuffer(
        ["-C", cmd.sourceRepoDir, "pack-objects", "--stdout", "-q"],
        { input: revListBuf },
      );
      await execHardenedGit(["-C", safeMirrorDir, "unpack-objects", "-q"], {
        input: packBuf,
      });
      await execHardenedGit([
        "-C",
        safeMirrorDir,
        "update-ref",
        `refs/p45/pinned/${cmd.commitSha}`,
        cmd.commitSha,
      ]);
      return execHardenedGit(["-C", safeMirrorDir, "cat-file", "-t", cmd.commitSha]);
    }

    case "worktree_add_locked_detached": {
      const safeWt = assertInsideDeskPrivateRoot(
        options.deskHome,
        safeBotId,
        "checkouts",
        cmd.worktreePath,
      );
      assertNotCodingCommonRepo(safeWt, options.forbiddenCodingRepoRoots);
      return execHardenedGit([
        "-C",
        safeMirrorDir,
        "worktree",
        "add",
        "--lock",
        "--reason",
        cmd.lockReason,
        "--detach",
        safeWt,
        cmd.commitSha,
      ]);
    }

    case "worktree_unlock_remove": {
      const safeWt = assertInsideDeskPrivateRoot(
        options.deskHome,
        safeBotId,
        "checkouts",
        cmd.worktreePath,
      );
      assertNotCodingCommonRepo(safeWt, options.forbiddenCodingRepoRoots);
      const verified = verifyWorktreeGitdirInsideMirror(safeWt, safeMirrorDir);
      const worktreeGitDir = verified.ok
        ? verified.worktreeGitDir
        : isDotGitMissing(safeWt)
          ? findVerifiedWorktreeGitdirByPath(safeWt, safeMirrorDir)
          : null;
      await execHardenedGit(["-C", safeMirrorDir, "worktree", "unlock", safeWt], {
        allowNonZeroExit: true,
      });
      const removeArgs = ["-C", safeMirrorDir, "worktree", "remove"];
      if (cmd.force) {
        removeArgs.push("--force");
      }
      removeArgs.push(safeWt);
      const removeRes = await execHardenedGit(removeArgs, { allowNonZeroExit: true });
      if (!cmd.force && removeRes.exitCode !== 0 && existsSync(safeWt)) {
        throw new InspectionGitError(
          "E_GIT_EXEC_FAILED",
          `Refusing to force-delete remaining worktree "${safeWt}" after git worktree remove failed (exit ${removeRes.exitCode}): ${removeRes.stderr.trim()}`,
        );
      }
      if (existsSync(safeWt)) {
        rmSync(safeWt, { recursive: true, force: true });
      }
      if (worktreeGitDir !== null) {
        const mirrorWorktreesDir = join(canonicalizeIfExists(safeMirrorDir), "worktrees");
        if (isStrictDescendant(mirrorWorktreesDir, worktreeGitDir) && existsSync(worktreeGitDir)) {
          rmSync(worktreeGitDir, { recursive: true, force: true });
        }
      }
      const checkoutRemains = existsSync(safeWt);
      const metadataRemains = worktreeGitDir !== null && existsSync(worktreeGitDir);
      if (checkoutRemains || metadataRemains) {
        throw new InspectionGitError(
          "E_GIT_EXEC_FAILED",
          `Failed to clean target worktree "${safeWt}" (exit ${removeRes.exitCode}): ${removeRes.stderr.trim()}`,
        );
      }
      return { stdout: removeRes.stdout, stderr: removeRes.stderr, exitCode: 0 };
    }

    case "status_porcelain": {
      const safeWt = assertInsideDeskPrivateRoot(
        options.deskHome,
        safeBotId,
        "checkouts",
        cmd.worktreePath,
      );
      assertNotCodingCommonRepo(safeWt, options.forbiddenCodingRepoRoots);
      const verified = verifyWorktreeGitdirInsideMirror(safeWt, safeMirrorDir);
      if (!verified.ok) {
        throw new InspectionGitError("E_GIT_EXEC_FAILED", verified.reason);
      }
      return execHardenedGit([
        `--git-dir=${verified.worktreeGitDir}`,
        `--work-tree=${safeWt}`,
        "status",
        "--porcelain=v1",
        "--untracked-files=all",
        "--ignore-submodules=dirty",
      ]);
    }

    case "merge_tree_preview":
      return execHardenedGit(
        [
          "-C",
          safeMirrorDir,
          "merge-tree",
          "--write-tree",
          "--messages",
          cmd.baseCommitSha,
          cmd.headCommitSha,
        ],
        { allowNonZeroExit: true },
      );

    case "rev_list_ahead_count": {
      const safeWt = assertInsideDeskPrivateRoot(
        options.deskHome,
        safeBotId,
        "checkouts",
        cmd.worktreePath,
      );
      assertNotCodingCommonRepo(safeWt, options.forbiddenCodingRepoRoots);
      const verified = verifyWorktreeGitdirInsideMirror(safeWt, safeMirrorDir);
      if (!verified.ok) {
        throw new InspectionGitError("E_GIT_EXEC_FAILED", verified.reason);
      }
      return execHardenedGit(
        [
          `--git-dir=${verified.worktreeGitDir}`,
          `--work-tree=${safeWt}`,
          "rev-list",
          "--count",
          `${cmd.upstreamRef}..HEAD`,
        ],
        { allowNonZeroExit: true },
      );
    }

    case "diff_unified":
      return execHardenedGit([
        "-C",
        safeMirrorDir,
        "diff",
        "--unified=3",
        "--no-ext-diff",
        "--no-textconv",
        `${cmd.baseCommitSha}...${cmd.headCommitSha}`,
      ]);

    case "branch_cleanup_squash_safe": {
      const cherryRes = await execHardenedGit(
        ["-C", safeMirrorDir, "cherry", cmd.targetCommitSha, `refs/heads/${cmd.branchName}`],
        { allowNonZeroExit: true },
      );
      const unmergedLines = cherryRes.stdout
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter((line) => line.startsWith("+ "));
      if (unmergedLines.length > 0) {
        throw new InspectionGitError(
          "E_GIT_EXEC_FAILED",
          `Branch "${cmd.branchName}" has ${unmergedLines.length} unmerged patch(es); refusing squash-safe delete`,
        );
      }
      return execHardenedGit(["-C", safeMirrorDir, "branch", "-D", cmd.branchName]);
    }
  }
}

const MID_SCAN_TEST_HOOK = Symbol("p45.inspectDirtyState.midScanHook");
const testMidScanHooks = new WeakMap<object, () => Promise<void> | void>();

export function registerMidScanTestHook(
  token: object,
  hook: () => Promise<void> | void,
): { [MID_SCAN_TEST_HOOK]: object } {
  if (process.env.VITEST !== "true") {
    throw new Error("Mid-scan test hook is restricted to VITEST");
  }
  testMidScanHooks.set(token, hook);
  return { [MID_SCAN_TEST_HOOK]: token };
}

export async function inspectDirtyState(
  worktreePath: string,
  options: {
    mirrorRepoPath: string;
    expectedBaseCommitSha?: string;
    gitVersionOverride?: string;
    upstreamRef?: string;
    testHookCarrier?: { [MID_SCAN_TEST_HOOK]?: object };
  },
): Promise<DirtyInspectionResult> {
  const versionInfo =
    options.gitVersionOverride !== undefined && process.env.VITEST === "true"
      ? parseGitVersion(options.gitVersionOverride)
      : await checkGitVersion();

  if (!versionInfo.supported) {
    return {
      safeToRemove: false,
      reason: "git_version_unsupported",
      untrackedFiles: [],
      modifiedFiles: [],
      unpushedCommitCount: 0,
      submoduleDirty: false,
      configSha256Before: null,
      configSha256After: null,
      gitVersion: versionInfo.raw,
    };
  }

  const verifiedGitdir = verifyWorktreeGitdirInsideMirror(worktreePath, options.mirrorRepoPath);
  if (!verifiedGitdir.ok) {
    return {
      safeToRemove: false,
      reason: "gitdir_tampered",
      untrackedFiles: [],
      modifiedFiles: [],
      unpushedCommitCount: 0,
      submoduleDirty: false,
      configSha256Before: null,
      configSha256After: null,
      gitVersion: versionInfo.raw,
    };
  }

  const configPaths = [
    verifiedGitdir.mirrorConfigPath,
    join(verifiedGitdir.worktreeGitDir, "config"),
    join(verifiedGitdir.worktreeGitDir, "config.worktree"),
  ];
  const configSha256Before = hashGitConfigFiles(configPaths);
  if (!configSha256Before) {
    return {
      safeToRemove: false,
      reason: "config_unreadable",
      untrackedFiles: [],
      modifiedFiles: [],
      unpushedCommitCount: 0,
      submoduleDirty: false,
      configSha256Before: null,
      configSha256After: null,
      gitVersion: versionInfo.raw,
    };
  }

  const gitPrefix = [
    `--git-dir=${verifiedGitdir.worktreeGitDir}`,
    `--work-tree=${canonicalizeIfExists(worktreePath)}`,
  ];

  const statusRes = await execHardenedGit([
    ...gitPrefix,
    "status",
    "--porcelain=v1",
    "--untracked-files=all",
    "--ignore-submodules=dirty",
  ]);
  const subStatusRes = await execHardenedGit([...gitPrefix, "submodule", "status", "--recursive"], {
    allowNonZeroExit: true,
  });

  const untrackedFiles: string[] = [];
  const modifiedFiles: string[] = [];
  for (const rawLine of statusRes.stdout.split(/\r?\n/)) {
    if (rawLine.length < 4) {
      continue;
    }
    const xy = rawLine.slice(0, 2);
    const filePath = rawLine.slice(3).trim();
    if (xy === "??") {
      untrackedFiles.push(filePath);
    } else {
      modifiedFiles.push(filePath);
    }
  }

  const submoduleDirty =
    subStatusRes.exitCode === 0 &&
    subStatusRes.stdout
      .split(/\r?\n/)
      .some((line) => line.startsWith("+") || line.startsWith("-") || line.startsWith("U"));

  let unpushedCommitCount = 0;
  let commitHistoryDiverged = false;
  if (options.expectedBaseCommitSha) {
    const safeBase = GitCommitShaSchema.parse(options.expectedBaseCommitSha);
    const headRes = await execHardenedGit([...gitPrefix, "rev-parse", "HEAD"], {
      allowNonZeroExit: true,
    });
    const aheadRes = await execHardenedGit(
      [...gitPrefix, "rev-list", "--count", `${safeBase}..HEAD`],
      { allowNonZeroExit: true },
    );
    if (headRes.exitCode !== 0 || aheadRes.exitCode !== 0) {
      commitHistoryDiverged = true;
      unpushedCommitCount = 1;
    } else {
      const parsedCount = Number.parseInt(aheadRes.stdout.trim(), 10);
      const currentHead = headRes.stdout.trim();
      if (!Number.isInteger(parsedCount) || parsedCount > 0 || currentHead !== safeBase) {
        commitHistoryDiverged = true;
        unpushedCommitCount = Number.isInteger(parsedCount) && parsedCount > 0 ? parsedCount : 1;
      }
    }
  } else {
    const upstreamRef = options.upstreamRef ?? "@{upstream}";
    const aheadRes = await execHardenedGit(
      [...gitPrefix, "rev-list", "--count", `${upstreamRef}..HEAD`],
      { allowNonZeroExit: true },
    );
    if (aheadRes.exitCode !== 0) {
      commitHistoryDiverged = true;
      unpushedCommitCount = 1;
    } else {
      const parsedCount = Number.parseInt(aheadRes.stdout.trim(), 10);
      if (!Number.isInteger(parsedCount) || parsedCount > 0) {
        commitHistoryDiverged = true;
        unpushedCommitCount = Number.isInteger(parsedCount) && parsedCount > 0 ? parsedCount : 1;
      }
    }
  }

  if (process.env.VITEST === "true" && options.testHookCarrier?.[MID_SCAN_TEST_HOOK]) {
    const hook = testMidScanHooks.get(options.testHookCarrier[MID_SCAN_TEST_HOOK]);
    if (hook) {
      await hook();
    }
  }

  const recheckGitdir = verifyWorktreeGitdirInsideMirror(worktreePath, options.mirrorRepoPath);
  if (!recheckGitdir.ok || recheckGitdir.worktreeGitDir !== verifiedGitdir.worktreeGitDir) {
    return {
      safeToRemove: false,
      reason: "gitdir_tampered",
      untrackedFiles,
      modifiedFiles,
      unpushedCommitCount,
      submoduleDirty,
      configSha256Before,
      configSha256After: null,
      gitVersion: versionInfo.raw,
    };
  }

  const configSha256After = hashGitConfigFiles(configPaths);
  if (!configSha256After || configSha256Before !== configSha256After) {
    return {
      safeToRemove: false,
      reason: "config_mutated_mid_scan",
      untrackedFiles,
      modifiedFiles,
      unpushedCommitCount,
      submoduleDirty,
      configSha256Before,
      configSha256After,
      gitVersion: versionInfo.raw,
    };
  }

  if (submoduleDirty) {
    return {
      safeToRemove: false,
      reason: "dirty_submodules",
      untrackedFiles,
      modifiedFiles,
      unpushedCommitCount,
      submoduleDirty,
      configSha256Before,
      configSha256After,
      gitVersion: versionInfo.raw,
    };
  }

  if (untrackedFiles.length > 0 || modifiedFiles.length > 0) {
    return {
      safeToRemove: false,
      reason: "untracked_or_modified_files",
      untrackedFiles,
      modifiedFiles,
      unpushedCommitCount,
      submoduleDirty,
      configSha256Before,
      configSha256After,
      gitVersion: versionInfo.raw,
    };
  }

  if (commitHistoryDiverged || unpushedCommitCount > 0) {
    return {
      safeToRemove: false,
      reason: "unpushed_commits",
      untrackedFiles,
      modifiedFiles,
      unpushedCommitCount,
      submoduleDirty,
      configSha256Before,
      configSha256After,
      gitVersion: versionInfo.raw,
    };
  }

  return {
    safeToRemove: true,
    reason: "clean",
    untrackedFiles,
    modifiedFiles,
    unpushedCommitCount: 0,
    submoduleDirty,
    configSha256Before,
    configSha256After,
    gitVersion: versionInfo.raw,
  };
}

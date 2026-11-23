import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import type { GitCredential } from "@codeden/contracts";
import { logSpawn } from "@codeden/providers";
import { CommandError } from "../errors";
import { childEnv } from "../process/env";
import { captureProcessLife, killTree, killTreeAndOrphans } from "../process/tree";
import { credentialArgs, credentialEnv, scrubCredential } from "./credentials";

export interface GitOptions {
  /** Extra environment (e.g. `GIT_INDEX_FILE`). */
  env?: Record<string, string>;
  /** Written to stdin. */
  input?: string | Buffer;
  /** Default 60s. */
  timeoutMs?: number;
  /** Exit codes that are not errors (e.g. `[0, 1]` for `diff --quiet`). */
  okCodes?: number[];
  /** A brokered credential for this git process only (`./credentials`). */
  credential?: GitCredential;
  sessionId?: string;
}

export interface GitResult {
  stdout: Buffer;
  stderr: string;
  code: number;
}

/** The error for a working directory that no longer exists (instead of `spawn git ENOENT`). */
export function cwdMissing(cwd: string): CommandError {
  return new CommandError("cwd_missing", `${cwd} does not exist on this runner`);
}

/**
 * The error for a git command run outside any repository, such as in a session that runs in
 * place in a project folder without git, instead of `git_failed`.
 */
export function notARepo(cwd: string): CommandError {
  return new CommandError("not_a_repo", `${cwd} is not a git repository`);
}

/** Git's own message for a folder outside any repository (`LC_ALL=C` keeps it in English). */
const NOT_A_REPO = /^fatal: not a git repository/m;

function noAutoMaintenanceOverrides(
  env: Record<string, string | undefined>,
): Record<string, string> {
  const rawCount = Number.parseInt(env.GIT_CONFIG_COUNT ?? "", 10);
  const count = Number.isInteger(rawCount) && rawCount > 0 ? rawCount : 0;
  const hasEntry = (key: string, value: string): boolean => {
    for (let i = count - 1; i >= 0; i -= 1) {
      if (env[`GIT_CONFIG_KEY_${i}`]?.toLowerCase() === key) {
        return env[`GIT_CONFIG_VALUE_${i}`] === value;
      }
    }
    return false;
  };
  const additions: Array<[string, string]> = [];
  if (!hasEntry("maintenance.auto", "false")) additions.push(["maintenance.auto", "false"]);
  if (!hasEntry("gc.auto", "0")) additions.push(["gc.auto", "0"]);
  if (additions.length === 0) return {};
  const overrides: Record<string, string> = {};
  let idx = count;
  for (const [key, value] of additions) {
    overrides[`GIT_CONFIG_KEY_${idx}`] = key;
    overrides[`GIT_CONFIG_VALUE_${idx}`] = value;
    idx += 1;
  }
  overrides.GIT_CONFIG_COUNT = String(idx);
  return overrides;
}

export function withNoAutoMaintenanceEnv(
  env: Record<string, string | undefined>,
): Record<string, string | undefined> {
  const overrides = noAutoMaintenanceOverrides(env);
  return Object.keys(overrides).length === 0 ? env : { ...env, ...overrides };
}

/**
 * Run `git` non-interactively: no terminal prompts, no credential manager windows, no pager,
 * no editor, stable output. Throws `CommandError("git_failed")` with stderr for unexpected
 * exit codes, `not_a_repo` when `cwd` isn't in a git repository, and `cwd_missing` when `cwd`
 * doesn't exist. A brokered `credential` is never in an error message.
 */
export function git(cwd: string, args: string[], opts: GitOptions = {}): Promise<GitResult> {
  if (!existsSync(cwd)) return Promise.reject(cwdMissing(cwd));
  const scrub = (text: string) => scrubCredential(text, opts.credential);
  const auth = opts.credential ? credentialArgs(opts.credential) : [];
  return new Promise((resolve, reject) => {
    const startedAt = Date.now();
    const child = spawn("git", ["-c", "core.quotepath=off", ...auth, ...args], {
      cwd,
      windowsHide: true,
      env: childEnv({
        GIT_TERMINAL_PROMPT: "0",
        // Git Credential Manager: fail instead of opening a sign-in window (a background fetch).
        GCM_INTERACTIVE: "never",
        GIT_PAGER: "cat",
        GIT_EDITOR: "true",
        LC_ALL: "C",
        ...opts.env,
        ...(opts.credential ? credentialEnv(opts.credential) : {}),
        ...noAutoMaintenanceOverrides({ ...process.env, ...opts.env }),
      }),
      stdio: ["pipe", "pipe", "pipe"],
    });
    const life = captureProcessLife(child, startedAt);
    logSpawn(child.pid, "git", opts.sessionId);
    const out: Buffer[] = [];
    const err: Buffer[] = [];
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      if (child.pid !== undefined) {
        if (process.platform === "win32") void killTree(child.pid, 200);
        else void killTreeAndOrphans(child.pid, life, { graceMs: 200 });
      }
    }, opts.timeoutMs ?? 60_000);
    child.stdout.on("data", (d: Buffer) => out.push(d));
    child.stderr.on("data", (d: Buffer) => err.push(d));
    child.stdin.on("error", () => undefined);
    child.once("error", (error) => {
      clearTimeout(timer);
      reject(new CommandError("git_unavailable", `Could not run git: ${scrub(error.message)}`));
    });
    child.once("close", (code) => {
      clearTimeout(timer);
      const stderr = scrub(Buffer.concat(err).toString("utf8").trim());
      const exit = code ?? -1;
      if (timedOut) {
        reject(new CommandError("git_timeout", `git ${args[0]} timed out`));
      } else if (exit === 128 && NOT_A_REPO.test(stderr)) {
        reject(notARepo(cwd));
      } else if (!(opts.okCodes ?? [0]).includes(exit)) {
        reject(
          new CommandError(
            "git_failed",
            `git ${args[0]} failed (${exit}): ${stderr || "no output"}`,
          ),
        );
      } else {
        resolve({ stdout: Buffer.concat(out), stderr, code: exit });
      }
    });
    if (opts.input !== undefined) child.stdin.end(opts.input);
    else child.stdin.end();
  });
}

/** `git ...` and return trimmed stdout as text. */
export async function gitText(cwd: string, args: string[], opts?: GitOptions): Promise<string> {
  return (await git(cwd, args, opts)).stdout.toString("utf8").trim();
}

/** `git ...` returning true on exit 0, false on any failure. */
export async function gitOk(cwd: string, args: string[]): Promise<boolean> {
  try {
    await git(cwd, args);
    return true;
  } catch {
    return false;
  }
}

/** True when `cwd` is inside a git work tree. */
export function isWorkTree(cwd: string): Promise<boolean> {
  return gitOk(cwd, ["rev-parse", "--is-inside-work-tree"]);
}

/** Split NUL-separated output, dropping the trailing empty field. */
export function splitNul(buf: Buffer | string): string[] {
  const parts = buf.toString().split("\0");
  if (parts.at(-1) === "") parts.pop();
  return parts;
}

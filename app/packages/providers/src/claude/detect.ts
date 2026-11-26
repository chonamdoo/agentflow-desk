import type { ProviderIssue, ProviderStatus } from "@codeden/contracts";
import { agentEnv } from "../util/agent-env";
import {
  brokenInstallMessage,
  type DetectExeOptions,
  lookupForDetect,
  outdatedVersionMessage,
} from "../util/detect-exe";
import { runCommand } from "../util/exec";
import { compareVersions } from "../util/version";

/** Oldest Claude Code version the adapter is tested against (pinned SDK 0.3.330). */
export const CLAUDE_MIN_VERSION = "2.1.290";
const LOGIN_EXPIRY_WARNING_MS = 3 * 24 * 60 * 60 * 1000;
const INSTALL = { kind: "install", command: "npm install -g @anthropic-ai/claude-code" } as const;

export interface ClaudeDetectOptions extends DetectExeOptions {
  readonly env?: Record<string, string>;
}

/**
 * Find a working `claude` (PATH, then the native installer's folders; a copy older than
 * `CLAUDE_MIN_VERSION` only when there is no newer one), then `claude auth status` (§14).
 * Never throws.
 */
const TRANSIENT_AUTH_PROBE_RE =
  /keychain|security framework|errsec|user interaction is not allowed|timed out|econnrefused|enotfound|etimedout|eai_again|socket hang up/i;
const SENSITIVE_AUTH_TOKEN_RE =
  /(?:sk-ant-[A-Za-z0-9_-]+|Bearer\s+[A-Za-z0-9._~+/=-]+|eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+)/gi;

function summarizeProbeStderr(stderr: string): string | undefined {
  const lines = stderr
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
  if (lines.length === 0) return undefined;
  const preferred = lines.find((line) => TRANSIENT_AUTH_PROBE_RE.test(line)) ?? lines[0];
  return preferred?.replace(SENSITIVE_AUTH_TOKEN_RE, "[redacted]").slice(0, 160);
}

function parseJsonCandidates(text: string): Record<string, unknown> | null {
  let fallback: Record<string, unknown> | null = null;
  const accept = (parsed: unknown): Record<string, unknown> | null => {
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return null;
    const obj = parsed as Record<string, unknown>;
    if (typeof obj.loggedIn === "boolean") return obj;
    fallback ??= obj;
    return null;
  };
  const tryAcceptSlice = (raw: string): Record<string, unknown> | null => {
    try {
      return accept(JSON.parse(raw));
    } catch {
      return null;
    }
  };
  let cursor = text.indexOf("{");
  while (cursor >= 0) {
    const tailHit = tryAcceptSlice(text.slice(cursor));
    if (tailHit) return tailHit;
    let depth = 0;
    let inString = false;
    let escaped = false;
    for (let i = cursor; i < text.length; i += 1) {
      const ch = text[i];
      if (inString) {
        if (escaped) escaped = false;
        else if (ch === "\\") escaped = true;
        else if (ch === '"') inString = false;
        continue;
      }
      if (ch === '"') inString = true;
      else if (ch === "{") depth += 1;
      else if (ch === "}") {
        depth -= 1;
        if (depth === 0) {
          const hit = tryAcceptSlice(text.slice(cursor, i + 1));
          if (hit) return hit;
          break;
        }
      }
    }
    cursor = text.indexOf("{", cursor + 1);
  }
  return fallback;
}

export async function detectClaude(opts: ClaudeDetectOptions = {}): Promise<ProviderStatus> {
  const checkedAt = new Date().toISOString();
  const status: ProviderStatus = {
    providerId: "claude",
    installed: false,
    version: null,
    executablePath: null,
    loggedIn: null,
    authMethod: null,
    account: null,
    loginExpiresAt: null,
    supported: false,
    issues: [],
    checkedAt,
  };
  const issues: ProviderIssue[] = [];
  const timeoutMs = opts.timeoutMs ?? 15_000;
  const lookup = await lookupForDetect("claude", {
    ...opts,
    timeoutMs,
    minVersion: CLAUDE_MIN_VERSION,
  });
  const broken = lookup.broken.length > 0 ? { broken: lookup.broken } : {};
  const exe = lookup.command;
  if (!exe) {
    issues.push(
      lookup.broken.length > 0
        ? {
            code: "broken_install",
            message: brokenInstallMessage("Claude Code", lookup.broken),
            fix: INSTALL,
          }
        : {
            code: "not_installed",
            message: "Claude Code is not installed (no `claude` on PATH or in ~/.local/bin).",
            fix: INSTALL,
          },
    );
    return { ...status, ...broken, issues };
  }
  const version = lookup.version;
  const executablePath = exe.kind === "node-script" ? exe.script : exe.path;
  const supported = version !== null && compareVersions(version, CLAUDE_MIN_VERSION) >= 0;
  if (!supported) {
    // The login state is not asked of a copy this old: it has no `auth status` (it takes the
    // words as a prompt and spends a model call), so the answer would hide the real cause.
    issues.push({
      code: "version_unsupported",
      message: outdatedVersionMessage("Claude Code", version, executablePath, CLAUDE_MIN_VERSION),
      fix: { kind: "upgrade", command: "claude update" },
    });
    return { ...status, installed: true, version, executablePath, ...broken, issues };
  }
  const childEnv = opts.env
    ? agentEnv(opts.env, process.env, { allowKeys: Object.keys(opts.env) })
    : undefined;
  const authRun = await runCommand(exe, ["auth", "status"], {
    timeoutMs,
    ...(childEnv ? { env: childEnv } : {}),
  });
  const parsedAuth = parseClaudeAuthStatus(authRun.stdout, authRun.stderr);
  const stderrSummary = summarizeProbeStderr(authRun.stderr);
  const transientAuthFailure =
    parsedAuth.loggedIn === false &&
    authRun.code !== 0 &&
    TRANSIENT_AUTH_PROBE_RE.test(authRun.stderr);
  const explicitApiKey = Boolean(opts.env?.ANTHROPIC_API_KEY?.trim());
  const rawAuth = transientAuthFailure ? { ...parsedAuth, loggedIn: null } : parsedAuth;
  const auth =
    explicitApiKey && rawAuth.loggedIn !== true
      ? { ...rawAuth, loggedIn: true, authMethod: rawAuth.authMethod ?? "api_key" }
      : rawAuth;
  if (auth.loggedIn === false) {
    issues.push({
      code: "not_logged_in",
      message: "Claude Code is not logged in.",
      fix: { kind: "login", command: "claude auth login" },
    });
  } else if (auth.loggedIn === null) {
    const baseWhy =
      authRun.error?.message ?? (authRun.timedOut ? "timed out" : `exit ${authRun.code}`);
    const why = stderrSummary ? `${baseWhy}: ${stderrSummary}` : baseWhy;
    issues.push({
      code: "detect_failed",
      message: `Could not read \`claude auth status\` (${why}).`,
    });
  } else if (
    auth.loginExpiresAt &&
    Date.parse(auth.loginExpiresAt) - Date.now() < LOGIN_EXPIRY_WARNING_MS
  ) {
    issues.push({
      code: "login_expiring",
      message: `Claude Code login expires at ${auth.loginExpiresAt}.`,
      fix: { kind: "login", command: "claude auth login" },
    });
  }
  return {
    ...status,
    installed: true,
    version,
    executablePath,
    supported: true,
    ...auth,
    ...broken,
    issues,
  };
}

/** Parse `claude auth status` JSON (`loggedIn`, `authMethod`, `email`, `loginExpiresAt`). */
export function parseClaudeAuthStatus(
  stdout: string,
  stderr = "",
): Pick<ProviderStatus, "loggedIn" | "authMethod" | "account" | "loginExpiresAt"> {
  const unknown = { loggedIn: null, authMethod: null, account: null, loginExpiresAt: null };
  const json = parseJsonCandidates(stdout) ?? (stderr ? parseJsonCandidates(stderr) : null);
  if (!json) return unknown;
  const expires = typeof json.loginExpiresAt === "string" ? json.loginExpiresAt : null;
  return {
    loggedIn: typeof json.loggedIn === "boolean" ? json.loggedIn : null,
    authMethod: typeof json.authMethod === "string" ? json.authMethod : null,
    account: typeof json.email === "string" ? json.email : null,
    loginExpiresAt:
      expires && !Number.isNaN(Date.parse(expires)) ? new Date(expires).toISOString() : null,
  };
}

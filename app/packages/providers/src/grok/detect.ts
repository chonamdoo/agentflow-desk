import { existsSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import path from "node:path";
import type { ProviderIssue, ProviderStatus } from "@codeden/contracts";
import { brokenInstallMessage, type DetectExeOptions, lookupForDetect } from "../util/detect-exe";
import type { ResolvedCommand } from "../util/exec";
import { parseJsonc } from "../util/jsonc";
import {
  GROK_AUTH_METHOD_API_KEY,
  GROK_AUTH_METHOD_CACHED,
  type GrokAuthMethod,
  type GrokProbe,
  scrubGrokSecrets,
} from "./probe";

export const GROK_INSTALL_COMMAND = "npm install -g @xai/grok-cli";
export const GROK_LOGIN_COMMAND = "grok login";
export const XAI_API_KEY_ENV = "XAI_API_KEY";

const SAFE_CONFIG_FILES = ["config.json", "settings.json"] as const;
const CACHED_SESSION_MARKERS = ["auth.json", "session.json", "credentials.json", "token"] as const;

export interface GrokAuth {
  loggedIn: boolean | null;
  authMethod: string | null;
  account: string | null;
  note?: string;
}

export interface GrokAuthOptions {
  home?: string;
  env?: NodeJS.ProcessEnv;
  xaiApiKey?: string;
}

export interface GrokDetectOptions extends DetectExeOptions {
  probe?: (exe: ResolvedCommand, version: string | null) => Promise<GrokProbe>;
  auth?: () => GrokAuth;
  xaiApiKey?: string;
  home?: string;
  env?: NodeJS.ProcessEnv;
}

export function resolveGrokAuthMethod(opts: {
  xaiApiKey?: string;
  sessionEnv?: Record<string, string>;
}): GrokAuthMethod {
  const explicitKey = opts.sessionEnv?.[XAI_API_KEY_ENV]?.trim() || opts.xaiApiKey?.trim();
  return explicitKey ? GROK_AUTH_METHOD_API_KEY : GROK_AUTH_METHOD_CACHED;
}

export function grokConfigDir(
  home: string = homedir(),
  env: NodeJS.ProcessEnv = process.env,
): string {
  return env.GROK_HOME?.trim() || env.XAI_HOME?.trim() || path.join(home, ".grok");
}

function readSafeAccountMeta(dir: string): {
  hasConfig: boolean;
  account: string | null;
} {
  for (const name of SAFE_CONFIG_FILES) {
    const file = path.join(dir, name);
    if (!existsSync(file)) continue;
    try {
      const parsed = parseJsonc(readFileSync(file, "utf8")) as Record<string, unknown> | undefined;
      if (!parsed || typeof parsed !== "object") return { hasConfig: true, account: null };
      const rawAccount = parsed.account ?? parsed.email ?? parsed.user ?? null;
      const account =
        typeof rawAccount === "string" && rawAccount.trim() ? rawAccount.trim() : null;
      return { hasConfig: true, account };
    } catch {
      return { hasConfig: true, account: null };
    }
  }
  return { hasConfig: false, account: null };
}

export function readGrokAuth(opts: GrokAuthOptions = {}): GrokAuth {
  if (opts.xaiApiKey?.trim()) {
    return {
      loggedIn: true,
      authMethod: GROK_AUTH_METHOD_API_KEY,
      account: null,
    };
  }
  const dir = grokConfigDir(opts.home ?? homedir(), opts.env ?? process.env);
  const meta = readSafeAccountMeta(dir);
  const hasCachedMarker = CACHED_SESSION_MARKERS.some((file) => existsSync(path.join(dir, file)));
  if (hasCachedMarker) {
    return {
      loggedIn: true,
      authMethod: GROK_AUTH_METHOD_CACHED,
      account: meta.account,
    };
  }
  if (meta.hasConfig) {
    return {
      loggedIn: null,
      authMethod: GROK_AUTH_METHOD_CACHED,
      account: meta.account,
      note: "Grok CLI configuration found; run `grok login` if sign-in is required",
    };
  }
  return {
    loggedIn: false,
    authMethod: null,
    account: null,
  };
}

export async function detectGrok(opts: GrokDetectOptions = {}): Promise<ProviderStatus> {
  const status: ProviderStatus = {
    providerId: "grok",
    installed: false,
    version: null,
    executablePath: null,
    loggedIn: null,
    authMethod: null,
    account: null,
    loginExpiresAt: null,
    supported: false,
    issues: [],
    checkedAt: new Date().toISOString(),
  };
  const issues: ProviderIssue[] = [];
  const install = { kind: "install" as const, command: GROK_INSTALL_COMMAND };
  const lookup = await lookupForDetect("grok", {
    ...opts,
    timeoutMs: opts.timeoutMs ?? 15_000,
  });
  const broken = lookup.broken.length > 0 ? { broken: lookup.broken } : {};
  const exe = lookup.command;
  if (!exe) {
    issues.push(
      lookup.broken.length > 0
        ? {
            code: "broken_install",
            message: brokenInstallMessage("Grok", lookup.broken),
            fix: install,
          }
        : {
            code: "not_installed",
            message: "Grok CLI is not installed (no `grok` on PATH).",
            fix: install,
          },
    );
    return { ...status, ...broken, issues };
  }

  const found = {
    ...status,
    ...broken,
    installed: true,
    version: lookup.version,
    executablePath: exe.kind === "node-script" ? exe.script : exe.path,
  };

  let supported = true;
  const probe = await opts.probe?.(exe, lookup.version);
  if (probe && !probe.acp) {
    supported = false;
    const detail = probe.error
      ? scrubGrokSecrets(probe.error, opts.xaiApiKey ? [opts.xaiApiKey] : [])
      : "";
    issues.push({
      code: "version_unsupported",
      message: `Grok CLI${lookup.version ? ` ${lookup.version}` : ""} did not start its ACP server (\`grok --permission-mode default agent stdio\`)${detail ? `: ${detail}` : ""}.`,
      fix: install,
    });
  }

  const auth = (
    opts.auth ??
    (() =>
      readGrokAuth({
        ...(opts.home ? { home: opts.home } : {}),
        ...(opts.env ? { env: opts.env } : {}),
        ...(opts.xaiApiKey ? { xaiApiKey: opts.xaiApiKey } : {}),
      }))
  )();

  if (auth.loggedIn === false) {
    issues.push({
      code: "not_logged_in",
      message: "Grok CLI is not signed in. Run `grok login`, or opt in with XAI_API_KEY.",
      fix: { kind: "login", command: GROK_LOGIN_COMMAND },
    });
  } else if (auth.loggedIn === null) {
    issues.push({
      code: "detect_failed",
      message: `Could not confirm Grok CLI sign-in${auth.note ? `: ${auth.note}` : ""}.`,
      fix: { kind: "login", command: GROK_LOGIN_COMMAND },
    });
  }

  return {
    ...found,
    supported,
    loggedIn: auth.loggedIn,
    authMethod: auth.authMethod,
    account: auth.account,
    issues,
  };
}

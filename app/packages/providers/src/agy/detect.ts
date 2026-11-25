import { existsSync, readFileSync, statSync } from "node:fs";
import { homedir } from "node:os";
import path from "node:path";
import type { BrokenExecutable, ProviderIssue, ProviderStatus } from "@codeden/contracts";
import { brokenInstallMessage, type DetectExeOptions } from "../util/detect-exe";
import { classify, pathCandidates, type ResolvedCommand } from "../util/exec";
import { parseJsonc } from "../util/jsonc";
import { knownLocations } from "../util/known-locations";
import type { ExecutableLookup, LocateOptions } from "../util/locate";
import { inspectFile } from "../util/shim";
import {
  AGY_EXTERNAL_ONLY_MESSAGE,
  AGY_EXTERNAL_ONLY_POLICY,
  type AgyModelsFetchResult,
  type AgyProbe,
} from "./probe";

export const AGY_INSTALL_COMMAND = "curl -fsSL https://antigravity.google/install.sh | sh";
export const AGY_LOGIN_COMMAND = ["agy", "acp", "--login"] as const;
export const AGY_EXTERNAL_ONLY_POLICY_MESSAGE = `Antigravity (agy) is external-only by policy (${AGY_EXTERNAL_ONLY_POLICY}); use the official agy CLI outside AgentFlow.`;

export interface AgyAuth {
  loggedIn: boolean | null;
  authMethod: string | null;
  account: string | null;
  note?: string;
}

export interface AgyAuthOptions {
  home?: string;
  env?: NodeJS.ProcessEnv;
}

export interface AgyDetectOptions extends DetectExeOptions {
  probe?: (exe: ResolvedCommand, version: string | null) => Promise<AgyProbe>;
  fetchModels?: (exe: ResolvedCommand) => Promise<AgyModelsFetchResult>;
  auth?: () => AgyAuth;
}

export function agyConfigDir(
  home: string = homedir(),
  env: NodeJS.ProcessEnv = process.env,
): string {
  return env.AGY_HOME?.trim() || path.join(home, ".gemini", "antigravity-cli");
}

function readSafeSettingsMeta(file: string): {
  authMethod: string | null;
  account: string | null;
} {
  try {
    const parsed = parseJsonc(readFileSync(file, "utf8")) as Record<string, unknown> | undefined;
    if (!parsed || typeof parsed !== "object") {
      return { authMethod: null, account: null };
    }
    const security = parsed.security as { auth?: { selectedType?: unknown } } | undefined;
    const rawMethod =
      security?.auth?.selectedType ?? parsed.selectedAuthType ?? parsed.authMethod ?? null;
    const rawAccount = parsed.account ?? parsed.email ?? null;
    return {
      authMethod: typeof rawMethod === "string" && rawMethod.trim() ? rawMethod.trim() : null,
      account: typeof rawAccount === "string" && rawAccount.trim() ? rawAccount.trim() : null,
    };
  } catch {
    return { authMethod: null, account: null };
  }
}

export function readAgyAuth(opts: AgyAuthOptions = {}): AgyAuth {
  const env = opts.env ?? process.env;
  const dir = agyConfigDir(opts.home ?? homedir(), env);
  const settingsPath = path.join(dir, "settings.json");
  const hasSettings = existsSync(settingsPath);
  const hasInstallationId = existsSync(path.join(dir, "installation_id"));
  const meta = hasSettings
    ? readSafeSettingsMeta(settingsPath)
    : { authMethod: null, account: null };
  if (hasInstallationId || hasSettings) {
    return {
      loggedIn: null,
      authMethod: meta.authMethod ?? "agy-cli",
      account: meta.account,
      note: AGY_EXTERNAL_ONLY_MESSAGE,
    };
  }
  return {
    loggedIn: false,
    authMethod: null,
    account: null,
    note: AGY_EXTERNAL_ONLY_MESSAGE,
  };
}

function inspectProvidedExecutable(exe: ResolvedCommand, win: boolean): ExecutableLookup {
  if (exe.kind === "node-script") {
    try {
      const stat = statSync(exe.script);
      if (!stat.isFile()) return { version: null, broken: [] };
      if (stat.size === 0) {
        return { version: null, broken: [{ path: exe.script, reason: "is empty" }] };
      }
      return { command: exe, version: null, broken: [] };
    } catch {
      return { version: null, broken: [] };
    }
  }
  const seen = inspectFile(exe.path, win);
  if (seen.kind === "candidate") return { command: exe, version: null, broken: [] };
  if (seen.kind === "broken") return { version: null, broken: [seen.broken] };
  return { version: null, broken: [] };
}

function candidateFiles(opts: LocateOptions): string[] {
  const win = (opts.platform ?? process.platform) === "win32";
  const files = [
    ...pathCandidates("agy", opts, win ? [".ps1"] : []),
    ...(opts.knownLocations ?? knownLocations("agy", opts)),
  ];
  const seen = new Set<string>();
  return files.filter((file) => {
    const key = win ? file.toLowerCase() : file;
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

function locateAgyWithoutSpawn(opts: AgyDetectOptions): ExecutableLookup {
  if (opts.lookup) return opts.lookup;
  const locateOpts = opts.locate ?? {};
  const win = (locateOpts.platform ?? process.platform) === "win32";
  if (opts.executable) return inspectProvidedExecutable(opts.executable, win);
  const broken: BrokenExecutable[] = [];
  for (const file of candidateFiles(locateOpts)) {
    const seen = inspectFile(file, win);
    if (seen.kind === "absent" || seen.kind === "skip") continue;
    if (seen.kind === "broken") {
      broken.push(seen.broken);
      continue;
    }
    return { command: classify(file, win), version: null, broken };
  }
  return { version: null, broken };
}

export async function detectAgy(opts: AgyDetectOptions = {}): Promise<ProviderStatus> {
  const status: ProviderStatus = {
    providerId: "agy",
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
  const install = { kind: "install" as const, command: AGY_INSTALL_COMMAND };
  const lookup = locateAgyWithoutSpawn(opts);
  const broken = lookup.broken.length > 0 ? { broken: lookup.broken } : {};
  const exe = lookup.command;
  if (!exe) {
    issues.push(
      lookup.broken.length > 0
        ? {
            code: "broken_install",
            message: brokenInstallMessage("Antigravity (agy)", lookup.broken),
            fix: install,
          }
        : {
            code: "not_installed",
            message: "Antigravity (agy) is not installed (no `agy` on PATH).",
            fix: install,
          },
      {
        code: "version_unsupported",
        message: AGY_EXTERNAL_ONLY_POLICY_MESSAGE,
      },
    );
    return { ...status, ...broken, issues };
  }

  const auth = (
    opts.auth ??
    (() =>
      readAgyAuth({
        ...(opts.locate?.home ? { home: opts.locate.home } : {}),
        ...(opts.locate?.env ? { env: opts.locate.env } : {}),
      }))
  )();

  issues.push({
    code: "version_unsupported",
    message: AGY_EXTERNAL_ONLY_POLICY_MESSAGE,
  });

  return {
    ...status,
    ...broken,
    installed: true,
    version: lookup.version,
    executablePath: exe.kind === "node-script" ? exe.script : exe.path,
    supported: false,
    loggedIn: null,
    authMethod: auth.authMethod,
    account: auth.account,
    issues,
  };
}

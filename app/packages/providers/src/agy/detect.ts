import { existsSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import path from "node:path";
import type { ProviderIssue, ProviderStatus } from "@codeden/contracts";
import { brokenInstallMessage, type DetectExeOptions, lookupForDetect } from "../util/detect-exe";
import type { ResolvedCommand } from "../util/exec";
import { parseJsonc } from "../util/jsonc";
import { parseAgyModelsOutput } from "./models";
import type { AgyModelsFetchResult, AgyProbe } from "./probe";

export const AGY_INSTALL_COMMAND = "curl -fsSL https://antigravity.google/install.sh | sh";
export const AGY_LOGIN_COMMAND = ["agy", "acp", "--login"] as const;
const AGY_LOGIN_COMMAND_LINE = AGY_LOGIN_COMMAND.join(" ");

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
  readonly env?: Record<string, string>;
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
      note: "Antigravity CLI is initialized locally; run `agy acp --login` if sign-in is required",
    };
  }
  return {
    loggedIn: false,
    authMethod: null,
    account: null,
  };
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
  const lookup = await lookupForDetect("agy", {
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
            message: brokenInstallMessage("Antigravity (agy)", lookup.broken),
            fix: install,
          }
        : {
            code: "not_installed",
            message: "Antigravity (agy) is not installed (no `agy` on PATH).",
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
    issues.push({
      code: "version_unsupported",
      message:
        `Antigravity (agy) ${lookup.version ?? ""} did not start its ACP server (\`agy acp --stdio --process-per-session\`)${probe.error ? `: ${probe.error}` : ""}.`.replace(
          "  ",
          " ",
        ),
      fix: install,
    });
  }

  const mergedEnv = opts.env ? { ...opts.locate?.env, ...opts.env } : opts.locate?.env;
  const auth = (
    opts.auth ??
    (() =>
      readAgyAuth({
        ...(opts.locate?.home ? { home: opts.locate.home } : {}),
        ...(mergedEnv ? { env: mergedEnv } : {}),
      }))
  )();
  let loggedIn = auth.loggedIn;
  let authMethod = auth.authMethod;
  const modelsResult = await opts.fetchModels?.(exe);
  if (modelsResult?.ok && parseAgyModelsOutput(modelsResult.stdout).length > 0) {
    loggedIn = true;
    authMethod ??= "agy-cli";
  }

  if (loggedIn === false) {
    issues.push({
      code: "not_logged_in",
      message: "Antigravity (agy) is not signed in. Run `agy acp --login` to authenticate.",
      fix: { kind: "login", command: AGY_LOGIN_COMMAND_LINE },
    });
  } else if (loggedIn === null) {
    issues.push({
      code: "detect_failed",
      message: `Could not confirm Antigravity (agy) sign-in${auth.note ? `: ${auth.note}` : ""}.`,
      fix: { kind: "login", command: AGY_LOGIN_COMMAND_LINE },
    });
  }

  return {
    ...found,
    supported,
    loggedIn,
    authMethod,
    account: auth.account,
    issues,
  };
}

import { join } from "node:path";
import type { AccountLoginCommandResponse, ProviderAccount } from "@codeden/contracts";

const HTTP_LOCAL_KINDS: ReadonlySet<string> = new Set(["openai_compat", "ollama", "lmstudio"]);

export function isHttpLocalProviderKind(providerKind: string): boolean {
  return HTTP_LOCAL_KINDS.has(providerKind);
}

export interface ResolvedAccountEnv {
  readonly profileEnv: Record<string, string>;
  readonly secretEnv: Record<string, string>;
}

export function resolveAccountEnv(
  account: Pick<ProviderAccount, "providerKind" | "authMode" | "profileDir" | "endpointUrl">,
  apiKey?: string | null,
): ResolvedAccountEnv {
  const profileEnv: Record<string, string> = {};
  const secretEnv: Record<string, string> = {};
  const dir = account.profileDir ?? undefined;
  const endpoint = account.endpointUrl ?? undefined;
  const key = apiKey?.trim() || undefined;

  switch (account.providerKind) {
    case "claude":
      if (dir) profileEnv.CLAUDE_CONFIG_DIR = dir;
      if (account.authMode === "api_key") {
        if (endpoint) profileEnv.ANTHROPIC_BASE_URL = endpoint;
        if (key) secretEnv.ANTHROPIC_API_KEY = key;
      }
      break;
    case "codex":
      if (dir) profileEnv.CODEX_HOME = dir;
      if (account.authMode === "api_key") {
        if (endpoint) profileEnv.OPENAI_BASE_URL = endpoint;
        if (key) secretEnv.OPENAI_API_KEY = key;
      }
      break;
    case "agy":
      if (dir) profileEnv.AGY_HOME = dir;
      if (account.authMode === "api_key" && key) {
        secretEnv.GEMINI_API_KEY = key;
      }
      break;
    case "opencode":
      if (dir) {
        profileEnv.XDG_DATA_HOME = join(dir, "data");
        profileEnv.XDG_CONFIG_HOME = join(dir, "config");
        profileEnv.OPENCODE_CONFIG_DIR = join(dir, "config", "opencode");
      }
      if (account.authMode === "api_key" && key) {
        if (key.startsWith("sk-ant-")) secretEnv.ANTHROPIC_API_KEY = key;
        else secretEnv.OPENAI_API_KEY = key;
      }
      break;
    case "cursor":
      if (dir) {
        profileEnv.CURSOR_CONFIG_DIR = dir;
        profileEnv.XDG_CONFIG_HOME = join(dir, "config");
      }
      if (account.authMode === "api_key" && key) {
        secretEnv.CURSOR_API_KEY = key;
      }
      break;
    case "grok":
      if (dir) {
        profileEnv.GROK_HOME = dir;
        profileEnv.XAI_HOME = dir;
      }
      if (account.authMode === "api_key" && key) {
        secretEnv.XAI_API_KEY = key;
      }
      break;
    default:
      break;
  }

  return { profileEnv, secretEnv };
}

const LOGIN_ARGV_BY_PROVIDER: Readonly<Record<string, readonly string[]>> = {
  claude: ["claude", "auth", "login"],
  codex: ["codex", "login"],
  agy: ["agy", "acp", "--login"],
  opencode: ["opencode", "auth", "login"],
  cursor: ["agent", "login"],
  grok: ["grok", "auth", "login"],
};

export function buildAccountLoginCommand(
  account: Pick<ProviderAccount, "id" | "providerKind" | "profileDir">,
  home: string,
): AccountLoginCommandResponse | null {
  const argv = LOGIN_ARGV_BY_PROVIDER[account.providerKind];
  if (!argv) return null;
  const { profileEnv } = resolveAccountEnv(
    {
      providerKind: account.providerKind,
      authMode: "subscription_cli",
      profileDir: account.profileDir,
      endpointUrl: null,
    },
    null,
  );
  const envEntries = Object.entries(profileEnv);
  const prefix = envEntries.map(([k, v]) => `${k}=${JSON.stringify(v)}`).join(" ");
  const command = prefix ? `${prefix} ${argv.join(" ")}` : argv.join(" ");
  return {
    accountId: account.id,
    command,
    argv: [...argv],
    envKeys: envEntries.map(([k]) => k),
    env: profileEnv,
    cwd: account.profileDir ?? home,
    profileDir: account.profileDir ?? home,
  };
}

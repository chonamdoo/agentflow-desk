const CODEDEN_VAR = /^CODEDEN_/i;
const AF_BLOCKED_PREFIX = /^AF_TEST_/i;
const BLOCKED_EXACT = new Set([
  "ELECTRON_RUN_AS_NODE",
  "DBUS_SESSION_BUS_ADDRESS",
  "AF_HUMAN_SURFACE",
  "AF_HOST_SESSION",
  "AF_CGROUP_ROOT",
]);
const SECRET_SUFFIX = /_(?:KEY|SECRET|TOKEN|PASSWORD|PASS|CREDENTIAL|CREDENTIALS|AUTH)$/i;
const ALLOWED_EXACT = new Set([
  "PATH",
  "HOME",
  "USER",
  "USERNAME",
  "LOGNAME",
  "SHELL",
  "LANG",
  "LANGUAGE",
  "TERM",
  "COLORTERM",
  "TERM_PROGRAM",
  "TERM_PROGRAM_VERSION",
  "FORCE_COLOR",
  "NO_COLOR",
  "CLICOLOR",
  "CLICOLOR_FORCE",
  "TMPDIR",
  "TEMP",
  "TMP",
  "TZ",
  "CI",
  "SHLVL",
  "PWD",
  "OLDPWD",
  "EDITOR",
  "VISUAL",
  "PAGER",
  "DISPLAY",
  "WAYLAND_DISPLAY",
  "SYSTEMROOT",
  "SYSTEMDRIVE",
  "COMSPEC",
  "WINDIR",
  "OS",
  "PATHEXT",
  "PROCESSOR_ARCHITECTURE",
  "NUMBER_OF_PROCESSORS",
  "USERPROFILE",
  "HOMEDRIVE",
  "HOMEPATH",
  "APPDATA",
  "LOCALAPPDATA",
  "PROGRAMDATA",
  "PROGRAMFILES",
  "PROGRAMFILES(X86)",
  "COMMONPROGRAMFILES",
  "COMMONPROGRAMFILES(X86)",
  "NODE_ENV",
  "SSL_CERT_FILE",
  "SSL_CERT_DIR",
  "NODE_EXTRA_CA_CERTS",
  "BUN_INSTALL",
  "PNPM_HOME",
  "VOLTA_HOME",
  "CODEX_HOME",
  "CLAUDE_CONFIG_DIR",
  "AGY_HOME",
  "GEMINI_CLI_HOME",
  "CURSOR_CONFIG_DIR",
  "GH_CONFIG_DIR",
  "GOOGLE_CLOUD_PROJECT",
  "GOOGLE_CLOUD_LOCATION",
  "GOOGLE_GEMINI_BASE_URL",
  "OPENCODE_CONFIG_CONTENT",
  "OPENCODE_CONFIG",
  "OPENCODE_CONFIG_DIR",
  "CLAUDE_CODE_USE_BEDROCK",
  "CLAUDE_CODE_USE_VERTEX",
  "CLAUDE_CODE_USE_FOUNDRY",
  "AGENT_FLOW_STATE_ROOT",
  "AF_RUN",
  "AF_RUN_ID",
  "AF_SCOPE_LEAF",
  "AF_CARD_ID",
]);
const ALLOWED_PREFIXES = [/^LC_[A-Z0-9_]+$/i, /^XDG_[A-Z0-9_]+$/i, /^AGENT_FLOW_[A-Z0-9_]+$/i];
const TEST_HARNESS_PREFIX = /^FAKE_(?:CODEX|OPENCODE|ACP|GEMINI|NPM)_[A-Z0-9_]+$/i;

export interface AgentEnvFilterOptions {
  allowKeys?: readonly string[];
  stripKeys?: readonly string[];
}

function toUpperSet(keys: readonly string[] | undefined): ReadonlySet<string> {
  if (!keys || keys.length === 0) return EMPTY_SET;
  return new Set(keys.map((key) => key.toUpperCase()));
}

const EMPTY_SET: ReadonlySet<string> = new Set();

function isAllowedWithSets(
  key: string,
  allowSet: ReadonlySet<string>,
  stripSet: ReadonlySet<string>,
): boolean {
  const upper = key.toUpperCase();
  if (stripSet.has(upper)) return false;
  if (CODEDEN_VAR.test(key) || AF_BLOCKED_PREFIX.test(key) || BLOCKED_EXACT.has(upper)) {
    return false;
  }
  if (allowSet.has(upper)) return true;
  if (SECRET_SUFFIX.test(key)) return false;
  if (ALLOWED_EXACT.has(upper)) return true;
  if (ALLOWED_PREFIXES.some((pattern) => pattern.test(key))) return true;
  if (process.env.VITEST === "true" && TEST_HARNESS_PREFIX.test(key)) return true;
  return false;
}

export function isAllowedAgentEnvKey(key: string, options?: AgentEnvFilterOptions): boolean {
  return isAllowedWithSets(key, toUpperSet(options?.allowKeys), toUpperSet(options?.stripKeys));
}

export function agentEnv(
  extra: Record<string, string> = {},
  base: NodeJS.ProcessEnv = process.env,
  options?: AgentEnvFilterOptions,
): Record<string, string> {
  const allowSet = toUpperSet(options?.allowKeys);
  const stripSet = toUpperSet(options?.stripKeys);
  const out: Record<string, string> = {};
  for (const [key, value] of Object.entries(base)) {
    if (value === undefined || !isAllowedWithSets(key, allowSet, stripSet)) {
      continue;
    }
    out[key] = value;
  }
  for (const [key, value] of Object.entries(extra)) {
    if (value === undefined || stripSet.has(key.toUpperCase())) {
      continue;
    }
    out[key] = value;
  }
  return out;
}

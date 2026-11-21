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

export function isAllowedAgentEnvKey(key: string): boolean {
  const upper = key.toUpperCase();
  if (
    CODEDEN_VAR.test(key) ||
    AF_BLOCKED_PREFIX.test(key) ||
    BLOCKED_EXACT.has(upper) ||
    SECRET_SUFFIX.test(key)
  ) {
    return false;
  }
  if (ALLOWED_EXACT.has(upper)) return true;
  if (ALLOWED_PREFIXES.some((pattern) => pattern.test(key))) return true;
  if (process.env.VITEST === "true" && TEST_HARNESS_PREFIX.test(key)) return true;
  return false;
}

export function agentEnv(
  extra: Record<string, string> = {},
  base: NodeJS.ProcessEnv = process.env,
): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [key, value] of Object.entries(base)) {
    if (value === undefined || !isAllowedAgentEnvKey(key)) {
      continue;
    }
    out[key] = value;
  }
  return { ...out, ...extra };
}

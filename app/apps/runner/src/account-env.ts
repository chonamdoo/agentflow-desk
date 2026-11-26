const PROFILE_ENV_KEYS = new Set([
  "CLAUDE_CONFIG_DIR",
  "CODEX_HOME",
  "AGY_HOME",
  "OPENCODE_CONFIG_DIR",
  "CURSOR_CONFIG_DIR",
  "GROK_HOME",
  "XAI_HOME",
  "XDG_DATA_HOME",
  "XDG_CONFIG_HOME",
  "ANTHROPIC_BASE_URL",
  "OPENAI_BASE_URL",
]);

const SECRET_ENV_BY_PROVIDER: Readonly<Record<string, ReadonlySet<string>>> = {
  claude: new Set(["ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL"]),
  codex: new Set(["OPENAI_API_KEY", "OPENAI_BASE_URL"]),
  agy: new Set(["GEMINI_API_KEY", "GOOGLE_API_KEY"]),
  opencode: new Set([
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
    "OPENROUTER_API_KEY",
    "GEMINI_API_KEY",
    "XAI_API_KEY",
  ]),
  cursor: new Set(["CURSOR_API_KEY"]),
  grok: new Set(["XAI_API_KEY"]),
};

function isCleanEnvValue(value: string): boolean {
  return value.length > 0 && !value.includes("\0") && !/[\r\n]/.test(value);
}

export interface AccountEnvBundle {
  readonly env?: Record<string, string>;
  readonly secretValues: readonly string[];
}

export function buildAccountCallEnv(
  providerId: string | undefined,
  profileEnv?: Readonly<Record<string, string>>,
  secretEnv?: Readonly<Record<string, string>>,
): AccountEnvBundle {
  const out: Record<string, string> = {};
  const secretValues: string[] = [];

  if (profileEnv) {
    for (const [key, value] of Object.entries(profileEnv)) {
      if (PROFILE_ENV_KEYS.has(key) && isCleanEnvValue(value)) {
        out[key] = value;
      }
    }
  }

  if (secretEnv && providerId) {
    const allowedSecrets = SECRET_ENV_BY_PROVIDER[providerId];
    if (allowedSecrets) {
      for (const [key, value] of Object.entries(secretEnv)) {
        if (allowedSecrets.has(key) && isCleanEnvValue(value)) {
          out[key] = value;
          if (!key.endsWith("_BASE_URL")) {
            secretValues.push(value);
          }
        }
      }
    }
  }

  return {
    env: Object.keys(out).length > 0 ? out : undefined,
    secretValues,
  };
}

export function scrubAccountSecrets(message: string, secretValues: readonly string[]): string {
  let clean = message;
  for (const secret of secretValues) {
    if (secret.length >= 4 && clean.includes(secret)) {
      clean = clean.split(secret).join("[redacted]");
    }
  }
  return clean;
}

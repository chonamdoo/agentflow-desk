import {
  ClaudeSdkStatus,
  LoginCommandResponse,
  type SetupCheck,
  SetupStatus,
} from "@codeden/contracts";

export interface SetupCompletionSettingsLike {
  setup?: { completed?: boolean | null; completedAt?: string | null } | null;
  setupCompleted?: boolean | null;
}

export interface SetupCompleteResponse {
  setupCompleted: boolean;
  setup: {
    completed: boolean;
    completedAt: string | null;
  };
}

export const SUBSCRIPTION_CLI_IDS = ["claude", "codex", "agy"] as const;

const AGENT_PROVIDER_IDS = new Set<string>(["claude", "codex", "agy", "opencode", "cursor"]);

function isPlainRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function normalizeIsoTimestamp(value: unknown): unknown {
  if (typeof value !== "string") return value;
  const parsed = Date.parse(value);
  if (Number.isNaN(parsed)) return value;
  return new Date(parsed).toISOString();
}

export function isSetupCompleted(
  settings: SetupCompletionSettingsLike | null | undefined,
): boolean {
  if (!settings) return false;
  if (settings.setup?.completed === true) return true;
  return settings.setupCompleted === true;
}

export function isNeutralSetupCheck(
  check: Pick<SetupCheck, "state" | "installed"> | null | undefined,
): boolean {
  return Boolean(check && check.state === "unknown" && check.installed);
}

function isProviderReadyCheck(check: SetupCheck): boolean {
  if (!AGENT_PROVIDER_IDS.has(check.id)) return false;
  return check.state === "ok" || isNeutralSetupCheck(check);
}

function normalizeCheckEntry(raw: unknown): unknown {
  if (!isPlainRecord(raw)) return raw;
  return {
    version: null,
    executablePath: null,
    loggedIn: null,
    authMethod: null,
    account: null,
    fix: null,
    durationMs: 0,
    ...raw,
    loginExpiresAt:
      raw.loginExpiresAt === undefined || raw.loginExpiresAt === null
        ? null
        : normalizeIsoTimestamp(raw.loginExpiresAt),
  };
}

export function parseSetupStatus(raw: unknown): SetupStatus {
  if (!isPlainRecord(raw)) {
    return SetupStatus.parse(raw);
  }
  const setupRecord = isPlainRecord(raw.setup) ? raw.setup : undefined;
  const setupCompleted = isSetupCompleted({
    setup: setupRecord
      ? {
          completed: typeof setupRecord.completed === "boolean" ? setupRecord.completed : undefined,
        }
      : undefined,
    setupCompleted: typeof raw.setupCompleted === "boolean" ? raw.setupCompleted : undefined,
  });
  const rawChecks = Array.isArray(raw.checks) ? raw.checks : [];
  const normalizedChecks = rawChecks.map(normalizeCheckEntry);
  const warnings = Array.isArray(raw.warnings) ? raw.warnings : [];
  const checkedAt =
    raw.checkedAt === undefined ? new Date().toISOString() : normalizeIsoTimestamp(raw.checkedAt);

  const parsed = SetupStatus.parse({
    checkedAt,
    setupCompleted,
    ready: typeof raw.ready === "boolean" ? raw.ready : false,
    checks: normalizedChecks,
    warnings,
  });

  if (typeof raw.ready === "boolean") {
    return parsed;
  }

  return {
    ...parsed,
    ready: parsed.checks.some(isProviderReadyCheck),
  };
}

export function parseLoginCommandResponse(raw: unknown): LoginCommandResponse {
  if (!isPlainRecord(raw)) {
    return LoginCommandResponse.parse(raw);
  }
  if (Array.isArray(raw.args)) {
    return LoginCommandResponse.parse(raw);
  }
  const command = typeof raw.command === "string" ? raw.command.trim() : "";
  const args = command.length > 0 ? command.split(/\s+/).slice(1) : [];
  return LoginCommandResponse.parse({
    ...raw,
    args,
  });
}

export function parseClaudeSdkStatus(raw: unknown): ClaudeSdkStatus {
  const direct = ClaudeSdkStatus.safeParse(raw);
  if (direct.success) {
    return direct.data;
  }
  if (isPlainRecord(raw) && typeof raw.installed === "boolean") {
    return ClaudeSdkStatus.parse({
      state: raw.installed ? "ready" : "missing",
      version: "built-in",
      source: raw.installed ? "workspace" : "deps",
      location: null,
      progress: null,
      error: null,
    });
  }
  return ClaudeSdkStatus.parse(raw);
}

export function parseSetupCompleteResponse(raw: unknown): SetupCompleteResponse {
  if (raw === undefined || raw === null) {
    return {
      setupCompleted: true,
      setup: { completed: true, completedAt: null },
    };
  }
  if (!isPlainRecord(raw)) {
    throw new Error("Invalid setup completion response");
  }
  const setupObj = isPlainRecord(raw.setup) ? raw.setup : undefined;
  const completedAtRaw = setupObj?.completedAt;
  const normalizedAt =
    typeof completedAtRaw === "string" ? String(normalizeIsoTimestamp(completedAtRaw)) : null;
  const completed =
    isSetupCompleted({
      setup: setupObj
        ? { completed: typeof setupObj.completed === "boolean" ? setupObj.completed : undefined }
        : undefined,
      setupCompleted: typeof raw.setupCompleted === "boolean" ? raw.setupCompleted : undefined,
    }) || raw.ok === true;

  return {
    setupCompleted: completed,
    setup: {
      completed,
      completedAt: normalizedAt,
    },
  };
}

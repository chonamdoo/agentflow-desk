import { accessSync, constants, lstatSync, readFileSync, statSync } from "node:fs";
import { basename, dirname, isAbsolute, join } from "node:path";
import { AfProjectRegistration, type AfStartRefusalDiagnostic } from "@codeden/contracts";
import { usesLoginShellPath } from "@codeden/providers";
import { z } from "zod";

const LockedToolEntrySchema = z.object({
  path: z.string().min(1).refine(isAbsolute, "Tool path must be absolute"),
  sha256: z.string().min(1).optional(),
  version: z.string().min(1).optional(),
});

const OptionalProviderEntrySchema = z.object({
  path: z
    .string()
    .refine(
      (value) => value.length === 0 || isAbsolute(value),
      "Provider path must be empty or absolute",
    )
    .optional(),
  sha256: z.string().optional(),
  version: z.string().optional(),
});

const ToolsLockSchema = z.object({
  schema: z.literal(1),
  af: LockedToolEntrySchema,
  providers: z.record(z.string(), OptionalProviderEntrySchema.nullable()).optional(),
  path_env: z.string().optional(),
});

export type LockedToolEntry = z.infer<typeof LockedToolEntrySchema>;
export type OptionalProviderEntry = z.infer<typeof OptionalProviderEntrySchema>;
export type ToolsLock = z.infer<typeof ToolsLockSchema>;

export type AfToolsErrorCode =
  | "login_shell_path_required"
  | "tools_lock_missing"
  | "tools_lock_invalid"
  | "af_not_executable"
  | "state_root_resolution_failed"
  | "kit_upgrade_blocked"
  | "kit_too_old"
  | "state_root_mismatch"
  | "no_scope"
  | "config_error";

export interface AfToolDiagnostic {
  code: AfToolsErrorCode;
  exitCode: 78;
  message: string;
  hint: string;
}

export class AfToolsError extends Error {
  readonly code: AfToolsErrorCode;
  readonly exitCode = 78 as const;
  readonly hint: string;

  constructor(code: AfToolsErrorCode, message: string, hint: string) {
    super(message);
    this.name = "AfToolsError";
    this.code = code;
    this.hint = hint;
  }
}

export interface ReadToolsLockOptions {
  platform?: NodeJS.Platform;
  isLoginShellApplied?: () => boolean;
}

let loginShellPathApplied = false;

export function markLoginShellPathApplied(): void {
  loginShellPathApplied = true;
}

export function isLoginShellPathApplied(): boolean {
  return loginShellPathApplied;
}

export function resetLoginShellPathApplied(): void {
  loginShellPathApplied = false;
}

export function assertLoginShellPathApplied(
  platform: NodeJS.Platform = process.platform,
  checkApplied: () => boolean = isLoginShellPathApplied,
): void {
  if (usesLoginShellPath(platform) && !checkApplied()) {
    throw new AfToolsError(
      "login_shell_path_required",
      "Cannot read tools.lock.json before applyLoginShellPath() completes.",
      "Invoke applyLoginShellPath() and markLoginShellPathApplied() during startup before reading tools.lock.json.",
    );
  }
}

function verifyExecutableFile(filePath: string, platform: NodeJS.Platform): void {
  try {
    const parent = dirname(filePath);
    if (
      lstatSync(filePath).isSymbolicLink() ||
      (basename(parent) === "current" && lstatSync(parent).isSymbolicLink())
    ) {
      throw new AfToolsError(
        "tools_lock_invalid",
        `Locked af path must point to a real versioned executable rather than a symlink: ${filePath}. Run \`af tools resolve\`.`,
        "Run `af tools resolve --af <versioned-af-path>` to record the real versioned executable.",
      );
    }
    const stat = statSync(filePath);
    if (!stat.isFile()) {
      throw new AfToolsError(
        "af_not_executable",
        `Locked af path is not a regular file: ${filePath}. Run \`af tools resolve\` to update tools.lock.json.`,
        "Run `af tools resolve` to update tools.lock.json with a valid af executable.",
      );
    }
    if (platform !== "win32") {
      accessSync(filePath, constants.X_OK);
    }
  } catch (error) {
    if (error instanceof AfToolsError) throw error;
    throw new AfToolsError(
      "af_not_executable",
      `Locked af executable is missing or not executable: ${filePath}. Run \`af tools resolve\` to fix it.`,
      "Run `af tools resolve` to register a working af executable in tools.lock.json.",
    );
  }
}

export function readToolsLock(stateRoot: string, opts: ReadToolsLockOptions = {}): ToolsLock {
  const platform = opts.platform ?? process.platform;
  assertLoginShellPathApplied(platform, opts.isLoginShellApplied);

  const normalizedRoot = stateRoot.trim();
  if (normalizedRoot.length === 0) {
    throw new AfToolsError(
      "tools_lock_missing",
      "State root is empty; cannot locate tools.lock.json. Run `af tools resolve` after resolving state root.",
      "Ensure `af state-root` or AGENT_FLOW_STATE_ROOT resolves, then run `af tools resolve`.",
    );
  }

  const lockFile = join(normalizedRoot, "tools.lock.json");
  let rawText: string;
  try {
    rawText = readFileSync(lockFile, "utf8");
  } catch (error) {
    const code = (error as NodeJS.ErrnoException).code;
    if (code === "ENOENT") {
      throw new AfToolsError(
        "tools_lock_missing",
        `Missing tools.lock.json at ${lockFile}. Run \`af tools resolve\` to initialize it.`,
        "Run `af tools resolve` to initialize tools.lock.json.",
      );
    }
    throw new AfToolsError(
      "tools_lock_invalid",
      `Could not read tools.lock.json at ${lockFile}: ${error instanceof Error ? error.message : String(error)}. Run \`af tools resolve\`.`,
      "Check permissions and run `af tools resolve` to regenerate tools.lock.json.",
    );
  }

  let rawJson: unknown;
  try {
    rawJson = JSON.parse(rawText);
  } catch {
    throw new AfToolsError(
      "tools_lock_invalid",
      `Invalid JSON in tools.lock.json at ${lockFile}. Run \`af tools resolve\` to regenerate it.`,
      "Run `af tools resolve` to regenerate tools.lock.json.",
    );
  }

  const parsed = ToolsLockSchema.safeParse(rawJson);
  if (!parsed.success) {
    throw new AfToolsError(
      "tools_lock_invalid",
      `Invalid tools.lock.json schema at ${lockFile}. Run \`af tools resolve\` to regenerate it.`,
      "Run `af tools resolve` to regenerate tools.lock.json.",
    );
  }

  verifyExecutableFile(parsed.data.af.path, platform);
  return parsed.data;
}

export function resolveLockedAfPath(stateRoot: string, opts: ReadToolsLockOptions = {}): string {
  return readToolsLock(stateRoot, opts).af.path;
}

const KNOWN_EXIT_78_CODES: ReadonlyArray<{
  code: AfToolsErrorCode;
  hint: string;
}> = [
  {
    code: "kit_upgrade_blocked",
    hint: "Finish or abort unfinished runs in this repository, then run `af project add` or `af install`.",
  },
  {
    code: "kit_too_old",
    hint: "Run `af install` for this repository after unfinished runs settle.",
  },
  {
    code: "state_root_mismatch",
    hint: "Match AGENT_FLOW_STATE_ROOT to the repository project.json state_root or run `af doctor`.",
  },
  {
    code: "no_scope",
    hint: "Run `af scope init` or `af doctor` to verify execution scope support.",
  },
  {
    code: "tools_lock_missing",
    hint: "Run `af tools resolve` to initialize tools.lock.json.",
  },
];

function parseJsonRecord(text: string): Record<string, unknown> | null {
  const trimmed = text.trim();
  if (!trimmed.startsWith("{")) return null;
  try {
    const parsed: unknown = JSON.parse(trimmed);
    return parsed && typeof parsed === "object" && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
}

function extractJsonDiagnosticCode(text: string): string | null {
  const parsed = parseJsonRecord(text);
  if (!parsed) return null;
  if (typeof parsed.code === "string") return parsed.code;
  if (typeof parsed.error === "string") return parsed.error;
  if (typeof parsed.refused === "string") return parsed.refused;
  const kit = parsed.kit as { action?: unknown } | undefined;
  if (kit?.action === "blocked") return "kit_upgrade_blocked";
  return null;
}

function extractAfLineCode(text: string): string | null {
  const match = /(?:^|\n)\s*af:\s*([a-z0-9_]+)\s*:/i.exec(text);
  return match?.[1]?.toLowerCase() ?? null;
}

export function diagnoseAfExit(result: {
  code: number;
  stdout: string;
  stderr: string;
}): AfToolDiagnostic | null {
  if (result.code !== 78) return null;

  const combined = `${result.stderr}\n${result.stdout}`.trim();
  const explicitCode =
    extractAfLineCode(result.stderr) ??
    extractJsonDiagnosticCode(result.stdout) ??
    extractJsonDiagnosticCode(result.stderr) ??
    extractAfLineCode(result.stdout);

  if (explicitCode) {
    for (const entry of KNOWN_EXIT_78_CODES) {
      if (explicitCode === entry.code) {
        return {
          code: entry.code,
          exitCode: 78,
          message: combined.split(/\r?\n/)[0] ?? entry.code,
          hint: entry.hint,
        };
      }
    }
  }

  for (const entry of KNOWN_EXIT_78_CODES) {
    if (combined.includes(entry.code)) {
      return {
        code: entry.code,
        exitCode: 78,
        message: combined.split(/\r?\n/)[0] ?? entry.code,
        hint: entry.hint,
      };
    }
  }

  if (combined.includes("af tools resolve")) {
    return {
      code: "tools_lock_missing",
      exitCode: 78,
      message: combined.split(/\r?\n/)[0] ?? "Missing tools.lock.json entry",
      hint: "Run `af tools resolve` to update tools.lock.json.",
    };
  }

  return {
    code: "config_error",
    exitCode: 78,
    message: combined.split(/\r?\n/)[0] ?? "af exited with configuration error 78",
    hint: "Run `af doctor` to inspect configuration diagnostics.",
  };
}

export type AfStartRefusalMatch = AfStartRefusalDiagnostic & {
  readonly status: 409 | 422;
};

const COMPOSITION_INVALID_HINT =
  "Fix the custom v2 YAML composition validation errors and retry `af start`.";

export function classifyAfStartRefusal(result: {
  code: number;
  stdout: string;
  stderr: string;
}): AfStartRefusalMatch | null {
  if (result.code === 2) {
    const stdoutJson = parseJsonRecord(result.stdout);
    const explicitCode =
      extractAfLineCode(result.stderr) ??
      extractJsonDiagnosticCode(result.stdout) ??
      extractJsonDiagnosticCode(result.stderr) ??
      extractAfLineCode(result.stdout);
    if (explicitCode !== "composition_invalid") return null;
    const errors = Array.isArray(stdoutJson?.errors) ? stdoutJson.errors : undefined;
    return {
      status: 422,
      code: "composition_invalid",
      exitCode: 2,
      hint: COMPOSITION_INVALID_HINT,
      ...(errors !== undefined ? { errors } : {}),
    };
  }
  if (result.code === 78) {
    const diag = diagnoseAfExit(result);
    if (diag?.code === "kit_too_old" || diag?.code === "kit_upgrade_blocked") {
      return {
        status: 409,
        code: diag.code,
        exitCode: 78,
        hint: diag.hint,
      };
    }
  }
  return null;
}

export interface V1RegistrationRefusal {
  files: string[];
  entryCount: number;
  hasV1Kit: boolean;
  hasInexactEntries: boolean;
  canAutoCleanup: boolean;
}

const V1_KIT_MARKER = "a v1 installation (.agent-flow/kit.json) is present";
const V1_REGISTRATIONS_BANNER = "v1 registrations are present";
const V1_INEXACT_MARKER = "not an exact v1 registration of this checkout";
const V1_INEXACT_SUFFIX = " (not an exact v1 registration of this checkout — remove it yourself)";
const V1_ENTRY_PREFIX = "af install: v1 registration: ";
const V1_NOT_REMOVED_PREFIX = "af install: v1 registration not removed (";

function countAsciiLowercase(value: string): number {
  let count = 0;
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code >= 97 && code <= 122) count += 1;
  }
  return count;
}

function parseV1EntryBody(body: string): { file: string; event: string; command: string } | null {
  const spaceIdx = body.indexOf(" ");
  if (spaceIdx <= 0) return null;
  const file = body.slice(0, spaceIdx).trim();
  const rest = body.slice(spaceIdx + 1);
  const colonIdx = rest.indexOf(":");
  if (colonIdx <= 0) return null;
  const event = rest.slice(0, colonIdx).trim();
  const command = rest.slice(colonIdx + 1).trim();
  if (!file || !event) return null;
  return { file, event, command };
}

export function parseV1RegistrationRefusal(stderr: string): V1RegistrationRefusal | null {
  let hasV1Kit = false;
  let hasInexactEntries = false;
  let sawBanner = false;
  const fileOrder: string[] = [];
  const preferredFileByLower = new Map<string, string>();
  const uniqueEntries = new Set<string>();

  const recordFile = (file: string): string => {
    const lower = file.toLowerCase();
    const existing = preferredFileByLower.get(lower);
    if (!existing) {
      fileOrder.push(lower);
      preferredFileByLower.set(lower, file);
    } else if (countAsciiLowercase(file) > countAsciiLowercase(existing)) {
      preferredFileByLower.set(lower, file);
    }
    return lower;
  };

  for (const rawLine of stderr.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line) continue;
    if (line.includes(V1_KIT_MARKER)) {
      hasV1Kit = true;
      continue;
    }
    if (line.includes(V1_REGISTRATIONS_BANNER)) {
      sawBanner = true;
      continue;
    }
    if (line.startsWith(V1_NOT_REMOVED_PREFIX)) {
      hasInexactEntries = true;
      const bodyStart = line.indexOf("): ");
      if (bodyStart !== -1) {
        const parsed = parseV1EntryBody(line.slice(bodyStart + 3));
        if (parsed) {
          const fileLower = recordFile(parsed.file);
          uniqueEntries.add(`${fileLower}\0${parsed.event}\0${parsed.command}`);
        }
      }
      continue;
    }
    if (line.startsWith(V1_ENTRY_PREFIX)) {
      let body = line.slice(V1_ENTRY_PREFIX.length);
      if (body.includes(V1_INEXACT_MARKER)) {
        hasInexactEntries = true;
        if (body.endsWith(V1_INEXACT_SUFFIX)) {
          body = body.slice(0, -V1_INEXACT_SUFFIX.length);
        }
      }
      const parsed = parseV1EntryBody(body);
      if (parsed) {
        const fileLower = recordFile(parsed.file);
        uniqueEntries.add(`${fileLower}\0${parsed.event}\0${parsed.command}`);
      }
    }
  }

  if (!hasV1Kit && !sawBanner && uniqueEntries.size === 0 && !hasInexactEntries) {
    return null;
  }

  const files = fileOrder
    .map((lower) => preferredFileByLower.get(lower))
    .filter((file): file is string => file !== undefined);
  const entryCount = uniqueEntries.size;
  return {
    files,
    entryCount,
    hasV1Kit,
    hasInexactEntries,
    canAutoCleanup: !hasV1Kit && !hasInexactEntries && (entryCount > 0 || sawBanner),
  };
}

export type ProjectAddOutcome =
  | ({ ok: true } & AfProjectRegistration)
  | {
      ok: false;
      exitCode: number;
      diagnostic: AfToolDiagnostic | null;
      stderr: string;
    };

export function parseProjectAddOutput(result: {
  code: number;
  stdout: string;
  stderr: string;
}): ProjectAddOutcome {
  if (result.code !== 0) {
    return {
      ok: false,
      exitCode: result.code,
      diagnostic: diagnoseAfExit(result),
      stderr: result.stderr,
    };
  }

  let parsedJson: unknown;
  try {
    parsedJson = JSON.parse(result.stdout.trim()) as unknown;
  } catch (error) {
    throw new AfToolsError(
      "config_error",
      `Invalid JSON from af project add: ${error instanceof Error ? error.message : String(error)}`,
      "Verify `af project add` output matches CONTRACTS.md §16.3.",
    );
  }

  const validated = AfProjectRegistration.safeParse(parsedJson);
  if (!validated.success) {
    throw new AfToolsError(
      "config_error",
      `Invalid af project add output schema: ${validated.error.message}`,
      "Verify `af project add` output matches CONTRACTS.md §16.3.",
    );
  }

  return {
    ok: true,
    ...validated.data,
  };
}

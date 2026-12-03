import { execFile } from "node:child_process";
import { pathToFileURL } from "node:url";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);

/** Parsed entry from `codex features list`. */
export interface CodexFeatureFlag {
  name: string;
  stage: string;
  enabled: boolean;
}

/** Structured read-only probe result for local Codex CLI P1 code_mode capabilities. */
export interface CodexProbeResult {
  available: boolean;
  binary: string;
  rawVersion: string | null;
  version: string | null;
  codeMode: CodexFeatureFlag | null;
  codeModeOnly: CodexFeatureFlag | null;
  codeModeHost: CodexFeatureFlag | null;
  allCodeModeFlags: CodexFeatureFlag[];
  p1ExperimentFlagsAvailable: boolean;
  error: string | null;
  probedAt: string;
}

/** Options for {@link probeLocalCodexCli}. */
export interface CodexProbeOptions {
  binary?: string;
  timeoutMs?: number;
}

/** Parses a semantic version string from `codex --version` output. */
export function parseCodexVersion(stdout: string): string | null {
  const trimmed = stdout.trim();
  if (trimmed.length === 0) {
    return null;
  }
  const match = trimmed.match(/(\d+\.\d+\.\d+(?:[-+][^\s]+)?)/);
  return match ? match[1] : trimmed;
}

/** Parses feature flag rows emitted by `codex features list`. */
export function parseCodexFeaturesList(stdout: string): CodexFeatureFlag[] {
  const flags: CodexFeatureFlag[] = [];
  for (const rawLine of stdout.split("\n")) {
    const line = rawLine.trim();
    if (line.length === 0) {
      continue;
    }
    const match = line.match(/^([a-z0-9_]+)\s+(.+?)\s+(true|false)$/i);
    if (!match) {
      continue;
    }
    flags.push({
      name: match[1],
      stage: match[2].trim(),
      enabled: match[3].toLowerCase() === "true",
    });
  }
  return flags;
}

/** Runs read-only `codex --version` and `codex features list` without invoking any LLM API. */
export async function probeLocalCodexCli(
  options: CodexProbeOptions = {},
): Promise<CodexProbeResult> {
  const binary = options.binary ?? "codex";
  const timeoutMs = options.timeoutMs ?? 10_000;
  const probedAt = new Date().toISOString();

  try {
    const versionExec = await execFileAsync(binary, ["--version"], {
      timeout: timeoutMs,
      encoding: "utf8",
    });
    const featuresExec = await execFileAsync(binary, ["features", "list"], {
      timeout: timeoutMs,
      encoding: "utf8",
    });
    const rawVersion = versionExec.stdout.trim();
    const version = parseCodexVersion(rawVersion);
    const allFlags = parseCodexFeaturesList(featuresExec.stdout);
    const allCodeModeFlags = allFlags.filter((flag) => flag.name.startsWith("code_mode"));
    const byName = new Map(allCodeModeFlags.map((flag) => [flag.name, flag]));
    const codeMode = byName.get("code_mode") ?? null;
    const codeModeOnly = byName.get("code_mode_only") ?? null;
    const codeModeHost = byName.get("code_mode_host") ?? null;

    const p1ExperimentFlagsAvailable =
      codeMode !== null &&
      codeMode.stage !== "removed" &&
      codeModeHost !== null &&
      codeModeHost.stage !== "removed";

    return {
      available: true,
      binary,
      rawVersion,
      version,
      codeMode,
      codeModeOnly,
      codeModeHost,
      allCodeModeFlags,
      p1ExperimentFlagsAvailable,
      error: null,
      probedAt,
    };
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err);
    return {
      available: false,
      binary,
      rawVersion: null,
      version: null,
      codeMode: null,
      codeModeOnly: null,
      codeModeHost: null,
      allCodeModeFlags: [],
      p1ExperimentFlagsAvailable: false,
      error: message,
      probedAt,
    };
  }
}

const isDirectEntrypoint =
  typeof process.argv[1] === "string" &&
  import.meta.url === pathToFileURL(process.argv[1]).href;

if (isDirectEntrypoint) {
  probeLocalCodexCli().then((result) => {
    process.stdout.write(`${JSON.stringify(result, null, 2)}\n`);
    if (!result.available) {
      process.exitCode = 1;
    }
  });
}

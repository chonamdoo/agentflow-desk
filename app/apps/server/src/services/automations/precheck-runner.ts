import { spawn } from "node:child_process";
import { badRequest } from "../errors";

const ALLOWED_EXTRA_AGENT_FLAGS = new Set(["--model", "--effort", "--add-dir"]);
const ALLOWED_EFFORT_VALUES = new Set(["minimal", "low", "medium", "high", "xhigh", "max"]);
const MODEL_VALUE_RE = /^[A-Za-z0-9][A-Za-z0-9_.:/@-]{0,127}$/;

const DEFAULT_PRECHECK_TIMEOUT_MS = 15_000;
const MIN_PRECHECK_TIMEOUT_MS = 100;
const MAX_PRECHECK_TIMEOUT_MS = 120_000;
const DEFAULT_MAX_OUTPUT_BYTES = 64 * 1024;
const MIN_MAX_OUTPUT_BYTES = 256;
const MAX_ALLOWED_OUTPUT_BYTES = 4 * 1024 * 1024;
const KILL_GRACE_MS = 1_500;

export type ExtraAgentArgsValidation =
  | { readonly ok: true; readonly args: readonly string[] }
  | { readonly ok: false; readonly rejectedArg: string; readonly reason: string };

export interface PrecheckCommandSpec {
  readonly command: string;
  readonly args?: readonly string[];
  readonly cwd: string;
  readonly timeoutMs?: number;
  readonly maxOutputBytes?: number;
  readonly env?: Readonly<Record<string, string | undefined>>;
  readonly signal?: AbortSignal;
}

export interface PrecheckResult {
  readonly shouldRun: boolean;
  readonly exitCode: number | null;
  readonly signal: NodeJS.Signals | null;
  readonly timedOut: boolean;
  readonly aborted: boolean;
  readonly truncated: boolean;
  readonly stdout: string;
  readonly stderr: string;
  readonly durationMs: number;
  readonly errorCode?: string;
}

export type PrecheckLaunchOutcome<T> =
  | { readonly launched: true; readonly precheck: PrecheckResult; readonly value: T }
  | { readonly launched: false; readonly precheck: PrecheckResult };

function hasControlChars(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code < 32 || code === 127) return true;
  }
  return false;
}

function validateFlagValue(flag: string, value: string): string | null {
  if (value.length === 0 || value.trim().length === 0) {
    return `${flag} requires a non-empty value`;
  }
  if (hasControlChars(value)) {
    return `${flag} value must not contain control characters`;
  }
  if (value.trimStart().startsWith("-")) {
    return `${flag} value must not start with '-'`;
  }
  if (flag === "--model" && !MODEL_VALUE_RE.test(value)) {
    return "--model value contains unsupported characters";
  }
  if (flag === "--effort" && !ALLOWED_EFFORT_VALUES.has(value)) {
    return `--effort value must be one of: ${[...ALLOWED_EFFORT_VALUES].join(", ")}`;
  }
  return null;
}

export function validateExtraAgentArgs(args: readonly string[]): ExtraAgentArgsValidation {
  const normalized: string[] = [];
  for (let i = 0; i < args.length; i += 1) {
    const token = args[i];
    if (typeof token !== "string" || token.length === 0) {
      return {
        ok: false,
        rejectedArg: String(token),
        reason: "Extra agent argument must be a non-empty string",
      };
    }
    if (hasControlChars(token)) {
      return {
        ok: false,
        rejectedArg: token,
        reason: "Extra agent argument must not contain control characters",
      };
    }

    const eqIndex = token.indexOf("=");
    const flag = eqIndex >= 0 ? token.slice(0, eqIndex) : token;
    if (!ALLOWED_EXTRA_AGENT_FLAGS.has(flag)) {
      return {
        ok: false,
        rejectedArg: token,
        reason: `Flag '${flag}' is not permitted in --extra-agent-args`,
      };
    }

    let value: string;
    if (eqIndex >= 0) {
      value = token.slice(eqIndex + 1);
    } else {
      const next = args[i + 1];
      if (typeof next !== "string") {
        return {
          ok: false,
          rejectedArg: token,
          reason: `${flag} requires a string value`,
        };
      }
      value = next;
      i += 1;
    }

    const valueError = validateFlagValue(flag, value);
    if (valueError !== null) {
      return {
        ok: false,
        rejectedArg: eqIndex >= 0 ? token : `${flag} ${value}`,
        reason: valueError,
      };
    }

    normalized.push(flag, value);
  }
  return { ok: true, args: normalized };
}

export function assertValidExtraAgentArgs(args: readonly string[]): readonly string[] {
  const result = validateExtraAgentArgs(args);
  if (!result.ok) {
    throw badRequest(`${result.reason}: ${result.rejectedArg}`, "disallowed_extra_agent_arg");
  }
  return result.args;
}

function clampTimeoutMs(timeoutMs: number | undefined): number {
  if (timeoutMs === undefined || !Number.isFinite(timeoutMs)) {
    return DEFAULT_PRECHECK_TIMEOUT_MS;
  }
  return Math.min(
    MAX_PRECHECK_TIMEOUT_MS,
    Math.max(MIN_PRECHECK_TIMEOUT_MS, Math.trunc(timeoutMs)),
  );
}

function clampMaxOutputBytes(maxOutputBytes: number | undefined): number {
  if (maxOutputBytes === undefined || !Number.isFinite(maxOutputBytes)) {
    return DEFAULT_MAX_OUTPUT_BYTES;
  }
  return Math.min(
    MAX_ALLOWED_OUTPUT_BYTES,
    Math.max(MIN_MAX_OUTPUT_BYTES, Math.trunc(maxOutputBytes)),
  );
}

function buildPrecheckEnv(
  override?: Readonly<Record<string, string | undefined>>,
): NodeJS.ProcessEnv {
  const source = override ?? process.env;
  const env: NodeJS.ProcessEnv = {};
  for (const [key, value] of Object.entries(source)) {
    if (value !== undefined) {
      env[key] = value;
    }
  }
  return env;
}

export function runPrecheck(spec: PrecheckCommandSpec): Promise<PrecheckResult> {
  const startedAt = Date.now();
  if (
    typeof spec.command !== "string" ||
    spec.command.trim().length === 0 ||
    hasControlChars(spec.command)
  ) {
    return Promise.resolve({
      shouldRun: false,
      exitCode: null,
      signal: null,
      timedOut: false,
      aborted: false,
      truncated: false,
      stdout: "",
      stderr: "Precheck command must be a non-empty executable name without control characters",
      durationMs: 0,
      errorCode: "invalid_command",
    });
  }

  const args = spec.args ?? [];
  for (const arg of args) {
    if (typeof arg !== "string" || hasControlChars(arg)) {
      return Promise.resolve({
        shouldRun: false,
        exitCode: null,
        signal: null,
        timedOut: false,
        aborted: false,
        truncated: false,
        stdout: "",
        stderr: "Precheck argument must not contain control characters",
        durationMs: 0,
        errorCode: "invalid_argument",
      });
    }
  }

  if (spec.signal?.aborted) {
    return Promise.resolve({
      shouldRun: false,
      exitCode: null,
      signal: null,
      timedOut: false,
      aborted: true,
      truncated: false,
      stdout: "",
      stderr: "",
      durationMs: 0,
    });
  }

  const timeoutMs = clampTimeoutMs(spec.timeoutMs);
  const maxOutputBytes = clampMaxOutputBytes(spec.maxOutputBytes);

  return new Promise<PrecheckResult>((resolve) => {
    const child = spawn(spec.command, [...args], {
      cwd: spec.cwd,
      shell: false,
      stdio: ["ignore", "pipe", "pipe"],
      env: buildPrecheckEnv(spec.env),
    });

    const stdoutChunks: Buffer[] = [];
    const stderrChunks: Buffer[] = [];
    let totalBytes = 0;
    let truncated = false;
    let timedOut = false;
    let aborted = false;
    let settled = false;
    let killTimer: ReturnType<typeof setTimeout> | undefined;

    const terminateChild = () => {
      try {
        child.kill("SIGTERM");
      } catch {
        return;
      }
      if (killTimer === undefined) {
        killTimer = setTimeout(() => {
          try {
            child.kill("SIGKILL");
          } catch {
            return;
          }
        }, KILL_GRACE_MS);
        killTimer.unref();
      }
    };

    const appendChunk = (target: Buffer[], chunk: Buffer) => {
      if (totalBytes >= maxOutputBytes) {
        truncated = true;
        return;
      }
      const remaining = maxOutputBytes - totalBytes;
      if (chunk.length <= remaining) {
        target.push(chunk);
        totalBytes += chunk.length;
      } else {
        target.push(chunk.subarray(0, remaining));
        totalBytes += remaining;
        truncated = true;
      }
    };

    child.stdout?.on("data", (chunk: Buffer) => appendChunk(stdoutChunks, chunk));
    child.stderr?.on("data", (chunk: Buffer) => appendChunk(stderrChunks, chunk));

    const timer = setTimeout(() => {
      timedOut = true;
      terminateChild();
    }, timeoutMs);
    timer.unref();

    const onAbort = () => {
      aborted = true;
      terminateChild();
    };
    spec.signal?.addEventListener("abort", onAbort, { once: true });

    const finish = (
      exitCode: number | null,
      signal: NodeJS.Signals | null,
      errorCode?: string,
      errorMessage?: string,
    ) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      if (killTimer !== undefined) clearTimeout(killTimer);
      spec.signal?.removeEventListener("abort", onAbort);
      const stderrText = Buffer.concat(stderrChunks).toString("utf8");
      const finalStderr =
        errorMessage !== undefined
          ? stderrText.length > 0
            ? `${stderrText}\n${errorMessage}`
            : errorMessage
          : stderrText;
      resolve({
        shouldRun:
          exitCode === 0 && signal === null && !timedOut && !aborted && errorCode === undefined,
        exitCode,
        signal,
        timedOut,
        aborted,
        truncated,
        stdout: Buffer.concat(stdoutChunks).toString("utf8"),
        stderr: finalStderr,
        durationMs: Math.max(0, Date.now() - startedAt),
        ...(errorCode !== undefined ? { errorCode } : {}),
      });
    };

    child.once("error", (error: NodeJS.ErrnoException) => {
      finish(null, null, error.code ?? "spawn_error", error.message);
    });

    child.once("close", (code, signal) => {
      finish(code, signal);
    });
  });
}

export async function runWithPrecheck<T>(options: {
  readonly precheck: PrecheckCommandSpec;
  readonly extraAgentArgs?: readonly string[];
  readonly launch: (validatedExtraArgs: readonly string[]) => Promise<T>;
}): Promise<PrecheckLaunchOutcome<T>> {
  const validatedExtraArgs = assertValidExtraAgentArgs(options.extraAgentArgs ?? []);
  const precheck = await runPrecheck(options.precheck);
  if (!precheck.shouldRun) {
    return { launched: false, precheck };
  }
  const value = await options.launch(validatedExtraArgs);
  return { launched: true, precheck, value };
}

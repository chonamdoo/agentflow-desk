import { type ChildProcess, spawn } from "node:child_process";
import { createHash, timingSafeEqual } from "node:crypto";
import { realpathSync, statSync } from "node:fs";
import { dirname, isAbsolute, resolve } from "node:path";
import { agentEnv, isInsidePath } from "@codeden/providers";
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
const CLOSE_DRAIN_FAST_MS = 50;
const CLOSE_DRAIN_NORMAL_MS = 250;

const SHA256_HEX_RE = /^[0-9a-f]{64}$/i;

const isWindows = process.platform === "win32";

export interface ValidateExtraAgentArgsOptions {
  readonly allowedAddDirRoots?: readonly string[];
}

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
  readonly previousOutputSha256?: string;
  readonly unchangedSkip?: boolean;
}

export type PrecheckSkipReason = "unchanged_precheck_hash";

export interface PrecheckResult {
  readonly shouldRun: boolean;
  readonly reason?: PrecheckSkipReason;
  readonly outputSha256?: string;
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

export function computePrecheckOutputSha256(output: string | Buffer): string {
  const hash = createHash("sha256");
  if (typeof output === "string") {
    hash.update(output, "utf8");
  } else {
    hash.update(output);
  }
  return hash.digest("hex");
}

function normalizeSha256Hex(value: string | undefined): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  if (!SHA256_HEX_RE.test(trimmed)) return null;
  return trimmed.toLowerCase();
}

function digestsEqual(aHex: string, bHex: string): boolean {
  const aBuf = Buffer.from(aHex, "hex");
  const bBuf = Buffer.from(bHex, "hex");
  return aBuf.length === 32 && bBuf.length === 32 && timingSafeEqual(aBuf, bBuf);
}

function hasControlChars(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code < 32 || code === 127) return true;
  }
  return false;
}

function resolveAllowedRoots(roots: readonly string[] | undefined): string[] {
  if (!roots || roots.length === 0) return [];
  const resolved: string[] = [];
  for (const root of roots) {
    if (typeof root !== "string" || root.trim().length === 0 || hasControlChars(root)) continue;
    try {
      const real = realpathSync.native(resolve(root));
      if (dirname(real) === real) continue;
      if (statSync(real).isDirectory()) {
        resolved.push(real);
      }
    } catch {
      void 0;
    }
  }
  return resolved;
}

function validateAddDirValue(
  value: string,
  allowedRoots: readonly string[],
):
  | { readonly ok: true; readonly canonical: string }
  | { readonly ok: false; readonly reason: string } {
  if (value === "~" || value.startsWith("~/") || value.startsWith("~\\")) {
    return { ok: false, reason: "--add-dir must not use home-directory expansion (~)" };
  }
  if (allowedRoots.length === 0) {
    return { ok: false, reason: "--add-dir requires configured allowedAddDirRoots" };
  }
  let candidate: string;
  if (isAbsolute(value)) {
    candidate = value;
  } else if (allowedRoots.length === 1 && allowedRoots[0] !== undefined) {
    candidate = resolve(allowedRoots[0], value);
  } else {
    return {
      ok: false,
      reason: "--add-dir requires an absolute path when multiple roots are configured",
    };
  }
  let real: string;
  try {
    real = realpathSync.native(candidate);
    if (!statSync(real).isDirectory()) {
      return { ok: false, reason: "--add-dir target must be an existing directory" };
    }
  } catch {
    return { ok: false, reason: "--add-dir target must be an existing directory" };
  }
  if (dirname(real) === real) {
    return { ok: false, reason: "--add-dir must not target filesystem root" };
  }
  if (!allowedRoots.some((root) => isInsidePath(root, real))) {
    return { ok: false, reason: "--add-dir target resolves outside allowed roots" };
  }
  return { ok: true, canonical: real };
}

function validateFlagValue(
  flag: string,
  value: string,
  allowedRoots: readonly string[],
): { readonly ok: true; readonly value: string } | { readonly ok: false; readonly reason: string } {
  if (value.length === 0 || value.trim().length === 0) {
    return { ok: false, reason: `${flag} requires a non-empty value` };
  }
  if (hasControlChars(value)) {
    return { ok: false, reason: `${flag} value must not contain control characters` };
  }
  if (value.trimStart().startsWith("-")) {
    return { ok: false, reason: `${flag} value must not start with '-'` };
  }
  if (flag === "--model") {
    if (!MODEL_VALUE_RE.test(value)) {
      return { ok: false, reason: "--model value contains unsupported characters" };
    }
    return { ok: true, value };
  }
  if (flag === "--effort") {
    if (!ALLOWED_EFFORT_VALUES.has(value)) {
      return {
        ok: false,
        reason: `--effort value must be one of: ${[...ALLOWED_EFFORT_VALUES].join(", ")}`,
      };
    }
    return { ok: true, value };
  }
  if (flag === "--add-dir") {
    const dirCheck = validateAddDirValue(value, allowedRoots);
    if (!dirCheck.ok) return dirCheck;
    return { ok: true, value: dirCheck.canonical };
  }
  return { ok: false, reason: `Flag '${flag}' is not permitted in --extra-agent-args` };
}

export function validateExtraAgentArgs(
  args: readonly string[],
  options?: ValidateExtraAgentArgsOptions,
): ExtraAgentArgsValidation {
  const allowedRoots = resolveAllowedRoots(options?.allowedAddDirRoots);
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

    const checked = validateFlagValue(flag, value, allowedRoots);
    if (!checked.ok) {
      return {
        ok: false,
        rejectedArg: eqIndex >= 0 ? token : `${flag} ${value}`,
        reason: checked.reason,
      };
    }

    normalized.push(flag, checked.value);
  }
  return { ok: true, args: normalized };
}

export function assertValidExtraAgentArgs(
  args: readonly string[],
  options?: ValidateExtraAgentArgsOptions,
): readonly string[] {
  const result = validateExtraAgentArgs(args, options);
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
  const base = agentEnv(
    {
      NO_COLOR: "1",
      FORCE_COLOR: "0",
      GIT_TERMINAL_PROMPT: "0",
      GCM_INTERACTIVE: "never",
    },
    process.env,
  );
  if (!override) return base;
  const filteredOverride = agentEnv({}, override);
  const merged: NodeJS.ProcessEnv = { ...base, ...filteredOverride };
  for (const [key, value] of Object.entries(override)) {
    if (value === undefined) {
      delete merged[key];
    }
  }
  return merged;
}

function sliceValidUtf8Prefix(buf: Buffer, maxBytes: number): Buffer {
  if (maxBytes <= 0) return Buffer.alloc(0);
  if (buf.length <= maxBytes) return buf;
  let end = maxBytes;
  let leadIdx = end - 1;
  while (leadIdx >= 0 && leadIdx >= end - 4 && ((buf[leadIdx] ?? 0) & 0xc0) === 0x80) {
    leadIdx -= 1;
  }
  if (leadIdx >= 0) {
    const lead = buf[leadIdx] ?? 0;
    let expected = 1;
    if ((lead & 0xe0) === 0xc0) expected = 2;
    else if ((lead & 0xf0) === 0xe0) expected = 3;
    else if ((lead & 0xf8) === 0xf0) expected = 4;
    if (leadIdx + expected > end) {
      end = leadIdx;
    }
  }
  return buf.subarray(0, end);
}

function signalProcessTree(child: ChildProcess, signal: NodeJS.Signals): void {
  const pid = child.pid;
  if (!pid) return;
  if (isWindows) {
    if (signal === "SIGKILL") {
      try {
        spawn("taskkill", ["/pid", String(pid), "/t", "/f"], {
          windowsHide: true,
          stdio: "ignore",
        });
      } catch {
        return;
      }
    }
    try {
      child.kill();
    } catch {
      return;
    }
    return;
  }
  try {
    process.kill(-pid, signal);
    return;
  } catch {
    try {
      child.kill(signal);
    } catch {
      return;
    }
  }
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

  return new Promise<PrecheckResult>((resolvePromise) => {
    let child: ChildProcess;
    try {
      child = spawn(spec.command, [...args], {
        cwd: spec.cwd,
        shell: false,
        detached: !isWindows,
        windowsHide: true,
        stdio: ["ignore", "pipe", "pipe"],
        env: buildPrecheckEnv(spec.env),
      });
    } catch (error) {
      const err = error as NodeJS.ErrnoException;
      resolvePromise({
        shouldRun: false,
        exitCode: null,
        signal: null,
        timedOut: false,
        aborted: false,
        truncated: false,
        stdout: "",
        stderr: err?.message ?? String(error),
        durationMs: Math.max(0, Date.now() - startedAt),
        errorCode: err?.code ?? "spawn_error",
      });
      return;
    }

    const stdoutChunks: Buffer[] = [];
    const stderrChunks: Buffer[] = [];
    const stdoutHasher = createHash("sha256");
    let stdoutBytes = 0;
    let stderrBytes = 0;
    let truncated = false;
    let timedOut = false;
    let aborted = false;
    let childExited = false;
    let closed = false;
    let settled = false;
    let killTimer: ReturnType<typeof setTimeout> | undefined;
    let closeDrainTimer: ReturnType<typeof setTimeout> | undefined;
    const expectedPrevSha256 =
      spec.unchangedSkip === true ? normalizeSha256Hex(spec.previousOutputSha256) : null;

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
      if (closeDrainTimer !== undefined) clearTimeout(closeDrainTimer);
      spec.signal?.removeEventListener("abort", onAbort);
      const stderrText = Buffer.concat(stderrChunks).toString("utf8");
      const finalStderr =
        errorMessage !== undefined
          ? stderrText.length > 0
            ? `${stderrText}\n${errorMessage}`
            : errorMessage
          : stderrText;
      const cleanSuccess =
        exitCode === 0 && signal === null && !timedOut && !aborted && errorCode === undefined;
      const outputSha256 = cleanSuccess && closed ? stdoutHasher.digest("hex") : undefined;
      const unchangedHashMatch =
        cleanSuccess &&
        outputSha256 !== undefined &&
        expectedPrevSha256 !== null &&
        digestsEqual(outputSha256, expectedPrevSha256);
      resolvePromise({
        shouldRun: cleanSuccess && !unchangedHashMatch,
        ...(unchangedHashMatch ? { reason: "unchanged_precheck_hash" as const } : {}),
        ...(outputSha256 !== undefined ? { outputSha256 } : {}),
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

    const destroyStreams = () => {
      child.stdout?.destroy();
      child.stderr?.destroy();
    };

    const scheduleForceSettle = (
      delayMs: number,
      exitCode: number | null,
      signal: NodeJS.Signals | null,
      killSurvivingGroup: boolean,
    ) => {
      if (closeDrainTimer !== undefined) clearTimeout(closeDrainTimer);
      closeDrainTimer = setTimeout(() => {
        if (settled) return;
        if (killSurvivingGroup && !closed) {
          signalProcessTree(child, "SIGKILL");
        }
        destroyStreams();
        finish(exitCode, signal);
      }, delayMs);
      closeDrainTimer.unref();
    };

    const terminateChild = () => {
      if (!childExited || !closed) {
        signalProcessTree(child, "SIGTERM");
      }
      if (killTimer === undefined) {
        killTimer = setTimeout(() => {
          if (!childExited || !closed) {
            signalProcessTree(child, "SIGKILL");
          }
          destroyStreams();
          scheduleForceSettle(CLOSE_DRAIN_FAST_MS, null, "SIGKILL", false);
        }, KILL_GRACE_MS);
        killTimer.unref();
      }
    };

    const appendChunk = (stream: "stdout" | "stderr", chunk: Buffer) => {
      const totalBytes = stdoutBytes + stderrBytes;
      if (totalBytes >= maxOutputBytes) {
        truncated = true;
        return;
      }
      const remaining = maxOutputBytes - totalBytes;
      const target = stream === "stdout" ? stdoutChunks : stderrChunks;
      const currentStreamBytes = stream === "stdout" ? stdoutBytes : stderrBytes;
      if (chunk.length <= remaining) {
        target.push(chunk);
        if (stream === "stdout") stdoutBytes += chunk.length;
        else stderrBytes += chunk.length;
        return;
      }
      const combined = Buffer.concat([...target, chunk]);
      const safe = sliceValidUtf8Prefix(combined, currentStreamBytes + remaining);
      target.length = 0;
      if (safe.length > 0) target.push(safe);
      if (stream === "stdout") stdoutBytes = safe.length;
      else stderrBytes = safe.length;
      truncated = true;
    };

    child.stdout?.on("data", (chunk: Buffer) => {
      stdoutHasher.update(chunk);
      appendChunk("stdout", chunk);
    });
    child.stderr?.on("data", (chunk: Buffer) => appendChunk("stderr", chunk));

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

    child.once("error", (error: NodeJS.ErrnoException) => {
      finish(null, null, error.code ?? "spawn_error", error.message);
    });

    child.once("exit", (code, signal) => {
      childExited = true;
      clearTimeout(timer);
      if (killTimer !== undefined) {
        clearTimeout(killTimer);
        killTimer = undefined;
      }
      if (settled) return;
      if (timedOut || aborted) {
        if (!closed) {
          signalProcessTree(child, "SIGKILL");
        }
        destroyStreams();
        scheduleForceSettle(CLOSE_DRAIN_FAST_MS, code, signal, false);
        return;
      }
      scheduleForceSettle(CLOSE_DRAIN_NORMAL_MS, code, signal, true);
    });

    child.once("close", (code, signal) => {
      closed = true;
      finish(code, signal);
    });
  });
}

export async function runWithPrecheck<T>(options: {
  readonly precheck: PrecheckCommandSpec;
  readonly extraAgentArgs?: readonly string[];
  readonly allowedAddDirRoots?: readonly string[];
  readonly launch: (validatedExtraArgs: readonly string[]) => Promise<T>;
}): Promise<PrecheckLaunchOutcome<T>> {
  const validatedExtraArgs = assertValidExtraAgentArgs(options.extraAgentArgs ?? [], {
    allowedAddDirRoots: options.allowedAddDirRoots ?? [options.precheck.cwd],
  });
  const precheck = await runPrecheck(options.precheck);
  if (!precheck.shouldRun) {
    return { launched: false, precheck };
  }
  if (options.precheck.signal?.aborted) {
    return {
      launched: false,
      precheck: {
        ...precheck,
        shouldRun: false,
        aborted: true,
      },
    };
  }
  const value = await options.launch(validatedExtraArgs);
  return { launched: true, precheck, value };
}

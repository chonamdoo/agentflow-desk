import { type ChildProcess, spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { appendFileSync, existsSync, mkdirSync, readFileSync } from "node:fs";
import { homedir, constants as osConstants } from "node:os";
import { dirname, isAbsolute, join, resolve as resolvePath } from "node:path";
import { resolveHome } from "../paths";
import {
  CODEDEN_GIT_CREDENTIAL_FILE_ENV,
  PUBLISH_GIT_PASSWORD_ENV,
  PUBLISH_GIT_USERNAME_ENV,
  type PublishCredentialHandle,
} from "./publish-credential";
import {
  AfToolsError,
  assertLoginShellPathApplied,
  isLoginShellPathApplied,
  readToolsLock,
  resolveLockedAfPath,
  type ToolsLock,
} from "./tools";

export interface AfCall {
  argv: string[];
  cwd: string;
  kind: "read" | "write";
  timeoutMs?: number;
  human?: boolean;
  onLine?: (line: string) => void;
  signal?: AbortSignal;
  stdin?: string;
}

export interface AfResult {
  code: number;
  stdout: string;
  stderr: string;
  timedOut: boolean;
}

export interface AfInvoker {
  af: (call: AfCall) => Promise<AfResult>;
  resolveStateRoot: () => Promise<string>;
}

export interface AfInvokerOptions {
  home?: string;
  userHome?: string;
  env?: NodeJS.ProcessEnv;
  platform?: NodeJS.Platform;
  stateRoot?: string;
  bootstrapAfPath?: string;
  stateRootCommand?: string;
  stateRootTimeoutMs?: number;
  stateRootRetryCooldownMs?: number;
  killGraceMs?: number;
  maxStreamingOutputBytes?: number;
  onLogError?: (error: unknown) => void;
  isLoginShellApplied?: () => boolean;
  publishCredential?: PublishCredentialHandle;
}

export type AfStartupCheckResult =
  | { ok: true; stateRoot: string; tools: ToolsLock }
  | { ok: false; error: AfToolsError };

const READ_TIMEOUT_MS = 10_000;
const WRITE_TIMEOUT_MS = 60_000;
const LONG_WRITE_TIMEOUT_MS = 600_000;
const MAX_TIMEOUT_MS = 2_147_483_647;
const DEFAULT_KILL_GRACE_MS = 2_000;
const DEFAULT_STATE_ROOT_TIMEOUT_MS = 10_000;
const DEFAULT_STATE_ROOT_COOLDOWN_MS = 5_000;
const MAX_SHELL_OUTPUT_BYTES = 256 * 1024;
const DEFAULT_STREAMING_OUTPUT_BYTES = 256 * 1024;
const MAX_BUFFERED_OUTPUT_BYTES = 16 * 1024 * 1024;
const LOGIN_SHELL_EXIT_GRACE_MS = 100;
const CLOSE_DRAIN_FAST_MS = 25;
const CLOSE_DRAIN_NORMAL_MS = 50;
const CLOSE_DRAIN_MAX_MS = 500;

function resolveAfVerb(argv: readonly string[]): string | undefined {
  for (let i = 0; i < argv.length; i += 1) {
    const token = argv[i];
    if (!token || token === "--") return undefined;
    if (token === "--project") {
      i += 1;
      continue;
    }
    if (token.startsWith("-")) continue;
    return token;
  }
  return undefined;
}

export function defaultTimeoutMs(call: Pick<AfCall, "kind" | "argv" | "timeoutMs">): number {
  if (call.timeoutMs !== undefined) {
    if (
      typeof call.timeoutMs !== "number" ||
      !Number.isInteger(call.timeoutMs) ||
      call.timeoutMs < 1 ||
      call.timeoutMs > MAX_TIMEOUT_MS
    ) {
      throw new AfToolsError(
        "config_error",
        `Invalid af call timeoutMs: ${String(call.timeoutMs)}`,
        `Provide an integer millisecond timeoutMs between 1 and ${MAX_TIMEOUT_MS}.`,
      );
    }
    return call.timeoutMs;
  }
  if (call.kind === "read") return READ_TIMEOUT_MS;
  const verb = resolveAfVerb(call.argv);
  if (verb === "start") return LONG_WRITE_TIMEOUT_MS;
  const dashIndex = call.argv.indexOf("--");
  const flagArgs = dashIndex === -1 ? call.argv : call.argv.slice(0, dashIndex);
  if (verb === "hold" && flagArgs.includes("--global")) return LONG_WRITE_TIMEOUT_MS;
  return WRITE_TIMEOUT_MS;
}

export function scopeExecArgv(
  run: string,
  task: string,
  attempt: number,
  statusFile: string,
  argv: string[],
): string[] {
  return [
    "scope",
    "exec",
    "--run",
    run,
    "--role",
    "worker",
    ...(task.length > 0 ? ["--task", task] : []),
    "--attempt",
    String(attempt),
    "--status-file",
    statusFile,
    "--",
    ...argv,
  ];
}

function quotePosixArg(value: string): string {
  return `'${value.replaceAll("'", `'\\''`)}'`;
}

export function isPublishAfCall(call: Pick<AfCall, "argv" | "kind">): boolean {
  return call.kind === "write" && resolveAfVerb(call.argv) === "publish";
}

function buildChildEnv(
  baseEnv: NodeJS.ProcessEnv,
  stateRoot: string,
  human: boolean,
  publishCredential?: PublishCredentialHandle,
  isPublish = false,
): NodeJS.ProcessEnv {
  const childEnv: NodeJS.ProcessEnv = {
    ...baseEnv,
    AGENT_FLOW_STATE_ROOT: stateRoot,
  };
  delete childEnv[CODEDEN_GIT_CREDENTIAL_FILE_ENV];
  delete childEnv[PUBLISH_GIT_USERNAME_ENV];
  delete childEnv[PUBLISH_GIT_PASSWORD_ENV];
  if (human) {
    childEnv.AF_HUMAN_SURFACE = "1";
  } else {
    delete childEnv.AF_HUMAN_SURFACE;
  }
  if (isPublish && publishCredential) {
    return publishCredential.applyToPublishEnv(childEnv);
  }
  return childEnv;
}

function extractResolvedJson(raw: string): string | null {
  try {
    const parsed = JSON.parse(raw) as { resolved?: unknown };
    if (typeof parsed.resolved === "string") {
      const candidate = parsed.resolved.trim();
      if (candidate.length > 0 && isAbsolute(candidate)) {
        return candidate;
      }
    }
  } catch {
    return null;
  }
  return null;
}

function parseStateRootPayload(rawPayload: string): string | null {
  const payload = rawPayload.trim();
  if (!payload) return null;

  const whole = extractResolvedJson(payload);
  if (whole) return whole;

  const lines = payload
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
  for (let i = lines.length - 1; i >= 0; i -= 1) {
    const line = lines[i];
    if (!line?.startsWith("{")) continue;
    const found = extractResolvedJson(line);
    if (found) return found;
  }

  const starts: number[] = [];
  for (const match of payload.matchAll(/(?:^|\n)\s*\{/g)) {
    const idx = (match.index ?? 0) + match[0].lastIndexOf("{");
    starts.push(idx);
  }
  for (let i = starts.length - 1; i >= 0; i -= 1) {
    const startIdx = starts[i];
    if (startIdx === undefined) continue;
    const found = extractResolvedJson(payload.slice(startIdx));
    if (found) return found;
  }

  return null;
}

function parseMarkedStateRoot(output: string, mark: string): string | null {
  const start = output.indexOf(mark);
  if (start < 0) return null;
  const end = output.indexOf(mark, start + mark.length);
  if (end < 0) return null;
  return parseStateRootPayload(output.slice(start + mark.length, end));
}

function stopProcessGroup(pid: number | undefined, signal: NodeJS.Signals): void {
  if (!pid) return;
  try {
    process.kill(-pid, signal);
  } catch {
    return;
  }
}

function resolveStateRootFromLoginShell(
  baseEnv: NodeJS.ProcessEnv,
  userHome: string,
  opts: {
    bootstrapAfPath?: string;
    stateRootCommand?: string;
    timeoutMs: number;
    killGraceMs: number;
  },
): Promise<string> {
  const shell = baseEnv.SHELL?.startsWith("/") ? baseEnv.SHELL : "/bin/sh";
  const mark = `_AFDESK_STATE_ROOT_${randomBytes(8).toString("hex")}_`;
  const cmd =
    opts.stateRootCommand ??
    (opts.bootstrapAfPath ? `${quotePosixArg(opts.bootstrapAfPath)} state-root` : "af state-root");
  const script = `echo ${mark}; ${cmd}; echo ${mark}`;
  const shellEnv: NodeJS.ProcessEnv = {
    ...baseEnv,
    DISABLE_AUTO_UPDATE: "true",
    ZSH_TMUX_AUTOSTARTED: "true",
    ZSH_TMUX_AUTOSTART: "false",
  };
  delete shellEnv.AF_HUMAN_SURFACE;

  return new Promise((resolve, reject) => {
    let stdout = "";
    let stderr = "";
    let settled = false;
    let exited = false;
    let groupKillScheduled = false;
    let deadlineTimer: ReturnType<typeof setTimeout> | undefined;
    let exitGraceTimer: ReturnType<typeof setTimeout> | undefined;
    let killTimer: ReturnType<typeof setTimeout> | undefined;

    const clearKillTimer = () => {
      if (killTimer) {
        clearTimeout(killTimer);
        killTimer = undefined;
      }
      if (exitGraceTimer) {
        clearTimeout(exitGraceTimer);
        exitGraceTimer = undefined;
      }
    };

    const scheduleGroupKill = (pid: number | undefined) => {
      groupKillScheduled = true;
      stopProcessGroup(pid, "SIGTERM");
      if (!killTimer) {
        killTimer = setTimeout(() => {
          stopProcessGroup(pid, "SIGKILL");
        }, opts.killGraceMs);
        killTimer.unref?.();
      }
    };

    const finishError = (message: string) => {
      if (settled) return;
      settled = true;
      if (deadlineTimer) clearTimeout(deadlineTimer);
      reject(
        new AfToolsError(
          "state_root_resolution_failed",
          message,
          "Ensure `af state-root` returns valid JSON in your login shell or set AGENT_FLOW_STATE_ROOT.",
        ),
      );
    };

    const finishOk = (resolved: string, child: ChildProcess) => {
      if (settled) return;
      settled = true;
      if (deadlineTimer) clearTimeout(deadlineTimer);
      child.stdout?.destroy();
      child.stderr?.destroy();
      child.unref();
      if (!exited && child.exitCode === null && child.signalCode === null) {
        exitGraceTimer = setTimeout(() => {
          if (!exited && child.exitCode === null && child.signalCode === null) {
            scheduleGroupKill(child.pid);
          }
        }, LOGIN_SHELL_EXIT_GRACE_MS);
        exitGraceTimer.unref?.();
      }
      resolve(resolved);
    };

    let child: ChildProcess;
    try {
      child = spawn(shell, ["-i", "-l", "-c", script], {
        cwd: userHome,
        detached: true,
        stdio: ["ignore", "pipe", "pipe"],
        env: shellEnv,
      });
    } catch (error) {
      finishError(
        `Failed to start login shell for af state-root: ${error instanceof Error ? error.message : String(error)}`,
      );
      return;
    }

    deadlineTimer = setTimeout(() => {
      scheduleGroupKill(child.pid);
      child.stdout?.destroy();
      child.stderr?.destroy();
      finishError("Timed out resolving AGENT_FLOW_STATE_ROOT via login-shell `af state-root`.");
    }, opts.timeoutMs);
    deadlineTimer.unref?.();

    child.stdout?.setEncoding("utf8").on("data", (chunk: string) => {
      if (stdout.length < MAX_SHELL_OUTPUT_BYTES) stdout += chunk;
      const value = parseMarkedStateRoot(stdout, mark);
      if (value) {
        finishOk(value, child);
      }
    });

    child.stderr?.setEncoding("utf8").on("data", (chunk: string) => {
      if (stderr.length < MAX_SHELL_OUTPUT_BYTES) stderr += chunk;
    });

    child.on("error", (error) => {
      clearKillTimer();
      finishError(`Login shell error while running af state-root: ${error.message}`);
    });

    child.on("exit", () => {
      exited = true;
      if (!groupKillScheduled) clearKillTimer();
    });

    child.on("close", (code) => {
      exited = true;
      if (!groupKillScheduled) clearKillTimer();
      const value = parseMarkedStateRoot(stdout, mark);
      if (value) {
        finishOk(value, child);
        return;
      }
      const detail = stderr.trim() || stdout.trim();
      finishError(
        `Could not resolve AGENT_FLOW_STATE_ROOT via \`af state-root\` (exit ${code ?? "none"})${detail ? `: ${detail}` : "."}`,
      );
    });
  });
}

function signalExitCode(signal: NodeJS.Signals | null): number {
  if (!signal) return 1;
  const num = osConstants.signals[signal];
  return typeof num === "number" ? 128 + num : 1;
}

function safeEmitLine(onLine: ((line: string) => void) | undefined, line: string): void {
  if (!onLine) return;
  try {
    onLine(line);
  } catch (error) {
    console.warn(
      "af line callback failed:",
      error instanceof Error ? error.message : String(error),
    );
  }
}

function sendSignal(child: ChildProcess, signal: NodeJS.Signals): void {
  if (child.exitCode !== null || child.signalCode !== null) return;
  try {
    child.kill(signal);
  } catch (error) {
    const code = (error as NodeJS.ErrnoException)?.code;
    if (code !== "ESRCH") {
      console.warn(
        `af signal ${signal} failed:`,
        error instanceof Error ? error.message : String(error),
      );
    }
  }
}

function appendBounded(current: string, chunk: string, maxChars: number): string {
  const combined = current + chunk;
  if (combined.length <= maxChars) return combined;
  return combined.slice(combined.length - maxChars);
}

export function raceWithAbort<T>(
  promise: Promise<T>,
  signal: AbortSignal | undefined,
): Promise<{ aborted: true } | { aborted: false; value: T }> {
  if (!signal) {
    return promise.then((value) => ({ aborted: false as const, value }));
  }
  if (signal.aborted) {
    return Promise.resolve({ aborted: true as const });
  }
  return new Promise((resolve, reject) => {
    const onAbort = () => {
      signal.removeEventListener("abort", onAbort);
      resolve({ aborted: true as const });
    };
    signal.addEventListener("abort", onAbort, { once: true });
    promise.then(
      (value) => {
        signal.removeEventListener("abort", onAbort);
        resolve({ aborted: false as const, value });
      },
      (error: unknown) => {
        signal.removeEventListener("abort", onAbort);
        if (signal.aborted) {
          resolve({ aborted: true as const });
          return;
        }
        reject(error);
      },
    );
  });
}

function spawnAfProcess(
  exe: string,
  call: AfCall,
  env: NodeJS.ProcessEnv,
  timeoutMs: number,
  killGraceMs: number,
  maxStreamingOutputBytes: number,
  redact?: (text: string) => string,
): Promise<AfResult> {
  if (call.signal?.aborted) {
    return Promise.resolve({
      code: signalExitCode("SIGTERM"),
      stdout: "",
      stderr: "Aborted",
      timedOut: false,
    });
  }

  const maxChars = call.onLine ? maxStreamingOutputBytes : MAX_BUFFERED_OUTPUT_BYTES;
  const scrub = (text: string): string => (redact ? redact(text) : text);

  return new Promise((resolve) => {
    let stdout = "";
    let stderr = "";
    let lineBuffer = "";
    let timedOut = false;
    let aborted = false;
    let stdinFailed = false;
    let childExited = false;
    let settled = false;
    let deadlineTimer: ReturnType<typeof setTimeout> | undefined;
    let killTimer: ReturnType<typeof setTimeout> | undefined;
    let closeFallbackTimer: ReturnType<typeof setTimeout> | undefined;
    let drainCode: number | undefined;
    let drainStartedAt = 0;
    let child: ChildProcess | undefined;

    const armNormalDrain = () => {
      if (drainCode === undefined || settled || timedOut || aborted) return;
      const code = drainCode;
      const remaining = CLOSE_DRAIN_MAX_MS - (Date.now() - drainStartedAt);
      if (remaining <= 0) {
        if (closeFallbackTimer) clearTimeout(closeFallbackTimer);
        child?.stdout?.destroy();
        child?.stderr?.destroy();
        finish(code);
        return;
      }
      if (closeFallbackTimer) clearTimeout(closeFallbackTimer);
      closeFallbackTimer = setTimeout(
        () => {
          if (settled) return;
          child?.stdout?.destroy();
          child?.stderr?.destroy();
          finish(code);
        },
        Math.min(CLOSE_DRAIN_NORMAL_MS, remaining),
      );
      closeFallbackTimer.unref?.();
    };

    const scheduleKill = () => {
      if (killTimer || !child) return;
      const target = child;
      killTimer = setTimeout(() => {
        sendSignal(target, "SIGKILL");
      }, killGraceMs);
      killTimer.unref?.();
    };

    const onAbort = () => {
      if (settled || aborted || childExited) return;
      aborted = true;
      if (child && child.exitCode === null && child.signalCode === null) {
        sendSignal(child, "SIGTERM");
        scheduleKill();
      }
    };

    const finish = (code: number) => {
      if (settled) return;
      settled = true;
      if (deadlineTimer) clearTimeout(deadlineTimer);
      if (killTimer) clearTimeout(killTimer);
      if (closeFallbackTimer) clearTimeout(closeFallbackTimer);
      call.signal?.removeEventListener("abort", onAbort);
      if (lineBuffer.length > 0) {
        safeEmitLine(call.onLine, scrub(lineBuffer));
        lineBuffer = "";
      }
      const cleanStdout = scrub(stdout);
      const cleanStderr = scrub(stderr);
      if (code === 0 && stdinFailed) {
        resolve({
          code: 1,
          stdout: cleanStdout,
          stderr: appendBounded(cleanStderr, "af stdin write failed\n", maxChars),
          timedOut,
        });
        return;
      }
      resolve({ code, stdout: cleanStdout, stderr: cleanStderr, timedOut });
    };

    try {
      child = spawn(exe, call.argv, {
        cwd: call.cwd,
        env,
        stdio: [call.stdin === undefined ? "ignore" : "pipe", "pipe", "pipe"],
      });
    } catch (error) {
      stderr = scrub(error instanceof Error ? error.message : String(error));
      finish(1);
      return;
    }

    call.signal?.addEventListener("abort", onAbort, { once: true });

    deadlineTimer = setTimeout(() => {
      if (settled || childExited || !child) return;
      if (child.exitCode !== null || child.signalCode !== null) return;
      timedOut = true;
      sendSignal(child, "SIGTERM");
      scheduleKill();
    }, timeoutMs);
    deadlineTimer.unref?.();

    child.stdout?.setEncoding("utf8").on("data", (chunk: string) => {
      stdout = appendBounded(stdout, chunk, maxChars);
      armNormalDrain();
      if (!call.onLine) return;
      lineBuffer += chunk;
      const parts = lineBuffer.split(/\r?\n/);
      lineBuffer = parts.pop() ?? "";
      for (const line of parts) {
        safeEmitLine(call.onLine, scrub(line));
      }
    });

    child.stderr?.setEncoding("utf8").on("data", (chunk: string) => {
      stderr = appendBounded(stderr, chunk, maxChars);
      armNormalDrain();
    });

    child.on("error", (error) => {
      stderr = appendBounded(stderr, scrub(error.message), maxChars);
      finish(1);
    });

    child.on("exit", (exitCode, signal) => {
      childExited = true;
      if (deadlineTimer) {
        clearTimeout(deadlineTimer);
        deadlineTimer = undefined;
      }
      if (killTimer) {
        clearTimeout(killTimer);
        killTimer = undefined;
      }
      if (settled) return;
      const code = exitCode !== null ? exitCode : signalExitCode(signal);
      if (timedOut || aborted) {
        child?.stdout?.destroy();
        child?.stderr?.destroy();
        closeFallbackTimer = setTimeout(() => finish(code), CLOSE_DRAIN_FAST_MS);
        closeFallbackTimer.unref?.();
        return;
      }
      drainCode = code;
      drainStartedAt = Date.now();
      armNormalDrain();
    });

    child.on("close", (exitCode, signal) => {
      const code = exitCode !== null ? exitCode : signalExitCode(signal);
      finish(code);
    });

    if (call.stdin !== undefined) {
      child.stdin?.on("error", () => {
        stdinFailed = true;
      });
      child.stdin?.end(call.stdin, "utf8");
    }
  });
}

const seqByLogFile = new Map<string, number>();

function countExistingLines(logFile: string, onLogError: (error: unknown) => void): number {
  if (!existsSync(logFile)) return 0;
  try {
    return readFileSync(logFile, "utf8")
      .split(/\r?\n/)
      .filter((line) => line.length > 0).length;
  } catch (error) {
    onLogError(error);
    return 0;
  }
}

function peekNextSeq(logFile: string, onLogError: (error: unknown) => void): number {
  const key = resolvePath(logFile);
  const current = seqByLogFile.get(key) ?? countExistingLines(key, onLogError);
  return current + 1;
}

function commitSeq(logFile: string, seq: number): void {
  seqByLogFile.set(resolvePath(logFile), seq);
}

function validateExplicitStateRoot(value: string, sourceLabel: string): string {
  const trimmed = value.trim();
  if (!isAbsolute(trimmed)) {
    throw new AfToolsError(
      "state_root_resolution_failed",
      `${sourceLabel} must be an absolute path: ${trimmed}`,
      "Set AGENT_FLOW_STATE_ROOT to an absolute directory path.",
    );
  }
  return trimmed;
}

function isSecretStartRefusal(result: AfResult): boolean {
  if (result.code !== 2) return false;
  try {
    const refusal = JSON.parse(result.stdout) as { refused?: unknown } | null;
    return refusal?.refused === "secret_shaped";
  } catch {
    return false;
  }
}

export function createAfInvoker(opts: AfInvokerOptions = {}): AfInvoker {
  let cachedStateRootPromise: Promise<string> | undefined;
  let lastStateRootFailure: { at: number; error: unknown } | undefined;

  const currentEnv = (): NodeJS.ProcessEnv => opts.env ?? process.env;
  const currentPlatform = (): NodeJS.Platform => opts.platform ?? process.platform;
  const currentCheckApplied = (): (() => boolean) =>
    opts.isLoginShellApplied ?? isLoginShellPathApplied;
  const currentHome = (): string => opts.home ?? resolveHome(undefined, currentEnv());
  const currentUserHome = (env: NodeJS.ProcessEnv): string =>
    opts.userHome ?? env.HOME ?? homedir();
  const killGraceMs = opts.killGraceMs ?? DEFAULT_KILL_GRACE_MS;
  const stateRootCooldownMs = opts.stateRootRetryCooldownMs ?? DEFAULT_STATE_ROOT_COOLDOWN_MS;
  const maxStreamingOutputBytes = opts.maxStreamingOutputBytes ?? DEFAULT_STREAMING_OUTPUT_BYTES;
  const reportLogError = (error: unknown): void => {
    try {
      if (opts.onLogError) {
        opts.onLogError(error);
        return;
      }
      console.error(
        `af-calls.jsonl write failed: ${error instanceof Error ? error.message : String(error)}`,
      );
    } catch {
      return;
    }
  };

  const resolveStateRoot = async (): Promise<string> => {
    const env = currentEnv();
    const platform = currentPlatform();
    assertLoginShellPathApplied(platform, currentCheckApplied());

    const explicitEnvRoot = env.AGENT_FLOW_STATE_ROOT?.trim();
    if (explicitEnvRoot) {
      return validateExplicitStateRoot(explicitEnvRoot, "AGENT_FLOW_STATE_ROOT");
    }

    const configuredRoot = opts.stateRoot?.trim();
    if (configuredRoot) {
      return validateExplicitStateRoot(configuredRoot, "stateRoot");
    }

    if (
      lastStateRootFailure &&
      stateRootCooldownMs > 0 &&
      Date.now() - lastStateRootFailure.at < stateRootCooldownMs
    ) {
      throw lastStateRootFailure.error;
    }

    if (!cachedStateRootPromise) {
      cachedStateRootPromise = resolveStateRootFromLoginShell(env, currentUserHome(env), {
        bootstrapAfPath: opts.bootstrapAfPath,
        stateRootCommand: opts.stateRootCommand,
        timeoutMs: opts.stateRootTimeoutMs ?? DEFAULT_STATE_ROOT_TIMEOUT_MS,
        killGraceMs,
      })
        .then((resolved) => {
          lastStateRootFailure = undefined;
          return resolved;
        })
        .catch((error: unknown) => {
          cachedStateRootPromise = undefined;
          lastStateRootFailure = { at: Date.now(), error };
          throw error;
        });
    }
    return cachedStateRootPromise;
  };

  const appendCallRecord = (call: AfCall, exe: string, result: AfResult): void => {
    const home = currentHome();
    const logPath = join(home, "af-calls.jsonl");
    try {
      mkdirSync(dirname(logPath), { recursive: true });
      const seq = peekNextSeq(logPath, reportLogError);
      const rawArgv =
        resolveAfVerb(call.argv) === "start" && isSecretStartRefusal(result)
          ? ["start", "[redacted]"]
          : [...call.argv];
      const argv = opts.publishCredential
        ? rawArgv.map((arg) => opts.publishCredential?.redact(arg) ?? arg)
        : rawArgv;
      const entry = {
        seq,
        kind: call.kind,
        argv,
        exe,
        code: result.code,
        human: call.human === true,
      };
      appendFileSync(logPath, `${JSON.stringify(entry)}\n`, "utf8");
      commitSeq(logPath, seq);
    } catch (error) {
      reportLogError(error);
    }
  };

  const invokeAf = async (call: AfCall): Promise<AfResult> => {
    const env = currentEnv();
    const platform = currentPlatform();
    const checkApplied = currentCheckApplied();

    assertLoginShellPathApplied(platform, checkApplied);
    const timeoutMs = defaultTimeoutMs(call);
    if (call.signal?.aborted) {
      return {
        code: signalExitCode("SIGTERM"),
        stdout: "",
        stderr: "Aborted",
        timedOut: false,
      };
    }

    const stateRootRace = await raceWithAbort(resolveStateRoot(), call.signal);
    if (stateRootRace.aborted) {
      return {
        code: signalExitCode("SIGTERM"),
        stdout: "",
        stderr: "Aborted",
        timedOut: false,
      };
    }

    const stateRoot = stateRootRace.value;
    const exe = resolveLockedAfPath(stateRoot, {
      platform,
      isLoginShellApplied: checkApplied,
    });
    const childEnv = buildChildEnv(
      env,
      stateRoot,
      call.human === true,
      opts.publishCredential,
      isPublishAfCall(call),
    );
    const result = await spawnAfProcess(
      exe,
      call,
      childEnv,
      timeoutMs,
      killGraceMs,
      maxStreamingOutputBytes,
      opts.publishCredential ? (text) => opts.publishCredential?.redact(text) ?? text : undefined,
    );
    appendCallRecord(call, exe, result);
    return result;
  };

  return {
    af: invokeAf,
    resolveStateRoot,
  };
}

export interface AfBootstrapCall {
  executable: string;
  argv: readonly string[];
  cwd?: string;
  env?: NodeJS.ProcessEnv;
  timeoutMs?: number;
  killGraceMs?: number;
}

export interface AfBootstrapStateRootOptions {
  executable: string;
  env?: NodeJS.ProcessEnv;
  platform?: NodeJS.Platform;
  userHome?: string;
  timeoutMs?: number;
  killGraceMs?: number;
}

export async function resolveAfBootstrapStateRoot(
  opts: AfBootstrapStateRootOptions,
): Promise<string> {
  const executable = opts.executable.trim();
  if (!executable || !isAbsolute(executable)) {
    throw new AfToolsError(
      "af_not_executable",
      `Bootstrap af executable must be an absolute path: ${opts.executable}`,
      "Pass an absolute path to the bundled or installed af executable.",
    );
  }
  const env = opts.env ?? process.env;
  const explicitEnvRoot = env.AGENT_FLOW_STATE_ROOT?.trim();
  if (explicitEnvRoot) {
    return validateExplicitStateRoot(explicitEnvRoot, "AGENT_FLOW_STATE_ROOT");
  }
  const platform = opts.platform ?? process.platform;
  const userHome = opts.userHome ?? env.HOME ?? homedir();
  const timeoutMs = opts.timeoutMs ?? DEFAULT_STATE_ROOT_TIMEOUT_MS;
  const killGraceMs = opts.killGraceMs ?? DEFAULT_KILL_GRACE_MS;

  if (platform === "win32" || env.CODEDEN_LOGIN_SHELL === "0") {
    const res = await runAfBootstrap({
      executable,
      argv: ["state-root"],
      cwd: userHome,
      env,
      timeoutMs,
      killGraceMs,
    });
    if (res.timedOut || res.code !== 0) {
      throw new AfToolsError(
        "state_root_resolution_failed",
        `Bundled state-root check failed (${res.code}): ${res.stderr || res.stdout}`.trim(),
        "Ensure `af state-root` returns valid JSON or set AGENT_FLOW_STATE_ROOT.",
      );
    }
    const parsed = parseStateRootPayload(res.stdout);
    if (!parsed) {
      throw new AfToolsError(
        "state_root_resolution_failed",
        `Invalid state-root output: ${res.stdout.trim()}`,
        "Ensure `af state-root` returns valid JSON or set AGENT_FLOW_STATE_ROOT.",
      );
    }
    return parsed;
  }

  return resolveStateRootFromLoginShell(env, userHome, {
    bootstrapAfPath: executable,
    timeoutMs,
    killGraceMs,
  });
}

export async function runAfBootstrap(call: AfBootstrapCall): Promise<AfResult> {
  const executable = call.executable.trim();
  if (!executable || !isAbsolute(executable)) {
    throw new AfToolsError(
      "af_not_executable",
      `Bootstrap af executable must be an absolute path: ${call.executable}`,
      "Pass an absolute path to the bundled or installed af executable.",
    );
  }
  const childEnv: NodeJS.ProcessEnv = { ...(call.env ?? process.env) };
  delete childEnv.AF_HUMAN_SURFACE;
  const argv = [...call.argv];
  const timeoutMs = defaultTimeoutMs({
    kind: "read",
    argv,
    timeoutMs: call.timeoutMs ?? DEFAULT_STATE_ROOT_TIMEOUT_MS,
  });
  return spawnAfProcess(
    executable,
    {
      argv,
      cwd: call.cwd ?? dirname(executable),
      kind: "read",
      timeoutMs,
    },
    childEnv,
    timeoutMs,
    call.killGraceMs ?? DEFAULT_KILL_GRACE_MS,
    DEFAULT_STREAMING_OUTPUT_BYTES,
  );
}

export async function checkAfStartup(opts: AfInvokerOptions = {}): Promise<AfStartupCheckResult> {
  const invoker = createAfInvoker(opts);
  const platform = opts.platform ?? process.platform;
  const checkApplied = opts.isLoginShellApplied ?? isLoginShellPathApplied;
  try {
    const stateRoot = await invoker.resolveStateRoot();
    const tools = readToolsLock(stateRoot, {
      platform,
      isLoginShellApplied: checkApplied,
    });
    return { ok: true, stateRoot, tools };
  } catch (error) {
    if (error instanceof AfToolsError) {
      return { ok: false, error };
    }
    return {
      ok: false,
      error: new AfToolsError(
        "config_error",
        error instanceof Error ? error.message : String(error),
        "Run `af doctor` and `af tools resolve` to inspect af configuration.",
      ),
    };
  }
}

let defaultHomeOverride: string | undefined;
let cachedDefaultInvoker: { key: string; invoker: AfInvoker } | undefined;

export function setDefaultAfHome(home: string | undefined): void {
  defaultHomeOverride = home?.trim() ? resolvePath(home) : undefined;
  cachedDefaultInvoker = undefined;
}

function defaultInvokerKey(): string {
  return [
    defaultHomeOverride ?? "",
    process.env.CODEDEN_HOME ?? "",
    process.env.AGENT_FLOW_STATE_ROOT ?? "",
    process.env.HOME ?? "",
    process.env.SHELL ?? "",
    process.platform,
  ].join("\0");
}

function getDefaultInvoker(): AfInvoker {
  const key = defaultInvokerKey();
  if (!cachedDefaultInvoker || cachedDefaultInvoker.key !== key) {
    cachedDefaultInvoker = {
      key,
      invoker: createAfInvoker(defaultHomeOverride ? { home: defaultHomeOverride } : {}),
    };
  }
  return cachedDefaultInvoker.invoker;
}

export function resetDefaultAfInvoker(): void {
  defaultHomeOverride = undefined;
  cachedDefaultInvoker = undefined;
  seqByLogFile.clear();
}

export function af(call: AfCall): Promise<AfResult> {
  return getDefaultInvoker().af(call);
}

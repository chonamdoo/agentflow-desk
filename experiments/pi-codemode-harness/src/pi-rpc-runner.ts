import { spawn, type ChildProcess } from "node:child_process";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Readable } from "node:stream";
import { StringDecoder } from "node:string_decoder";
import { assertLoopbackHttpUrl } from "./desk-ro-client.ts";
import {
  ALLOWED_PI_EXPERIMENT_TOOLS,
  CODEMODE_TOOL_NAME,
  READONLY_CODEMODE_SENTINEL,
  isAllowedExperimentToolName,
} from "./readonly-extension.ts";

/** Environment gate variable that must equal `"1"` before spawning Pi RPC. */
export const EXPERIMENT_ENV_GATE = "AFDESK_EXPERIMENT_PI";

/** Strict allowlist of outbound RPC commands permitted by {@link PiRpcRunner}. */
export const ALLOWED_RPC_COMMANDS = [
  "prompt",
  "get_state",
  "get_session_stats",
  "abort",
] as const;

/** Union of allowlisted outbound RPC command types. */
export type AllowedRpcCommandType = (typeof ALLOWED_RPC_COMMANDS)[number];

/** Outbound RPC command payload accepted by the allowlist validator. */
export type AllowedRpcCommand =
  | { id?: string; type: "prompt"; message: string }
  | { id?: string; type: "get_state" }
  | { id?: string; type: "get_session_stats" }
  | { id?: string; type: "abort" };

/** Token accounting fields reported by Pi's `get_session_stats` command. */
export interface PiSessionTokenStats {
  input: number;
  output: number;
  cacheRead: number | null;
  cacheWrite: number | null;
}

/** Normalized subset of Pi's `get_session_stats` response. */
export interface PiSessionStats {
  assistantMessages: number;
  tokens: PiSessionTokenStats;
}

/** Nested codemode call record extracted from `details.calls` (`<toolCallId>/<n>`). */
export interface PiReportedNestedCall {
  id: string;
  name: string;
  status?: string;
  durationMs?: number;
  error?: string;
}

/** Parameters for building an explicit minimal child process environment. */
export interface MinimalChildEnvOptions {
  tmpDir: string;
  afdeskRoUrl: string;
  afdeskRoToken: string;
  path?: string;
  providerApiKeyEnvVar?: string;
  providerApiKeyValue?: string;
  parentEnv?: Readonly<Record<string, string | undefined>>;
}

/** Parameters for building controlled Pi RPC spawn arguments. */
export interface PiRpcSpawnArgsOptions {
  agentDir: string;
  extensionPath: string;
  provider?: string;
  model?: string;
}

/** Options for running a controlled single-turn Pi RPC experiment. */
export interface PiRpcRunOptions {
  prompt: string;
  afdeskRoUrl: string;
  afdeskRoToken: string;
  extensionPath: string;
  command?: string;
  commandPrefixArgs?: readonly string[];
  provider?: string;
  model?: string;
  providerApiKeyEnvVar?: string;
  providerApiKeyValue?: string;
  cwd?: string;
  timeoutMs?: number;
  shutdownTimeoutMs?: number;
  parentEnv?: Readonly<Record<string, string | undefined>>;
}

/** Structured result returned after a controlled Pi RPC run completes. */
export interface PiRpcRunResult {
  assistantText: string;
  activeTools: string[];
  reportedNestedCalls: PiReportedNestedCall[];
  subtoolCallsReported: number;
  stats: PiSessionStats;
  ttftMs: number;
  totalMs: number;
  exitCode: number | null;
  stderr: string;
}

/** Error raised when `get_state` reports any tool outside the 5-tool allowlist. */
export class DisallowedActiveToolsError extends Error {
  readonly disallowedTools: readonly string[];

  constructor(disallowedTools: readonly string[]) {
    super(
      `Disallowed active tools reported by get_state: ${disallowedTools.join(", ")} (allowed: ${ALLOWED_PI_EXPERIMENT_TOOLS.join(", ")})`,
    );
    this.name = "DisallowedActiveToolsError";
    this.disallowedTools = disallowedTools;
  }
}

const ALLOWED_RPC_COMMAND_SET: ReadonlySet<string> = new Set(ALLOWED_RPC_COMMANDS);
const PROVIDER_API_KEY_ENV_VAR_PATTERN = /^[A-Z][A-Z0-9_]*_API_KEY$/;
const NESTED_CALL_ID_PATTERN = /^[^/\s]+\/\d+$/;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Serializes a JSON value as a single strict LF-terminated JSONL record. */
export function serializeJsonLine(value: unknown): string {
  return `${JSON.stringify(value)}\n`;
}

/** Attaches an LF-only byte-stream JSONL reader that does not split on `U+2028` or `U+2029`. */
export function attachStrictLfJsonlReader(
  stream: Readable,
  onLine: (line: string) => void,
): () => void {
  const decoder = new StringDecoder("utf8");
  let buffer = "";

  const emitLine = (rawLine: string) => {
    const normalized = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine;
    if (normalized.length > 0) {
      onLine(normalized);
    }
  };

  const onData = (chunk: string | Buffer) => {
    const text = typeof chunk === "string" ? chunk : decoder.write(chunk);
    let start = 0;
    for (
      let newlineIndex = text.indexOf("\n");
      newlineIndex !== -1;
      newlineIndex = text.indexOf("\n", start)
    ) {
      const line = buffer + text.slice(start, newlineIndex);
      buffer = "";
      start = newlineIndex + 1;
      emitLine(line);
    }
    buffer += text.slice(start);
  };

  const onEnd = () => {
    const remaining = buffer + decoder.end();
    buffer = "";
    if (remaining.length > 0) {
      emitLine(remaining);
    }
  };

  stream.on("data", onData);
  stream.on("end", onEnd);

  return () => {
    stream.off("data", onData);
    stream.off("end", onEnd);
  };
}

/** Verifies that `AFDESK_EXPERIMENT_PI=1` is explicitly enabled before spawning Pi RPC. */
export function assertExperimentGateEnabled(
  env: Readonly<Record<string, string | undefined>> = process.env,
): void {
  if (env[EXPERIMENT_ENV_GATE] !== "1") {
    throw new Error(
      `Refusing to launch Pi RPC experiment without ${EXPERIMENT_ENV_GATE}=1`,
    );
  }
}

/** Enforces the strict outbound RPC command allowlist (`prompt`, `get_state`, `get_session_stats`, `abort`). */
export function assertAllowedRpcCommand(
  command: { type: string },
): asserts command is AllowedRpcCommand {
  if (!ALLOWED_RPC_COMMAND_SET.has(command.type)) {
    throw new Error(
      `Disallowed outbound RPC command '${command.type}' (allowed: ${ALLOWED_RPC_COMMANDS.join(", ")})`,
    );
  }
}

/** Builds an explicit minimal child environment containing only allowlisted variables. */
export function buildMinimalChildEnv(options: MinimalChildEnvOptions): Record<string, string> {
  const validatedUrl = assertLoopbackHttpUrl(options.afdeskRoUrl);
  if (typeof options.afdeskRoToken !== "string" || options.afdeskRoToken.trim().length === 0) {
    throw new Error("afdeskRoToken must be a non-empty string");
  }
  if (typeof options.tmpDir !== "string" || options.tmpDir.trim().length === 0) {
    throw new Error("tmpDir must be a non-empty path");
  }

  const parentEnv = options.parentEnv ?? process.env;
  const childEnv: Record<string, string> = {
    PATH: options.path ?? parentEnv.PATH ?? "/usr/bin:/bin",
    TMPDIR: options.tmpDir,
    AFDESK_RO_URL: validatedUrl.toString(),
    AFDESK_RO_TOKEN: options.afdeskRoToken,
  };

  if (options.providerApiKeyEnvVar !== undefined) {
    const keyName = options.providerApiKeyEnvVar;
    if (!PROVIDER_API_KEY_ENV_VAR_PATTERN.test(keyName)) {
      throw new Error(
        `Invalid providerApiKeyEnvVar name '${keyName}': must match /^[A-Z][A-Z0-9_]*_API_KEY$/`,
      );
    }
    if (keyName in childEnv) {
      throw new Error(`providerApiKeyEnvVar must not override reserved variable: ${keyName}`);
    }
    const keyValue = options.providerApiKeyValue ?? parentEnv[keyName];
    if (typeof keyValue === "string" && keyValue.length > 0) {
      childEnv[keyName] = keyValue;
    }
  }

  return childEnv;
}

/** Constructs the controlled Pi RPC CLI arguments with explicit tool allowlist, required hardened `--extension`, and ephemeral `--agent-dir`. */
export function buildPiRpcSpawnArgs(options: PiRpcSpawnArgsOptions): string[] {
  const extensionPath =
    typeof options.extensionPath === "string" ? options.extensionPath.trim() : "";
  if (extensionPath.length === 0) {
    throw new Error(
      "extensionPath is required so Pi always loads the hardened read-only Desk extension",
    );
  }
  const args = [
    "--mode",
    "rpc",
    "--no-session",
    "--no-mcp",
    "--no-skills",
    "--no-tools",
    "--tools",
    ALLOWED_PI_EXPERIMENT_TOOLS.join(","),
    "--agent-dir",
    options.agentDir,
    "--extension",
    extensionPath,
  ];
  if (options.provider) {
    args.push("--provider", options.provider);
  }
  if (options.model) {
    args.push("--model", options.model);
  }
  return args;
}

function objectHasHardenedSentinel(candidate: unknown): boolean {
  if (!isRecord(candidate)) {
    return false;
  }
  const label = typeof candidate.label === "string" ? candidate.label : "";
  const description = typeof candidate.description === "string" ? candidate.description : "";
  return (
    label.includes(READONLY_CODEMODE_SENTINEL) ||
    description.includes(READONLY_CODEMODE_SENTINEL)
  );
}

function resolveUniqueHardenedCodemodeMetadata(
  entry: unknown,
  stateData: Record<string, unknown>,
): boolean {
  if (Array.isArray(stateData.tools)) {
    const matchingToolObjects = stateData.tools.filter(
      (toolEntry) => isRecord(toolEntry) && toolEntry.name === CODEMODE_TOOL_NAME,
    );
    if (matchingToolObjects.length > 1) {
      throw new DisallowedActiveToolsError([
        `${CODEMODE_TOOL_NAME} (duplicate tool entries in get_state.tools)`,
      ]);
    }
    if (matchingToolObjects.length === 1 && !objectHasHardenedSentinel(matchingToolObjects[0])) {
      return false;
    }
  }
  if (isRecord(entry)) {
    return objectHasHardenedSentinel(entry);
  }
  if (Array.isArray(stateData.tools)) {
    const matching = stateData.tools.find(
      (toolEntry) => isRecord(toolEntry) && toolEntry.name === CODEMODE_TOOL_NAME,
    );
    if (matching !== undefined) {
      return objectHasHardenedSentinel(matching);
    }
  }
  if (isRecord(stateData.toolMetadata)) {
    return objectHasHardenedSentinel(stateData.toolMetadata[CODEMODE_TOOL_NAME]);
  }
  return false;
}

/** Validates that `get_state` reports active tools strictly within the 5-tool allowlist, rejects duplicate `codemode` entries, and verifies the hardened read-only sentinel on `codemode`. */
export function assertAllowedActiveTools(stateData: unknown): string[] {
  if (!isRecord(stateData)) {
    throw new Error("get_state response data must be an object");
  }
  const rawTools = Array.isArray(stateData.activeTools)
    ? stateData.activeTools
    : Array.isArray(stateData.tools)
      ? stateData.tools
      : null;
  if (rawTools === null) {
    throw new Error("get_state response missing activeTools array");
  }
  const activeTools: string[] = [];
  const disallowed: string[] = [];
  const codemodeEntries: unknown[] = [];
  for (const entry of rawTools) {
    const name =
      typeof entry === "string"
        ? entry
        : isRecord(entry) && typeof entry.name === "string"
          ? entry.name
          : null;
    if (name === null) {
      throw new Error("get_state activeTools contains a non-string tool entry");
    }
    activeTools.push(name);
    if (!isAllowedExperimentToolName(name)) {
      disallowed.push(name);
    }
    if (name === CODEMODE_TOOL_NAME) {
      codemodeEntries.push(entry);
    }
  }
  if (disallowed.length > 0) {
    throw new DisallowedActiveToolsError(disallowed);
  }
  if (codemodeEntries.length > 1) {
    throw new DisallowedActiveToolsError([
      `${CODEMODE_TOOL_NAME} (duplicate activeTools entry)`,
    ]);
  }
  if (codemodeEntries.length === 1) {
    if (!resolveUniqueHardenedCodemodeMetadata(codemodeEntries[0], stateData)) {
      throw new DisallowedActiveToolsError([
        `${CODEMODE_TOOL_NAME} (missing hardened sentinel ${READONLY_CODEMODE_SENTINEL})`,
      ]);
    }
  }
  return activeTools;
}

/** Extracts `<toolCallId>/<n>` nested subtool call records from codemode `details.calls`. */
export function extractCodemodeNestedCalls(details: unknown): PiReportedNestedCall[] {
  if (!isRecord(details) || !Array.isArray(details.calls)) {
    return [];
  }
  const extracted: PiReportedNestedCall[] = [];
  for (const entry of details.calls) {
    if (!isRecord(entry)) {
      continue;
    }
    if (
      typeof entry.id === "string" &&
      NESTED_CALL_ID_PATTERN.test(entry.id) &&
      typeof entry.name === "string"
    ) {
      extracted.push({
        id: entry.id,
        name: entry.name,
        status: typeof entry.status === "string" ? entry.status : undefined,
        durationMs: typeof entry.durationMs === "number" ? entry.durationMs : undefined,
        error: typeof entry.error === "string" ? entry.error : undefined,
      });
    }
  }
  return extracted;
}

function parseSessionStats(rawData: unknown): PiSessionStats {
  if (!isRecord(rawData)) {
    throw new Error("get_session_stats response data must be an object");
  }
  const tokensRaw = isRecord(rawData.tokens) ? rawData.tokens : {};
  const assistantMessages =
    typeof rawData.assistantMessages === "number" ? rawData.assistantMessages : 0;
  const input = typeof tokensRaw.input === "number" ? tokensRaw.input : 0;
  const output = typeof tokensRaw.output === "number" ? tokensRaw.output : 0;
  const cacheRead =
    typeof tokensRaw.cacheRead === "number"
      ? tokensRaw.cacheRead
      : tokensRaw.cacheRead === null
        ? null
        : null;
  const cacheWrite =
    typeof tokensRaw.cacheWrite === "number"
      ? tokensRaw.cacheWrite
      : tokensRaw.cacheWrite === null
        ? null
        : null;

  return {
    assistantMessages,
    tokens: {
      input,
      output,
      cacheRead,
      cacheWrite,
    },
  };
}

interface PendingRpcRequest {
  command: AllowedRpcCommandType;
  resolve: (data: unknown) => void;
  reject: (err: Error) => void;
  cleanup?: () => void;
}

/** Active RPC session enforcing the outbound command allowlist, strict JSONL framing, and per-command cancellation. */
export class PiRpcSession {
  private readonly child: ChildProcess;
  private readonly stopReader: () => void;
  private readonly pending = new Map<string, PendingRpcRequest>();
  private readonly eventListeners = new Set<(record: Record<string, unknown>) => void>();
  private readonly errorListeners = new Set<(err: Error) => void>();
  private nextRequestId = 1;
  private stderrText = "";
  private terminalError: Error | null = null;
  private exitCodeValue: number | null = null;
  private exited = false;
  private readonly exitPromise: Promise<number | null>;

  constructor(child: ChildProcess) {
    if (!child.stdin || !child.stdout) {
      throw new Error("Pi RPC child process must expose piped stdin and stdout");
    }
    this.child = child;
    this.exitPromise = new Promise((resolve) => {
      child.once("exit", (code, signal) => {
        this.exited = true;
        this.exitCodeValue = code;
        const exitErr = new Error(
          `Pi RPC process exited unexpectedly (code=${String(code)}, signal=${String(signal)}): ${this.stderrText}`,
        );
        this.failSession(exitErr);
        resolve(code);
      });
      child.once("error", (err) => {
        this.exited = true;
        this.failSession(err);
        resolve(null);
      });
    });

    child.stderr?.on("data", (chunk: Buffer | string) => {
      this.stderrText += typeof chunk === "string" ? chunk : chunk.toString("utf8");
    });

    this.stopReader = attachStrictLfJsonlReader(child.stdout, (line) => {
      this.handleStdoutLine(line);
    });
  }

  /** Subscribes to non-response JSONL session events emitted by the Pi RPC process. */
  onEvent(listener: (record: Record<string, unknown>) => void): () => void {
    this.eventListeners.add(listener);
    return () => {
      this.eventListeners.delete(listener);
    };
  }

  /** Subscribes to fatal protocol or process-exit errors on this RPC session. */
  onError(listener: (err: Error) => void): () => void {
    this.errorListeners.add(listener);
    return () => {
      this.errorListeners.delete(listener);
    };
  }

  /** Sends an allowlisted outbound RPC command and awaits its correlated response, honoring an optional `AbortSignal`. */
  async sendCommand(
    command: { type: string; [key: string]: unknown },
    signal?: AbortSignal,
  ): Promise<unknown> {
    assertAllowedRpcCommand(command);
    if (this.terminalError !== null) {
      throw this.terminalError;
    }
    if (this.exited) {
      throw new Error("Pi RPC process has already exited");
    }
    if (signal?.aborted) {
      const reason = signal.reason;
      throw reason instanceof Error
        ? reason
        : new Error(`Pi RPC command '${command.type}' aborted`);
    }
    const id = `rpc-${this.nextRequestId++}`;
    const payload = { ...command, id };
    return new Promise((resolve, reject) => {
      const onAbort = () => {
        const entry = this.pending.get(id);
        if (!entry) {
          return;
        }
        this.pending.delete(id);
        entry.cleanup?.();
        const reason = signal?.reason;
        reject(
          reason instanceof Error
            ? reason
            : new Error(`Pi RPC command '${command.type}' timed out or aborted`),
        );
      };
      const cleanup = () => {
        signal?.removeEventListener("abort", onAbort);
      };
      signal?.addEventListener("abort", onAbort, { once: true });
      this.pending.set(id, {
        command: command.type,
        resolve: (data) => {
          cleanup();
          resolve(data);
        },
        reject: (err) => {
          cleanup();
          reject(err);
        },
        cleanup,
      });
      this.child.stdin?.write(serializeJsonLine(payload), (err) => {
        if (err) {
          const entry = this.pending.get(id);
          if (entry) {
            this.pending.delete(id);
            entry.cleanup?.();
          }
          reject(err);
        }
      });
    });
  }

  /** Closes stdin EOF for orderly shutdown and falls back to SIGTERM/SIGKILL if the child does not exit in time. */
  async close(shutdownTimeoutMs = 3_000): Promise<number | null> {
    if (!this.exited && this.child.stdin && !this.child.stdin.writableEnded) {
      this.child.stdin.end();
    }
    if (this.exited) {
      this.stopReader();
      return this.exitCodeValue;
    }
    const timer = setTimeout(() => {
      if (!this.exited) {
        this.child.kill("SIGTERM");
      }
    }, shutdownTimeoutMs);
    const hardKillTimer = setTimeout(() => {
      if (!this.exited) {
        this.child.kill("SIGKILL");
      }
    }, shutdownTimeoutMs * 2);
    try {
      return await this.exitPromise;
    } finally {
      clearTimeout(timer);
      clearTimeout(hardKillTimer);
      this.stopReader();
    }
  }

  /** Returns accumulated diagnostic stderr text from the child process. */
  get stderr(): string {
    return this.stderrText;
  }

  private failSession(err: Error): void {
    if (this.terminalError === null) {
      this.terminalError = err;
    }
    for (const req of this.pending.values()) {
      req.reject(err);
    }
    this.pending.clear();
    for (const listener of this.errorListeners) {
      listener(err);
    }
  }

  private handleStdoutLine(line: string): void {
    let parsed: unknown;
    try {
      parsed = JSON.parse(line);
    } catch (err) {
      const detail = err instanceof Error ? err.message : String(err);
      this.failSession(
        new Error(`Malformed non-JSON stdout line from Pi RPC process: ${detail}`),
      );
      return;
    }
    if (!isRecord(parsed)) {
      this.failSession(new Error("Pi RPC stdout line must be a JSON object"));
      return;
    }
    if (parsed.type === "response" && typeof parsed.id === "string") {
      const pending = this.pending.get(parsed.id);
      if (!pending) {
        return;
      }
      this.pending.delete(parsed.id);
      if (parsed.success === true) {
        pending.resolve(parsed.data);
      } else {
        const message =
          typeof parsed.error === "string" ? parsed.error : `RPC command ${pending.command} failed`;
        pending.reject(new Error(message));
      }
      return;
    }
    for (const listener of this.eventListeners) {
      listener(parsed);
    }
  }
}

/** Controlled launcher for Pi RPC experiments enforcing env gating, isolation, command allowlist, and pre-prompt tool checks. */
export class PiRpcRunner {
  /** Launches an isolated Pi RPC child process, verifies allowed tools, runs one prompt, collects stats, and cleans up all temp directories. */
  async run(options: PiRpcRunOptions): Promise<PiRpcRunResult> {
    const parentEnv = options.parentEnv ?? process.env;
    assertExperimentGateEnabled(parentEnv);

    const agentDir = await mkdtemp(join(tmpdir(), "afdesk-pi-agent-"));
    const ephemeralTmpDir = await mkdtemp(join(tmpdir(), "afdesk-pi-tmp-"));
    const rpcArgs = buildPiRpcSpawnArgs({
      agentDir,
      extensionPath: options.extensionPath,
      provider: options.provider,
      model: options.model,
    });
    const childEnv = buildMinimalChildEnv({
      tmpDir: ephemeralTmpDir,
      afdeskRoUrl: options.afdeskRoUrl,
      afdeskRoToken: options.afdeskRoToken,
      providerApiKeyEnvVar: options.providerApiKeyEnvVar,
      providerApiKeyValue: options.providerApiKeyValue,
      parentEnv,
    });
    const spawnCommand = options.command ?? "pi";
    const spawnArgs = [...(options.commandPrefixArgs ?? []), ...rpcArgs];
    const timeoutMs = options.timeoutMs ?? 30_000;
    const shutdownTimeoutMs = options.shutdownTimeoutMs ?? 3_000;

    let session: PiRpcSession | null = null;
    const deadlineController = new AbortController();
    const deadlineTimer = setTimeout(() => {
      deadlineController.abort(new Error(`Pi RPC session timed out after ${timeoutMs}ms`));
    }, timeoutMs);

    try {
      const child = spawn(spawnCommand, spawnArgs, {
        cwd: options.cwd ?? agentDir,
        env: childEnv,
        stdio: ["pipe", "pipe", "pipe"],
      });
      session = new PiRpcSession(child);

      const stateData = await session.sendCommand(
        { type: "get_state" },
        deadlineController.signal,
      );
      let activeTools: string[];
      try {
        activeTools = assertAllowedActiveTools(stateData);
      } catch (err) {
        const abortSignal = AbortSignal.timeout(Math.min(shutdownTimeoutMs, 1_000));
        try {
          await session.sendCommand({ type: "abort" }, abortSignal);
        } catch {
          child.kill("SIGTERM");
        }
        throw err;
      }

      const startedAt = Date.now();
      let firstTokenAt: number | null = null;
      const textChunks: string[] = [];
      const reportedNestedCalls: PiReportedNestedCall[] = [];
      const seenCallIds = new Set<string>();

      let settled = false;
      let resolveSettled: (() => void) | null = null;
      let rejectSettled: ((err: Error) => void) | null = null;
      const settledPromise = new Promise<void>((resolve, reject) => {
        resolveSettled = resolve;
        rejectSettled = reject;
      });
      settledPromise.catch(() => undefined);

      const unsubscribeEvent = session.onEvent((event) => {
        if (event.type === "message_update" && isRecord(event.assistantMessageEvent)) {
          const update = event.assistantMessageEvent;
          if (update.type === "text_delta" && typeof update.delta === "string") {
            if (firstTokenAt === null) {
              firstTokenAt = Date.now();
            }
            textChunks.push(update.delta);
          }
        } else if (event.type === "tool_execution_end") {
          const resultObj = isRecord(event.result) ? event.result : event;
          const nested = extractCodemodeNestedCalls(resultObj.details);
          for (const call of nested) {
            if (!seenCallIds.has(call.id)) {
              seenCallIds.add(call.id);
              reportedNestedCalls.push(call);
            }
          }
        } else if (event.type === "agent_settled") {
          settled = true;
          resolveSettled?.();
        }
      });

      const unsubscribeError = session.onError((err) => {
        if (!settled) {
          rejectSettled?.(err);
        }
      });

      const onDeadlineAbort = () => {
        if (!settled) {
          void session
            ?.sendCommand({ type: "abort" }, AbortSignal.timeout(500))
            .catch(() => undefined);
          const reason = deadlineController.signal.reason;
          rejectSettled?.(
            reason instanceof Error
              ? reason
              : new Error(`Pi RPC prompt timed out after ${timeoutMs}ms`),
          );
        }
      };
      deadlineController.signal.addEventListener("abort", onDeadlineAbort, { once: true });

      try {
        const promptData = await session.sendCommand(
          {
            type: "prompt",
            message: options.prompt,
          },
          deadlineController.signal,
        );
        const disposition = isRecord(promptData) ? promptData.disposition : undefined;
        if (disposition !== "handled" && !settled) {
          await settledPromise;
        }
      } finally {
        deadlineController.signal.removeEventListener("abort", onDeadlineAbort);
        unsubscribeEvent();
        unsubscribeError();
      }

      const totalMs = Date.now() - startedAt;
      const ttftMs = firstTokenAt !== null ? firstTokenAt - startedAt : totalMs;
      const statsData = await session.sendCommand(
        { type: "get_session_stats" },
        deadlineController.signal,
      );
      const stats = parseSessionStats(statsData);
      const exitCode = await session.close(shutdownTimeoutMs);

      return {
        assistantText: textChunks.join(""),
        activeTools,
        reportedNestedCalls,
        subtoolCallsReported: reportedNestedCalls.length,
        stats,
        ttftMs,
        totalMs,
        exitCode,
        stderr: session.stderr,
      };
    } finally {
      clearTimeout(deadlineTimer);
      if (session !== null) {
        await session.close(shutdownTimeoutMs).catch(() => undefined);
      }
      await Promise.all([
        rm(agentDir, { recursive: true, force: true }),
        rm(ephemeralTmpDir, { recursive: true, force: true }),
      ]);
    }
  }
}

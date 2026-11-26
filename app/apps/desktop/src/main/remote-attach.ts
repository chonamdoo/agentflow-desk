import { type ChildProcess, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { mkdir, readFile, rename, unlink, writeFile } from "node:fs/promises";
import { createServer } from "node:net";
import { join } from "node:path";
import { HealthResponse } from "@codeden/contracts";
import { z } from "zod";

export const DEFAULT_SSH_ATTACH_REMOTE_PORT = 4327;
export const SSH_ATTACH_COOKIE_NAME = "codeden_attach_4327";
export const SSH_SERVER_ALIVE_INTERVAL_SEC = 5;
export const SSH_SERVER_ALIVE_COUNT_MAX = 3;
export const REMOTE_HEARTBEAT_INTERVAL_MS = 5_000;
export const REMOTE_HEARTBEAT_MISS_THRESHOLD = 2;
const REMOTE_PARTITION_PREFIX = "remote-attach-";
const REMOTE_SETTINGS_FILENAME = "remote-attach.json";
const DEFAULT_ISSUE_TIMEOUT_MS = 15_000;
const DEFAULT_FORWARD_TIMEOUT_MS = 15_000;
const DEFAULT_HEALTH_TIMEOUT_MS = 4_000;
const HEALTH_POLL_INTERVAL_MS = 50;
const SSH_KILL_GRACE_MS = 1_500;

export type RemoteAttachErrorCode =
  | "invalid_destination"
  | "issue_failed"
  | "invalid_issue_payload"
  | "forward_failed"
  | "health_failed"
  | "instance_mismatch"
  | "version_mismatch"
  | "exchange_failed"
  | "session_blocked"
  | "ssh_exited"
  | "cancelled";

export class RemoteAttachError extends Error {
  readonly code: RemoteAttachErrorCode;

  constructor(code: RemoteAttachErrorCode, message: string, options?: { cause?: unknown }) {
    super(message, options);
    this.name = "RemoteAttachError";
    this.code = code;
  }
}

export interface RemoteAttachConfig {
  readonly destination: string;
  readonly identityFile?: string;
  readonly remotePort?: number;
  readonly sshBinary?: string;
  readonly deviceLabel?: string;
  readonly issueTimeoutMs?: number;
  readonly forwardTimeoutMs?: number;
  readonly healthTimeoutMs?: number;
  readonly heartbeatIntervalMs?: number;
  readonly heartbeatMissThreshold?: number;
}

export interface IssuedAttachCode {
  readonly code: string;
  readonly instanceId: string;
  readonly version: string;
  readonly expiresAt?: string;
}

export interface RemoteDisconnectInfo {
  readonly reason: "ssh_exit" | "heartbeat_timeout" | "instance_mismatch" | "manual";
  readonly exitCode: number | null;
  readonly signal: NodeJS.Signals | null;
  readonly lastSeenAt: string;
  readonly bannerText: string;
}

export interface RemoteAttachCookieDetails {
  readonly url: string;
  readonly name: string;
  readonly value: string;
  readonly httpOnly: boolean;
  readonly sameSite: "strict";
  readonly path: string;
}

export interface RemoteAttachSessionLike {
  readonly cookies: {
    set(details: RemoteAttachCookieDetails): Promise<void>;
    remove(url: string, name: string): Promise<void>;
  };
  clearStorageData(options?: { storages?: string[] }): Promise<void>;
  closeAllConnections?: () => Promise<void>;
  readonly webRequest: {
    onBeforeRequest(
      listener:
        | ((details: { url: string }, callback: (response: { cancel?: boolean }) => void) => void)
        | null,
    ): void;
    onBeforeSendHeaders(
      listener:
        | ((
            details: { url: string; requestHeaders: Record<string, string> },
            callback: (response: {
              cancel?: boolean;
              requestHeaders?: Record<string, string>;
            }) => void,
          ) => void)
        | null,
    ): void;
  };
}

export interface AttachRemoteServerOptions {
  readonly config: RemoteAttachConfig;
  readonly createSession?: (partition: string) => RemoteAttachSessionLike | null;
  readonly allocatePort?: () => Promise<number>;
  readonly fetchImpl?: typeof fetch;
  readonly spawnImpl?: typeof spawn;
  readonly onDisconnect?: (info: RemoteDisconnectInfo) => void;
  readonly log?: (message: string) => void;
  readonly signal?: AbortSignal;
}

export interface RemoteAttachConnection {
  readonly mode: "remote";
  readonly url: string;
  readonly localPort: number;
  readonly instanceId: string;
  readonly version: string;
  readonly sessionId: string;
  readonly partition: string;
  readonly gate: RemoteSessionGate;
  readonly sshPid: number | undefined;
  isDisconnected(): boolean;
  lastDisconnect(): RemoteDisconnectInfo | null;
  checkHeartbeat(): Promise<boolean>;
  close(): Promise<void>;
}

const IssuedAttachCodeSchema = z.object({
  code: z.string().min(1),
  instanceId: z.string().min(1),
  version: z.string().min(1),
  expiresAt: z.string().min(1).optional(),
});

const DeviceExchangeResponseSchema = z.object({
  sessionId: z.string().min(1),
  scope: z.literal("desktop:attach"),
  boundOrigin: z.string().min(1),
  expiresAt: z.string().min(1),
  instanceId: z.string().min(1),
  serverVersion: z.string().min(1),
});

const PersistedRemoteSettingsSchema = z.object({
  destination: z.string().min(1).max(256),
  identityFile: z.string().min(1).max(4096).optional(),
  remotePort: z.number().int().min(1).max(65535).optional(),
});

const VALID_SSH_DESTINATION_RE = /^[A-Za-z0-9._:@[\]-]+$/;

function validateSshDestination(raw: string): string {
  const destination = raw.trim();
  if (
    destination.length === 0 ||
    destination.startsWith("-") ||
    !VALID_SSH_DESTINATION_RE.test(destination)
  ) {
    throw new RemoteAttachError(
      "invalid_destination",
      `Invalid SSH destination "${destination.slice(0, 64)}".`,
    );
  }
  return destination;
}

export function isMemoryOnlyPartition(partition: string): boolean {
  return partition.length > 0 && !partition.startsWith("persist:");
}

export function createEphemeralRemotePartition(): string {
  return `${REMOTE_PARTITION_PREFIX}${randomUUID()}`;
}

function redactRemoteSecrets(
  text: string,
  secrets: readonly (string | null | undefined)[],
): string {
  let out = text.replace(
    new RegExp(`(${SSH_ATTACH_COOKIE_NAME}=)[^;\\s'"]+`, "gi"),
    "$1[redacted]",
  );
  for (const secret of secrets) {
    if (secret && secret.length > 0) {
      out = out.split(secret).join("[redacted]");
    }
  }
  return out;
}

export function formatDisconnectBanner(lastSeenAt: Date): string {
  const hh = String(lastSeenAt.getHours()).padStart(2, "0");
  const mm = String(lastSeenAt.getMinutes()).padStart(2, "0");
  const ss = String(lastSeenAt.getSeconds()).padStart(2, "0");
  return `연결 끊김 — ${hh}:${mm}:${ss} 기준`;
}

export function buildSshIssueArgs(
  config: Pick<RemoteAttachConfig, "destination" | "identityFile">,
): string[] {
  const destination = validateSshDestination(config.destination);
  const args = ["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10"];
  if (config.identityFile?.trim()) {
    args.push("-i", config.identityFile.trim(), "-o", "IdentitiesOnly=yes");
  }
  args.push(destination, "codeden", "session", "issue", "--scope", "desktop:attach", "--json");
  return args;
}

export function buildSshForwardArgs(
  config: Pick<RemoteAttachConfig, "destination" | "identityFile" | "remotePort">,
  localPort: number,
): string[] {
  const destination = validateSshDestination(config.destination);
  const remotePort = config.remotePort ?? DEFAULT_SSH_ATTACH_REMOTE_PORT;
  if (!Number.isInteger(localPort) || localPort < 1 || localPort > 65535) {
    throw new RemoteAttachError("forward_failed", `Invalid local forward port: ${localPort}`);
  }
  if (!Number.isInteger(remotePort) || remotePort < 1 || remotePort > 65535) {
    throw new RemoteAttachError("forward_failed", `Invalid remote attach port: ${remotePort}`);
  }
  const args = [
    "-N",
    "-o",
    "ExitOnForwardFailure=yes",
    "-o",
    `ServerAliveInterval=${SSH_SERVER_ALIVE_INTERVAL_SEC}`,
    "-o",
    `ServerAliveCountMax=${SSH_SERVER_ALIVE_COUNT_MAX}`,
    "-o",
    "BatchMode=yes",
  ];
  if (config.identityFile?.trim()) {
    args.push("-i", config.identityFile.trim(), "-o", "IdentitiesOnly=yes");
  }
  args.push("-L", `127.0.0.1:${localPort}:127.0.0.1:${remotePort}`, destination);
  return args;
}

function parseIssuedAttachCode(rawStdout: string): IssuedAttachCode {
  const trimmed = rawStdout.trim();
  if (!trimmed) {
    throw new RemoteAttachError(
      "invalid_issue_payload",
      "Forced-command SSH returned empty output.",
    );
  }
  let parsedJson: unknown;
  try {
    parsedJson = JSON.parse(trimmed);
  } catch {
    throw new RemoteAttachError(
      "invalid_issue_payload",
      "Forced-command SSH did not return valid JSON.",
    );
  }
  const validated = IssuedAttachCodeSchema.safeParse(parsedJson);
  if (!validated.success) {
    throw new RemoteAttachError(
      "invalid_issue_payload",
      "Forced-command SSH payload is missing required fields (code, instanceId, version).",
    );
  }
  return validated.data;
}

function extractAttachCookieValue(setCookieHeaders: readonly string[]): string | null {
  const prefix = `${SSH_ATTACH_COOKIE_NAME}=`;
  for (const header of setCookieHeaders) {
    const firstPart = header.split(";")[0]?.trim() ?? "";
    if (firstPart.startsWith(prefix)) {
      const value = firstPart.slice(prefix.length).trim();
      if (value.length > 0) return value;
    }
  }
  return null;
}

function getSetCookieHeaders(headers: Headers): string[] {
  const withList = headers as Headers & { getSetCookie?: () => string[] };
  if (typeof withList.getSetCookie === "function") {
    return withList.getSetCookie();
  }
  const single = headers.get("set-cookie");
  return single ? [single] : [];
}

async function allocateLoopbackPort(): Promise<number> {
  return new Promise<number>((resolve, reject) => {
    const server = createServer();
    server.unref();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      if (!address || typeof address === "string") {
        server.close(() => reject(new Error("Could not allocate an ephemeral loopback port")));
        return;
      }
      const { port } = address;
      server.close((err) => {
        if (err) reject(err);
        else resolve(port);
      });
    });
  });
}

export async function readRemoteAttachSettings(
  desktopDir: string,
): Promise<RemoteAttachConfig | null> {
  try {
    const raw = await readFile(join(desktopDir, REMOTE_SETTINGS_FILENAME), "utf8");
    const parsed = PersistedRemoteSettingsSchema.safeParse(JSON.parse(raw));
    if (!parsed.success) return null;
    validateSshDestination(parsed.data.destination);
    return parsed.data;
  } catch {
    return null;
  }
}

export async function writeRemoteAttachSettings(
  desktopDir: string,
  config: Pick<RemoteAttachConfig, "destination" | "identityFile" | "remotePort">,
): Promise<void> {
  const destination = validateSshDestination(config.destination);
  const payload = PersistedRemoteSettingsSchema.parse({
    destination,
    ...(config.identityFile?.trim() ? { identityFile: config.identityFile.trim() } : {}),
    ...(config.remotePort !== undefined ? { remotePort: config.remotePort } : {}),
  });
  await mkdir(desktopDir, { recursive: true });
  const targetFile = join(desktopDir, REMOTE_SETTINGS_FILENAME);
  const tmpFile = `${targetFile}.${process.pid}.${randomUUID()}.tmp`;
  try {
    await writeFile(tmpFile, `${JSON.stringify(payload, null, 2)}\n`, {
      encoding: "utf8",
      mode: 0o600,
    });
    await rename(tmpFile, targetFile);
  } catch (error) {
    await unlink(tmpFile).catch(() => {});
    throw error;
  }
}

function isAllowedTunnelUrl(rawUrl: string, pinnedOrigin: string): boolean {
  try {
    const parsed = new URL(rawUrl);
    const pinned = new URL(pinnedOrigin);
    const protocolAllowed =
      parsed.protocol === "http:" || parsed.protocol === "ws:" || parsed.protocol === "data:";
    if (!protocolAllowed) return false;
    if (parsed.protocol === "data:") return true;
    return parsed.hostname === pinned.hostname && parsed.port === pinned.port;
  } catch {
    return false;
  }
}

function stripSensitiveHeaders(headers: Record<string, string>): Record<string, string> {
  const cleaned: Record<string, string> = {};
  for (const [key, value] of Object.entries(headers)) {
    const lower = key.toLowerCase();
    if (lower === "cookie" || lower === "authorization") continue;
    cleaned[key] = value;
  }
  return cleaned;
}

/**
 * Memory-only session gate for a single SSH attach tunnel (§3.3).
 * Immediately revokes cookies and cancels all outbound requests when the SSH process exits.
 */
export class RemoteSessionGate {
  private readonly fetchImpl: typeof fetch;
  private readonly inFlight = new Set<AbortController>();
  private session: RemoteAttachSessionLike | null = null;
  private cookieValue: string | null = null;
  private revoked = false;

  constructor(
    readonly origin: string,
    opts: { readonly fetchImpl?: typeof fetch } = {},
  ) {
    this.fetchImpl = opts.fetchImpl ?? fetch;
  }

  get isBlocked(): boolean {
    return this.revoked;
  }

  get cookieHeader(): string | null {
    if (this.revoked || !this.cookieValue) return null;
    return `${SSH_ATTACH_COOKIE_NAME}=${this.cookieValue}`;
  }

  attachSession(session: RemoteAttachSessionLike): void {
    this.session = session;
    session.webRequest.onBeforeRequest((details, callback) => {
      if (this.revoked || !isAllowedTunnelUrl(details.url, this.origin)) {
        callback({ cancel: true });
        return;
      }
      callback({});
    });
    session.webRequest.onBeforeSendHeaders((details, callback) => {
      if (this.revoked || !isAllowedTunnelUrl(details.url, this.origin)) {
        callback({ cancel: true, requestHeaders: stripSensitiveHeaders(details.requestHeaders) });
        return;
      }
      callback({ requestHeaders: details.requestHeaders });
    });
  }

  async setCookie(token: string): Promise<void> {
    if (this.revoked) {
      throw new RemoteAttachError("session_blocked", "Remote attach session has been revoked.");
    }
    this.cookieValue = token;
    if (this.session) {
      await this.session.cookies.set({
        url: this.origin,
        name: SSH_ATTACH_COOKIE_NAME,
        value: token,
        httpOnly: true,
        sameSite: "strict",
        path: "/",
      });
    }
  }

  revoke(): void {
    const wasRevoked = this.revoked;
    this.revoked = true;
    this.cookieValue = null;
    for (const controller of this.inFlight) {
      controller.abort();
    }
    this.inFlight.clear();
    if (!wasRevoked && this.session) {
      const targetSession = this.session;
      void targetSession.cookies.remove(this.origin, SSH_ATTACH_COOKIE_NAME).catch(() => {});
      void targetSession
        .clearStorageData({ storages: ["cookies", "localstorage", "caches", "serviceworkers"] })
        .catch(() => {});
      void targetSession.closeAllConnections?.().catch(() => {});
    }
  }

  async fetch(pathOrUrl: string, init: RequestInit = {}): Promise<Response> {
    if (this.revoked) {
      throw new RemoteAttachError("session_blocked", "Remote attach session is closed.");
    }
    const targetUrl = new URL(pathOrUrl, this.origin);
    if (targetUrl.origin !== this.origin) {
      throw new RemoteAttachError(
        "session_blocked",
        `Refusing remote attach request outside pinned origin ${this.origin}.`,
      );
    }

    const controller = new AbortController();
    const externalSignal = init.signal;
    const onExternalAbort = () => controller.abort();
    if (externalSignal) {
      if (externalSignal.aborted) {
        throw new RemoteAttachError("cancelled", "Remote attach request was cancelled.");
      }
      externalSignal.addEventListener("abort", onExternalAbort, { once: true });
    }
    this.inFlight.add(controller);

    const headers = new Headers(init.headers);
    headers.set("origin", this.origin);
    const cookie = this.cookieHeader;
    if (cookie) {
      headers.set("cookie", cookie);
    } else {
      headers.delete("cookie");
    }

    let cleaned = false;
    const cleanup = () => {
      if (cleaned) return;
      cleaned = true;
      this.inFlight.delete(controller);
      externalSignal?.removeEventListener("abort", onExternalAbort);
    };

    try {
      if (this.revoked) {
        throw new RemoteAttachError("session_blocked", "Remote attach session is closed.");
      }
      const response = await this.fetchImpl(targetUrl.href, {
        ...init,
        headers,
        signal: controller.signal,
      });
      const body = response.body;
      if (!body || typeof body.getReader !== "function") {
        cleanup();
        return response;
      }
      const reader = body.getReader();
      const wrappedBody = new ReadableStream<Uint8Array>({
        async pull(streamController) {
          try {
            const chunk = await reader.read();
            if (chunk.done) {
              cleanup();
              streamController.close();
              return;
            }
            streamController.enqueue(chunk.value);
          } catch (error) {
            cleanup();
            streamController.error(error);
          }
        },
        async cancel(reason) {
          try {
            await reader.cancel(reason);
          } finally {
            cleanup();
          }
        },
      });
      return new Response(wrappedBody, {
        status: response.status,
        statusText: response.statusText,
        headers: response.headers,
      });
    } catch (error) {
      cleanup();
      throw error;
    }
  }
}

async function runForcedCommandIssue(
  sshBinary: string,
  args: readonly string[],
  timeoutMs: number,
  spawnImpl: typeof spawn,
  signal?: AbortSignal,
): Promise<IssuedAttachCode> {
  return new Promise<IssuedAttachCode>((resolve, reject) => {
    if (signal?.aborted) {
      reject(new RemoteAttachError("cancelled", "Remote attach cancelled before code issue."));
      return;
    }
    const child = spawnImpl(sshBinary, [...args], {
      stdio: ["ignore", "pipe", "pipe"],
    });
    const stdoutChunks: Buffer[] = [];
    const stderrChunks: Buffer[] = [];
    let settled = false;

    const finish = (fn: () => void) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      signal?.removeEventListener("abort", onAbort);
      fn();
    };

    const killChild = () => {
      try {
        child.kill("SIGTERM");
      } catch {
        return;
      }
    };

    const onAbort = () => {
      killChild();
      finish(() =>
        reject(new RemoteAttachError("cancelled", "Remote attach cancelled during code issue.")),
      );
    };

    const timer = setTimeout(() => {
      killChild();
      finish(() =>
        reject(
          new RemoteAttachError(
            "issue_failed",
            `Timed out waiting for SSH session issue after ${timeoutMs} ms.`,
          ),
        ),
      );
    }, timeoutMs);
    timer.unref?.();

    signal?.addEventListener("abort", onAbort, { once: true });
    child.stdout?.on("data", (chunk: Buffer) => stdoutChunks.push(chunk));
    child.stderr?.on("data", (chunk: Buffer) => stderrChunks.push(chunk));
    child.once("error", (error) => {
      finish(() =>
        reject(
          new RemoteAttachError("issue_failed", `Failed to start SSH: ${error.message}`, {
            cause: error,
          }),
        ),
      );
    });
    child.once("close", (code, sig) => {
      if (code !== 0) {
        const stderr = Buffer.concat(stderrChunks).toString("utf8").trim();
        const detail = stderr || `exit code ${code ?? "null"}${sig ? ` (${sig})` : ""}`;
        finish(() =>
          reject(new RemoteAttachError("issue_failed", `SSH session issue failed: ${detail}`)),
        );
        return;
      }
      const stdout = Buffer.concat(stdoutChunks).toString("utf8");
      try {
        const issued = parseIssuedAttachCode(stdout);
        finish(() => resolve(issued));
      } catch (error) {
        finish(() => reject(error));
      }
    });
  });
}

async function terminateProcess(child: ChildProcess): Promise<void> {
  if (child.exitCode !== null || child.signalCode !== null) return;
  await new Promise<void>((resolve) => {
    const done = () => {
      clearTimeout(hardTimer);
      resolve();
    };
    child.once("exit", done);
    child.once("close", done);
    try {
      child.kill("SIGTERM");
    } catch {
      done();
      return;
    }
    const hardTimer = setTimeout(() => {
      try {
        child.kill("SIGKILL");
      } catch {
        done();
      }
    }, SSH_KILL_GRACE_MS);
    hardTimer.unref?.();
  });
}

async function waitForHealthThroughTunnel(opts: {
  readonly gate: RemoteSessionGate;
  readonly timeoutMs: number;
  readonly healthTimeoutMs: number;
  readonly isTunnelExited: () => boolean;
  readonly getExitDetail: () => string;
  readonly signal?: AbortSignal;
}): Promise<z.infer<typeof HealthResponse>> {
  const deadline = Date.now() + opts.timeoutMs;
  let lastError: unknown;

  while (Date.now() < deadline) {
    if (opts.signal?.aborted) {
      throw new RemoteAttachError(
        "cancelled",
        "Remote attach cancelled while probing /api/health.",
      );
    }
    if (opts.isTunnelExited()) {
      throw new RemoteAttachError(
        "forward_failed",
        `SSH port-forward exited before tunnel became ready: ${opts.getExitDetail()}`,
      );
    }
    try {
      const response = await opts.gate.fetch("/api/health", {
        method: "GET",
        headers: { accept: "application/json" },
        signal: AbortSignal.timeout(
          Math.min(opts.healthTimeoutMs, Math.max(250, deadline - Date.now())),
        ),
      });
      if (response.ok) {
        const raw = await response.json().catch(() => null);
        const parsed = HealthResponse.safeParse(raw);
        if (parsed.success) {
          return parsed.data;
        }
        throw new RemoteAttachError(
          "health_failed",
          "Target server returned an invalid /api/health payload.",
        );
      }
      void response.body?.cancel();
      lastError = new Error(`HTTP ${response.status}`);
    } catch (error) {
      if (error instanceof RemoteAttachError && error.code !== "session_blocked") {
        throw error;
      }
      if (opts.isTunnelExited()) {
        throw new RemoteAttachError(
          "forward_failed",
          `SSH port-forward exited before tunnel became ready: ${opts.getExitDetail()}`,
        );
      }
      lastError = error;
    }
    await new Promise((resolve) => setTimeout(resolve, HEALTH_POLL_INTERVAL_MS));
  }

  throw new RemoteAttachError(
    "health_failed",
    `Timed out waiting for /api/health over SSH forward (${String(lastError ?? "timeout")}).`,
  );
}

/**
 * Perform the full desktop remote attach sequence (§3.3, §4.4):
 * 1) Forced-command SSH issues one-time code + instanceId + version
 * 2) Ephemeral SSH port-forward (`-L 127.0.0.1:<lp>:127.0.0.1:4327`)
 * 3) Verify `/api/health` instanceId + version BEFORE exchanging code
 * 4) Exchange code for memory-only `desktop:attach` session cookie
 * 5) Monitor SSH child + 5s heartbeat; immediately block all requests on SSH exit
 */
export async function attachRemoteServer(
  opts: AttachRemoteServerOptions,
): Promise<RemoteAttachConnection> {
  const sshBinary = opts.config.sshBinary?.trim() || "ssh";
  const spawnImpl = opts.spawnImpl ?? spawn;
  const fetchImpl = opts.fetchImpl ?? fetch;
  const log = opts.log ?? (() => {});
  const issueTimeoutMs = opts.config.issueTimeoutMs ?? DEFAULT_ISSUE_TIMEOUT_MS;
  const forwardTimeoutMs = opts.config.forwardTimeoutMs ?? DEFAULT_FORWARD_TIMEOUT_MS;
  const healthTimeoutMs = opts.config.healthTimeoutMs ?? DEFAULT_HEALTH_TIMEOUT_MS;
  const heartbeatIntervalMs = opts.config.heartbeatIntervalMs ?? REMOTE_HEARTBEAT_INTERVAL_MS;
  const heartbeatMissThreshold =
    opts.config.heartbeatMissThreshold ?? REMOTE_HEARTBEAT_MISS_THRESHOLD;

  const destination = validateSshDestination(opts.config.destination);
  const issueArgs = buildSshIssueArgs({
    destination,
    identityFile: opts.config.identityFile,
  });

  log(`remote-attach: requesting one-time code from ${destination}`);
  const issued = await runForcedCommandIssue(
    sshBinary,
    issueArgs,
    issueTimeoutMs,
    spawnImpl,
    opts.signal,
  );
  const secretsToRedact: string[] = [issued.code];

  const localPort = await (opts.allocatePort ?? allocateLoopbackPort)();
  const origin = `http://127.0.0.1:${localPort}`;
  const partition = createEphemeralRemotePartition();
  if (!isMemoryOnlyPartition(partition)) {
    throw new RemoteAttachError("session_blocked", "Remote attach partition must be memory-only.");
  }

  const gate = new RemoteSessionGate(origin, { fetchImpl });
  const attachedSession = opts.createSession?.(partition) ?? null;
  if (attachedSession) {
    gate.attachSession(attachedSession);
  }

  const forwardArgs = buildSshForwardArgs(
    {
      destination,
      identityFile: opts.config.identityFile,
      remotePort: opts.config.remotePort,
    },
    localPort,
  );

  log(`remote-attach: opening SSH forward 127.0.0.1:${localPort} -> ${destination}`);
  const tunnel = spawnImpl(sshBinary, forwardArgs, {
    stdio: ["ignore", "ignore", "pipe"],
  });
  const tunnelStderr: Buffer[] = [];
  tunnel.stderr?.on("data", (chunk: Buffer) => tunnelStderr.push(chunk));

  let tunnelExited = false;
  let tunnelExitCode: number | null = null;
  let tunnelSignal: NodeJS.Signals | null = null;
  let tunnelSpawnError: Error | null = null;
  let ready = false;
  let disconnected: RemoteDisconnectInfo | null = null;
  let lastSeenAtMs = Date.now();
  let missedHeartbeats = 0;
  let heartbeatTimer: NodeJS.Timeout | undefined;

  const getExitDetail = (): string => {
    const stderr = redactRemoteSecrets(
      Buffer.concat(tunnelStderr).toString("utf8").trim(),
      secretsToRedact,
    );
    if (stderr) return stderr;
    if (tunnelSpawnError) return tunnelSpawnError.message;
    return `exit code ${tunnelExitCode ?? "null"}${tunnelSignal ? ` (${tunnelSignal})` : ""}`;
  };

  const triggerDisconnect = (
    reason: RemoteDisconnectInfo["reason"],
    exitCode: number | null,
    sig: NodeJS.Signals | null,
  ): void => {
    gate.revoke();
    if (heartbeatTimer !== undefined) {
      clearInterval(heartbeatTimer);
      heartbeatTimer = undefined;
    }
    if (disconnected !== null) return;
    const lastSeenDate = new Date(lastSeenAtMs);
    disconnected = {
      reason,
      exitCode,
      signal: sig,
      lastSeenAt: lastSeenDate.toISOString(),
      bannerText: formatDisconnectBanner(lastSeenDate),
    };
    if (ready) {
      log(`remote-attach: disconnected (${reason}); session gate revoked`);
      opts.onDisconnect?.(disconnected);
    }
  };

  tunnel.once("error", (error) => {
    tunnelExited = true;
    tunnelSpawnError = error;
    triggerDisconnect("ssh_exit", null, null);
  });
  tunnel.once("exit", (code, sig) => {
    tunnelExited = true;
    tunnelExitCode = code;
    tunnelSignal = sig;
    triggerDisconnect("ssh_exit", code, sig);
  });

  const abortTunnel = async () => {
    gate.revoke();
    await terminateProcess(tunnel);
  };

  try {
    const health = await waitForHealthThroughTunnel({
      gate,
      timeoutMs: forwardTimeoutMs,
      healthTimeoutMs,
      isTunnelExited: () => tunnelExited,
      getExitDetail,
      signal: opts.signal,
    });

    if (!health.instanceId || health.instanceId !== issued.instanceId) {
      await abortTunnel();
      throw new RemoteAttachError(
        "instance_mismatch",
        "Remote /api/health instanceId does not match the SSH-issued instanceId; aborted before sending code.",
      );
    }
    if (health.version !== issued.version) {
      await abortTunnel();
      throw new RemoteAttachError(
        "version_mismatch",
        `Remote /api/health version "${health.version}" does not match SSH-issued version "${issued.version}"; aborted before sending code.`,
      );
    }

    const exchangeRes = await gate.fetch("/api/auth/device/exchange", {
      method: "POST",
      headers: {
        "content-type": "application/json",
        accept: "application/json",
      },
      body: JSON.stringify({
        code: issued.code,
        deviceLabel: opts.config.deviceLabel?.trim() || "AgentFlow Desktop",
        instanceId: issued.instanceId,
      }),
      signal: AbortSignal.timeout(healthTimeoutMs),
    });

    if (!exchangeRes.ok) {
      void exchangeRes.body?.cancel();
      await abortTunnel();
      throw new RemoteAttachError(
        "exchange_failed",
        `Device attach exchange failed (HTTP ${exchangeRes.status}).`,
      );
    }

    const cookieToken = extractAttachCookieValue(getSetCookieHeaders(exchangeRes.headers));
    if (!cookieToken) {
      void exchangeRes.body?.cancel();
      await abortTunnel();
      throw new RemoteAttachError(
        "exchange_failed",
        `Device attach exchange succeeded without ${SSH_ATTACH_COOKIE_NAME} cookie.`,
      );
    }
    secretsToRedact.push(cookieToken);

    const exchangeJson = await exchangeRes.json().catch(() => null);
    const exchanged = DeviceExchangeResponseSchema.safeParse(exchangeJson);
    if (
      !exchanged.success ||
      exchanged.data.instanceId !== issued.instanceId ||
      exchanged.data.boundOrigin !== origin
    ) {
      await abortTunnel();
      throw new RemoteAttachError(
        "exchange_failed",
        "Device attach exchange returned an invalid or mismatched session payload.",
      );
    }

    await gate.setCookie(cookieToken);
    lastSeenAtMs = Date.now();
    ready = true;
    log(`remote-attach: connected to ${destination} on 127.0.0.1:${localPort}`);

    const checkHeartbeat = async (): Promise<boolean> => {
      if (disconnected !== null || gate.isBlocked) return false;
      try {
        const res = await gate.fetch("/api/health", {
          method: "GET",
          headers: { accept: "application/json" },
          signal: AbortSignal.timeout(healthTimeoutMs),
        });
        if (!res.ok) {
          void res.body?.cancel();
          throw new Error(`HTTP ${res.status}`);
        }
        const parsed = HealthResponse.safeParse(await res.json().catch(() => null));
        if (!parsed.success) throw new Error("invalid health payload");
        if (parsed.data.instanceId && parsed.data.instanceId !== issued.instanceId) {
          triggerDisconnect("instance_mismatch", null, null);
          await terminateProcess(tunnel);
          return false;
        }
        missedHeartbeats = 0;
        lastSeenAtMs = Date.now();
        return true;
      } catch {
        if (disconnected !== null) return false;
        missedHeartbeats += 1;
        if (missedHeartbeats >= heartbeatMissThreshold) {
          triggerDisconnect("heartbeat_timeout", null, null);
          await terminateProcess(tunnel);
        }
        return false;
      }
    };

    heartbeatTimer = setInterval(() => {
      void checkHeartbeat();
    }, heartbeatIntervalMs);
    heartbeatTimer.unref?.();

    return {
      mode: "remote",
      url: origin,
      localPort,
      instanceId: issued.instanceId,
      version: issued.version,
      sessionId: exchanged.data.sessionId,
      partition,
      gate,
      sshPid: tunnel.pid,
      isDisconnected: () => disconnected !== null,
      lastDisconnect: () => disconnected,
      checkHeartbeat,
      close: async () => {
        triggerDisconnect("manual", null, null);
        await terminateProcess(tunnel);
      },
    };
  } catch (error) {
    await abortTunnel();
    if (error instanceof RemoteAttachError) throw error;
    const message = redactRemoteSecrets(
      error instanceof Error ? error.message : String(error),
      secretsToRedact,
    );
    throw new RemoteAttachError("exchange_failed", message);
  }
}

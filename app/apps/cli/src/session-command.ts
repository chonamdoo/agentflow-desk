import { readFileSync } from "node:fs";
import { type DeviceIssueResponse, homePaths } from "@codeden/server";
import { DEFAULT_PORT } from "./args";
import { findRunningServer } from "./running";

const LOOPBACK_HOSTNAMES = new Set(["127.0.0.1", "localhost", "::1", "[::1]"]);
const ISSUE_TIMEOUT_MS = 10_000;
const DESKTOP_ATTACH_SCOPE = "desktop:attach";

export const SESSION_HELP = `Usage:
  codeden session issue --scope desktop:attach [--json] [--home <dir>] [--port <n>]

Options:
  --scope <scope>  Session scope to issue (supported: desktop:attach)
  --json           Print JSON output ({ code, instanceId, version, expiresAt })
  --home <dir>     Data directory
  --port <n>       Local server port (default ${DEFAULT_PORT})
  --url <baseUrl>  Override local loopback server URL
`;

export interface SessionCommandOptions {
  readonly scope?: string;
  readonly json?: boolean;
  readonly port?: string;
  readonly url?: string;
  readonly token?: string;
  readonly fetchImpl?: typeof fetch;
  readonly findServer?: typeof findRunningServer;
}

function scrubSecret(text: string, secret: string): string {
  if (!secret) return text;
  return text.split(secret).join("[REDACTED]");
}

function parseLoopbackBaseUrl(rawUrl: string): string | null {
  try {
    const parsed = new URL(rawUrl);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return null;
    if (!LOOPBACK_HOSTNAMES.has(parsed.hostname.toLowerCase())) return null;
    return parsed.origin;
  } catch {
    return null;
  }
}

function parseDeviceIssueResponse(raw: unknown): DeviceIssueResponse | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  const record = raw as Record<string, unknown>;
  if (
    typeof record.code !== "string" ||
    record.code.length === 0 ||
    typeof record.instanceId !== "string" ||
    record.instanceId.length === 0 ||
    typeof record.version !== "string" ||
    record.version.length === 0 ||
    typeof record.expiresAt !== "string" ||
    record.expiresAt.length === 0
  ) {
    return null;
  }
  return {
    code: record.code,
    instanceId: record.instanceId,
    version: record.version,
    expiresAt: record.expiresAt,
  };
}

function extractApiErrorMessage(body: unknown, fallback: string): string {
  if (body && typeof body === "object") {
    const record = body as { error?: unknown; feature?: unknown };
    if (record.error === "feature_disabled" && typeof record.feature === "string") {
      return `Feature "${record.feature}" is disabled.`;
    }
    if (typeof record.error === "string" && record.error.length > 0) {
      return record.error;
    }
    if (record.error && typeof record.error === "object") {
      const msg = (record.error as { message?: unknown }).message;
      if (typeof msg === "string" && msg.length > 0) return msg;
    }
  }
  return fallback;
}

function readLocalInstallToken(tokenPath: string, override?: string): string | null {
  const direct = override?.trim();
  if (direct) return direct;
  try {
    const raw = readFileSync(tokenPath, "utf8").trim();
    return raw.length > 0 ? raw : null;
  } catch {
    return null;
  }
}

async function resolveLocalIngressUrl(
  home: string,
  opts: SessionCommandOptions,
): Promise<
  | { readonly ok: true; readonly baseUrl: string }
  | { readonly ok: false; readonly message: string; readonly exitCode: 1 | 2 }
> {
  if (opts.url) {
    const normalized = parseLoopbackBaseUrl(opts.url);
    if (!normalized) {
      return {
        ok: false,
        exitCode: 2,
        message: "Session issue URL must target loopback (127.0.0.1, localhost, or ::1).",
      };
    }
    return { ok: true, baseUrl: normalized };
  }
  if (opts.port !== undefined) {
    const parsedPort = Number(opts.port);
    if (!Number.isInteger(parsedPort) || parsedPort < 1 || parsedPort > 65535) {
      return {
        ok: false,
        exitCode: 2,
        message: `Invalid port "${opts.port}".`,
      };
    }
    return { ok: true, baseUrl: `http://127.0.0.1:${parsedPort}` };
  }
  const paths = homePaths(home);
  const findServer = opts.findServer ?? findRunningServer;
  const running = await findServer(paths.serverLock);
  if (running) {
    return { ok: true, baseUrl: `http://127.0.0.1:${running.port}` };
  }
  return { ok: true, baseUrl: `http://127.0.0.1:${DEFAULT_PORT}` };
}

async function sessionIssueCommand(home: string, opts: SessionCommandOptions): Promise<number> {
  const scope = opts.scope?.trim();
  if (scope !== DESKTOP_ATTACH_SCOPE) {
    console.error(
      `Invalid or missing --scope "${scope ?? ""}". Supported scope: ${DESKTOP_ATTACH_SCOPE}.`,
    );
    return 2;
  }

  const target = await resolveLocalIngressUrl(home, opts);
  if (!target.ok) {
    console.error(target.message);
    return target.exitCode;
  }

  const paths = homePaths(home);
  const installToken = readLocalInstallToken(paths.token, opts.token);
  if (!installToken) {
    console.error(
      `Local install token not found at "${paths.token}". Start or initialize the AgentFlow server first.`,
    );
    return 1;
  }

  const fetchImpl = opts.fetchImpl ?? fetch;
  let status: number;
  let ok: boolean;
  let body: unknown;
  try {
    const res = await fetchImpl(`${target.baseUrl}/api/auth/device/issue`, {
      method: "POST",
      headers: {
        authorization: `Bearer ${installToken}`,
        "content-type": "application/json",
        accept: "application/json",
      },
      body: JSON.stringify({ scope: DESKTOP_ATTACH_SCOPE }),
      signal: AbortSignal.timeout(ISSUE_TIMEOUT_MS),
    });
    ok = res.ok;
    status = res.status;
    body = await res.json().catch(() => null);
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.error(
      scrubSecret(
        `Failed to reach local AgentFlow server at ${target.baseUrl}: ${detail}`,
        installToken,
      ),
    );
    return 1;
  }

  if (!ok) {
    const msg = extractApiErrorMessage(body, `Server refused session issue (HTTP ${status}).`);
    console.error(scrubSecret(msg, installToken));
    return 1;
  }

  const issued = parseDeviceIssueResponse(body);
  if (!issued) {
    console.error("Local AgentFlow server returned an invalid device issue response.");
    return 1;
  }

  const serialized = JSON.stringify(issued);
  if (serialized.includes(installToken)) {
    console.error("Refusing to emit device code payload containing the local install token.");
    return 1;
  }

  if (opts.json) {
    console.log(serialized);
  } else {
    console.log(`Code:        ${issued.code}`);
    console.log(`Instance ID: ${issued.instanceId}`);
    console.log(`Version:     ${issued.version}`);
    console.log(`Expires at:  ${issued.expiresAt}`);
  }
  return 0;
}

/** `codeden session issue --scope desktop:attach [--json]`: mint a one-time attach code (§3.3). */
export async function sessionCommand(
  home: string,
  args: readonly string[],
  opts: SessionCommandOptions = {},
): Promise<number> {
  const subcommand = args[0];
  if (!subcommand || subcommand === "help") {
    console.log(SESSION_HELP);
    return 0;
  }
  if (args.length > 1 || subcommand !== "issue") {
    console.error(`Unknown session subcommand "${subcommand}".\n\n${SESSION_HELP}`);
    return 2;
  }
  return sessionIssueCommand(home, opts);
}

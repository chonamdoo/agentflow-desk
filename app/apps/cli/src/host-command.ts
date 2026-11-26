import { execFile } from "node:child_process";
import { existsSync, lstatSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { promisify } from "node:util";
import {
  type HostMode,
  HostResumeResponse,
  HostStatusResponse,
  type ServerLock,
} from "@codeden/contracts";
import { applyLoginShellPath } from "@codeden/providers";
import {
  type AdoptGlobalHoldInput,
  type AdoptRestoredHostResult,
  adoptRestoredHost,
  createAfInvoker,
  DEFAULT_HOSTCTL_BIN,
  HostAdoptError,
  HostModeError,
  homePaths,
  isLoginShellPathApplied,
  isProcessAlive,
  markLoginShellPathApplied,
  readHostMode,
  resolveCliHeadlessHost,
  resolveHostModeFilePath,
} from "@codeden/server";
import { findRunningServer } from "./running";

const execFileAsync = promisify(execFile);

const HOSTCTL_TIMEOUT_MS = 30_000;
const DESK_SERVER_LOCK_FILENAME = "desk.server.lock";
const AFDESK_HOSTCTL_BIN_ENV = "AFDESK_HOSTCTL_BIN";
const LOOPBACK_HOSTNAMES = new Set(["127.0.0.1", "localhost", "::1", "[::1]"]);

const HOST_HELP = `Usage:
  codeden host status [--json] [--home <dir>] [--mode-file <path>]
  codeden host resume [--json] [--home <dir>] [--mode-file <path>]
  codeden host adopt --original-retired <instanceId> [--json] [--home <dir>]
  codeden host adopt --commit [--json] [--home <dir>]

Options:
  --json                         Print JSON output
  --commit                       Finalize adoption (sanitize DB, reissue tokens, transition to boot-hold)
  --original-retired <id>        Record retired original instance ID before entering adopting mode
  --mode-file <path>             Override host mode file path (default /run/afdesk/mode)
  --hostctl <path>               Override afdesk-hostctl binary path
  --url <baseUrl>                Override local loopback AgentFlow server URL
  --home <dir>                   Data directory
`;

export type HostctlAction =
  | { readonly kind: "resume" }
  | { readonly kind: "adopt-begin"; readonly originalRetired?: string }
  | { readonly kind: "adopt-commit" };

export type HostctlRunner = (action: HostctlAction) => Promise<void>;

export interface HostStatusOutput {
  readonly mode: HostMode;
  readonly headlessHost: boolean;
  readonly canResume: boolean;
  readonly instanceId: string | null;
  readonly serverRunning: boolean;
  readonly modeFile: string;
  readonly reason: string;
}

export interface HostCommandOptions {
  readonly json?: boolean;
  readonly commit?: boolean;
  readonly originalRetired?: string;
  readonly modeFile?: string;
  readonly hostctlBin?: string;
  readonly url?: string;
  readonly token?: string;
  readonly headlessHost?: boolean;
  readonly env?: Readonly<Record<string, string | undefined>>;
  readonly fetchImpl?: typeof fetch;
  readonly findServer?: typeof findRunningServer;
  readonly runHostctl?: HostctlRunner;
  readonly readGlobalHold?: (home: string) => Promise<AdoptGlobalHoldInput | null>;
  readonly adoptHost?: typeof adoptRestoredHost;
}

function scrubSecret(text: string, secret: string | null): string {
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

function readTokenIfPresent(tokenPath: string, override?: string): string | null {
  const direct = override?.trim();
  if (direct) return direct;
  try {
    const raw = readFileSync(tokenPath, "utf8").trim();
    return raw.length > 0 ? raw : null;
  } catch {
    return null;
  }
}

function reasonForHostMode(mode: HostMode, serverRunning: boolean): string {
  if (mode === "normal") {
    return serverRunning
      ? "Host is running in normal mode."
      : "Host mode is normal (server stopped).";
  }
  if (mode === "boot-hold") {
    return serverRunning
      ? "Host booted in boot-hold mode; resume required before starting new work."
      : "Host is in boot-hold mode (server stopped).";
  }
  if (mode === "adopting") {
    return "Host adoption is in progress; run af hold --global --pause then codeden host adopt --commit.";
  }
  return "Host is in quarantine; retire the original instance and run codeden host adopt.";
}

function resolveHostctlBin(
  explicit: string | undefined,
  env: Readonly<Record<string, string | undefined>>,
): string {
  return explicit?.trim() || env[AFDESK_HOSTCTL_BIN_ENV]?.trim() || DEFAULT_HOSTCTL_BIN;
}

function createDefaultHostctlRunner(hostctlBin = DEFAULT_HOSTCTL_BIN): HostctlRunner {
  return async (action: HostctlAction) => {
    const args = ["-n", hostctlBin];
    if (action.kind === "resume") {
      args.push("resume");
    } else if (action.kind === "adopt-begin") {
      args.push("adopt-begin");
      if (action.originalRetired) {
        args.push("--original-retired", action.originalRetired);
      }
    } else {
      args.push("adopt-commit");
    }
    await execFileAsync("sudo", args, {
      timeout: HOSTCTL_TIMEOUT_MS,
      encoding: "utf8",
    });
  };
}

function extractApiErrorMessage(body: unknown, fallback: string): string {
  if (body && typeof body === "object") {
    const record = body as { error?: unknown };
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

async function resolveServerTarget(
  home: string,
  opts: HostCommandOptions,
): Promise<{ readonly baseUrl: string; readonly lock?: ServerLock } | null> {
  if (opts.url) {
    const normalized = parseLoopbackBaseUrl(opts.url);
    if (!normalized) {
      throw new Error("Host API URL must target loopback (127.0.0.1, localhost, or ::1).");
    }
    return { baseUrl: normalized };
  }
  const paths = homePaths(home);
  const findServer = opts.findServer ?? findRunningServer;
  const running = await findServer(paths.serverLock);
  if (!running) return null;
  return { baseUrl: `http://127.0.0.1:${running.port}`, lock: running };
}

async function queryRunningHostStatus(
  home: string,
  baseUrl: string,
  opts: HostCommandOptions,
): Promise<HostStatusResponse | null> {
  const paths = homePaths(home);
  const token = readTokenIfPresent(paths.token, opts.token);
  const fetchImpl = opts.fetchImpl ?? fetch;
  const headers: Record<string, string> = { accept: "application/json" };
  if (token) {
    headers.authorization = `Bearer ${token}`;
  }
  try {
    const res = await fetchImpl(`${baseUrl}/api/host/status`, {
      method: "GET",
      headers,
      signal: AbortSignal.timeout(5_000),
    });
    if (!res.ok) return null;
    const raw = await res.json().catch(() => null);
    const parsed = HostStatusResponse.safeParse(raw);
    return parsed.success ? parsed.data : null;
  } catch {
    return null;
  }
}

function readModeFromFileSafe(
  modeFile: string,
):
  | { readonly ok: true; readonly mode: HostMode }
  | { readonly ok: false; readonly reason: string } {
  try {
    return { ok: true, mode: readHostMode(modeFile) };
  } catch (error) {
    if (error instanceof HostModeError) {
      return { ok: false, reason: error.message };
    }
    return { ok: false, reason: error instanceof Error ? error.message : String(error) };
  }
}

function parseExclusiveLockPid(raw: string): number | null {
  const trimmed = raw.trim();
  if (!/^[1-9]\d*$/.test(trimmed)) return null;
  const pid = Number(trimmed);
  if (!Number.isSafeInteger(pid) || pid <= 0 || pid > 2_147_483_647) return null;
  return pid;
}

async function findActiveServerForAdopt(
  home: string,
  opts: HostCommandOptions,
): Promise<string | null> {
  const absHome = resolve(home);
  const paths = homePaths(absHome);
  const findServer = opts.findServer ?? findRunningServer;
  const running = await findServer(paths.serverLock);
  if (running) {
    return `Desk server is currently running (pid ${running.pid}, port ${running.port}).`;
  }
  const exclusiveLockPath = join(absHome, DESK_SERVER_LOCK_FILENAME);
  const lockStat = lstatSync(exclusiveLockPath, { throwIfNoEntry: false });
  if (lockStat) {
    if (lockStat.isSymbolicLink() || !lockStat.isFile()) {
      return `Exclusive server lock "${exclusiveLockPath}" is present.`;
    }
    const raw = readFileSync(exclusiveLockPath, "utf8");
    const ownerPid = parseExclusiveLockPid(raw);
    if (ownerPid !== null && isProcessAlive(ownerPid)) {
      return `Desk server lock "${exclusiveLockPath}" is held by live pid ${ownerPid}.`;
    }
    if (ownerPid === null && raw.trim().length > 0) {
      return `Desk server lock "${exclusiveLockPath}" is held.`;
    }
  }
  if (existsSync(paths.serverLock)) {
    try {
      const parsed = JSON.parse(readFileSync(paths.serverLock, "utf8")) as {
        pid?: unknown;
        port?: unknown;
      };
      if (typeof parsed.pid === "number" && isProcessAlive(parsed.pid)) {
        return `Desk server lock "${paths.serverLock}" references live pid ${parsed.pid}.`;
      }
    } catch {
      return null;
    }
  }
  return null;
}

async function readGlobalHoldFromAf(home: string): Promise<AdoptGlobalHoldInput | null> {
  if (!isLoginShellPathApplied()) {
    await applyLoginShellPath();
    markLoginShellPathApplied();
  }
  const invoker = createAfInvoker({ home });
  const result = await invoker.af({
    argv: ["status", "--all", "--board"],
    cwd: resolve(home),
    kind: "read",
  });
  if (result.code !== 0) {
    const detail = result.stderr.trim() || `af exited with code ${result.code}`;
    throw new Error(`Failed to read global hold via af status --all --board: ${detail}`);
  }
  const parsed = JSON.parse(result.stdout) as {
    global?: { hold?: { mode?: string | null; drained?: boolean | null } | null };
  };
  return parsed.global?.hold ?? null;
}

function printHostStatus(status: HostStatusOutput, json: boolean): void {
  if (json) {
    console.log(JSON.stringify(status, null, 2));
    return;
  }
  console.log(`Mode:          ${status.mode}`);
  console.log(`Headless host: ${status.headlessHost ? "yes" : "no"}`);
  console.log(`Can resume:    ${status.canResume ? "yes" : "no"}`);
  console.log(`Instance ID:   ${status.instanceId ?? "none"}`);
  console.log(`Server:        ${status.serverRunning ? "running" : "stopped"}`);
  console.log(`Reason:        ${status.reason}`);
}

async function hostStatusCommand(home: string, opts: HostCommandOptions): Promise<number> {
  const env = opts.env ?? process.env;
  const modeFile = resolveHostModeFilePath(opts.modeFile, env);
  let target: { readonly baseUrl: string; readonly lock?: ServerLock } | null;
  try {
    target = await resolveServerTarget(home, opts);
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    return 2;
  }

  if (target) {
    const live = await queryRunningHostStatus(home, target.baseUrl, opts);
    if (live) {
      const output: HostStatusOutput = {
        mode: live.mode,
        headlessHost: live.headlessHost,
        canResume: live.canResume,
        instanceId: live.instanceId,
        serverRunning: true,
        modeFile,
        reason: reasonForHostMode(live.mode, true),
      };
      printHostStatus(output, opts.json === true);
      return 0;
    }
  }

  const fileState = readModeFromFileSafe(modeFile);
  if (fileState.ok) {
    const headlessHost = opts.headlessHost ?? resolveCliHeadlessHost([], env) ?? true;
    const output: HostStatusOutput = {
      mode: fileState.mode,
      headlessHost,
      canResume: fileState.mode === "boot-hold",
      instanceId: null,
      serverRunning: false,
      modeFile,
      reason: reasonForHostMode(fileState.mode, false),
    };
    printHostStatus(output, opts.json === true);
    return 0;
  }

  const explicitHeadless = opts.headlessHost ?? resolveCliHeadlessHost([], env);
  if (explicitHeadless === false && !opts.modeFile) {
    const output: HostStatusOutput = {
      mode: "normal",
      headlessHost: false,
      canResume: false,
      instanceId: null,
      serverRunning: false,
      modeFile,
      reason: "Headless host mode is disabled.",
    };
    printHostStatus(output, opts.json === true);
    return 0;
  }

  const output: HostStatusOutput = {
    mode: "quarantine",
    headlessHost: true,
    canResume: false,
    instanceId: null,
    serverRunning: false,
    modeFile,
    reason: fileState.reason,
  };
  printHostStatus(output, opts.json === true);
  return 0;
}

async function hostResumeCommand(home: string, opts: HostCommandOptions): Promise<number> {
  const env = opts.env ?? process.env;
  const modeFile = resolveHostModeFilePath(opts.modeFile, env);
  let target: { readonly baseUrl: string; readonly lock?: ServerLock } | null;
  try {
    target = await resolveServerTarget(home, opts);
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    return 2;
  }

  if (target) {
    const live = await queryRunningHostStatus(home, target.baseUrl, opts);
    if (live && live.mode !== "boot-hold") {
      console.error(
        `Cannot resume host from mode "${live.mode}"; resume is only allowed in "boot-hold" mode.`,
      );
      return 1;
    }
    const paths = homePaths(home);
    const token = readTokenIfPresent(paths.token, opts.token);
    if (!token) {
      console.error(`Local install token not found at "${paths.token}".`);
      return 1;
    }
    const fetchImpl = opts.fetchImpl ?? fetch;
    try {
      const res = await fetchImpl(`${target.baseUrl}/api/host/resume`, {
        method: "POST",
        headers: {
          authorization: `Bearer ${token}`,
          accept: "application/json",
        },
        signal: AbortSignal.timeout(HOSTCTL_TIMEOUT_MS),
      });
      const body = await res.json().catch(() => null);
      if (!res.ok) {
        const msg = extractApiErrorMessage(body, `Server refused host resume (HTTP ${res.status})`);
        console.error(scrubSecret(msg, token));
        return 1;
      }
      const parsed = HostResumeResponse.parse(body);
      if (opts.json) {
        console.log(JSON.stringify(parsed, null, 2));
      } else {
        console.log("Host resumed to normal mode; server is restarting.");
      }
      return 0;
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      console.error(scrubSecret(`Failed to resume host via local server: ${detail}`, token));
      return 1;
    }
  }

  const fileState = readModeFromFileSafe(modeFile);
  if (!fileState.ok) {
    console.error(
      `Cannot resume host: host mode is unreadable (${fileState.reason}); treated as quarantine.`,
    );
    return 1;
  }
  if (fileState.mode !== "boot-hold") {
    console.error(
      `Cannot resume host from mode "${fileState.mode}"; resume is only allowed in "boot-hold" mode.`,
    );
    return 1;
  }

  const runHostctl =
    opts.runHostctl ?? createDefaultHostctlRunner(resolveHostctlBin(opts.hostctlBin, env));
  try {
    await runHostctl({ kind: "resume" });
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.error(`Failed to resume host via afdesk-hostctl: ${detail}`);
    return 1;
  }

  const payload = { ok: true as const, mode: "normal" as const, restarting: false as const };
  if (opts.json) {
    console.log(JSON.stringify(payload, null, 2));
  } else {
    console.log("Host resumed to normal mode.");
  }
  return 0;
}

async function hostAdoptCommand(home: string, opts: HostCommandOptions): Promise<number> {
  const env = opts.env ?? process.env;
  const modeFile = resolveHostModeFilePath(opts.modeFile, env);

  const runningReason = await findActiveServerForAdopt(home, opts);
  if (runningReason) {
    console.error(`Refusing host adopt: ${runningReason} Stop the Desk server first.`);
    return 1;
  }

  const fileState = readModeFromFileSafe(modeFile);
  const currentMode: HostMode = fileState.ok ? fileState.mode : "quarantine";
  const runHostctl =
    opts.runHostctl ?? createDefaultHostctlRunner(resolveHostctlBin(opts.hostctlBin, env));

  if (!opts.commit) {
    if (currentMode === "normal" || currentMode === "boot-hold") {
      console.error(`Refusing host adopt: host is already in "${currentMode}" mode.`);
      return 1;
    }
    const originalRetired = opts.originalRetired?.trim();
    if (currentMode === "quarantine" && !originalRetired) {
      console.error(
        "Refusing host adopt from quarantine without --original-retired <instanceId>. Retire the original instance and revoke its GitHub credentials and Tailscale node first.",
      );
      return 2;
    }
    try {
      await runHostctl({
        kind: "adopt-begin",
        ...(originalRetired ? { originalRetired } : {}),
      });
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      console.error(`Failed to enter adopting mode via afdesk-hostctl: ${detail}`);
      return 1;
    }
    const stageResult = {
      ok: true as const,
      mode: "adopting" as const,
      ...(originalRetired ? { originalRetired } : {}),
      nextSteps: ["af hold --global --pause", "codeden host adopt --commit"],
    };
    if (opts.json) {
      console.log(JSON.stringify(stageResult, null, 2));
    } else {
      console.log(
        "Host entered adopting mode (/data mounted read-write; services remain stopped).",
      );
      console.log("Next steps:");
      console.log("  1. Run: af hold --global --pause");
      console.log("  2. Run: codeden host adopt --commit");
    }
    return 0;
  }

  if (currentMode === "normal" || currentMode === "boot-hold") {
    console.error(`Refusing host adopt --commit: host is already in "${currentMode}" mode.`);
    return 1;
  }
  if (currentMode !== "adopting") {
    console.error(
      `Refusing host adopt --commit: host is in "${currentMode}" mode; run "codeden host adopt --original-retired <instanceId>" and "af hold --global --pause" first.`,
    );
    return 1;
  }

  const readGlobalHold = opts.readGlobalHold ?? readGlobalHoldFromAf;
  let globalHold: AdoptGlobalHoldInput | null;
  try {
    globalHold = await readGlobalHold(home);
  } catch (error) {
    const detail = error instanceof Error ? error.message : String(error);
    console.error(`Refusing host adopt --commit: ${detail}`);
    return 1;
  }

  const adoptHost = opts.adoptHost ?? adoptRestoredHost;
  let result: AdoptRestoredHostResult;
  try {
    result = await adoptHost({
      homeDir: home,
      globalHold,
      modeFile,
      writeMode: async (nextMode) => {
        if (nextMode !== "boot-hold") {
          throw new Error(`Refusing unexpected post-adopt host mode "${nextMode}"`);
        }
        await runHostctl({ kind: "adopt-commit" });
      },
    });
  } catch (error) {
    if (error instanceof HostAdoptError) {
      console.error(`Host adopt failed (${error.code}): ${error.message}`);
      return 1;
    }
    const detail = error instanceof Error ? error.message : String(error);
    console.error(`Host adopt failed: ${detail}`);
    return 1;
  }

  const output = {
    ok: result.ok,
    mode: result.mode,
    dbPath: result.dbPath,
    installTokenReissued: result.installTokenReissued,
    runnerTokenReissued: result.runnerTokenReissued,
    sessionsWiped: result.sessionsWiped,
    qaSanitization: result.qaSanitization,
  };
  if (opts.json) {
    console.log(JSON.stringify(output, null, 2));
  } else {
    console.log(`Host adoption committed; mode is now "${result.mode}".`);
    console.log(
      `Install and runner tokens reissued; wiped ${result.sessionsWiped} session(s); sanitized ${result.qaSanitization.unknownAttempts} unfinished QA attempt(s).`,
    );
    console.log('Run "codeden host resume" when ready to start normal operation.');
  }
  return 0;
}

/** `codeden host <status|resume|adopt>`: inspect and manage headless host boot-guard mode (§7.4). */
export async function hostCommand(
  home: string,
  args: readonly string[],
  opts: HostCommandOptions = {},
): Promise<number> {
  const subcommand = args[0];
  if (!subcommand || subcommand === "help") {
    console.log(HOST_HELP);
    return 0;
  }
  if (args.length > 1) {
    console.error(`Unexpected extra arguments for "codeden host ${subcommand}".\n\n${HOST_HELP}`);
    return 2;
  }
  if (subcommand === "status") {
    return hostStatusCommand(home, opts);
  }
  if (subcommand === "resume") {
    return hostResumeCommand(home, opts);
  }
  if (subcommand === "adopt") {
    return hostAdoptCommand(home, opts);
  }
  console.error(`Unknown host subcommand "${subcommand}".\n\n${HOST_HELP}`);
  return 2;
}

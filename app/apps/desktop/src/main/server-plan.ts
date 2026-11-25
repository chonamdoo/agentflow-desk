import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, renameSync, unlinkSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { HealthResponse, ServerLock } from "@codeden/contracts";

/** Files the desktop app reads in the CodeDen home (same layout as the server's `homePaths`). */
export function homeFiles(home: string) {
  return {
    token: join(home, "install-token"),
    serverLock: join(home, "server.json"),
    runnerLock: join(home, "runner", "runner.json"),
    logs: join(home, "logs"),
    /** The app's Chromium profile, window state and logs live here, next to the data. */
    desktop: join(home, "desktop"),
    desktopBackend: join(home, "desktop", "backend.json"),
  };
}

export interface DesktopBackendRecord {
  pid: number;
  port: number;
  home: string;
  entry: string;
  startedAt: string;
  processStartTime: string;
  commandLine: string;
}

export interface ProcessIdentity {
  startTime: string;
  commandLine: string;
}

export type BackendRecoveryResult =
  | { outcome: "none" }
  | { outcome: "cleaned-stale"; pid: number }
  | { outcome: "healthy"; pid: number; port: number }
  | { outcome: "refused-mismatch"; pid: number }
  | { outcome: "recovered"; pid: number; signal: "SIGTERM" | "SIGKILL" }
  | { outcome: "still-alive"; pid: number };

export interface RecoverBackendDeps {
  readBackend(file: string): unknown;
  removeBackend(file: string): void;
  readServerLock(file: string): unknown;
  removeServerLock(file: string): void;
  isAlive(pid: number): boolean;
  healthy(port: number): Promise<boolean>;
  inspectProcess(pid: number): ProcessIdentity | null;
  sendSignal(pid: number, signal: "SIGTERM" | "SIGKILL"): void;
  sleep(ms: number): Promise<void>;
  now(): number;
}

export interface RecoverBackendOptions {
  log?: (message: string) => void;
  signal?: AbortSignal;
  termGraceMs?: number;
  killGraceMs?: number;
  pollIntervalMs?: number;
  deps?: Partial<RecoverBackendDeps>;
}

/** Either attach to a live server for this home (started by `codeden`), or start our own. */
export type ServerPlan = { kind: "attach"; lock: ServerLock } | { kind: "start" };

export interface PlanDeps {
  readLock(file: string): unknown;
  isAlive(pid: number): boolean;
  /** `/api/health` on that port answers as CodeDen. */
  healthy(port: number): Promise<boolean>;
}

/**
 * Decide how to get a server (§17): the same home as `npx codeden` means the same data, so a
 * server already running for it (lock file, live pid, answering `/api/health`) is reused;
 * otherwise the app starts one. A stale or unreadable lock means start.
 */
export async function planServer(home: string, deps: PlanDeps = defaultDeps): Promise<ServerPlan> {
  const lock = liveLock(home, deps);
  if (!lock) return { kind: "start" };
  return (await deps.healthy(lock.port)) ? { kind: "attach", lock } : { kind: "start" };
}

export async function mayReconnect(home: string, deps: PlanDeps = defaultDeps): Promise<boolean> {
  const lock = liveLock(home, deps);
  return lock === null || (await deps.healthy(lock.port));
}

function liveLock(home: string, deps: PlanDeps): ServerLock | null {
  const parsed = ServerLock.safeParse(deps.readLock(homeFiles(home).serverLock));
  return parsed.success && deps.isAlive(parsed.data.pid) ? parsed.data : null;
}

/** The install token, or null when the home has none yet (the server creates it). */
export function readToken(home: string): string | null {
  try {
    const token = readFileSync(homeFiles(home).token, "utf8").trim();
    return token.length >= 32 ? token : null;
  } catch {
    return null;
  }
}

export function isProcessAlive(pid: number): boolean {
  if (!Number.isSafeInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    if (process.platform === "linux") {
      try {
        const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
        const rparen = stat.lastIndexOf(")");
        if (rparen !== -1 && stat[rparen + 2] === "Z") return false;
      } catch {
        return false;
      }
    }
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === "EPERM";
  }
}

export function isProtectedPid(pid: number): boolean {
  return !Number.isSafeInteger(pid) || pid <= 1 || pid === process.pid || pid === process.ppid;
}

export function parseDesktopBackendRecord(raw: unknown): DesktopBackendRecord | null {
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) return null;
  const candidate = raw as Record<string, unknown>;
  const { pid, port, home, entry, startedAt, processStartTime, commandLine } = candidate;
  if (typeof pid !== "number" || !Number.isSafeInteger(pid) || pid <= 0) return null;
  if (typeof port !== "number" || !Number.isSafeInteger(port) || port < 1 || port > 65535) {
    return null;
  }
  if (typeof home !== "string" || home.trim().length === 0) return null;
  if (typeof entry !== "string" || entry.trim().length === 0) return null;
  if (typeof startedAt !== "string" || startedAt.trim().length === 0) return null;
  if (typeof processStartTime !== "string" || processStartTime.trim().length === 0) return null;
  if (typeof commandLine !== "string" || commandLine.trim().length === 0) return null;
  return { pid, port, home, entry, startedAt, processStartTime, commandLine };
}

function normalizeWhitespace(value: string): string {
  return value.trim().replace(/\s+/g, " ");
}

function hasCommandFragment(commandLine: string, fragment: string): boolean {
  const hay = normalizeWhitespace(commandLine);
  const needle = normalizeWhitespace(fragment);
  if (!needle) return false;
  let idx = hay.indexOf(needle);
  while (idx !== -1) {
    const beforeOk = idx === 0 || hay[idx - 1] === " ";
    const afterIdx = idx + needle.length;
    const afterOk = afterIdx === hay.length || hay[afterIdx] === " ";
    if (beforeOk && afterOk) return true;
    idx = hay.indexOf(needle, idx + 1);
  }
  return false;
}

export function inspectProcess(pid: number): ProcessIdentity | null {
  if (!Number.isSafeInteger(pid) || pid <= 1) return null;
  if (process.platform === "win32") return null;
  if (process.platform === "linux") {
    try {
      const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
      const rparen = stat.lastIndexOf(")");
      if (rparen === -1) return null;
      const fields = stat
        .slice(rparen + 2)
        .trim()
        .split(/\s+/);
      const state = fields[0];
      const startTime = fields[19];
      if (!state || state === "Z" || !startTime) return null;
      const rawCmd = readFileSync(`/proc/${pid}/cmdline`, "utf8");
      const commandLine = rawCmd.split("\0").filter(Boolean).join(" ").trim();
      if (!commandLine) return null;
      return { startTime, commandLine };
    } catch {
      return null;
    }
  }
  try {
    const env = { ...process.env, LC_ALL: "C", TZ: "UTC" };
    const stateAndStart = execFileSync(
      "/bin/ps",
      ["-ww", "-p", String(pid), "-o", "state=,lstart="],
      {
        encoding: "utf8",
        timeout: 2_000,
        env,
        stdio: ["ignore", "pipe", "ignore"],
      },
    ).trim();
    if (!stateAndStart) return null;
    const firstSpace = stateAndStart.search(/\s/);
    if (firstSpace === -1) return null;
    const state = stateAndStart.slice(0, firstSpace);
    const startTime = normalizeWhitespace(stateAndStart.slice(firstSpace + 1));
    if (!state || state.startsWith("Z") || !startTime) return null;
    const commandLine = execFileSync("/bin/ps", ["-ww", "-p", String(pid), "-o", "args="], {
      encoding: "utf8",
      timeout: 2_000,
      env,
      stdio: ["ignore", "pipe", "ignore"],
    }).trim();
    if (!commandLine) return null;
    return { startTime, commandLine };
  } catch {
    return null;
  }
}

export function verifyBackendIdentity(
  record: DesktopBackendRecord,
  expectedHome: string,
  live: ProcessIdentity | null,
): boolean {
  if (isProtectedPid(record.pid)) return false;
  const resolvedHome = resolve(expectedHome);
  if (resolve(record.home) !== resolvedHome) return false;
  if (!live) return false;
  if (normalizeWhitespace(live.startTime) !== normalizeWhitespace(record.processStartTime)) {
    return false;
  }
  if (normalizeWhitespace(live.commandLine) !== normalizeWhitespace(record.commandLine)) {
    return false;
  }
  if (!hasCommandFragment(live.commandLine, record.entry)) return false;
  const hasHomeArg =
    hasCommandFragment(live.commandLine, `--home ${record.home}`) ||
    hasCommandFragment(live.commandLine, `--home ${resolvedHome}`);
  if (!hasHomeArg) return false;
  if (!hasCommandFragment(live.commandLine, "--port")) return false;
  return true;
}

function readJsonFile(file: string): unknown {
  try {
    return JSON.parse(readFileSync(file, "utf8"));
  } catch {
    return null;
  }
}

function removeFileQuietly(file: string): void {
  try {
    unlinkSync(file);
  } catch {
    return;
  }
}

export function readDesktopBackendRecord(home: string): DesktopBackendRecord | null {
  return parseDesktopBackendRecord(readJsonFile(homeFiles(home).desktopBackend));
}

export function writeDesktopBackendRecord(home: string, record: DesktopBackendRecord): void {
  const files = homeFiles(home);
  mkdirSync(files.desktop, { recursive: true });
  const tmp = `${files.desktopBackend}.${process.pid}.${Date.now()}.tmp`;
  writeFileSync(tmp, `${JSON.stringify(record, null, 2)}\n`, { encoding: "utf8", mode: 0o600 });
  renameSync(tmp, files.desktopBackend);
}

export function clearDesktopBackendRecord(home: string, expectedPid?: number): void {
  const files = homeFiles(home);
  if (expectedPid !== undefined) {
    const current = parseDesktopBackendRecord(readJsonFile(files.desktopBackend));
    if (current && current.pid !== expectedPid) return;
  }
  removeFileQuietly(files.desktopBackend);
}

export function recordDesktopBackend(
  home: string,
  info: { pid: number; port: number; entry: string },
  inspect: (pid: number) => ProcessIdentity | null = inspectProcess,
): DesktopBackendRecord | null {
  if (isProtectedPid(info.pid)) return null;
  const identity = inspect(info.pid);
  if (!identity) return null;
  const record: DesktopBackendRecord = {
    pid: info.pid,
    port: info.port,
    home: resolve(home),
    entry: resolve(info.entry),
    startedAt: new Date().toISOString(),
    processStartTime: identity.startTime,
    commandLine: identity.commandLine,
  };
  writeDesktopBackendRecord(home, record);
  return record;
}

function sendVerifiedSignal(pid: number, signal: "SIGTERM" | "SIGKILL"): void {
  if (isProtectedPid(pid)) {
    throw new Error(`Refusing to signal protected pid ${pid}`);
  }
  try {
    process.kill(pid, signal);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ESRCH") return;
    throw error;
  }
}

const defaultRecoverDeps: RecoverBackendDeps = {
  readBackend: readJsonFile,
  removeBackend: removeFileQuietly,
  readServerLock: readJsonFile,
  removeServerLock: removeFileQuietly,
  isAlive: isProcessAlive,
  healthy: (port) => serverHealthy(`http://127.0.0.1:${port}`),
  inspectProcess,
  sendSignal: sendVerifiedSignal,
  sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
  now: () => Date.now(),
};

function removeMatchingServerLock(
  serverLockFile: string,
  expectedPid: number,
  deps: RecoverBackendDeps,
): void {
  const parsed = ServerLock.safeParse(deps.readServerLock(serverLockFile));
  if (parsed.success && parsed.data.pid === expectedPid) {
    deps.removeServerLock(serverLockFile);
  }
}

async function waitForExit(
  pid: number,
  graceMs: number,
  pollIntervalMs: number,
  deps: RecoverBackendDeps,
  signal?: AbortSignal,
): Promise<boolean> {
  const deadline = deps.now() + graceMs;
  while (!signal?.aborted) {
    if (!deps.isAlive(pid)) return true;
    const remaining = deadline - deps.now();
    if (remaining <= 0) break;
    await deps.sleep(Math.min(pollIntervalMs, remaining));
  }
  return !deps.isAlive(pid);
}

export async function recoverOrphanedBackend(
  home: string,
  opts: RecoverBackendOptions = {},
): Promise<BackendRecoveryResult> {
  const deps: RecoverBackendDeps = { ...defaultRecoverDeps, ...opts.deps };
  const files = homeFiles(home);
  const record = parseDesktopBackendRecord(deps.readBackend(files.desktopBackend));
  if (!record) return { outcome: "none" };
  if (isProtectedPid(record.pid)) {
    opts.log?.(`server: refusing to signal protected pid ${record.pid} from backend.json`);
    deps.removeBackend(files.desktopBackend);
    return { outcome: "refused-mismatch", pid: record.pid };
  }
  if (!deps.isAlive(record.pid)) {
    deps.removeBackend(files.desktopBackend);
    removeMatchingServerLock(files.serverLock, record.pid, deps);
    opts.log?.(`server: cleaned stale backend.json for exited pid ${record.pid}`);
    return { outcome: "cleaned-stale", pid: record.pid };
  }
  if (await deps.healthy(record.port)) {
    return { outcome: "healthy", pid: record.pid, port: record.port };
  }
  if (opts.signal?.aborted) return { outcome: "none" };
  const live = deps.inspectProcess(record.pid);
  if (!verifyBackendIdentity(record, home, live)) {
    opts.log?.(
      `server: refusing to signal pid ${record.pid} from backend.json (identity mismatch)`,
    );
    deps.removeBackend(files.desktopBackend);
    return { outcome: "refused-mismatch", pid: record.pid };
  }
  const termGraceMs = opts.termGraceMs ?? 3_000;
  const killGraceMs = opts.killGraceMs ?? 2_000;
  const pollIntervalMs = opts.pollIntervalMs ?? 50;
  opts.log?.(
    `server: recovering frozen own backend pid ${record.pid} on port ${record.port} (SIGTERM)`,
  );
  deps.sendSignal(record.pid, "SIGTERM");
  if (await waitForExit(record.pid, termGraceMs, pollIntervalMs, deps, opts.signal)) {
    deps.removeBackend(files.desktopBackend);
    removeMatchingServerLock(files.serverLock, record.pid, deps);
    return { outcome: "recovered", pid: record.pid, signal: "SIGTERM" };
  }
  if (opts.signal?.aborted) return { outcome: "still-alive", pid: record.pid };
  const rechecked = deps.inspectProcess(record.pid);
  if (!verifyBackendIdentity(record, home, rechecked)) {
    if (!deps.isAlive(record.pid)) {
      deps.removeBackend(files.desktopBackend);
      removeMatchingServerLock(files.serverLock, record.pid, deps);
      return { outcome: "recovered", pid: record.pid, signal: "SIGTERM" };
    }
    opts.log?.(`server: refusing to escalate pid ${record.pid} to SIGKILL (identity changed)`);
    deps.removeBackend(files.desktopBackend);
    return { outcome: "refused-mismatch", pid: record.pid };
  }
  opts.log?.(`server: escalating frozen own backend pid ${record.pid} to SIGKILL`);
  deps.sendSignal(record.pid, "SIGKILL");
  if (await waitForExit(record.pid, killGraceMs, pollIntervalMs, deps, opts.signal)) {
    deps.removeBackend(files.desktopBackend);
    removeMatchingServerLock(files.serverLock, record.pid, deps);
    return { outcome: "recovered", pid: record.pid, signal: "SIGKILL" };
  }
  return { outcome: "still-alive", pid: record.pid };
}

const defaultDeps: PlanDeps = {
  readLock: readJsonFile,
  isAlive: isProcessAlive,
  healthy: (port) => serverHealthy(`http://127.0.0.1:${port}`),
};

export async function serverHealthy(url: string): Promise<boolean> {
  try {
    const res = await fetch(new URL("/api/health", url), {
      signal: AbortSignal.timeout(2000),
    });
    return res.ok && HealthResponse.safeParse(await res.json()).success;
  } catch {
    return false;
  }
}

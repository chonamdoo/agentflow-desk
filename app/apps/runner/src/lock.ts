import { createHash, randomUUID } from "node:crypto";
import {
  closeSync,
  existsSync,
  fstatSync,
  linkSync,
  openSync,
  readdirSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { basename, dirname, join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { parseArgs } from "node:util";
import { RUNNER_SHUTDOWN_GRACE_MS, RunnerLock, RunnerShutdownHealth } from "@codeden/contracts";
import type { ProcessRow } from "./process/inside";
import { processTable } from "./process/table";
import {
  getProcessStartTime,
  isAlive,
  killTree,
  type PosixProcessEntry,
  type PosixTreeCleanup,
  waitForExit,
} from "./process/tree";

/** Lock files owned by runners in this process (several embedded runners in tests). */
const activeLocks = new Set<string>();

function shutdownFile(lockFile: string): string {
  return `${lockFile}.shutdown`;
}

function shutdownGeneration(lock: RunnerLock): string {
  return createHash("sha256").update(lock.token).digest("hex");
}

function cleanupFile(lockFile: string): string {
  return `${lockFile}.cleanup`;
}

function isCleanupEntry(row: Partial<PosixProcessEntry> | null): row is PosixProcessEntry {
  return (
    typeof row?.pid === "number" &&
    Number.isSafeInteger(row.pid) &&
    row.pid > 1 &&
    typeof row.ppid === "number" &&
    Number.isSafeInteger(row.ppid) &&
    row.ppid >= 0 &&
    Number.isFinite(row.startedAt) &&
    (row.pgid == null || (Number.isSafeInteger(row.pgid) && row.pgid > 0)) &&
    (row.sessionId == null || typeof row.sessionId === "string") &&
    (row.sessionLeader === undefined || typeof row.sessionLeader === "boolean")
  );
}

export function readTreeCleanup(lockFile: string, lock: RunnerLock): PosixTreeCleanup | undefined {
  let raw: string;
  try {
    raw = readFileSync(cleanupFile(lockFile), "utf8");
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
    throw error;
  }
  const { generation, tree } = JSON.parse(raw) as {
    generation: string;
    tree: PosixTreeCleanup;
  };
  if (generation !== shutdownGeneration(lock)) return undefined;
  if (
    !isCleanupEntry(tree?.root) ||
    tree.root.pid !== lock.pid ||
    !Array.isArray(tree.known) ||
    !tree.known.every(isCleanupEntry) ||
    !Number.isFinite(tree.rootObservedAt) ||
    (tree.orphanedAt !== undefined && !Number.isFinite(tree.orphanedAt))
  )
    throw new Error(`Invalid process cleanup state for runner (pid ${lock.pid})`);
  return tree;
}

/** Read the shutdown deadline published by this lock generation, even when health stalls. */
export function readShutdownDeadline(lockFile: string, lock: RunnerLock): number | undefined {
  try {
    const { generation, deadline } = JSON.parse(readFileSync(shutdownFile(lockFile), "utf8")) as {
      generation?: unknown;
      deadline?: unknown;
    };
    if (
      generation === shutdownGeneration(lock) &&
      typeof deadline === "number" &&
      Number.isSafeInteger(deadline)
    ) {
      return deadline;
    }
  } catch {
    return undefined;
  }
}

export function readLock(lockFile: string): RunnerLock | undefined {
  try {
    const parsed = RunnerLock.safeParse(JSON.parse(readFileSync(lockFile, "utf8")));
    return parsed.success ? parsed.data : undefined;
  } catch {
    return undefined;
  }
}

/**
 * Liveness check beyond "the pid exists": the runner answers `/health` with its token.
 * Guards against pid reuse after a crash left a stale lock file.
 */
export async function probeRunner(lock: RunnerLock, timeoutMs = 3_000) {
  if (!isAlive(lock.pid)) return "unreachable";
  try {
    const res = await fetch(`http://127.0.0.1:${lock.port}/health`, {
      headers: { authorization: `Bearer ${lock.token}` },
      signal: AbortSignal.timeout(timeoutMs),
    });
    if (!res.ok) return "unreachable";
    const body: unknown = await res.json().catch((error: unknown) => {
      if (!(error instanceof SyntaxError)) throw error;
      return null;
    });
    return RunnerShutdownHealth.safeParse(body).success ? "shuttingDown" : "ready";
  } catch {
    return "unreachable";
  }
}

function isRunnerScript(scriptPath: string | undefined): boolean {
  if (!scriptPath) return false;
  const normalized = scriptPath.replace(/\\/g, "/");
  const scriptBase = normalized.split("/").pop()?.toLowerCase() ?? "";
  if (/^runner(?:\.[cm]?[jt]s)?$/i.test(scriptBase)) {
    return true;
  }
  if (
    /^(?:main|index)\.[cm]?[jt]s$/i.test(scriptBase) &&
    /(?:^|\/)runner\/(?:src|dist)\//i.test(normalized)
  ) {
    return true;
  }
  return false;
}

const RUNTIME_EXES = new Set([
  "node",
  "node.exe",
  "bun",
  "bun.exe",
  "tsx",
  "deno",
  "deno.exe",
  "electron",
  "electron.exe",
]);

const RUNTIME_VALUE_FLAGS = new Set([
  "-r",
  "--require",
  "--import",
  "--loader",
  "--experimental-loader",
]);
const RUNTIME_SWITCHES = new Set([
  "--inspect",
  "--inspect-brk",
  "--enable-source-maps",
  "--no-warnings",
]);

export const runnerArgOptions = {
  home: { type: "string" },
  fake: { type: "boolean", default: false },
  "no-builtin": { type: "boolean", default: false },
  replay: { type: "string", multiple: true },
  "mcp-upstream": { type: "string" },
  opencode: { type: "string" },
  backend: { type: "string" },
} as const;

function runnerArguments(args: string[], exe: string): number | undefined {
  const base = exe.split(/[\\/]/).pop()?.toLowerCase() ?? "";
  if (/^(?:codeden-)?runner(?:\.exe)?$/.test(base)) return 0;
  const app = /^(?:codeden|agentflow(?: desk)?)(?:\.exe)?$/.test(base);
  if (app && args[0] === "runner") return 1;
  const selfExe = process.execPath.split(/[\\/]/).pop()?.toLowerCase();
  if (
    !app &&
    !RUNTIME_EXES.has(base) &&
    base !== selfExe &&
    !/^(?:codeden|agentflow) helper/.test(base)
  ) {
    return undefined;
  }

  let index = 0;
  while (args[index]?.startsWith("-")) {
    const token = args[index] ?? "";
    if (token === "--") {
      index += 1;
      break;
    }
    const [flag = ""] = token.split("=", 1);
    if (RUNTIME_VALUE_FLAGS.has(flag)) {
      index += token === flag ? 2 : 1;
    } else if (RUNTIME_SWITCHES.has(flag)) {
      index += 1;
    } else {
      return undefined;
    }
  }
  return isRunnerScript(args[index]) ? index + 1 : undefined;
}

function flatExecutable(line: string, exe: string | null): [string, string] {
  const knownExe = [exe, process.execPath].find((path) => path && line.startsWith(`${path} `));
  if (knownExe) return [knownExe, line.slice(knownExe.length + 1)];
  const first = /^(?:"([^"]+)"|'([^']+)'|(\S+))(?:\s|$)/.exec(line);
  const path = first?.[1] ?? first?.[2] ?? first?.[3] ?? "";
  if (first?.[3] && /^(?:\/|\w:\/)/.test(path) && !existsSync(path)) {
    const bundle =
      /^((?:\/|\w:\/).*?\.app\/Contents\/(?:MacOS|Frameworks\/[^/]+\.app\/Contents\/MacOS)\/(?:AgentFlow Desk|(?:CodeDen|AgentFlow) Helper(?: \([^)]*\))?|\S+))(?:\s|$)/i.exec(
        line,
      );
    if (bundle?.[1] && existsSync(bundle[1])) {
      return [exe ?? bundle[1], line.slice(bundle[0].length)];
    }
  }
  return [exe ?? path, line.slice(first?.[0].length ?? 0)];
}

function flatEntrypointArgs(text: string): { args: string[]; ends: number[] } {
  const args: string[] = [];
  const ends: number[] = [];
  const words = [...text.matchAll(/"([^"]*)"|'([^']*)'|(\S+)/g)];
  const absolutePath = /^(?:[\\/]|\w:[\\/])/;
  const scriptSuffix = /\.[cm]?[jt]sx?$/i;
  for (let index = 0; index < words.length; index++) {
    const match = words[index];
    if (!match || match[0] === "--home" || match[0].startsWith("--home=")) break;
    let value = match[1] ?? match[2] ?? match[0];
    let end = match.index + match[0].length;
    if (match[3] && absolutePath.test(value) && !scriptSuffix.test(value) && !existsSync(value)) {
      for (let next = index + 1; next < words.length; next++) {
        const part = words[next];
        const tail = part?.[3];
        if (!part || !tail || tail.startsWith("-") || absolutePath.test(tail)) break;
        if (!scriptSuffix.test(tail)) continue;
        if (/[\\/]/.test(tail)) {
          const pathEnd = part.index + tail.length;
          const path = text.slice(match.index, pathEnd);
          const archive = /^(.*?\.asar)(?:[\\/])/.exec(path)?.[1];
          if (existsSync(path) || (archive && existsSync(archive))) {
            end = pathEnd;
            value = path;
            index = next;
          }
        }
        break;
      }
    }
    args.push(value);
    ends.push(end);
  }
  return { args, ends };
}

const FLAT_RUNNER_FLAG = new RegExp(
  ` (?=--(?:${Object.keys(runnerArgOptions).join("|")})(?:[ =]|$)|--(?: |$))`,
);

function flatRunnerArgs(rest: string): string[] {
  const args: string[] = [];
  while (rest.length > 0) {
    const flag = /^--[^ =]+/.exec(rest)?.[0];
    if (flag === undefined) return [...args, rest];
    rest = rest.slice(flag.length);
    const option = runnerArgOptions[flag.slice(2) as keyof typeof runnerArgOptions];
    if (option?.type !== "string") {
      args.push(flag);
      if (rest && !rest.startsWith(" ")) return [...args, rest];
      rest = rest.slice(1);
      continue;
    }
    const equals = rest.startsWith("=");
    if (!equals && !rest.startsWith(" ")) return [...args, flag];
    rest = rest.slice(1);
    const quoted = /^(?:"([^"]*)"|'([^']*)')(?= |$)/.exec(rest);
    const end = quoted?.[0].length ?? rest.search(FLAT_RUNNER_FLAG);
    const value = quoted?.[1] ?? quoted?.[2] ?? rest.slice(0, end < 0 ? undefined : end);
    if (equals) args.push(`${flag}=${value}`);
    else args.push(flag, value);
    rest = end < 0 ? "" : rest.slice(end + 1);
  }
  return args;
}

function passesHome(row: ProcessRow, home: string): boolean {
  if (!home) return false;
  let args: string[];
  if (row.argv?.length) {
    const [exe = "", ...runtimeArgs] = row.argv;
    const index = runnerArguments(runtimeArgs, row.exe ?? exe);
    if (index === undefined) return false;
    args = runtimeArgs.slice(index);
  } else {
    const [exe, rest] = flatExecutable(row.commandLine ?? "", row.exe);
    const { args: runtimeArgs, ends } = flatEntrypointArgs(rest);
    const index = runnerArguments(runtimeArgs, exe);
    if (index === undefined) return false;
    args = flatRunnerArgs(index === 0 ? rest : rest.slice((ends[index - 1] ?? 0) + 1));
  }

  try {
    const actual = parseArgs({ args, options: runnerArgOptions, allowPositionals: false }).values
      .home;
    if (actual === home) return true;
    if (!actual) return false;
    try {
      return realpathSync(actual) === realpathSync(home);
    } catch {
      return false;
    }
  } catch {
    return false;
  }
}

export function isLockOwner(row: ProcessRow | undefined, lock: RunnerLock, home: string): boolean {
  if (
    row?.pid !== lock.pid ||
    row.startedAt === null ||
    (!row.commandLine && (!row.argv || row.argv.length === 0))
  ) {
    return false;
  }
  const written = Date.parse(lock.startedAt);
  return row.startedAt <= written && passesHome(row, home);
}

interface FileIdentity {
  dev: bigint;
  ino: bigint;
  raw: string;
}

function readIdentity(file: string): FileIdentity | undefined {
  let fd: number;
  try {
    fd = openSync(file, "r");
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined;
    throw error;
  }
  try {
    const { dev, ino } = fstatSync(fd, { bigint: true });
    return { dev, ino, raw: readFileSync(fd, "utf8") };
  } finally {
    closeSync(fd);
  }
}

function sameInode(a: FileIdentity, b: FileIdentity): boolean {
  return a.dev === b.dev && a.ino === b.ino;
}

function sameGeneration(a?: FileIdentity, b?: FileIdentity): boolean {
  if (!a || !b) return a === b;
  return sameInode(a, b) && a.raw === b.raw;
}

function sameOwner(a: RunnerLock | undefined, b: RunnerLock): boolean {
  return a?.pid === b.pid && a.token === b.token && a.startedAt === b.startedAt;
}

function claimOwner(
  file: string,
  identity: FileIdentity,
): { pid?: number; startedAt?: number; ownerFile?: string } {
  if (identity.raw) {
    try {
      const { pid, nonce, startedAt } = JSON.parse(identity.raw) as {
        pid?: number;
        nonce?: string;
        startedAt?: number;
      };
      if (typeof pid === "number" && Number.isSafeInteger(pid) && pid > 0) {
        const ownerFile =
          typeof nonce === "string" && /^[0-9a-f-]{36}$/.test(nonce)
            ? `${file}.${pid}.${nonce}`
            : undefined;
        const verifiedStart =
          typeof startedAt === "number" && Number.isFinite(startedAt) ? startedAt : undefined;
        return {
          pid,
          ...(verifiedStart !== undefined ? { startedAt: verifiedStart } : {}),
          ownerFile,
        };
      }
    } catch {}
    return {};
  }
  const prefix = `${basename(file)}.`;
  for (const entry of readdirSync(dirname(file))) {
    if (!entry.startsWith(prefix)) continue;
    const match = /^(\d+)\.[0-9a-f-]{36}$/.exec(entry.slice(prefix.length));
    const pid = Number(match?.[1]);
    if (!Number.isSafeInteger(pid) || pid <= 0) continue;
    const ownerFile = join(dirname(file), entry);
    const owner = readIdentity(ownerFile);
    if (owner && sameInode(identity, owner)) return { pid, ownerFile };
  }
  return {};
}

class LockGuard {
  private readonly db: DatabaseSync;
  readonly lockFile: string;
  readonly claimFile: string;

  constructor(file: string) {
    this.lockFile = join(realpathSync(dirname(file)), basename(file));
    this.claimFile = `${this.lockFile}.claim`;
    this.db = new DatabaseSync(`${this.claimFile}.sqlite`, { timeout: 5_000 });
  }

  run<T>(action: () => T): T {
    this.db.exec("BEGIN IMMEDIATE");
    try {
      return action();
    } finally {
      this.db.exec("ROLLBACK");
    }
  }

  removeClaim(identity: FileIdentity, ownerFile?: string): void {
    if (!sameGeneration(readIdentity(this.claimFile), identity)) return;
    rmSync(this.claimFile);
    if (ownerFile) {
      const owner = readIdentity(ownerFile);
      if (owner && sameInode(identity, owner)) rmSync(ownerFile);
    }
  }

  close(): void {
    this.db.close();
  }
}

type AcquireResult =
  | { acquired: true }
  | {
      acquired: false;
      needsSelfStart?: boolean;
      blockedBy?: { identity: FileIdentity; pid: number; startedAt?: number };
    };

class RunnerOwnership {
  private identity: FileIdentity | undefined;
  private ownerFile: string | undefined;
  private generation: FileIdentity | undefined;
  private published: FileIdentity | undefined;

  constructor(
    private readonly guard: LockGuard,
    private readonly tracksActiveLock = true,
  ) {}

  tryAcquire(selfStartedAt?: number | null, staleIdentity?: FileIdentity): AcquireResult {
    return this.guard.run(() => {
      const file = this.guard.claimFile;
      const current = readIdentity(file);
      if (current) {
        const owner = claimOwner(file, current);
        if (staleIdentity && sameGeneration(current, staleIdentity)) {
          this.guard.removeClaim(current, owner.ownerFile);
        } else if (owner.pid === undefined) {
          return { acquired: false };
        } else if (isAlive(owner.pid)) {
          return {
            acquired: false,
            blockedBy: { identity: current, pid: owner.pid, startedAt: owner.startedAt },
          };
        } else {
          this.guard.removeClaim(current, owner.ownerFile);
        }
      }

      if (selfStartedAt === undefined) {
        return { acquired: false, needsSelfStart: true };
      }

      const nonce = randomUUID();
      const ownerFile = `${file}.${process.pid}.${nonce}`;
      writeFileSync(
        ownerFile,
        JSON.stringify({
          pid: process.pid,
          nonce,
          ...(selfStartedAt !== null ? { startedAt: selfStartedAt } : {}),
        }),
        {
          flag: "wx",
          mode: 0o600,
        },
      );
      try {
        linkSync(ownerFile, file);
      } catch (error) {
        rmSync(ownerFile);
        if ((error as NodeJS.ErrnoException).code === "EEXIST") return { acquired: false };
        throw error;
      }
      this.ownerFile = ownerFile;
      this.identity = readIdentity(ownerFile);
      this.generation = readIdentity(this.guard.lockFile);
      return { acquired: true };
    });
  }

  verifyGeneration(): void {
    if (
      !sameGeneration(readIdentity(this.guard.claimFile), this.identity) ||
      !sameGeneration(readIdentity(this.guard.lockFile), this.generation)
    ) {
      throw new Error("Lock generation changed or owned by another runner");
    }
  }

  publish<T>(lock: RunnerLock, initialize: () => T): T {
    return this.guard.run(() => {
      this.verifyGeneration();
      const tmp = `${this.guard.lockFile}.${process.pid}.tmp`;
      writeFileSync(tmp, `${JSON.stringify(lock, null, 2)}\n`, { mode: 0o600 });
      renameSync(tmp, this.guard.lockFile);
      rmSync(shutdownFile(this.guard.lockFile), { force: true });
      rmSync(cleanupFile(this.guard.lockFile), { force: true });
      this.published = readIdentity(this.guard.lockFile);
      const initialized = initialize();
      this.releaseWhileGuarded();
      return initialized;
    });
  }

  yieldClaim(): void {
    this.guard.run(() => this.releaseWhileGuarded());
  }

  treeCleanup(lock: RunnerLock) {
    const file = cleanupFile(this.guard.lockFile);
    return {
      previous: readTreeCleanup(this.guard.lockFile, lock),
      save: (tree: PosixTreeCleanup) => {
        this.verifyGeneration();
        const temp = `${file}.${process.pid}.tmp`;
        writeFileSync(temp, JSON.stringify({ generation: shutdownGeneration(lock), tree }), {
          mode: 0o600,
        });
        renameSync(temp, file);
      },
    };
  }

  finishTreeCleanup(removeLock = false): void {
    this.guard.run(() => {
      this.verifyGeneration();
      rmSync(cleanupFile(this.guard.lockFile), { force: true });
      if (removeLock) {
        rmSync(this.guard.lockFile);
        rmSync(shutdownFile(this.guard.lockFile), { force: true });
      }
    });
  }

  withOwner(action: () => void): boolean {
    return this.guard.run(() => {
      if (!this.published || !sameGeneration(readIdentity(this.guard.lockFile), this.published))
        return false;
      action();
      return true;
    });
  }

  /** Publish the grace period before cleanup can block the runner's HTTP and WebSocket replies. */
  markShuttingDown(lock: RunnerLock, deadline: number): void {
    this.withOwner(() => {
      const file = shutdownFile(this.guard.lockFile);
      const temp = `${file}.${process.pid}.tmp`;
      writeFileSync(temp, JSON.stringify({ generation: shutdownGeneration(lock), deadline }), {
        mode: 0o600,
      });
      renameSync(temp, file);
    });
  }

  /** Remove the lock file if it still belongs to this process. */
  release(): void {
    try {
      this.guard.run(() => {
        this.releaseWhileGuarded();
        const activeClaim = readIdentity(this.guard.claimFile);
        if (!this.published || !sameGeneration(readIdentity(this.guard.lockFile), this.published))
          return;
        if (activeClaim || existsSync(cleanupFile(this.guard.lockFile))) return;
        rmSync(this.guard.lockFile);
        rmSync(shutdownFile(this.guard.lockFile), { force: true });
      });
    } finally {
      if (this.tracksActiveLock) activeLocks.delete(this.guard.lockFile);
      this.guard.close();
    }
  }

  private releaseWhileGuarded(): void {
    if (this.identity) this.guard.removeClaim(this.identity, this.ownerFile);
    this.identity = undefined;
  }
}

async function waitForShutdownRelease(
  lockFile: string,
  lock: RunnerLock,
  deadline: number,
  healthPollMs: number,
): Promise<void> {
  const pollMs = Math.max(50, healthPollMs);
  let nextProbeAt = Date.now() + pollMs;
  while (isCurrentLock(lockFile, lock) && isAlive(lock.pid)) {
    const now = Date.now();
    const remaining = deadline - now;
    if (remaining <= 0) return;
    if (now >= nextProbeAt) {
      const health = await probeRunner(lock, Math.min(10_000, remaining));
      if (health === "ready" && isCurrentLock(lockFile, lock) && isAlive(lock.pid)) {
        throw new Error(`Another runner (pid ${lock.pid}) is already running for this home`);
      }
      nextProbeAt = Date.now() + pollMs;
      continue;
    }
    await new Promise((resolve) => setTimeout(resolve, Math.min(50, remaining)));
  }
}

/** Throw when another live runner owns this home; claim the lock for this process. */
export async function assertSingleInstance(
  lockFile: string,
  home: string,
  log: (message: string) => void = () => {},
  opts?: { shutdownGraceMs?: number; healthPollMs?: number },
): Promise<RunnerOwnership> {
  const guard = new LockGuard(lockFile);
  if (activeLocks.has(guard.lockFile)) {
    guard.close();
    throw new Error("Another runner is already running for this home");
  }
  activeLocks.add(guard.lockFile);
  const claim = new RunnerOwnership(guard);
  try {
    const shutdownGraceMs = opts?.shutdownGraceMs ?? RUNNER_SHUTDOWN_GRACE_MS;
    const healthPollMs = opts?.healthPollMs ?? 1_000;
    let deadline = Date.now() + 5_000;
    let selfStartedAt: number | null | undefined;
    let staleClaim: FileIdentity | undefined;
    let shutdownToken: string | undefined;
    let shutdownDeadline = 0;
    for (;;) {
      const attempt = claim.tryAcquire(selfStartedAt, staleClaim);
      staleClaim = undefined;
      if (attempt.acquired) {
        const lock = readLock(lockFile);
        if (!lock) break;
        const pending = readTreeCleanup(lockFile, lock);
        if (!pending && (lock.pid === process.pid || !isAlive(lock.pid))) break;
        if (
          !pending &&
          readShutdownDeadline(lockFile, lock) === undefined &&
          !(shutdownToken === lock.token && Date.now() >= shutdownDeadline)
        ) {
          const health = await probeRunner(lock, 10_000);
          if (health === "ready" && readShutdownDeadline(lockFile, lock) === undefined) {
            throw new Error(`Another runner (pid ${lock.pid}) is already running for this home`);
          }
          if (health === "shuttingDown" && shutdownToken !== lock.token) {
            shutdownToken = lock.token;
            shutdownDeadline = Date.now() + shutdownGraceMs;
          }
        }
        const knownDeadline =
          readShutdownDeadline(lockFile, lock) ??
          (shutdownToken === lock.token ? shutdownDeadline : 0);
        const activeDeadline =
          knownDeadline > Date.now() && isAlive(lock.pid)
            ? knownDeadline
            : await stopUnresponsiveRunner(lockFile, lock, home, claim, log);
        if (activeDeadline === undefined) break;
        claim.yieldClaim();
        await waitForShutdownRelease(lockFile, lock, activeDeadline, healthPollMs);
        deadline = Date.now() + 5_000;
        continue;
      }
      if (attempt.needsSelfStart) {
        selfStartedAt = await getProcessStartTime(process.pid);
        continue;
      }
      if (attempt.blockedBy?.startedAt !== undefined) {
        const liveStart = await getProcessStartTime(attempt.blockedBy.pid);
        if (liveStart !== null && liveStart !== attempt.blockedBy.startedAt) {
          staleClaim = attempt.blockedBy.identity;
          continue;
        }
      }
      if (Date.now() >= deadline)
        throw new Error("Failed to acquire runner lock claim within timeout");
      await new Promise((resolve) => setTimeout(resolve, 50));
    }

    claim.verifyGeneration();
    return claim;
  } catch (error) {
    claim.release();
    throw error;
  }
}

async function stopUnresponsiveRunner(
  lockFile: string,
  lock: RunnerLock,
  home: string,
  claim: RunnerOwnership,
  log: (message: string) => void,
): Promise<number | undefined> {
  const cleanup = claim.treeCleanup(lock);
  const activeDeadline = () => {
    const deadline = readShutdownDeadline(lockFile, lock);
    return deadline !== undefined && deadline > Date.now() && isAlive(lock.pid)
      ? deadline
      : undefined;
  };
  let waitUntil = activeDeadline();
  if (waitUntil !== undefined) return waitUntil;
  let expectedStart = cleanup.previous?.root.startedAt;
  if (expectedStart === undefined) {
    const rows = await processTable(lock.pid).catch(() => [] as ProcessRow[]);
    if (!isAlive(lock.pid)) return undefined;
    const target = rows.find((row) => row.pid === lock.pid);
    waitUntil = activeDeadline();
    if (waitUntil !== undefined) return waitUntil;
    if (target?.startedAt != null && target.startedAt > Date.parse(lock.startedAt))
      return undefined;
    if (!target || !isLockOwner(target, lock, home)) {
      throw new Error(`Could not verify previous runner process (pid ${lock.pid})`);
    }
    expectedStart = target.startedAt;
  }
  const verifyIdentity = (rootAlive: boolean, startedAt: number | null): boolean => {
    claim.verifyGeneration();
    waitUntil = activeDeadline();
    if (waitUntil !== undefined) return false;
    if (rootAlive && startedAt !== expectedStart) {
      throw new Error("Previous runner process identity changed");
    }
    return true;
  };

  log(`runner pid ${lock.pid} holds the lock but does not answer; stopping it`);
  const stopped = await killTree(lock.pid, 5_000, verifyIdentity, {
    waitForTreeMs: 5_000,
    cleanup,
  });
  if (waitUntil !== undefined) return waitUntil;
  const exited = stopped !== false && (await waitForExit(lock.pid, 5_000));
  claim.verifyGeneration();
  if (!exited) {
    throw new Error(
      `Failed to stop previous runner (pid ${lock.pid}); refusing to start duplicate runner`,
    );
  }
  claim.finishTreeCleanup();
  return undefined;
}

export function isCurrentLock(lockFile: string, lock: RunnerLock): boolean {
  return sameOwner(readLock(lockFile), lock);
}

export async function withStopClaim<T>(
  lockFile: string,
  lock: RunnerLock,
  stop: (claim: RunnerOwnership) => Promise<T>,
): Promise<T | undefined> {
  const guard = new LockGuard(lockFile);
  const claim = new RunnerOwnership(guard, false);
  try {
    if (!claim.tryAcquire(await getProcessStartTime(process.pid)).acquired) return undefined;
    if (!isCurrentLock(guard.lockFile, lock)) return undefined;
    return await stop(claim);
  } finally {
    claim.release();
  }
}

import { readFileSync } from "node:fs";
import { RUNNER_SHUTDOWN_GRACE_MS, RunnerLock, RunnerShutdownHealth } from "@codeden/contracts";
import {
  activeLocks,
  type FileIdentity,
  LockGuard,
  RunnerOwnership,
  readShutdownDeadline,
  readTreeCleanup,
} from "./lock-claim";
import { isLockOwner } from "./lock-owner";
import type { ProcessRow } from "./process/inside";
import { processTable } from "./process/table";
import {
  getProcessStartTime,
  isAlive,
  killTree,
  type PosixProcessEntry,
  waitForExit,
} from "./process/tree";

export { readShutdownDeadline, readTreeCleanup } from "./lock-claim";
export { isLockOwner, runnerArgOptions } from "./lock-owner";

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

function sameOwner(a: RunnerLock | undefined, b: RunnerLock): boolean {
  return a?.pid === b.pid && a.token === b.token && a.startedAt === b.startedAt;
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
  let expected = cleanup.previous?.root;
  if (!expected) {
    const rows = await processTable(lock.pid).catch(() => [] as ProcessRow[]);
    const target = rows.find((row) => row.pid === lock.pid);
    waitUntil = activeDeadline();
    if (waitUntil !== undefined) return waitUntil;
    if (target?.startedAt != null && target.startedAt > Date.parse(lock.startedAt))
      return undefined;
    if (!target || !isLockOwner(target, lock, home)) {
      if (!isAlive(lock.pid)) return undefined;
      throw new Error(`Could not verify previous runner process (pid ${lock.pid})`);
    }
    if (!target.windowsCreationTime && !isAlive(lock.pid)) return undefined;
    expected = target;
  }
  const verifyIdentity = (
    rootAlive: boolean,
    startedAt: number | null,
    row?: PosixProcessEntry,
  ): boolean => {
    claim.verifyGeneration();
    waitUntil = activeDeadline();
    if (waitUntil !== undefined) return false;
    if (
      rootAlive &&
      (startedAt !== expected.startedAt ||
        expected.windowsCreationTime !== row?.windowsCreationTime ||
        (expected.processInstance !== undefined &&
          expected.processInstance !== row?.processInstance))
    ) {
      throw new Error("Previous runner process identity changed");
    }
    return true;
  };

  log(`runner pid ${lock.pid} holds the lock but does not answer; stopping it`);
  const stopped = await killTree(lock.pid, 5_000, verifyIdentity, {
    waitForTreeMs: 5_000,
    verifiedRoot: expected,
    cleanup,
  });
  if (waitUntil !== undefined) return waitUntil;
  const exited =
    stopped !== false && (process.platform === "win32" || (await waitForExit(lock.pid, 5_000)));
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

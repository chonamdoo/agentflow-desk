import { dirname } from "node:path";
import {
  CODEDEN_VERSION,
  RUNNER_PROTOCOL_VERSION,
  RUNNER_SHUTDOWN_GRACE_MS,
  type RunnerLock,
  RunnerToServerMessage,
} from "@codeden/contracts";
import WebSocket from "ws";
import {
  isCurrentLock,
  isLockOwner,
  probeRunner,
  readLock,
  readShutdownDeadline,
  readTreeCleanup,
  withStopClaim,
} from "./lock";
import type { ProcessRow } from "./process/inside";
import { processTable } from "./process/table";
import { isAlive, killTree, waitForExit } from "./process/tree";

const stopping = new Map<string, Promise<number | undefined>>();

/**
 * Ask a runner to shut down over its protocol (`hello` + `runner.shutdown`), so it closes
 * sessions and kills its process trees itself. Resolves true when the request was accepted.
 */
export function requestShutdown(lock: RunnerLock, timeoutMs = 5_000): Promise<boolean> {
  return new Promise((resolve) => {
    const ws = new WebSocket(`ws://127.0.0.1:${lock.port}/runner`, {
      headers: { authorization: `Bearer ${lock.token}` },
    });
    const done = (ok: boolean) => {
      clearTimeout(timer);
      ws.removeAllListeners();
      ws.on("error", () => undefined);
      ws.terminate();
      resolve(ok);
    };
    const timer = setTimeout(() => done(false), timeoutMs);
    ws.on("open", () => {
      ws.send(
        JSON.stringify({
          type: "hello",
          protocolVersion: RUNNER_PROTOCOL_VERSION,
          serverVersion: CODEDEN_VERSION,
        }),
      );
    });
    ws.on("message", (data) => {
      const parsed = RunnerToServerMessage.safeParse(JSON.parse(data.toString()));
      if (!parsed.success) return;
      const msg = parsed.data;
      if (msg.type === "welcome") {
        ws.send(
          JSON.stringify({ type: "command", id: "shutdown", command: { name: "runner.shutdown" } }),
        );
      } else if (msg.type === "reject") {
        done(false);
      } else if (msg.type === "result" && msg.id === "shutdown") {
        done(msg.ok);
      }
    });
    ws.on("error", () => done(false));
    ws.on("close", () => done(false));
  });
}

async function waitForGracefulExit(
  lockFile: string,
  lock: RunnerLock,
  deadline: number,
): Promise<boolean> {
  while (isAlive(lock.pid) && isCurrentLock(lockFile, lock)) {
    const remaining = deadline - Date.now();
    if (remaining <= 0) return false;
    await new Promise((resolve) => setTimeout(resolve, Math.min(50, remaining)));
  }
  return true;
}

/**
 * Stop the runner for a home (`codeden stop`): graceful shutdown request first, then a
 * process-tree kill if it is still alive. Returns the stopped pid, or undefined when no
 * runner was running.
 */
export async function stopRunner(
  lockFile: string,
  timeoutMs = RUNNER_SHUTDOWN_GRACE_MS,
  home = dirname(dirname(lockFile)),
): Promise<number | undefined> {
  const lock = readLock(lockFile);
  if (!lock) return undefined;
  if (!isCurrentLock(lockFile, lock)) return undefined;
  let stop = stopping.get(lock.token);
  if (!stop) {
    if (!isAlive(lock.pid) && !readTreeCleanup(lockFile, lock)) return undefined;
    stop = stopGeneration(lockFile, lock, timeoutMs, home).finally(() =>
      stopping.delete(lock.token),
    );
    stopping.set(lock.token, stop);
  }
  return stop;
}

async function stopGeneration(
  lockFile: string,
  lock: RunnerLock,
  graceMs: number,
  home: string,
): Promise<number | undefined> {
  let deadline = readShutdownDeadline(lockFile, lock);
  if (deadline === undefined && !readTreeCleanup(lockFile, lock)) {
    const confirmed = (await requestShutdown(lock)) || (await probeRunner(lock)) === "shuttingDown";
    deadline =
      readShutdownDeadline(lockFile, lock) ?? (confirmed ? Date.now() + graceMs : undefined);
  }
  for (;;) {
    if (
      deadline !== undefined &&
      (await waitForGracefulExit(lockFile, lock, deadline)) &&
      !readTreeCleanup(lockFile, lock)
    )
      return lock.pid;
    if (!isCurrentLock(lockFile, lock)) return undefined;
    deadline = undefined;
    const result = await withStopClaim(lockFile, lock, async (claim) => {
      const cleanup = claim.treeCleanup(lock);
      let expected = cleanup.previous?.root;
      if (!expected) {
        if (!isAlive(lock.pid)) return undefined;
        const rows = await processTable(lock.pid).catch(() => [] as ProcessRow[]);
        const target = rows.find((row) => row.pid === lock.pid);
        if (!target || !isLockOwner(target, lock, home) || !isCurrentLock(lockFile, lock))
          return undefined;
        expected = target;
      }
      const activeDeadline = () => {
        const published = readShutdownDeadline(lockFile, lock);
        return published !== undefined && published > Date.now() && isAlive(lock.pid)
          ? published
          : undefined;
      };
      deadline = activeDeadline();
      if (deadline !== undefined) return undefined;
      const stopped = await killTree(
        lock.pid,
        2_000,
        (rootAlive, currentStart, row) => {
          if (!isCurrentLock(lockFile, lock)) return false;
          claim.verifyGeneration();
          deadline = activeDeadline();
          return (
            deadline === undefined &&
            (!rootAlive ||
              (currentStart === expected.startedAt &&
                expected.windowsCreationTime === row?.windowsCreationTime &&
                (expected.processInstance === undefined ||
                  expected.processInstance === row?.processInstance)))
          );
        },
        { waitForTreeMs: 5_000, verifiedRoot: expected, cleanup },
      );
      if (
        deadline !== undefined ||
        stopped === false ||
        (process.platform !== "win32" && !(await waitForExit(lock.pid, 5_000)))
      )
        return undefined;
      if (!isCurrentLock(lockFile, lock)) return undefined;
      claim.finishTreeCleanup(true);
      return lock.pid;
    });
    if (deadline !== undefined) continue;
    return result;
  }
}

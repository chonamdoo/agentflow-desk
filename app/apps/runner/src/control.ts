import { dirname } from "node:path";
import {
  CODEDEN_VERSION,
  RUNNER_PROTOCOL_VERSION,
  RUNNER_SHUTDOWN_GRACE_MS,
  type RunnerLock,
  RunnerToServerMessage,
} from "@codeden/contracts";
import WebSocket from "ws";
import { isCurrentLock, isLockOwner, probeRunner, readLock, removeLockGeneration } from "./lock";
import type { ProcessRow } from "./process/inside";
import { processTable } from "./process/table";
import { isAlive, killTree, waitForExit } from "./process/tree";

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
  });
}

async function waitForGracefulExit(
  lockFile: string,
  lock: RunnerLock,
  timeoutMs: number,
  healthPollMs = 1_000,
): Promise<boolean> {
  const deadline = Date.now() + timeoutMs;
  const pollMs = Math.max(50, healthPollMs);
  let nextProbeAt = Date.now() + pollMs;
  while (Date.now() < deadline) {
    if (!isAlive(lock.pid)) return true;
    if (Date.now() >= nextProbeAt && isCurrentLock(lockFile, lock)) {
      const probeTimeout = Math.min(10_000, Math.max(100, deadline - Date.now()));
      const health = await probeRunner(lock, probeTimeout);
      if (!isAlive(lock.pid)) return true;
      if (health !== "shuttingDown" && isCurrentLock(lockFile, lock)) return false;
      nextProbeAt = Date.now() + pollMs;
    }
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  return !isAlive(lock.pid);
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
  if (!lock || !isAlive(lock.pid)) return undefined;
  if (!isCurrentLock(lockFile, lock)) return undefined;
  if (
    ((await requestShutdown(lock)) || (await probeRunner(lock)) === "shuttingDown") &&
    (await waitForGracefulExit(lockFile, lock, timeoutMs))
  )
    return lock.pid;
  if (!isAlive(lock.pid) || !isCurrentLock(lockFile, lock)) return undefined;
  const rows = await processTable().catch(() => [] as ProcessRow[]);
  const target = rows.find((row) => row.pid === lock.pid);
  if (!target || !isLockOwner(target, lock, home)) return undefined;
  if (!isCurrentLock(lockFile, lock)) return undefined;
  await killTree(lock.pid, 2_000, (rootAlive, currentStart) => {
    if (!isCurrentLock(lockFile, lock)) return false;
    return !rootAlive || currentStart === target.startedAt;
  });
  const exited = await waitForExit(lock.pid, 5_000);
  // A killed runner cannot remove its own lock file.
  if (!exited) return undefined;
  removeLockGeneration(lockFile, lock);
  return lock.pid;
}

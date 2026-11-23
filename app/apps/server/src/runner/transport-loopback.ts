import { setTimeout as sleep } from "node:timers/promises";
import { RUNNER_SHUTDOWN_GRACE_MS, type RunnerLock } from "@codeden/contracts";
import WebSocket from "ws";
import { type RunnerLaunchConfig, type RunnerStartTimeouts, startRunnerProcess } from "./launcher";
import { probeRunnerLock, readLiveRunnerLock } from "./lock";
import type { RunnerTransport, RunnerTransportHandlers } from "./transport";

export interface FindRunnerOptions {
  home: string;
  lockFile: string;
  /** How to start a runner when none is live; `null` only attaches to an existing one. */
  launch: RunnerLaunchConfig | null;
  startTimeouts?: RunnerStartTimeouts;
  /** Cancels the probe and the start (the client's `stop()`). */
  signal?: AbortSignal;
  log?: (message: string) => void;
  /** About to start a runner process. */
  onStarting: () => void;
  /** A started runner is taking longer than usual. */
  onSlow: () => void;
}

/**
 * The live runner in `lockFile`, or a newly started one (§4.2): a lock whose pid is alive and
 * that answers `/health` with its token as ready is used as is; one answering `shuttingDown: true`
 * is given up to `RUNNER_SHUTDOWN_GRACE_MS` to release its lock or exit before a replacement is
 * started. A replacement lock is probed before attaching to its runner.
 */
export async function findOrStartRunner(opts: FindRunnerOptions): Promise<RunnerLock> {
  let existing = readLiveRunnerLock(opts.lockFile);
  while (existing) {
    const health = await probeRunnerLock(existing, undefined, opts.signal);
    opts.signal?.throwIfAborted();
    if (health === "ready") return existing;
    if (health === "unreachable") {
      opts.log?.(`runner: pid ${existing.pid} does not answer; starting a new runner`);
      break;
    }
    const deadline = Date.now() + RUNNER_SHUTDOWN_GRACE_MS;
    const token = existing.token;
    let nextProbeAt = Date.now() + 1_000;
    while (existing?.token === token) {
      const now = Date.now();
      const remaining = deadline - now;
      if (remaining <= 0) break;
      if (now >= nextProbeAt) {
        const nextHealth = await probeRunnerLock(existing, Math.min(3_000, remaining), opts.signal);
        opts.signal?.throwIfAborted();
        existing = readLiveRunnerLock(opts.lockFile);
        if (existing?.token === token && nextHealth === "ready") return existing;
        nextProbeAt = Date.now() + 1_000;
        continue;
      }
      await sleep(Math.min(50, remaining), undefined, { signal: opts.signal });
      existing = readLiveRunnerLock(opts.lockFile);
    }
    if (existing?.token === token) {
      opts.log?.(`runner: pid ${existing.pid} did not finish shutting down in time`);
      break;
    }
  }
  opts.signal?.throwIfAborted();
  if (!opts.launch) throw new Error("No live runner and launching is disabled");
  opts.log?.("runner: starting a new runner process");
  opts.onStarting();
  return startRunnerProcess({
    launch: opts.launch,
    home: opts.home,
    lockFile: opts.lockFile,
    stale: existing,
    timeouts: opts.startTimeouts,
    signal: opts.signal,
    onSlow: ({ pid, elapsedMs }) => {
      const s = Math.round(elapsedMs / 1000);
      opts.log?.(`runner: pid ${pid} is still starting after ${s} s; waiting for it`);
      opts.onSlow();
    },
  });
}

/**
 * The `loopback` transport: the runner's WebSocket on `127.0.0.1`, authenticated with the
 * token from its lock file. Resolves once the socket is open; rejects if it fails before, or
 * when `signal` aborts first, which drops the socket at once, even while the runner has not
 * answered the upgrade yet (the client's `stop()` never waits on a hung runner).
 */
export function openLoopbackTransport(
  lock: RunnerLock,
  handlers: RunnerTransportHandlers,
  signal?: AbortSignal,
): Promise<RunnerTransport> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) return reject(new Error("Runner connection cancelled"));
    const ws = new WebSocket(`ws://127.0.0.1:${lock.port}/runner`, {
      headers: { authorization: `Bearer ${lock.token}` },
    });
    let opened = false;
    let lastError: Error | undefined;
    const cancel = () => {
      reject(new Error("Runner connection cancelled"));
      ws.terminate();
    };
    signal?.addEventListener("abort", cancel, { once: true });
    const transport: RunnerTransport = {
      send: (message) => {
        if (ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify(message));
      },
      close: (reason = "server stopping") => {
        if (ws.readyState !== WebSocket.OPEN) return Promise.resolve();
        return new Promise<void>((done) => {
          ws.once("close", () => done());
          ws.close(1000, reason);
          setTimeout(done, 1000).unref();
        });
      },
    };
    ws.on("open", () => {
      // Once open, the client's own abort handling closes it.
      signal?.removeEventListener("abort", cancel);
      opened = true;
      resolve(transport);
    });
    ws.on("message", (data) => {
      let message: unknown;
      try {
        message = JSON.parse(data.toString());
      } catch (error) {
        handlers.log?.(`runner: bad message: ${(error as Error).message}`);
        return;
      }
      handlers.onMessage(message);
    });
    ws.on("error", (error) => {
      lastError = error;
      if (opened) return;
      signal?.removeEventListener("abort", cancel);
      reject(error);
    });
    ws.on("close", () => {
      if (opened) handlers.onClose(lastError?.message);
    });
  });
}

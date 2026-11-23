import { once } from "node:events";
import { existsSync, readFileSync, unlinkSync } from "node:fs";
import { Socket } from "node:net";
import { join } from "node:path";
import { RUNNER_SHUTDOWN_GRACE_MS } from "@codeden/contracts";
import { describe, expect, it, vi } from "vitest";
import { isAlive, Journal, ProcessSupervisor, readLock, stopRunner } from "../src";
import { readShutdownDeadline } from "../src/lock";
import * as table from "../src/process/table";
import * as tree from "../src/process/tree";
import { closedPort, lockOf, useRunnerTakeoverFixture } from "./runner-takeover-fixture";

const fixture = useRunnerTakeoverFixture();

describe("stopRunner forced takeover identity", () => {
  it("kills a hung runner only when entrypoint, --home, and start time match the lock", async () => {
    const { home } = fixture;
    const hung = await fixture.idleProcess(["--home", home]);
    const exited = once(hung, "exit");
    const lockFile = join(home, "runner", "runner.json");
    fixture.writeLockFile(lockOf({ pid: hung.pid, port: await closedPort() }));

    const result = await stopRunner(lockFile, 50);
    expect(result).toBe(hung.pid);
    await exited;
    expect(existsSync(lockFile)).toBe(false);
  });

  it("refuses to kill a process whose command line belongs to another home", async () => {
    const { home } = fixture;
    const other = await fixture.idleProcess(["--home", join(home, "elsewhere")]);
    const lockFile = join(home, "runner", "runner.json");
    const lock = lockOf({ pid: other.pid, port: await closedPort() });
    fixture.writeLockFile(lock);

    const result = await stopRunner(lockFile, 50);
    expect(result).toBeUndefined();
    expect(isAlive(other.pid ?? 0)).toBe(true);
    expect(readLock(lockFile)).toEqual(lock);
  });

  it("aborts forced kill if the lock generation changed before killTree runs", async () => {
    const { home } = fixture;
    const hung = await fixture.idleProcess(["--home", home]);
    const lockFile = join(home, "runner", "runner.json");
    const lock = lockOf({ pid: hung.pid, port: await closedPort() });
    fixture.writeLockFile(lock);
    const replacement = lockOf({ pid: process.pid, token: "z".repeat(64) });
    const tableSpy = vi.spyOn(table, "processTable").mockImplementationOnce(async () => {
      fixture.writeLockFile(replacement);
      return [
        {
          pid: hung.pid ?? 0,
          ppid: process.pid,
          argv: [process.execPath, "runner.js", "--home", home],
          exe: process.execPath,
          commandLine: null,
          cwd: home,
          startedAt: Date.now() - 1_000,
        },
      ];
    });
    const killSpy = vi.spyOn(tree, "killTree");
    try {
      const result = await stopRunner(lockFile, 50);
      expect(result).toBeUndefined();
      expect(killSpy).not.toHaveBeenCalled();
      expect(isAlive(hung.pid ?? 0)).toBe(true);
      expect(readLock(lockFile)).toEqual(replacement);
    } finally {
      tableSpy.mockRestore();
      killSpy.mockRestore();
    }
  });

  it("lets concurrent stops share shutdown grace while the journal blocks health replies", async () => {
    const { home } = fixture;
    const runnerDir = join(home, "runner");
    const lockFile = join(runnerDir, "runner.json");
    const targetPid = process.pid + 1;
    const old = lockOf({ pid: targetPid });
    fixture.writeLockFile(old);
    const journal = new Journal(runnerDir, {
      persistMs: 60_000,
      isLockHeld: () => readLock(lockFile)?.token === old.token,
    });
    const appended = journal.append({ kind: "runner.draining", reason: "stop-grace" });
    journal.ack(appended.seq);

    const alive = vi.spyOn(tree, "isAlive").mockReturnValue(true);
    const tableSpy = vi.spyOn(table, "processTable").mockResolvedValue([
      {
        pid: targetPid,
        ppid: process.pid,
        argv: [process.execPath, "runner.js", "--home", home],
        exe: process.execPath,
        commandLine: null,
        cwd: home,
        startedAt: Date.parse(old.startedAt) - 1_000,
      },
    ]);
    const kill = vi.spyOn(tree, "killTree").mockResolvedValue(undefined);
    const waitExit = vi.spyOn(tree, "waitForExit").mockResolvedValue(false);
    let connected = false;
    const connect = vi.spyOn(Socket.prototype, "connect").mockImplementation(function (
      this: Socket,
    ) {
      if (!connected) {
        connected = true;
        process.nextTick(() => this.destroy(new Error("Runner WebSocket is closed")));
      }
      return this;
    });

    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
    const startedAt = Date.now();
    const probed = Promise.withResolvers<void>();
    const health = vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      probed.resolve();
      const elapsed = Date.now() - startedAt;
      if (elapsed >= 45_000 && elapsed < 64_000) {
        await new Promise((resolve) => setTimeout(resolve, Math.min(3_000, 64_000 - elapsed)));
        if (Date.now() - startedAt < 64_000) {
          throw new DOMException("Health probe timed out", "TimeoutError");
        }
      }
      return Response.json({ ok: false, shuttingDown: true });
    });
    setTimeout(() => {
      journal.close();
      unlinkSync(lockFile);
    }, 64_000);
    const stopping = stopRunner(lockFile);
    void stopping.catch(() => undefined);
    let followUp: ReturnType<typeof stopRunner> | undefined;
    try {
      await probed.promise;
      await vi.advanceTimersByTimeAsync(46_000);
      followUp = stopRunner(lockFile);
      await vi.advanceTimersByTimeAsync(9_500);
      expect(connect).toHaveBeenCalledTimes(1);
      expect(kill).not.toHaveBeenCalled();
      expect(readLock(lockFile)).toEqual(old);

      await vi.advanceTimersByTimeAsync(8_600);
      await expect(stopping).resolves.toBe(targetPid);
      await expect(followUp).resolves.toBe(targetPid);
      expect(kill).not.toHaveBeenCalled();
      expect(JSON.parse(readFileSync(join(runnerDir, "state.json"), "utf8"))).toMatchObject({
        ackedSeq: appended.seq,
        lastSeq: appended.seq,
      });
      expect(readFileSync(join(runnerDir, "journal.jsonl"), "utf8")).toBe("");
    } finally {
      await vi.advanceTimersByTimeAsync(RUNNER_SHUTDOWN_GRACE_MS);
      vi.useRealTimers();
      journal.disable();
      if (existsSync(lockFile)) unlinkSync(lockFile);
      await stopping.catch(() => undefined);
      await followUp?.catch(() => undefined);
      health.mockRestore();
      connect.mockRestore();
      waitExit.mockRestore();
      kill.mockRestore();
      tableSpy.mockRestore();
      alive.mockRestore();
    }
  });

  it("honors the runner's published deadline without an in-flight stop in this process", async () => {
    const { home } = fixture;
    const processes = Promise.withResolvers<void>();
    const killAll = vi
      .spyOn(ProcessSupervisor.prototype, "killAll")
      .mockReturnValue(processes.promise);
    const runner = await fixture.startRunner({ home, killAllGraceMs: 100_000 });
    const { lockFile } = runner;
    const lock = readLock(lockFile);
    if (!lock) throw new Error("Runner did not publish its lock");
    const tableSpy = vi.spyOn(table, "processTable").mockResolvedValue([
      {
        pid: lock.pid,
        ppid: process.ppid,
        argv: [process.execPath, "runner.js", "--home", home],
        exe: process.execPath,
        commandLine: null,
        cwd: home,
        startedAt: Date.parse(lock.startedAt) - 1_000,
      },
    ]);
    const kill = vi.spyOn(tree, "killTree").mockResolvedValue(undefined);
    const waitExit = vi.spyOn(tree, "waitForExit").mockResolvedValue(false);
    const health = vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("No health response"));
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
    const deadline = Date.now() + RUNNER_SHUTDOWN_GRACE_MS;
    const closing = runner.close();
    let followUp: ReturnType<typeof stopRunner> | undefined;
    try {
      expect(readShutdownDeadline(lockFile, lock)).toBe(deadline);
      expect(readShutdownDeadline(lockFile, { ...lock, token: "other" })).toBeUndefined();
      await vi.advanceTimersByTimeAsync(46_000);
      followUp = stopRunner(lockFile);
      await vi.advanceTimersByTimeAsync(18_999);
      expect(kill).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(1);
      await expect(followUp).resolves.toBeUndefined();
      expect(kill).toHaveBeenCalledExactlyOnceWith(lock.pid, 2_000, expect.any(Function), {
        waitForTreeMs: 5_000,
        cleanup: expect.objectContaining({ save: expect.any(Function) }),
        verifiedRoot: expect.objectContaining({
          pid: lock.pid,
          cwd: home,
          startedAt: Date.parse(lock.startedAt) - 1_000,
        }),
      });
      expect(health).not.toHaveBeenCalled();
    } finally {
      processes.resolve();
      await vi.advanceTimersByTimeAsync(RUNNER_SHUTDOWN_GRACE_MS);
      vi.useRealTimers();
      await closing;
      await followUp?.catch(() => undefined);
      expect(readShutdownDeadline(lockFile, lock)).toBeUndefined();
      health.mockRestore();
      waitExit.mockRestore();
      kill.mockRestore();
      tableSpy.mockRestore();
      killAll.mockRestore();
    }
  });
});

import { createHash } from "node:crypto";
import { existsSync, readFileSync, unlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { RUNNER_SHUTDOWN_GRACE_MS } from "@codeden/contracts";
import { describe, expect, it, vi } from "vitest";
import { Journal, readLock } from "../src";
import { assertSingleInstance } from "../src/lock";
import type { ProcessRow } from "../src/process/inside";
import * as table from "../src/process/table";
import * as tree from "../src/process/tree";
import { waitUntil } from "./helpers";
import { lockOf, useRunnerTakeoverFixture } from "./runner-takeover-fixture";

const fixture = useRunnerTakeoverFixture();

describe("starting beside a runner that does not answer (#588)", () => {
  it("yields the claim while the previous runner is shutting down and lets it release its lock", async () => {
    const { home } = fixture;
    const lockFile = join(home, "runner", "runner.json");
    const old = lockOf({ pid: process.pid + 1 });
    fixture.writeLockFile(old);
    const alive = vi.spyOn(tree, "isAlive").mockImplementation(() => true);
    const startTime = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(10_000);
    const kill = vi.spyOn(tree, "killTree").mockResolvedValue(undefined);
    const health = vi
      .spyOn(globalThis, "fetch")
      .mockImplementation(async () => Response.json({ ok: false, shuttingDown: true }));
    const starting = assertSingleInstance(lockFile, home);
    void starting.catch(() => undefined);
    try {
      await waitUntil(() => health.mock.calls.length > 0 && !existsSync(`${lockFile}.claim`));
      expect(readLock(lockFile)).toEqual(old);
      expect(kill).not.toHaveBeenCalled();
      unlinkSync(lockFile);
      await starting;
      expect(kill).not.toHaveBeenCalled();
    } finally {
      if (existsSync(lockFile)) unlinkSync(lockFile);
      (await starting.catch(() => undefined))?.release();
      health.mockRestore();
      kill.mockRestore();
      startTime.mockRestore();
      alive.mockRestore();
    }
  });

  it("waits past 20s during slow graceful shutdown so journal.close() completes without killTree", async () => {
    const { home } = fixture;
    const runnerDir = join(home, "runner");
    const lockFile = join(runnerDir, "runner.json");
    const old = lockOf({ pid: process.pid + 1 });
    fixture.writeLockFile(old);
    const journal = new Journal(runnerDir, {
      persistMs: 60_000,
      isLockHeld: () => readLock(lockFile)?.token === old.token,
    });
    const appended = journal.append({ kind: "runner.draining", reason: "slow-shutdown" });
    journal.ack(appended.seq);

    let oldAlive = true;
    const alive = vi
      .spyOn(tree, "isAlive")
      .mockImplementation((pid) => (pid === old.pid ? oldAlive : true));
    const startTime = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(10_000);
    const kill = vi.spyOn(tree, "killTree").mockResolvedValue(undefined);
    const health = vi
      .spyOn(globalThis, "fetch")
      .mockImplementation(async () => Response.json({ ok: false, shuttingDown: true }));

    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
    const starting = assertSingleInstance(lockFile, home);
    void starting.catch(() => undefined);
    try {
      await vi.advanceTimersByTimeAsync(100);
      expect(health).toHaveBeenCalled();
      expect(existsSync(`${lockFile}.claim`)).toBe(false);

      await vi.advanceTimersByTimeAsync(25_000);
      expect(kill).not.toHaveBeenCalled();
      expect(readLock(lockFile)).toEqual(old);

      journal.close();
      unlinkSync(lockFile);
      oldAlive = false;
      await vi.advanceTimersByTimeAsync(100);
      await starting;

      expect(kill).not.toHaveBeenCalled();
      expect(JSON.parse(readFileSync(join(runnerDir, "state.json"), "utf8"))).toMatchObject({
        ackedSeq: appended.seq,
        lastSeq: appended.seq,
      });
      expect(readFileSync(join(runnerDir, "journal.jsonl"), "utf8")).toBe("");
    } finally {
      vi.useRealTimers();
      health.mockRestore();
      kill.mockRestore();
      startTime.mockRestore();
      alive.mockRestore();
      journal.disable();
      if (existsSync(lockFile)) unlinkSync(lockFile);
      (await starting.catch(() => undefined))?.release();
    }
  });

  it("falls back to killTree only after grace expires even if shutdown health stops answering", async () => {
    const { home } = fixture;
    const lockFile = join(home, "runner", "runner.json");
    const targetPid = process.pid + 1;
    const ownerRow = (startedAt: number): ProcessRow => ({
      pid: targetPid,
      ppid: process.pid,
      argv: [process.execPath, "runner.js", "--home", home],
      exe: process.execPath,
      commandLine: null,
      cwd: home,
      startedAt,
    });

    for (const mode of ["unreachable", "grace_expired"] as const) {
      const startedAt = Date.now() - 1_000;
      const old = lockOf({ pid: targetPid, startedAt: new Date(startedAt + 1_000).toISOString() });
      fixture.writeLockFile(old);
      let oldAlive = true;
      let answering = true;
      const alive = vi
        .spyOn(tree, "isAlive")
        .mockImplementation((pid) => (pid === targetPid ? oldAlive : true));
      const startTime = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(10_000);
      const tableSpy = vi.spyOn(table, "processTable").mockResolvedValueOnce([ownerRow(startedAt)]);
      const kill = vi.spyOn(tree, "killTree").mockImplementationOnce(async () => {
        oldAlive = false;
      });
      const waitExitSpy = vi.spyOn(tree, "waitForExit").mockResolvedValueOnce(true);
      const health = vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
        if (!answering) throw new Error("ECONNREFUSED");
        return Response.json({ ok: false, shuttingDown: true });
      });

      vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
      const starting = assertSingleInstance(lockFile, home);
      void starting.catch(() => undefined);
      try {
        await vi.advanceTimersByTimeAsync(100);
        expect(kill).not.toHaveBeenCalled();

        if (mode === "unreachable") {
          answering = false;
          await vi.advanceTimersByTimeAsync(1_200);
          expect(kill).not.toHaveBeenCalled();
        }
        await vi.advanceTimersByTimeAsync(RUNNER_SHUTDOWN_GRACE_MS - 2_000);
        expect(kill).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(2_000);

        await starting;
        expect(kill).toHaveBeenCalledOnce();
      } finally {
        vi.useRealTimers();
        health.mockRestore();
        waitExitSpy.mockRestore();
        kill.mockRestore();
        tableSpy.mockRestore();
        startTime.mockRestore();
        alive.mockRestore();
        if (existsSync(lockFile)) unlinkSync(lockFile);
        (await starting.catch(() => undefined))?.release();
      }
    }
  });

  it("waits for the deadline published while its initial health probe is in flight", async () => {
    const { home } = fixture;
    const lockFile = join(home, "runner", "runner.json");
    const old = lockOf({ pid: process.pid + 1 });
    fixture.writeLockFile(old);
    const response = Promise.withResolvers<Response>();
    const probing = Promise.withResolvers<void>();
    const alive = vi.spyOn(tree, "isAlive").mockReturnValue(true);
    const startTime = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(10_000);
    const tableSpy = vi.spyOn(table, "processTable").mockResolvedValue([
      {
        pid: old.pid,
        ppid: process.pid,
        argv: [process.execPath, "runner.js", "--home", home],
        exe: process.execPath,
        commandLine: null,
        cwd: home,
        startedAt: Date.parse(old.startedAt) - 1_000,
      },
    ]);
    const kill = vi.spyOn(tree, "killTree").mockResolvedValue(undefined);
    const health = vi.spyOn(globalThis, "fetch").mockImplementation(() => {
      probing.resolve();
      return response.promise;
    });
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
    const starting = assertSingleInstance(lockFile, home);
    void starting.catch(() => undefined);
    try {
      await probing.promise;
      writeFileSync(
        `${lockFile}.shutdown`,
        JSON.stringify({
          generation: createHash("sha256").update(old.token).digest("hex"),
          deadline: Date.now() + RUNNER_SHUTDOWN_GRACE_MS,
        }),
      );
      response.resolve(new Response(null, { status: 503 }));
      await vi.advanceTimersByTimeAsync(RUNNER_SHUTDOWN_GRACE_MS - 1);
      expect(kill).not.toHaveBeenCalled();
      expect(existsSync(`${lockFile}.claim`)).toBe(false);
      unlinkSync(lockFile);
      await vi.advanceTimersByTimeAsync(1);
      await starting;
      expect(kill).not.toHaveBeenCalled();
    } finally {
      response.resolve(new Response(null, { status: 503 }));
      if (existsSync(lockFile)) unlinkSync(lockFile);
      await vi.advanceTimersByTimeAsync(RUNNER_SHUTDOWN_GRACE_MS);
      vi.useRealTimers();
      (await starting.catch(() => undefined))?.release();
      health.mockRestore();
      kill.mockRestore();
      tableSpy.mockRestore();
      startTime.mockRestore();
      alive.mockRestore();
    }
  });
});

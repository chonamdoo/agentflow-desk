import { once } from "node:events";
import { existsSync, linkSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it, vi } from "vitest";
import { isAlive, readLock, startRunner } from "../src";
import { assertSingleInstance } from "../src/lock";
import * as table from "../src/process/table";
import * as tree from "../src/process/tree";
import { waitUntil } from "./helpers";
import { closedPort, lockOf, useRunnerTakeoverFixture } from "./runner-takeover-fixture";

const fixture = useRunnerTakeoverFixture();

describe("starting beside a runner that does not answer (#588)", () => {
  it("stops the lock's runner when it is alive but silent", async () => {
    const { home } = fixture;
    const hung = await fixture.idleProcess(["--home", home]);
    const exited = new Promise((resolve) => hung.once("exit", resolve));
    const lock = lockOf({ pid: hung.pid, port: await closedPort() });
    fixture.writeLockFile(lock);

    const runner = await fixture.startRunner({ home, enableFakeProvider: true });
    expect(isAlive(hung.pid ?? 0)).toBe(false);
    await exited;
    expect(readLock(runner.lockFile)?.token).toBe(runner.token);
  });

  it("leaves a process alone that only reused the lock's pid", async () => {
    const { home } = fixture;
    const other = await fixture.idleProcess(["--home", join(home, "elsewhere")]);
    const lock = lockOf({
      pid: other.pid,
      port: await closedPort(),
      startedAt: new Date(0).toISOString(),
    });
    fixture.writeLockFile(lock);

    await fixture.startRunner({ home, enableFakeProvider: true });
    expect(isAlive(other.pid ?? 0)).toBe(true);
  });

  it("keeps the published lock when a live previous process cannot be identified", async () => {
    const { home } = fixture;
    const child = await fixture.idleProcess(["--home", home]);
    const lock = lockOf({ pid: child.pid });
    fixture.writeLockFile(lock);
    const processTable = vi.spyOn(table, "processTable").mockResolvedValueOnce([]);
    const lockFile = join(home, "runner", "runner.json");
    try {
      await expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "Could not verify previous runner process",
      );
      expect(readLock(lockFile)).toEqual(lock);
      expect(existsSync(`${lockFile}.claim`)).toBe(false);
    } finally {
      processTable.mockRestore();
    }
  });

  it("aborts when the lock generation changes as the previous process exits", async () => {
    const { home } = fixture;
    const hung = await fixture.idleProcess(["--home", home]);
    const exited = once(hung, "exit");
    fixture.writeLockFile(lockOf({ pid: hung.pid }));
    const processTable = vi.spyOn(table, "processTable").mockResolvedValueOnce([
      {
        pid: hung.pid ?? 0,
        ppid: process.pid,
        argv: [process.execPath, "runner.js", "--home", home],
        exe: process.execPath,
        commandLine: null,
        cwd: home,
        startedAt: Date.now() - 1_000,
      },
    ]);
    const replacement = lockOf({ pid: process.pid, token: "replacement".repeat(4) });
    const kill = vi.spyOn(tree, "killTree").mockImplementationOnce(async (_pid, _grace, verify) => {
      fixture.writeLockFile(replacement);
      hung.kill("SIGKILL");
      await exited;
      verify?.(false, null);
    });
    const lockFile = join(home, "runner", "runner.json");
    try {
      await expect(startRunner({ home })).rejects.toThrow("Lock generation changed");
      expect(kill).toHaveBeenCalledOnce();
      expect(readLock(lockFile)).toEqual(replacement);
      expect(existsSync(`${lockFile}.claim`)).toBe(false);
    } finally {
      processTable.mockRestore();
      kill.mockRestore();
    }
  });

  it("waits for a live claim regardless of its age", async () => {
    const { home } = fixture;
    const lockFile = join(home, "runner", "runner.json");
    mkdirSync(join(home, "runner"), { recursive: true });
    const claimFile = `${lockFile}.claim`;
    const claim = JSON.stringify({ pid: process.pid, time: Date.now() - 20_000 });
    writeFileSync(claimFile, claim);
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
    try {
      const rejected = expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "Failed to acquire runner lock claim within timeout",
      );
      await vi.advanceTimersByTimeAsync(5_000);
      await rejected;
      expect(readFileSync(claimFile, "utf8")).toBe(claim);
    } finally {
      vi.useRealTimers();
    }
  });

  it("reclaims an empty claim whose creator exited", async () => {
    const { home } = fixture;
    const creator = await fixture.idleProcess(["--home", home]);
    const exited = once(creator, "exit");
    const lockFile = join(home, "runner", "runner.json");
    mkdirSync(join(home, "runner"), { recursive: true });
    const claimFile = `${lockFile}.claim`;
    const ownerFile = `${claimFile}.${creator.pid}.e4a4909e-fea1-4821-bd6c-ab9f0bd40830`;
    writeFileSync(ownerFile, "");
    linkSync(ownerFile, claimFile);
    creator.kill("SIGKILL");
    await exited;

    const ownership = await assertSingleInstance(lockFile, home);
    try {
      expect(JSON.parse(readFileSync(claimFile, "utf8"))).toMatchObject({ pid: process.pid });
      expect(existsSync(ownerFile)).toBe(false);
    } finally {
      ownership.release();
    }
    expect(existsSync(claimFile)).toBe(false);
  });

  it("refuses to start when stopping previous runner times out or fails", async () => {
    const { home } = fixture;
    const hung = await fixture.idleProcess(["--home", home]);
    const lock = lockOf({ pid: hung.pid, port: await closedPort() });
    fixture.writeLockFile(lock);

    const spy = vi.spyOn(tree, "waitForExit").mockResolvedValue(false);
    try {
      await expect(assertSingleInstance(join(home, "runner", "runner.json"), home)).rejects.toThrow(
        `Failed to stop previous runner (pid ${hung.pid}); refusing to start duplicate runner`,
      );
    } finally {
      spy.mockRestore();
    }
  });

  it("reclaims a stale claim whose pid was reused by another process", async () => {
    const { home } = fixture;
    const other = await fixture.idleProcess(["--home", join(home, "elsewhere")]);
    const lockFile = join(home, "runner", "runner.json");
    mkdirSync(join(home, "runner"), { recursive: true });
    const claimFile = `${lockFile}.claim`;
    const nonce = "e4a4909e-fea1-4821-bd6c-ab9f0bd40830";
    const ownerFile = `${claimFile}.${other.pid}.${nonce}`;
    writeFileSync(ownerFile, JSON.stringify({ pid: other.pid, startedAt: 1_000, nonce }));
    linkSync(ownerFile, claimFile);

    const ownership = await assertSingleInstance(lockFile, home);
    try {
      const current = JSON.parse(readFileSync(claimFile, "utf8")) as {
        pid: number;
        startedAt?: number;
        nonce: string;
      };
      expect(current.pid).toBe(process.pid);
      expect(typeof current.startedAt).toBe("number");
      expect(current.nonce).not.toBe(nonce);
      expect(existsSync(ownerFile)).toBe(false);
      expect(isAlive(other.pid ?? 0)).toBe(true);
    } finally {
      ownership.release();
    }
    expect(existsSync(claimFile)).toBe(false);
  });

  it("waits on a claim whose live creator matches pid and startedAt", async () => {
    const { home } = fixture;
    const creator = await fixture.idleProcess(["--home", home]);
    await waitUntil(() => creator.pid !== undefined && isAlive(creator.pid));
    const actualStart = await tree.getProcessStartTime(creator.pid ?? 0);
    expect(actualStart).not.toBeNull();
    const lockFile = join(home, "runner", "runner.json");
    mkdirSync(join(home, "runner"), { recursive: true });
    const claimFile = `${lockFile}.claim`;
    const nonce = "a1b2c3d4-fea1-4821-bd6c-ab9f0bd40831";
    const payload = JSON.stringify({ pid: creator.pid, startedAt: actualStart, nonce });
    writeFileSync(claimFile, payload);
    const startSpy = vi.spyOn(tree, "getProcessStartTime").mockResolvedValue(actualStart);
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "Date"] });
    try {
      const rejected = expect(assertSingleInstance(lockFile, home)).rejects.toThrow(
        "Failed to acquire runner lock claim within timeout",
      );
      await vi.advanceTimersByTimeAsync(5_000);
      await rejected;
      expect(readFileSync(claimFile, "utf8")).toBe(payload);
    } finally {
      vi.useRealTimers();
      startSpy.mockRestore();
    }
  });
});

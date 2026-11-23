import { once } from "node:events";
import { existsSync, linkSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { SessionOptions } from "@codeden/contracts";
import { FakeProvider, type ProviderSession } from "@codeden/providers";
import { describe, expect, it, vi } from "vitest";
import { isAlive, Journal, readLock, startRunner } from "../src";
import { assertSingleInstance } from "../src/lock";
import * as table from "../src/process/table";
import * as tree from "../src/process/tree";
import { TestServer, waitUntil } from "./helpers";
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

class StuckClose extends FakeProvider {
  override async openSession(opts: SessionOptions): Promise<ProviderSession> {
    const session = await super.openSession(opts);
    return Object.assign(session, { close: () => new Promise<void>(() => {}) });
  }
}

class HeldClose extends FakeProvider {
  constructor(private readonly released: Promise<void>) {
    super();
  }

  override async openSession(opts: SessionOptions): Promise<ProviderSession> {
    const session = await super.openSession(opts);
    const close = session.close.bind(session);
    return Object.assign(session, { close: () => this.released.then(close) });
  }
}

async function startFakeSession(server: TestServer, cwd: string): Promise<void> {
  await server.request({
    name: "session.start",
    sessionId: "s1",
    providerId: "fake",
    options: {
      sessionId: "s1",
      role: "agent",
      cwd,
      autonomy: "auto",
      mcpServers: [],
      additionalDirectories: [],
      planMode: false,
    },
  });
}

describe("a runner replaced by another during stuck or closing sessions (#615)", () => {
  it("stops at once without waiting closeGraceMs, writing nothing more to journal or lock", async () => {
    const { home } = fixture;
    const runnerFile = (name: string) => join(home, "runner", name);
    const read = (file: string) => readFileSync(file, "utf8");
    let shutdown = false;
    const runner = await fixture.startRunner({
      home,
      adapters: [new StuckClose()],
      lockCheckMs: 20,
      closeGraceMs: 120_000,
      onShutdown: () => {
        shutdown = true;
      },
    });
    const server = await TestServer.attach(runner);
    await startFakeSession(server, home);
    await waitUntil(() => server.events().length > 0);
    const seq = Math.max(...server.events().map((e) => e.seq));
    server.send({ type: "ack", seq });
    await waitUntil(() => JSON.parse(read(runnerFile("state.json"))).ackedSeq === seq);
    const journal = read(runnerFile("journal.jsonl"));

    const takeover = lockOf({ pid: process.pid + 1 });
    const state = `${JSON.stringify({ runnerId: "kept", lastSeq: 42, ackedSeq: 40 })}\n`;
    writeFileSync(runnerFile("state.json"), state);
    writeFileSync(runner.lockFile, JSON.stringify(takeover));

    await waitUntil(() => shutdown);
    expect(readLock(runner.lockFile)?.token).toBe(takeover.token);
    expect(read(runnerFile("state.json"))).toBe(state);
    expect(read(runnerFile("journal.jsonl"))).toBe(journal);
    await server.close();
  });

  it("writes no journal at close once another runner took over meanwhile", async () => {
    const { home } = fixture;
    const runnerFile = (name: string) => join(home, "runner", name);
    const read = (file: string) => readFileSync(file, "utf8");
    let release = () => {};
    const released = new Promise<void>((resolve) => {
      release = resolve;
    });
    const runner = await fixture.startRunner({ home, adapters: [new HeldClose(released)] });
    const server = await TestServer.attach(runner);
    await startFakeSession(server, home);
    const closing = runner.close();
    const state = `${JSON.stringify({ runnerId: "kept", lastSeq: 42, ackedSeq: 40 })}\n`;
    writeFileSync(runnerFile("state.json"), state);
    writeFileSync(runner.lockFile, JSON.stringify(lockOf({ pid: process.pid + 1 })));
    const journal = read(runnerFile("journal.jsonl"));
    release();
    await closing;
    fixture.runner = undefined;
    expect(read(runnerFile("state.json"))).toBe(state);
    expect(read(runnerFile("journal.jsonl"))).toBe(journal);
    await server.close();
  });
});

describe("a journal another runner took over (#615)", () => {
  const event = { kind: "runner.draining", reason: "test" } as const;
  const read = (file: string) => readFileSync(file, "utf8");

  it("cancels a pending save and then ignores appends, acks and close", () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      const dir = join(fixture.home, "j");
      const journal = new Journal(dir);
      journal.append(event);
      journal.append(event);
      journal.ack(1);
      const files = [read(join(dir, "state.json")), read(join(dir, "journal.jsonl"))];
      journal.handOver();
      vi.advanceTimersByTime(60_000);
      journal.append(event);
      journal.ack(3);
      journal.close();
      expect([read(join(dir, "state.json")), read(join(dir, "journal.jsonl"))]).toEqual(files);
    } finally {
      vi.useRealTimers();
    }
  });

  it("saves nothing once owned says another runner has the files", () => {
    let owned = true;
    const dir = join(fixture.home, "j-owned");
    const journal = new Journal(dir, { owned: () => owned });
    journal.append(event);
    journal.ack(1);
    const files = [read(join(dir, "state.json")), read(join(dir, "journal.jsonl"))];
    owned = false;
    journal.close();
    journal.ack(1);
    expect([read(join(dir, "state.json")), read(join(dir, "journal.jsonl"))]).toEqual(files);
  });
});

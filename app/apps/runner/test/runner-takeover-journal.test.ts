import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { SessionOptions } from "@codeden/contracts";
import { FakeProvider, type ProviderSession } from "@codeden/providers";
import { describe, expect, it, vi } from "vitest";
import { ProcessSupervisor, readLock } from "../src";
import { TestServer, waitUntil } from "./helpers";
import { lockOf, useRunnerTakeoverFixture } from "./runner-takeover-fixture";

const fixture = useRunnerTakeoverFixture();

describe("a runner replaced by another (#588)", () => {
  it("shuts down once its lock names another runner, leaving the new runner's files alone", async () => {
    const { home } = fixture;
    let shutdown = false;
    const runner = await fixture.startRunner({
      home,
      enableFakeProvider: true,
      lockCheckMs: 20,
      onShutdown: () => {
        shutdown = true;
      },
    });
    const server = await TestServer.attach(runner);
    const takeover = lockOf({ pid: process.pid + 1 });
    const stateFile = join(home, "runner", "state.json");
    const state = `${JSON.stringify({ runnerId: "kept", lastSeq: 42, ackedSeq: 40 })}\n`;
    writeFileSync(stateFile, state);
    writeFileSync(runner.lockFile, JSON.stringify(takeover));

    await waitUntil(() => shutdown);
    await waitUntil(() => server.closeCode !== undefined);
    expect(server.closeCode).toBe(4001);
    expect(server.closeReason).toBe("superseded");
    expect(readLock(runner.lockFile)?.token).toBe(takeover.token);
    expect(readFileSync(stateFile, "utf8")).toBe(state);
    await server.close();
  });

  it("superseded runner never overwrites newer runner state on late ack or delayed persist", async () => {
    const { home } = fixture;
    const shutdown = Promise.withResolvers<void>();
    const runner = await fixture.startRunner({
      home,
      enableFakeProvider: true,
      journalPersistMs: 30,
      lockCheckMs: 20,
      onShutdown: () => shutdown.resolve(),
    });
    const server = await TestServer.attach(runner);
    await server.request({
      name: "session.start",
      sessionId: "s-persist",
      providerId: "fake",
      options: {
        sessionId: "s-persist",
        role: "agent",
        cwd: home,
        autonomy: "auto",
        mcpServers: [],
        additionalDirectories: [],
        planMode: false,
      },
    });
    await server.waitFor((message) => message.type === "event");
    const lastEvent = server.events().at(-1);
    if (!lastEvent) throw new Error("Missing runner event");
    const journal = runner.journal;
    if (!journal) throw new Error("Missing runner journal");
    const internals = journal as unknown as { persist(all: boolean): void; writeState(): void };
    const ack = journal.ack.bind(journal);
    const acked = Promise.withResolvers<void>();
    const ackSpy = vi.spyOn(journal, "ack").mockImplementationOnce((seq) => {
      ack(seq);
      acked.resolve();
    });
    const persistSpy = vi.spyOn(internals, "persist");
    const writeStateSpy = vi.spyOn(internals, "writeState");
    const takeover = lockOf({ pid: process.pid + 1 });
    const stateFile = join(home, "runner", "state.json");
    const state = `${JSON.stringify({ runnerId: "kept", lastSeq: 42, ackedSeq: 40 })}\n`;

    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      server.send({ type: "ack", seq: lastEvent.seq });
      await acked.promise;
      expect(journal.isPersistScheduled()).toBe(true);
      writeFileSync(stateFile, state);
      writeFileSync(runner.lockFile, JSON.stringify(takeover));

      vi.advanceTimersByTime(30);
      expect(persistSpy).toHaveBeenCalledExactlyOnceWith(false);
      expect(writeStateSpy).not.toHaveBeenCalled();
      journal.ack(42);
      expect(journal.isPersistScheduled()).toBe(false);
      expect(journal.isDisabled()).toBe(true);
      expect(existsSync(`${stateFile}.tmp`)).toBe(false);
      expect(readFileSync(stateFile, "utf8")).toBe(state);
      expect(server.closeCode).toBeUndefined();
    } finally {
      vi.useRealTimers();
      ackSpy.mockRestore();
      persistSpy.mockRestore();
      writeStateSpy.mockRestore();
    }

    await shutdown.promise;
    await waitUntil(() => server.closeCode !== undefined);
    expect(server.closeCode).toBe(4001);
    expect(server.closeReason).toBe("superseded");
    expect(readFileSync(stateFile, "utf8")).toBe(state);
    expect(readLock(runner.lockFile)?.token).toBe(takeover.token);
    await server.close();
  });

  it("passes delayed acknowledgement disk errors to the runner shutdown callback", async () => {
    const { home } = fixture;
    const shutdown = Promise.withResolvers<Error | undefined>();
    const runner = await fixture.startRunner({
      home,
      journalPersistMs: 30,
      onShutdown: shutdown.resolve,
    });
    const journal = runner.journal;
    if (!journal) throw new Error("Missing runner journal");
    const error = Object.assign(new Error("no space left on device"), { code: "ENOSPC" });
    const writeState = vi.spyOn(journal as unknown as { writeState(): void }, "writeState");
    writeState.mockImplementationOnce(() => {
      throw error;
    });

    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      journal.ack(journal.append({ kind: "runner.draining", reason: "persist" }).seq);
      vi.advanceTimersByTime(30);
      expect(writeState).toHaveBeenCalledOnce();
    } finally {
      vi.useRealTimers();
      writeState.mockRestore();
    }
    expect(await shutdown.promise).toBe(error);
  });

  it("ends sessions whose provider never finishes closing", async () => {
    const { home } = fixture;
    class StuckClose extends FakeProvider {
      override async openSession(opts: SessionOptions): Promise<ProviderSession> {
        const session = await super.openSession(opts);
        return Object.assign(session, { close: () => new Promise<void>(() => {}) });
      }
    }
    const logs: string[] = [];
    const runner = await fixture.startRunner({
      home,
      adapters: [new StuckClose()],
      closeGraceMs: 100,
      log: (m) => logs.push(m),
    });
    const server = await TestServer.attach(runner);
    await server.request({
      name: "session.start",
      sessionId: "s1",
      providerId: "fake",
      options: {
        sessionId: "s1",
        role: "agent",
        cwd: home,
        autonomy: "auto",
        mcpServers: [],
        additionalDirectories: [],
        planMode: false,
      },
    });
    await runner.close();
    expect(logs.some((l) => l.includes("did not close within 100 ms"))).toBe(true);
    await server.close();
  });

  it("bounds supervisor.killAll during close() so journal.close() and lock release still finish", async () => {
    const { home } = fixture;
    const killAllGate = Promise.withResolvers<void>();
    const killAllSpy = vi
      .spyOn(ProcessSupervisor.prototype, "killAll")
      .mockImplementation(() => killAllGate.promise);
    const logs: string[] = [];
    try {
      const runner = await fixture.startRunner({
        home,
        closeGraceMs: 50,
        killAllGraceMs: 50,
        journalPersistMs: 60_000,
        log: (m) => logs.push(m),
      });
      const activeRunner = runner;
      const journal = activeRunner.journal;
      if (!journal) throw new Error("Missing runner journal");
      const appended = journal.append({ kind: "runner.draining", reason: "test" });
      journal.ack(appended.seq);

      await activeRunner.close();
      fixture.runner = undefined;

      expect(logs.some((l) => l.includes("processes did not stop within 50 ms"))).toBe(true);
      expect(existsSync(activeRunner.lockFile)).toBe(false);
      expect(JSON.parse(readFileSync(join(home, "runner", "state.json"), "utf8"))).toMatchObject({
        ackedSeq: appended.seq,
        lastSeq: appended.seq,
      });
    } finally {
      killAllGate.resolve();
      killAllSpy.mockRestore();
    }
  });
});

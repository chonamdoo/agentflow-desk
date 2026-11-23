import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  type AgentEvent,
  RUNNER_PROTOCOL_VERSION,
  type RunnerEvent,
  type RunnerToServerMessage,
} from "@codeden/contracts";
import {
  FakeProvider,
  type ProviderAdapter,
  ProviderRegistry,
  type ProviderSession,
} from "@codeden/providers";
import { WSContext } from "hono/ws";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type RunnerCore, ServerConnection } from "../src/connection";
import { DeltaBatcher } from "../src/delta-batcher";
import { Journal } from "../src/journal";
import { assertSingleInstance } from "../src/lock";
import { SessionHost } from "../src/session-host";
import { draining, ITEM, io, resetIo, THREAD, TURN, textDelta } from "./journal-fixture";

vi.mock("node:fs", async (importOriginal) => {
  const { mockJournalFs } = await import("./journal-fixture");
  return mockJournalFs(await importOriginal<typeof import("node:fs")>());
});

let home: string;

beforeEach(() => {
  home = mkdtempSync(join(tmpdir(), "codeden-journal-cost-"));
  resetIo();
});
afterEach(() => {
  rmSync(home, { recursive: true, force: true });
});

it("coalesces streamed records, respects serialized byte bounds and publishes after append", () => {
  const dir = join(home, "bounded-deltas");
  const seen: number[] = [];
  const journal = new Journal(dir, {
    onAppend: (message) => {
      const written = readFileSync(join(dir, "journal.jsonl"), "utf8");
      expect(written).toContain(`"seq":${message.seq},`);
      seen.push(message.seq);
    },
  });
  for (let i = 0; i < 3; i++) journal.queueDelta(textDelta("\u0000".repeat(10_000)));
  journal.queueDelta(textDelta("y".repeat(140_000)));
  journal.queueDelta(textDelta("last delta"));
  journal.append(draining("fence"));
  expect(io.appendSizes).toHaveLength(5);
  expect(io.appendSizes.filter((bytes) => bytes > 128 * 1024)).toHaveLength(1);
  expect(seen).toEqual([1, 2, 3, 4, 5, 6]);
  expect(journal.queuedBytes).toBe(io.appendSizes.reduce((total, bytes) => total + bytes, 0));
  expect(journal.takeAppendDiagnostics()).toMatchObject({ appendCount: 5 });
  expect(journal.takeAppendDiagnostics()).toMatchObject({ appendCount: 0 });
  journal.close();
  expect(new Journal(dir).after(0).map((event) => event.seq)).toEqual(seen);
});

it("refuses further writes after a torn batch and recovers its complete prefix on restart", () => {
  const dir = join(home, "torn-batch");
  const onAppend = vi.fn();
  const onAppendError = vi.fn();
  const journal = new Journal(dir, { onAppend, onAppendError });
  journal.queueDelta(textDelta("one"));
  journal.queueDelta(textDelta("two"));
  io.tearNextAppend = true;
  expect(() => journal.flushDeltas()).toThrow("simulated torn append");
  expect(onAppend).not.toHaveBeenCalled();
  expect(() => journal.append(draining("stop"))).toThrow("simulated torn append");
  expect(() => journal.close()).toThrow("simulated torn append");
  expect(onAppendError).toHaveBeenCalledExactlyOnceWith(new Error("simulated torn append"));

  const reopened = new Journal(dir);
  expect(reopened.after(0).map((event) => event.seq)).toEqual([1]);
  expect(reopened.append(draining("recovered")).seq).toBe(2);
  reopened.close();
  expect(new Journal(dir).after(0).map((event) => event.seq)).toEqual([1, 2]);
});

it("completes short writes before assigning the next sequence", () => {
  const dir = join(home, "short-write");
  const journal = new Journal(dir);
  io.shortNextAppend = true;
  journal.queueDelta(textDelta("one"));
  journal.queueDelta(textDelta("한글"));
  expect(journal.append(draining("three")).seq).toBe(3);
  expect(io.appendSizes).toHaveLength(3);
  expect(new Journal(dir).after(0).map(({ seq }) => seq)).toEqual([1, 2, 3]);
  journal.close();
});

it("reports both the append error and a failed journal rollback", () => {
  const journal = new Journal(join(home, "failed-rollback"));
  journal.queueDelta(textDelta("one"));
  journal.queueDelta(textDelta("two"));
  io.tearNextAppend = true;
  io.failRollback = true;
  let failure: unknown;
  try {
    journal.flushDeltas();
  } catch (error) {
    failure = error;
  }
  expect(failure).toBeInstanceOf(AggregateError);
  expect((failure as AggregateError).errors.map((error: Error) => error.message)).toEqual([
    "simulated torn append",
    "simulated rollback failure",
  ]);
  expect(() => journal.append(draining("stop"))).toThrow("rollback failed");
});

it("keeps the ownership guard locked through rollback before the next runner appends", async () => {
  const lockFile = join(home, "runner.json");
  const claim = await assertSingleInstance(lockFile, home);
  const generation = {
    pid: process.pid,
    port: 1,
    token: "first".repeat(16),
    runnerId: "runner",
    protocolVersion: RUNNER_PROTOCOL_VERSION,
    version: "test",
    startedAt: new Date().toISOString(),
    providers: [],
  };
  const tryGuard = () =>
    spawnSync(
      process.execPath,
      [
        "-e",
        `
    const { DatabaseSync } = require("node:sqlite");
    const guard = new DatabaseSync(process.argv[1], { timeout: 0 });
    try {
      guard.exec("BEGIN IMMEDIATE; ROLLBACK");
    } catch (error) {
      if (error.errcode !== 5) throw error;
      process.exitCode = 5;
    } finally {
      guard.close();
    }
  `,
        `${lockFile}.claim.sqlite`,
      ],
      { timeout: 5_000 },
    ).status;

  try {
    const old = claim.publish(
      generation,
      () =>
        new Journal(home, {
          withLock: (write) => claim.withOwner(write),
        }),
    );
    expect(tryGuard()).toBe(0);
    const contender = vi.fn(tryGuard);
    io.onRollback = contender;
    old.queueDelta(textDelta("one"));
    old.queueDelta(textDelta("torn"));
    io.tearNextAppend = true;
    expect(() => old.flushDeltas()).toThrow("simulated torn append");
    expect(contender).toHaveBeenCalledOnce();
    expect(contender.mock.results[0]?.value).toBe(5);
  } finally {
    claim.release();
  }

  const next = await assertSingleInstance(lockFile, home);
  try {
    const journal = next.publish(
      { ...generation, token: "next".repeat(16) },
      () =>
        new Journal(home, {
          withLock: (write) => next.withOwner(write),
        }),
    );
    expect(journal.append(draining("two")).seq).toBe(2);
    expect(journal.after(0).map(({ seq }) => seq)).toEqual([1, 2]);
    journal.close();
  } finally {
    next.release();
  }
});

it("replays persisted records first and sends pending deltas once the runner attaches", async () => {
  const sent: RunnerToServerMessage[] = [];
  const journal = new Journal(join(home, "attach-with-pending"), {
    onAppend: (message) => connection.deliver(message),
  });
  const socket = new WSContext({
    readyState: 1,
    send: (data) => sent.push(JSON.parse(String(data))),
    close: () => undefined,
  });
  const connection = new ServerConnection(
    socket,
    { journal, registry: new ProviderRegistry([]) } as RunnerCore,
    () => undefined,
  );
  const sequences = () => sent.flatMap((msg) => (msg.type === "event" ? [msg.seq] : []));
  journal.append(draining("persisted"));
  journal.queueDelta(textDelta("pending"));
  await connection.handle({ type: "resume", lastAckedSeq: 0 });
  expect(sequences()).toEqual([1]);
  await new Promise<void>((resolve) => setImmediate(resolve));
  expect(sequences()).toEqual([1, 2]);
  journal.close();
});

it("flushes a count-bounded stream batch and yields before appending its remainder", async () => {
  const journal = new Journal(join(home, "stream-turn"));
  for (let i = 0; i < 17; i++) journal.queueDelta(textDelta(`chunk ${i}`));
  expect(journal.lastSeq).toBe(16);
  expect(io.appendSizes).toHaveLength(1);
  await new Promise<void>((resolve) => setImmediate(resolve));
  expect(journal.lastSeq).toBe(17);
  expect(io.appendSizes).toHaveLength(2);
  journal.ack(17);
  expect(journal.queuedBytes).toBe(0);
  journal.close();
});

/** A provider whose one session streams `tokens` as one-token text deltas, back to back. */
function streamingProvider(tokens: string[]): ProviderAdapter {
  async function* events(): AsyncGenerator<AgentEvent> {
    yield { type: "thread.started", thread: { id: THREAD } };
    yield { type: "turn.started", threadId: THREAD, turnId: TURN };
    const item = { id: ITEM, kind: "assistant_message" as const, text: "" };
    yield {
      type: "item.started",
      threadId: THREAD,
      turnId: TURN,
      item: { ...item, status: "in_progress" },
    };
    for (const text of tokens) {
      yield {
        type: "item.delta",
        threadId: THREAD,
        turnId: TURN,
        itemId: ITEM,
        delta: { type: "text", text },
      };
    }
    const done = { ...item, text: tokens.join(""), status: "completed" as const };
    yield { type: "item.completed", threadId: THREAD, turnId: TURN, item: done };
    yield { type: "turn.completed", threadId: THREAD, turnId: TURN };
  }
  const session: ProviderSession = {
    events: events(),
    send: async () => {},
    interrupt: async () => {},
    respond: async () => {},
    close: async () => {},
    resumeToken: () => "streaming-1",
  };
  return {
    id: "streaming",
    displayName: "Streaming",
    detect: () => new FakeProvider().detect(),
    capabilities: () => new FakeProvider().capabilities(),
    models: () => [],
    openSession: async () => session,
  };
}

describe("streamed tokens", () => {
  it("are journaled as a few batched deltas, not one durable event per token", async () => {
    const tokens = Array.from({ length: 1000 }, (_, i) => `w${i} `);
    const journaled: RunnerEvent[] = [];
    let exited: () => void = () => {};
    const ended = new Promise<void>((resolve) => {
      exited = resolve;
    });
    // Wired like the runner: the session host emits into the batcher, which journals.
    const deltas = new DeltaBatcher((event) => {
      journaled.push(event);
      if (event.kind === "session.process" && event.state === "exited") exited();
    });
    const registry = new ProviderRegistry([streamingProvider(tokens)]);
    const host = new SessionHost(registry, (event) => deltas.push(event));
    await host.start({
      name: "session.start",
      sessionId: "s1",
      providerId: "streaming",
      checkpoints: false,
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
    await ended;

    const agent = journaled.flatMap((e) => (e.kind === "agent" ? [e.event] : []));
    const items = agent.flatMap((e) => (e.type === "item.delta" ? [e] : []));
    // Nothing is lost or reordered: the deltas still add up to the message, before it completes.
    expect(items.map((d) => (d.delta.type === "text" ? d.delta.text : "")).join("")).toBe(
      tokens.join(""),
    );
    const types = agent.map((e) => e.type);
    expect(types.lastIndexOf("item.delta")).toBeLessThan(types.indexOf("item.completed"));
    // Every journaled event is also a WebSocket send, a server transaction and an ack.
    expect(items.length).toBeLessThanOrEqual(10);
  });
});

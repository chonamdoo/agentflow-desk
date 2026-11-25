import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { AgentEvent, SessionOptions } from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CodexSession } from "../src/codex/session";

const base: SessionOptions = {
  sessionId: "pm-steer-recovery",
  role: "pm",
  cwd: tmpdir(),
  autonomy: "auto",
  mcpServers: [],
  additionalDirectories: [],
  planMode: false,
};

const open: CodexSession[] = [];
const dirs: string[] = [];

afterEach(async () => {
  await Promise.all(open.splice(0).map((s) => s.close()));
  for (const dir of dirs.splice(0)) rmSync(dir, { recursive: true, force: true });
});

function createFakeServer(opts: { resumeFails?: boolean; steerError?: string }) {
  const dir = mkdtempSync(join(tmpdir(), "codeden-codex-steer-"));
  dirs.push(dir);
  const script = join(dir, "server.mjs");
  const log = join(dir, "requests.log");
  writeFileSync(
    script,
    `
import { appendFileSync } from "node:fs";
import { createInterface } from "node:readline";

const logFile = ${JSON.stringify(log)};
const resumeFails = ${JSON.stringify(Boolean(opts.resumeFails))};
const steerError = ${JSON.stringify(opts.steerError ?? "thread not found: thread-1")};
const send = (m) => process.stdout.write(JSON.stringify(m) + "\\n");
let threadSeq = 0;
let turnSeq = 0;

createInterface({ input: process.stdin }).on("line", (line) => {
  const msg = JSON.parse(line);
  if (msg.id === undefined || !msg.method) return;
  appendFileSync(logFile, JSON.stringify({ method: msg.method, params: msg.params }) + "\\n");
  switch (msg.method) {
    case "initialize":
      return send({ id: msg.id, result: { userAgent: "fake-codex/0.172.0" } });
    case "thread/start":
      return send({
        id: msg.id,
        result: { thread: { id: "thread-" + ++threadSeq }, model: "gpt-configured" },
      });
    case "thread/resume":
      if (resumeFails) {
        return send({ id: msg.id, error: { code: -32600, message: "thread not found: " + msg.params?.threadId } });
      }
      return send({
        id: msg.id,
        result: { thread: { id: msg.params?.threadId }, model: "gpt-configured" },
      });
    case "thread/unarchive":
      return send({ id: msg.id, error: { code: -32600, message: "no archived rollout" } });
    case "turn/start": {
      const id = "turn-" + ++turnSeq;
      send({ id: msg.id, result: { turn: { id, status: "inProgress", items: [], error: null } } });
      if (turnSeq === 1) return;
      setTimeout(() => {
        send({ method: "turn/completed", params: { threadId: msg.params.threadId, turn: { id, status: "completed", items: [], error: null } } });
      }, 20);
      return;
    }
    case "turn/steer":
      return send({ id: msg.id, error: { code: -32600, message: steerError } });
    default:
      return send({ id: msg.id, result: {} });
  }
});
`,
  );
  return {
    exe: { kind: "node-script" as const, path: process.execPath, script },
    requests: () =>
      readFileSync(log, "utf8")
        .trim()
        .split("\n")
        .map((line) => JSON.parse(line) as { method: string; params: Record<string, unknown> }),
  };
}

async function startSession(exe: { kind: "node-script"; path: string; script: string }) {
  const session = new CodexSession(base, { executable: exe, idleEvictTimeoutMs: 0 });
  open.push(session);
  const events: AgentEvent[] = [];
  void (async () => {
    for await (const event of session.events as AsyncIterable<AgentEvent>) events.push(event);
  })();
  await session.start();
  return { session, events };
}

describe("Codex turn/steer missing-thread recovery (#659)", () => {
  it("clears stale active turn state on thread not found and lets the next send recover", async () => {
    const fake = createFakeServer({ resumeFails: true });
    const { session, events } = await startSession(fake.exe);

    await session.send({ text: "Initial task", attachments: [] });
    await vi.waitFor(() => expect(events.some((e) => e.type === "turn.started")).toBe(true));

    await expect(session.steer({ text: "Preserved follow-up", attachments: [] })).rejects.toThrow(
      /thread not found/,
    );

    await vi.waitFor(() =>
      expect(
        events.some(
          (e) =>
            e.type === "turn.failed" &&
            e.error.code === "thread_not_found" &&
            e.error.kind === "fatal",
        ),
      ).toBe(true),
    );

    await session.send({ text: "Preserved follow-up", attachments: [] });
    await vi.waitFor(() => expect(events.some((e) => e.type === "turn.completed")).toBe(true));

    expect(session.resumeToken()).toBe("thread-2");
    const calls = fake.requests();
    const starts = calls.filter((c) => c.method === "turn/start");
    expect(starts).toHaveLength(2);
    expect(starts[1]?.params.threadId).toBe("thread-2");
    expect(calls.filter((c) => c.method === "turn/steer")).toHaveLength(1);
    expect(
      calls.filter((c) => c.method === "thread/archive" && c.params.threadId === "thread-1"),
    ).toHaveLength(0);
  });

  it("resumes the same thread on next send when the unloaded thread is still resumable", async () => {
    const fake = createFakeServer({ resumeFails: false });
    const { session, events } = await startSession(fake.exe);

    await session.send({ text: "Initial task", attachments: [] });
    await expect(session.steer({ text: "Steer attempt", attachments: [] })).rejects.toThrow(
      /thread not found/,
    );

    await vi.waitFor(() => expect(events.some((e) => e.type === "turn.failed")).toBe(true));

    await session.send({ text: "Steer attempt", attachments: [] });
    await vi.waitFor(() => expect(events.some((e) => e.type === "turn.completed")).toBe(true));

    expect(session.resumeToken()).toBe("thread-1");
    const starts = fake.requests().filter((c) => c.method === "turn/start");
    expect(starts).toHaveLength(2);
    expect(starts[1]?.params.threadId).toBe("thread-1");
  });

  it("keeps the active turn running when turn/steer fails for another reason", async () => {
    const fake = createFakeServer({ steerError: "invalid input payload" });
    const { session, events } = await startSession(fake.exe);

    await session.send({ text: "Initial task", attachments: [] });
    await expect(session.steer({ text: "Bad steer", attachments: [] })).rejects.toThrow(
      /invalid input payload/,
    );

    expect(events.some((e) => e.type === "turn.failed")).toBe(false);
    await expect(session.send({ text: "Should wait", attachments: [] })).rejects.toThrow(
      /A turn is already running/,
    );
  });
});

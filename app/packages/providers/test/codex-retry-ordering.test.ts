import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { AgentEvent, type SessionOptions } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { CodexEventMapper } from "../src/codex/mapper";
import type { ServerNotification } from "../src/codex/protocol";
import { CodexSession } from "../src/codex/session";

const fakeCodex = {
  kind: "node-script" as const,
  path: process.execPath,
  script: join(import.meta.dirname, "fixtures", "fake-codex", "app-server.mjs"),
};

const baseSessionOpts: SessionOptions = {
  sessionId: "s-retry",
  role: "agent",
  cwd: tmpdir(),
  autonomy: "auto",
  mcpServers: [],
  additionalDirectories: [],
  planMode: false,
};

const openSessions: CodexSession[] = [];
const tempDirs: string[] = [];

afterEach(async () => {
  await Promise.all(openSessions.splice(0).map((s) => s.close()));
  for (const dir of tempDirs.splice(0)) rmSync(dir, { recursive: true, force: true });
  for (const key of [
    "FAKE_CODEX_LOG",
    "FAKE_CODEX_ARCHIVE",
    "FAKE_CODEX_REQUESTS",
    "FAKE_CODEX_TURN",
  ]) {
    delete process.env[key];
  }
});

async function waitFor(predicate: () => boolean, timeoutMs = 4000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (!predicate()) {
    if (Date.now() > deadline) throw new Error("Timed out waiting for condition");
    await new Promise((r) => setTimeout(r, 10));
  }
}

describe("T3-P1-3 Codex capacity-backoff retry ordering and reconfigure guard", () => {
  it("emits monotonic terminal-failure:<turnId>:<seq> IDs and preserves timeline order across retries", () => {
    const events: AgentEvent[] = [];
    const mapper = new CodexEventMapper("s-order", (e) => events.push(AgentEvent.parse(e)));
    mapper.codexThreadId = "thread-1";
    const feed = (method: string, params: object) =>
      mapper.handle({
        method,
        params: { threadId: "thread-1", ...params },
      } as unknown as ServerNotification);

    feed("turn/started", {
      turn: {
        id: "turn-1",
        items: [],
        itemsView: "summary",
        status: "inProgress",
        error: null,
        startedAt: 1,
        completedAt: null,
        durationMs: null,
      },
    });
    expect(mapper.isRetrying).toBe(false);

    feed("error", {
      turnId: "turn-1",
      willRetry: true,
      error: {
        message: "Model at capacity, retrying",
        codexErrorInfo: "serverOverloaded",
        additionalDetails: null,
      },
    });
    expect(mapper.isRetrying).toBe(true);

    feed("item/completed", {
      turnId: "turn-1",
      completedAtMs: 100,
      item: { type: "agentMessage", id: "msg-1", text: "Completed step 1", phase: null },
    });
    expect(mapper.isRetrying).toBe(false);

    feed("error", {
      turnId: "turn-1",
      willRetry: true,
      error: {
        message: "Capacity spike 2",
        codexErrorInfo: "serverOverloaded",
        additionalDetails: null,
      },
    });
    expect(mapper.isRetrying).toBe(true);

    feed("error", {
      turnId: "turn-1",
      willRetry: false,
      error: {
        message: "Terminal failure 1",
        codexErrorInfo: "serverOverloaded",
        additionalDetails: null,
      },
    });
    expect(mapper.isRetrying).toBe(false);

    feed("error", {
      turnId: "turn-1",
      willRetry: false,
      error: {
        message: "Terminal failure 2",
        codexErrorInfo: "internalServerError",
        additionalDetails: null,
      },
    });

    const completedItems = events
      .filter(
        (e): e is Extract<AgentEvent, { type: "item.completed" }> => e.type === "item.completed",
      )
      .map((e) => ({ id: e.item.id, kind: e.item.kind }));

    expect(completedItems).toEqual([
      { id: "retrying-turn-1-1", kind: "notice" },
      { id: "msg-1", kind: "assistant_message" },
      { id: "retrying-turn-1-2", kind: "notice" },
      { id: "terminal-failure:turn-1:1", kind: "error" },
      { id: "terminal-failure:turn-1:2", kind: "error" },
    ]);
    expect(new Set(completedItems.map((i) => i.id)).size).toBe(completedItems.length);
  });

  it("does not send premature turn/interrupt during willRetry:true and applies mid-backoff model configure on next turn", async () => {
    const dir = mkdtempSync(join(tmpdir(), "codeden-codex-retry-"));
    tempDirs.push(dir);
    const log = join(dir, "requests.log");
    const reqFile = join(dir, "scripted.json");
    writeFileSync(
      reqFile,
      JSON.stringify([
        {
          notify: true,
          method: "error",
          params: {
            willRetry: true,
            error: {
              message: "Overloaded, backing off",
              codexErrorInfo: "serverOverloaded",
              additionalDetails: null,
            },
          },
        },
      ]),
    );
    process.env.FAKE_CODEX_LOG = log;
    process.env.FAKE_CODEX_REQUESTS = reqFile;
    process.env.FAKE_CODEX_TURN = "open";

    const events: AgentEvent[] = [];
    const session = new CodexSession(
      { ...baseSessionOpts, sessionId: "codex-backoff" },
      { executable: fakeCodex, idleEvictTimeoutMs: 0 },
    );
    openSessions.push(session);
    void (async () => {
      for await (const e of session.events) events.push(e);
    })();
    await session.start();

    await session.send({ text: "Run task", attachments: [] });
    await waitFor(() =>
      events.some(
        (e) =>
          e.type === "item.completed" && e.item.kind === "notice" && e.item.code === "retrying",
      ),
    );

    await session.configure({ model: "gpt-other" });
    await session.interrupt();
    await waitFor(() => events.some((e) => e.type === "turn.interrupted"));

    const readLog = () =>
      existsSync(log)
        ? readFileSync(log, "utf8")
            .trim()
            .split("\n")
            .map((line) => JSON.parse(line) as { method: string; params: Record<string, unknown> })
        : [];

    expect(readLog().filter((r) => r.method === "turn/interrupt")).toHaveLength(0);

    await session.send({ text: "Retry with new model", attachments: [] });
    await waitFor(() => readLog().filter((r) => r.method === "turn/start").length === 2);
    const starts = readLog().filter((r) => r.method === "turn/start");
    expect(starts[1]?.params.model).toBe("gpt-other");
  });

  it("resumes normal turn/interrupt once Codex recovers from willRetry:true", async () => {
    const dir = mkdtempSync(join(tmpdir(), "codeden-codex-recover-"));
    tempDirs.push(dir);
    const log = join(dir, "requests.log");
    const reqFile = join(dir, "scripted.json");
    writeFileSync(
      reqFile,
      JSON.stringify([
        {
          notify: true,
          method: "error",
          params: {
            willRetry: true,
            error: {
              message: "Overloaded",
              codexErrorInfo: "serverOverloaded",
              additionalDetails: null,
            },
          },
        },
        {
          notify: true,
          method: "item/completed",
          params: {
            completedAtMs: 200,
            item: { type: "agentMessage", id: "msg-recovered", text: "Back online", phase: null },
          },
        },
      ]),
    );
    process.env.FAKE_CODEX_LOG = log;
    process.env.FAKE_CODEX_REQUESTS = reqFile;
    process.env.FAKE_CODEX_TURN = "open";

    const events: AgentEvent[] = [];
    const session = new CodexSession(
      { ...baseSessionOpts, sessionId: "codex-recover-interrupt" },
      { executable: fakeCodex, idleEvictTimeoutMs: 0 },
    );
    openSessions.push(session);
    void (async () => {
      for await (const e of session.events) events.push(e);
    })();
    await session.start();

    await session.send({ text: "Run task", attachments: [] });
    await waitFor(() =>
      events.some((e) => e.type === "item.completed" && e.item.id === "msg-recovered"),
    );

    await session.interrupt();
    await waitFor(() => events.some((e) => e.type === "turn.interrupted"));
    const logged = existsSync(log)
      ? readFileSync(log, "utf8")
          .trim()
          .split("\n")
          .map((line) => JSON.parse(line) as { method: string })
      : [];
    expect(logged.filter((r) => r.method === "turn/interrupt")).toHaveLength(1);
  });
});

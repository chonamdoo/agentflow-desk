import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path, { join } from "node:path";
import type { Options, Query, SDKUserMessage } from "@anthropic-ai/claude-agent-sdk";
import type { AgentEvent, SessionOptions } from "@codeden/contracts";
import { afterEach, describe, expect, it } from "vitest";
import { AsyncQueue } from "../src/async-queue";
import { ClaudeSession } from "../src/claude/session";
import { CodexSession } from "../src/codex/session";

const fakeCodex = {
  kind: "node-script" as const,
  path: process.execPath,
  script: join(import.meta.dirname, "fixtures", "fake-codex", "app-server.mjs"),
};

const cwd = path.resolve(import.meta.dirname, "..");

const baseSessionOpts: SessionOptions = {
  sessionId: "s-soak",
  role: "agent",
  cwd,
  autonomy: "auto",
  mcpServers: [],
  additionalDirectories: [],
  planMode: false,
};

const openSessions: Array<{ close: () => Promise<void> }> = [];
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

function createScriptedClaudeSdk() {
  const launches: Array<{
    options: Options;
    stream: AsyncQueue<Record<string, unknown>>;
    prompts: AsyncIterable<SDKUserMessage>;
    closed: boolean;
    modelsSet: Array<string | undefined>;
  }> = [];

  const query = ((params: { prompt: AsyncIterable<SDKUserMessage>; options: Options }) => {
    const stream = new AsyncQueue<Record<string, unknown>>();
    const record = {
      options: params.options,
      stream,
      prompts: params.prompt,
      closed: false,
      modelsSet: [] as Array<string | undefined>,
    };
    launches.push(record);
    const q = {
      [Symbol.asyncIterator]: () => stream[Symbol.asyncIterator](),
      setPermissionMode: async () => {},
      setModel: async (model: string | undefined) => {
        record.modelsSet.push(model);
      },
      applyFlagSettings: async () => {},
      interrupt: async () => ({ still_queued: [], cancelled: [] }),
      supportedModels: async () => [],
      supportedCommands: async () => [],
      close: () => {
        record.closed = true;
        stream.close();
      },
    };
    return q as unknown as Query;
  }) as unknown as ConstructorParameters<typeof ClaudeSession>[1]["query"];

  return { query, launches };
}

describe("T3-P1-1 provider per-turn cleanup and idle native-resume worker eviction", () => {
  it("clears Claude ToolTracker tools/todos maps across a 50-turn soak including cancelled turns", async () => {
    const sdk = createScriptedClaudeSdk();
    const events: AgentEvent[] = [];
    const session = new ClaudeSession(
      { ...baseSessionOpts, sessionId: "claude-soak-50" },
      {
        executable: { kind: "native", path: "/bin/claude" } as never,
        query: sdk.query,
        idleEvictTimeoutMs: 0,
      },
    );
    openSessions.push(session);
    void (async () => {
      for await (const e of session.events) events.push(e);
    })();

    const launch = sdk.launches[0];
    if (!launch) throw new Error("expected initial query launch");
    launch.stream.push({ type: "system", subtype: "init", session_id: "claude-tok-50" });

    for (let i = 1; i <= 50; i += 1) {
      await session.send({ text: `Turn ${i}`, attachments: [] });
      launch.stream.push({
        type: "assistant",
        message: {
          id: `msg-${i}`,
          content: [
            { type: "tool_use", id: `tool-${i}`, name: "Read", input: { file_path: "README.md" } },
            {
              type: "tool_use",
              id: `todo-${i}`,
              name: "TodoWrite",
              input: { todos: [{ content: `Step ${i}`, status: "in_progress" }] },
            },
          ],
        },
      });
      if (i % 10 === 0) {
        launch.stream.push({
          type: "assistant",
          message: {
            id: `msg-sub-${i}`,
            content: [
              {
                type: "tool_use",
                id: `sub-${i}`,
                name: "Agent",
                input: { description: `Sub ${i}`, prompt: "work" },
              },
            ],
          },
        });
        launch.stream.push({ type: "result", subtype: "error", is_error: true, result: "boom" });
      } else {
        launch.stream.push({
          type: "user",
          message: {
            content: [{ type: "tool_result", tool_use_id: `tool-${i}`, content: "ok" }],
          },
        });
        launch.stream.push({ type: "result", subtype: "success", is_error: false });
      }
      await waitFor(
        () =>
          events.filter(
            (e) =>
              (e.type === "turn.completed" || e.type === "turn.failed") &&
              e.threadId === "claude-soak-50:thread-root",
          ).length === i,
      );
      expect(session.internalCounts.tools).toBe(0);
      expect(session.internalCounts.todos).toBe(0);
    }
  });

  it("evicts idle native-resume Claude worker after short timeout, respects active/approval/compacting guards, and resumes transparently", async () => {
    const sdk = createScriptedClaudeSdk();
    const events: AgentEvent[] = [];
    const session = new ClaudeSession(
      { ...baseSessionOpts, sessionId: "claude-evict" },
      {
        executable: { kind: "native", path: "/bin/claude" } as never,
        query: sdk.query,
        idleEvictTimeoutMs: 60,
      },
    );
    openSessions.push(session);
    void (async () => {
      for await (const e of session.events) events.push(e);
    })();

    const first = sdk.launches[0];
    if (!first) throw new Error("expected first launch");
    first.stream.push({ type: "system", subtype: "init", session_id: "claude-resume-1" });

    await session.send({ text: "Turn 1", attachments: [] });
    await new Promise((r) => setTimeout(r, 100));
    expect(session.internalCounts.hasQuery).toBe(true);
    expect(first.closed).toBe(false);

    first.stream.push({ type: "result", subtype: "success", is_error: false });
    await waitFor(() => !session.internalCounts.hasQuery);
    expect(first.closed).toBe(true);
    expect(events.some((e) => e.type === "turn.failed" && e.error.code === "provider_exited")).toBe(
      false,
    );

    await session.configure({ model: "claude-sonnet-4-6" });
    await session.send({ text: "Turn 2 after eviction", attachments: [] });
    expect(sdk.launches).toHaveLength(2);
    expect(sdk.launches[1]?.options.resume).toBe("claude-resume-1");
    expect(sdk.launches[1]?.options.model).toBe("claude-sonnet-4-6");

    const second = sdk.launches[1];
    if (!second) throw new Error("expected second launch");
    const canUseTool = second.options.canUseTool;
    if (!canUseTool) throw new Error("expected canUseTool");

    const ac = new AbortController();
    const pendingQuestion = canUseTool(
      "AskUserQuestion",
      {
        questions: [
          {
            question: "Proceed?",
            header: "Confirm",
            options: [{ label: "Yes", description: "Go" }],
            multiSelect: false,
          },
        ],
      },
      { toolUseID: "q-1", signal: ac.signal } as never,
    );
    await waitFor(() =>
      events.some((e) => e.type === "item.started" && e.item.kind === "user_question"),
    );
    second.stream.push({ type: "result", subtype: "success", is_error: false });
    await new Promise((r) => setTimeout(r, 110));
    expect(session.internalCounts.hasQuery).toBe(true);

    const qEvent = events.find(
      (e): e is Extract<AgentEvent, { type: "item.started" }> =>
        e.type === "item.started" && e.item.kind === "user_question",
    );
    if (qEvent?.item.kind !== "user_question") throw new Error("missing question item");
    await session.respond(qEvent.item.requestId, { kind: "answer", answers: { Proceed: ["Yes"] } });
    await pendingQuestion;

    await waitFor(() => !session.internalCounts.hasQuery);

    await session.compact();
    expect(sdk.launches).toHaveLength(3);
    const third = sdk.launches[2];
    if (!third) throw new Error("expected third launch");
    await new Promise((r) => setTimeout(r, 110));
    expect(session.internalCounts.hasQuery).toBe(true);
    expect(third.closed).toBe(false);
    third.stream.push({ type: "system", subtype: "compact_boundary", compact_metadata: {} });
    third.stream.push({ type: "result", subtype: "success", is_error: false });
    await waitFor(() => !session.internalCounts.hasQuery);

    const afSdk = createScriptedClaudeSdk();
    const afSession = new ClaudeSession(
      {
        ...baseSessionOpts,
        sessionId: "claude-af-no-evict",
        afScope: {
          afBin: "/bin/af",
          worktree: cwd,
          runId: "r-1",
          role: "worker",
          statusFile: join(tmpdir(), "af-status-nonexistent.json"),
        } as never,
      },
      {
        executable: { kind: "native", path: "/bin/claude" } as never,
        query: afSdk.query,
        idleEvictTimeoutMs: 40,
      },
    );
    openSessions.push(afSession);
    const afLaunch = afSdk.launches[0];
    if (!afLaunch) throw new Error("expected af launch");
    afLaunch.stream.push({ type: "system", subtype: "init", session_id: "claude-af-tok" });
    await afSession.send({ text: "AF turn", attachments: [] });
    afLaunch.stream.push({ type: "result", subtype: "success", is_error: false });
    await new Promise((r) => setTimeout(r, 100));
    expect(afSession.internalCounts.hasQuery).toBe(true);
    expect(afLaunch.closed).toBe(false);
  });

  it("clears Codex filePaths/open maps across a 50-turn soak and evicts idle non-af app-server with transparent resume", async () => {
    const dir = mkdtempSync(join(tmpdir(), "codeden-codex-soak-"));
    tempDirs.push(dir);
    const log = join(dir, "requests.log");
    const archive = join(dir, "archived.json");
    const reqFile = join(dir, "scripted.json");
    writeFileSync(archive, "[]");
    writeFileSync(
      reqFile,
      JSON.stringify([
        {
          notify: true,
          method: "item/started",
          params: {
            item: {
              type: "fileChange",
              id: "fc-1",
              status: "inProgress",
              changes: [{ path: "src/a.ts", kind: { type: "update" }, diff: "+a" }],
            },
          },
        },
        {
          notify: true,
          method: "item/completed",
          params: {
            item: {
              type: "fileChange",
              id: "fc-1",
              status: "completed",
              changes: [{ path: "src/a.ts", kind: { type: "update" }, diff: "+a" }],
            },
          },
        },
      ]),
    );
    process.env.FAKE_CODEX_LOG = log;
    process.env.FAKE_CODEX_ARCHIVE = archive;
    process.env.FAKE_CODEX_REQUESTS = reqFile;

    const events: AgentEvent[] = [];
    const session = new CodexSession(
      { ...baseSessionOpts, sessionId: "codex-soak-50", cwd: tmpdir() },
      { executable: fakeCodex, idleEvictTimeoutMs: 120 },
    );
    openSessions.push(session);
    void (async () => {
      for await (const e of session.events) events.push(e);
    })();
    await session.start();

    for (let i = 1; i <= 50; i += 1) {
      await session.send({ text: `Turn ${i}`, attachments: [] });
      await waitFor(
        () =>
          events.filter(
            (e) => e.type === "turn.completed" && e.threadId === "codex-soak-50:thread-root",
          ).length === i,
      );
      expect(session.internalCounts.filePaths).toBe(0);
      expect(session.internalCounts.openItems).toBe(0);
    }

    const tokenBeforeEvict = session.resumeToken();
    expect(tokenBeforeEvict).toBeTruthy();

    await waitFor(() => !session.internalCounts.hasRpc, 4000);
    expect(events.some((e) => e.type === "turn.failed" && e.error.code === "provider_exited")).toBe(
      false,
    );

    await session.send({ text: "Turn 51 after eviction", attachments: [] });
    await waitFor(
      () =>
        events.filter(
          (e) => e.type === "turn.completed" && e.threadId === "codex-soak-50:thread-root",
        ).length === 51,
      4000,
    );
    expect(session.resumeToken()).toBe(tokenBeforeEvict);
    const logged = existsSync(log)
      ? readFileSync(log, "utf8")
          .trim()
          .split("\n")
          .map((line) => JSON.parse(line) as { method: string })
      : [];
    expect(logged.filter((r) => r.method === "initialize").length).toBeGreaterThanOrEqual(2);
  }, 30_000);
});

import type { SessionSnapshot, Snapshot, TranscriptMessage } from "@codeden/contracts";
import { QueryClient } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { rankMentions } from "@/lib/api/http-client";
import { RealtimeSocket } from "@/lib/api/realtime-socket";
import { openTerminalSocket } from "@/lib/api/terminal-channel";
import { buildFileTree } from "@/lib/file-tree";
import { snapshotKey } from "@/lib/queries";
import { startRealtime } from "@/lib/realtime";
import { applyTranscriptMessage } from "@/lib/transcript/apply-transcript";
import { transcriptFromSnapshot } from "@/lib/transcript/reducer";
import { buildTimeline } from "@/lib/transcript/timeline";
import { liveClient } from "./support/realtime";

/** Minimal WebSocket double: records sent frames, lets the test push server frames. */
class FakeSocket {
  static instances: FakeSocket[] = [];
  static OPEN = 1;
  readyState = 0;
  sent: unknown[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((e: { data: string }) => void) | null = null;
  onclose: ((e: { code: number; reason?: string }) => void) | null = null;
  constructor(readonly url: string) {
    FakeSocket.instances.push(this);
  }
  send(data: string) {
    this.sent.push(data.startsWith("{") ? JSON.parse(data) : data);
  }
  close() {
    this.readyState = 3;
  }
  open() {
    this.readyState = 1;
    this.onopen?.();
  }
  push(msg: unknown) {
    this.onmessage?.({ data: typeof msg === "string" ? msg : JSON.stringify(msg) });
  }
  drop(code = 1006, reason = "") {
    this.readyState = 3;
    this.onclose?.({ code, reason });
  }
}

const ts = "2026-11-07T10:00:00.000Z";

beforeEach(() => {
  FakeSocket.instances = [];
  vi.stubGlobal("WebSocket", FakeSocket);
  vi.useFakeTimers();
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("RealtimeSocket", () => {
  it("subscribes, applies events, and resumes from the last seq", () => {
    const socket = new RealtimeSocket("ws://127.0.0.1:1/ws");
    const global: unknown[] = [];
    socket.subscribe(5, (m) => global.push(m));
    const ws = FakeSocket.instances[0];
    if (!ws) throw new Error("no socket");
    ws.open();
    expect(ws.sent).toEqual([{ type: "subscribe", fromSeq: 5, agentEvents: false }]);

    ws.push({
      type: "events",
      events: [{ seq: 9, sessionId: null, type: "x.unknown", payload: {}, ts }],
    });
    expect(global).toHaveLength(1);

    const resync = { type: "resync", reason: "gap", seq: 14 };
    ws.push(resync);
    expect(global.at(-1)).toEqual(resync);

    ws.drop();
    vi.advanceTimersByTime(600);
    const again = FakeSocket.instances[1];
    if (!again) throw new Error("no reconnect");
    again.open();
    expect(again.sent).toEqual([{ type: "subscribe", fromSeq: 9, agentEvents: false }]);
  });

  it("resumes worker updates past an unknown legacy role without admitting it", async () => {
    const initial = liveClient();
    await vi.runOnlyPendingTimersAsync();
    const { snapshot, client } = await initial;
    const agent = snapshot.sessions.find((session) => session.role === "agent");
    if (!agent) throw new Error("Missing agent in mock snapshot");
    const worker = { ...agent, id: "worker-1", role: "worker", status: "running", archivedAt: null };
    const socket = new RealtimeSocket("ws://127.0.0.1:1/ws");
    client.subscribe = socket.subscribe.bind(socket);
    client.onConnectionChange = socket.onState.bind(socket);
    const queries = new QueryClient();
    const stop = startRealtime(client, queries);
    try {
      await vi.advanceTimersByTimeAsync(0);
      const first = FakeSocket.instances[0];
      if (!first) throw new Error("no socket");
      const hello = { type: "hello", protocolVersion: 1, serverVersion: "1", seq: snapshot.seq };
      first.open();
      first.push(hello);
      const created = {
        seq: snapshot.seq + 1,
        ts,
        type: "session.created",
        sessionId: worker.id,
        payload: { session: worker },
      };
      const legacy = {
        ...created,
        seq: created.seq + 1,
        sessionId: "legacy",
        payload: { session: { ...worker, id: "legacy", role: "legacy-custom" } },
      };
      first.push({ type: "events", events: [created, legacy] });
      first.drop();
      await vi.advanceTimersByTimeAsync(600);
      const second = FakeSocket.instances[1];
      if (!second) throw new Error("no reconnect");
      second.open();
      expect(second.sent).toEqual([{ type: "subscribe", fromSeq: legacy.seq, agentEvents: false }]);
      second.push({ ...hello, seq: legacy.seq + 1 });
      const completed = {
        ...created,
        seq: legacy.seq + 1,
        type: "session.updated",
        payload: { session: { ...worker, status: "completed" } },
      };
      second.push({ type: "events", events: [completed, created] });
      const cached = queries.getQueryData<Snapshot>(snapshotKey);
      const ids = [worker.id, legacy.sessionId];
      expect(cached?.sessions.filter((s) => ids.includes(s.id))).toEqual([
        expect.objectContaining({ id: worker.id, role: "worker", status: "completed" }),
      ]);
      expect(cached?.seq).toBe(completed.seq);
    } finally {
      stop();
      queries.clear();
    }
  });

  it("stops reconnecting and invokes onAuthRevoked on close code 4001", () => {
    const onAuthRevoked = vi.fn();
    const socket = new RealtimeSocket("ws://127.0.0.1:1/ws", { onAuthRevoked });
    const states: string[] = [];
    socket.onState((s) => states.push(s));
    socket.subscribe(0, () => {});
    const ws = FakeSocket.instances[0];
    if (!ws) throw new Error("no socket");
    ws.open();

    ws.drop(4001, "session_revoked");
    vi.advanceTimersByTime(30_000);

    expect(FakeSocket.instances).toHaveLength(1);
    expect(onAuthRevoked).toHaveBeenCalledTimes(1);
    expect(onAuthRevoked).toHaveBeenCalledWith("session_revoked");
    expect(states.at(-1)).toBe("closed");
  });

  it("runs one revocation check at a time and only after a refused handshake", async () => {
    const settle: ((revoked: boolean) => void)[] = [];
    const checkRevoked = vi.fn(() => new Promise<boolean>((resolve) => settle.push(resolve)));
    const socket = new RealtimeSocket("ws://127.0.0.1:1/ws", { checkRevoked });
    const stop = socket.subscribe(0, () => {});
    FakeSocket.instances[0]?.open();
    FakeSocket.instances[0]?.drop();
    expect(checkRevoked).not.toHaveBeenCalled();
    const refuse = async () => {
      const attempts = FakeSocket.instances.length;
      await vi.advanceTimersByTimeAsync(10_000);
      expect(FakeSocket.instances).toHaveLength(attempts + 1);
      FakeSocket.instances.at(-1)?.drop();
    };
    for (let attempt = 0; attempt < 4; attempt += 1) await refuse();
    expect(checkRevoked).toHaveBeenCalledTimes(1);

    settle[0]?.(false);
    await refuse();
    expect(checkRevoked).toHaveBeenCalledTimes(2);
    stop();
  });

  it("stops reconnecting once the check confirms the revocation", async () => {
    const checkRevoked = vi.fn(() => Promise.resolve(true));
    const socket = new RealtimeSocket("ws://127.0.0.1:1/ws", { checkRevoked });
    const states: string[] = [];
    socket.onState((state) => states.push(state));
    const stop = socket.subscribe(0, () => {});
    FakeSocket.instances[0]?.drop();
    await vi.advanceTimersByTimeAsync(30_000);
    window.dispatchEvent(new Event("online"));
    await vi.advanceTimersByTimeAsync(30_000);
    expect(FakeSocket.instances).toHaveLength(1);
    expect(checkRevoked).toHaveBeenCalledTimes(1);
    expect(states.at(-1)).toBe("closed");
    stop();
  });

  it("closes a newer attempt when a slow check confirms the revocation", async () => {
    let settle: (revoked: boolean) => void = () => {};
    const checkRevoked = () =>
      new Promise<boolean>((resolve) => {
        settle = resolve;
      });
    const socket = new RealtimeSocket("ws://127.0.0.1:1/ws", { checkRevoked });
    const stop = socket.subscribe(0, () => {});
    FakeSocket.instances[0]?.drop();
    await vi.advanceTimersByTimeAsync(600);
    expect(FakeSocket.instances).toHaveLength(2);
    settle(true);
    await vi.advanceTimersByTimeAsync(30_000);
    expect(FakeSocket.instances[1]?.readyState).toBe(3);
    expect(FakeSocket.instances).toHaveLength(2);
    stop();
  });
});

describe("terminal channel", () => {
  it("buffers input until opened and splits control frames from output", () => {
    const ch = openTerminalSocket("ws://x", { sessionId: "s1", command: "echo hi" });
    const ws = FakeSocket.instances[0];
    if (!ws) throw new Error("no socket");
    expect(ws.url).toBe("ws://x/ws/pty?sessionId=s1&command=echo+hi");
    const out: string[] = [];
    const events: unknown[] = [];
    ch.onData((d) => out.push(d));
    ch.onEvent((e) => events.push(e));
    ch.write("ls\r");
    ws.readyState = 1;
    expect(ws.sent).toEqual([]);
    ws.push(`\u0000${JSON.stringify({ type: "opened", ptyId: "pty-1", pid: 3, attached: false })}`);
    expect(ws.sent).toEqual([{ type: "input", data: "ls\r" }]);
    ws.push("hello\r\n");
    expect(out).toEqual(["hello\r\n"]);
    expect(events).toEqual([{ type: "opened", ptyId: "pty-1", attached: false }]);
  });

  it("reports a dropped connection, but not a terminal that ended or was closed here", () => {
    const control = (msg: object) => `\u0000${JSON.stringify(msg)}`;
    const errorsAfter = (steps: (ws: FakeSocket) => void) => {
      const ch = openTerminalSocket("ws://x", { sessionId: "s1" });
      const ws = FakeSocket.instances.at(-1);
      if (!ws) throw new Error("no socket");
      const errors: string[] = [];
      ch.onEvent((e) => {
        if (e.type === "error") errors.push(e.message);
      });
      steps(ws);
      return errors;
    };
    const opened = control({ type: "opened", ptyId: "p", pid: 3, attached: false });
    expect(errorsAfter((ws) => ws.drop())).toEqual(["Terminal unavailable"]);
    expect(
      errorsAfter((ws) => {
        ws.push(opened);
        ws.drop();
      }),
    ).toEqual(["Terminal disconnected"]);
    expect(
      errorsAfter((ws) => {
        ws.push(opened);
        ws.push(control({ type: "exited", exitCode: 0 }));
        ws.drop();
      }),
    ).toEqual([]);
    expect(
      errorsAfter((ws) => {
        ws.push(opened);
        ws.drop(1000);
      }),
    ).toEqual([]);
  });
});

describe("transcript watch", () => {
  const snap: SessionSnapshot = {
    seq: 3,
    session: {
      id: "s1",
      projectId: "p",
      role: "agent",
      parentSessionId: null,
      startedBy: { kind: "user" },
      purpose: "x",
      workKey: "request:x",
      scope: { projectId: "p" },
      progress: null,
      title: null,
      provider: "fake",
      model: null,
      effort: null,
      autonomy: "auto",
      status: "running",
      cwd: "/tmp",
      worktreePath: null,
      branch: null,
      baseBranch: null,
      issue: null,
      pr: null,
      resumeToken: null,
      runnerId: null,
      automationRunId: null,
      rootThreadId: "t1",
      createdAt: ts,
      updatedAt: ts,
      endedAt: null,
    } as SessionSnapshot["session"],
    threads: [
      {
        id: "t1",
        sessionId: "s1",
        parentThreadId: null,
        parentItemId: null,
        title: null,
        agentType: null,
        createdAt: ts,
      },
    ],
    turns: [
      {
        id: "u1",
        threadId: "t1",
        sessionId: "s1",
        status: "running",
        startedAt: ts,
        completedAt: null,
        error: null,
      },
    ],
    items: [
      {
        sessionId: "s1",
        threadId: "t1",
        turnId: "u1",
        position: 2,
        item: { id: "a", kind: "assistant_message", status: "in_progress", text: "Hel" },
        createdAt: ts,
        updatedAt: ts,
      },
    ],
    earlierTurns: 0,
  };

  it("replaces rows by id and orders new items by position", () => {
    const state = transcriptFromSnapshot(snap);
    const msg: TranscriptMessage = {
      type: "transcript",
      sessionId: "s1",
      seq: 8,
      threads: [],
      turns: [
        {
          ...snap.turns[0],
          status: "completed",
          completedAt: ts,
        } as TranscriptMessage["turns"][number],
      ],
      items: [
        {
          ...(snap.items[0] as TranscriptMessage["items"][number]),
          item: { id: "a", kind: "assistant_message", status: "completed", text: "Hello" },
        },
        {
          sessionId: "s1",
          threadId: "t1",
          turnId: "u1",
          position: 1,
          item: {
            id: "u",
            kind: "user_message",
            status: "completed",
            input: { text: "hi", attachments: [] },
          },
          createdAt: ts,
          updatedAt: ts,
        },
      ],
    };
    const next = applyTranscriptMessage(state, msg);
    expect(next.seq).toBe(8);
    expect(next.threads.t1?.itemIds).toEqual(["u", "a"]);
    expect(next.items.a?.item).toMatchObject({ text: "Hello" });
    expect(next.turns.u1?.status).toBe("completed");
    expect(state.threads.t1?.itemIds).toEqual(["a"]);
  });

  it("keeps each turn's fork point as turns finish live", () => {
    const turn = (id: string, patch: object) =>
      ({ ...snap.turns[0], id, ...patch }) as TranscriptMessage["turns"][number];
    const say = (turnId: string, position: number) =>
      ({
        sessionId: "s1",
        threadId: "t1",
        turnId,
        position,
        item: { id: `m-${turnId}`, kind: "assistant_message", status: "completed", text: turnId },
        createdAt: ts,
        updatedAt: ts,
      }) as TranscriptMessage["items"][number];
    const message = (seq: number, turns: TranscriptMessage["turns"], items = [] as never[]) =>
      ({
        type: "transcript",
        sessionId: "s1",
        seq,
        threads: [],
        turns,
        items,
      }) as TranscriptMessage;

    // The hydrated turn u1 finishes, then u2 runs and finishes, then u3 starts.
    let state = transcriptFromSnapshot(snap);
    state = applyTranscriptMessage(
      state,
      message(8, [turn("u1", { status: "completed", completedAt: ts, forkPoint: "fp-1" })]),
    );
    state = applyTranscriptMessage(
      state,
      message(9, [turn("u2", { status: "completed", completedAt: ts, forkPoint: "fp-2" })], [
        say("u2", 3),
      ] as never[]),
    );
    state = applyTranscriptMessage(
      state,
      message(10, [turn("u3", { status: "running", completedAt: null, forkPoint: null })], [
        say("u3", 4),
      ] as never[]),
    );

    expect(state.turns.u1?.forkPoint).toBe("fp-1");
    expect(state.turns.u2?.forkPoint).toBe("fp-2");
    const ends = buildTimeline(state, "t1").flatMap((r) =>
      r.type === "turn-end" ? [[r.turn.id, r.turn.forkPoint, r.latest]] : [],
    );
    expect(ends).toEqual([
      ["u1", "fp-1", false],
      ["u2", "fp-2", false],
    ]);
  });
});

describe("files", () => {
  const list = {
    root: "/w",
    truncated: false,
    entries: [
      { path: "src", kind: "dir" as const },
      { path: "src/a.ts", kind: "file" as const },
      { path: "README.md", kind: "file" as const },
    ],
  };

  it("builds a tree with git badges", () => {
    const tree = buildFileTree(list.entries, [
      { path: "src/a.ts", status: "M" },
      { path: "README.md", status: "??" },
    ]);
    expect(tree.map((n) => n.path)).toEqual(["src", "README.md"]);
    expect(tree[0]?.children?.[0]).toMatchObject({ path: "src/a.ts", status: "modified" });
    expect(tree[1]?.status).toBe("added");
  });

  it("ranks @ mentions shortest first", () => {
    expect(rankMentions(list, "a").map((m) => m.path)).toEqual(["src/a.ts", "README.md"]);
  });
});

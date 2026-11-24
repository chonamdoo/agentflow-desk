import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { agentEventToNewEvent, type Session, type UserInput } from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type Database, openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { RunnerCommandError } from "../src/runner/client";
import type { RunnerPort } from "../src/services/runner-port";
import type { SessionLauncher } from "../src/services/sessions/launcher";
import { Outbox } from "../src/services/sessions/outbox";
import { OutboxHolds } from "../src/services/sessions/outbox-holds";
import { SessionRepo } from "../src/services/sessions/repo";
import { SessionService, type SessionServiceDeps } from "../src/services/sessions/session-service";
import { sampleSession } from "./helpers";
import { removeTree } from "./support/remove-tree";

let dir: string;
let database: Database;
let store: EventStore;
let repo: SessionRepo;
let outbox: Outbox;

const parentSession: Session = { ...sampleSession, id: "s-parent", status: "idle" };
const childSession: Session = { ...sampleSession, id: "s-child", status: "idle" };

beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "codeden-outbox-iso-"));
  database = openDatabase(join(dir, "codeden.db"));
  store = new EventStore(database.db);
  store.append([
    { type: "session.created", sessionId: parentSession.id, payload: { session: parentSession } },
    { type: "session.created", sessionId: childSession.id, payload: { session: childSession } },
  ]);
  repo = new SessionRepo(database.db, store);
  outbox = new Outbox(database.db, store);
});

afterEach(async () => {
  vi.useRealTimers();
  database.close();
  await removeTree(dir);
});

const msg = (text: string): UserInput => ({ text, attachments: [] });

function buildService(onSend: (sessionId: string, text: string) => Promise<void>) {
  const sent: Array<{ sessionId: string; text: string }> = [];
  const runner = {
    isConnected: () => true,
    providers: () => [],
    request: vi.fn(async (command: { name: string; sessionId?: string; input?: UserInput }) => {
      if (command.name === "session.send") {
        await onSend(command.sessionId ?? "", command.input?.text ?? "");
        sent.push({ sessionId: command.sessionId ?? "", text: command.input?.text ?? "" });
      }
      return {};
    }),
  } as unknown as RunnerPort;
  const launcher = { fail: vi.fn(), resume: vi.fn() };
  const sessions = new SessionService({
    repo,
    runner,
    outbox,
    launcher: launcher as unknown as SessionLauncher,
    tokens: { revokeSession: vi.fn() },
    inbox: { dismissRequestsForSession: vi.fn() },
    artifacts: {
      externalizeAttachments: (i: UserInput) => i,
      resolveAttachments: (i: UserInput) => i,
    },
    outboxRetryMs: 500,
  } as unknown as SessionServiceDeps);
  return { sessions, sent, launcher };
}

describe("T3-P1-5 sender-scoped OutboxHolds, restart queue visibility, and child-stop isolation", () => {
  it("isolates OutboxHolds by sender so a held pm delivery never starves user or orchestrator messages", async () => {
    vi.useFakeTimers();
    const retries: Array<{ sessionId: string; sender: string | undefined }> = [];
    const holds = new OutboxHolds({
      retryMs: 250,
      onRetry: (sessionId, sender) => retries.push({ sessionId, sender }),
    });
    holds.hold("s-parent", true, "pm");
    expect(holds.isHeld("s-parent", "pm")).toBe(true);
    expect(holds.isHeld("s-parent", "user")).toBe(false);
    expect(holds.isHeld("s-parent", "orchestrator")).toBe(false);
    await vi.advanceTimersByTimeAsync(250);
    expect(retries).toEqual([{ sessionId: "s-parent", sender: "pm" }]);
    expect(holds.isHeld("s-parent", "pm")).toBe(false);

    let failPm = true;
    const { sessions, sent } = buildService(async (_sid, text) => {
      if (failPm && text.startsWith("pm:")) {
        throw new RunnerCommandError("runner_unavailable", "PM lane paused");
      }
    });

    outbox.push("s-parent", msg("pm:check-status"), "pm");
    outbox.push("s-parent", msg("user:urgent-fix"), "user");
    outbox.push("s-parent", msg("orch:rebalance"), "orchestrator");

    await sessions.flushOutbox("s-parent");
    expect(sent).toEqual([]);
    expect(outbox.list("s-parent").map((m) => m.input.text)).toEqual([
      "pm:check-status",
      "user:urgent-fix",
      "orch:rebalance",
    ]);

    await sessions.flushOutbox("s-parent");
    expect(sent.map((s) => s.text)).toEqual(["user:urgent-fix"]);
    repo.update("s-parent", (s) => ({ ...s, status: "idle" }));
    await sessions.flushOutbox("s-parent");
    expect(sent.map((s) => s.text)).toEqual(["user:urgent-fix", "orch:rebalance"]);
    expect(outbox.list("s-parent").map((m) => m.input.text)).toEqual(["pm:check-status"]);

    failPm = false;
    repo.update("s-parent", (s) => ({ ...s, status: "idle" }));
    await vi.advanceTimersByTimeAsync(500);
    expect(sent.map((s) => s.text)).toEqual([
      "user:urgent-fix",
      "orch:rebalance",
      "pm:check-status",
    ]);
    expect(outbox.list("s-parent")).toEqual([]);
  });

  it("keeps queued messages visible across runner_restart and never clears parent queue when stopping a child session", async () => {
    const { sessions, sent } = buildService(async () => {});
    store.append([
      agentEventToNewEvent("s-parent", {
        type: "thread.started",
        thread: { id: "s-parent:thread-root" },
      }),
      agentEventToNewEvent("s-parent", {
        type: "turn.started",
        threadId: "s-parent:thread-root",
        turnId: "turn-inflight",
      }),
    ]);

    outbox.push("s-parent", msg("parent-queued-1"), "user");
    outbox.push("s-parent", msg("parent-queued-2"), "orchestrator");
    outbox.push("s-child", msg("child-queued-1"), "pm");

    repo.closeOrphanedTurns("s-parent");
    expect(repo.get("s-parent").status).toBe("interrupted");
    expect(sessions.detail("s-parent").queuedMessages).toBe(2);
    expect(outbox.list("s-parent").map((m) => m.input.text)).toEqual([
      "parent-queued-1",
      "parent-queued-2",
    ]);

    await sessions.stop("s-child");
    expect(outbox.list("s-child")).toEqual([]);
    expect(outbox.list("s-parent").map((m) => m.input.text)).toEqual([
      "parent-queued-1",
      "parent-queued-2",
    ]);

    await sessions.flushOutbox("s-parent");
    repo.update("s-parent", (s) => ({ ...s, status: "idle" }));
    await sessions.flushOutbox("s-parent");
    expect(sent.map((s) => s.text)).toEqual(["parent-queued-1", "parent-queued-2"]);
    expect(sessions.detail("s-parent").queuedMessages).toBe(0);
  });
});

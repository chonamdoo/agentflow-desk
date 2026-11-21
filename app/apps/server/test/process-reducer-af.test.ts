import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type AgentEvent, agentEventToNewEvent, type Session } from "@codeden/contracts";
import { eq } from "drizzle-orm";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type Database, openDatabase } from "../src/db/client";
import { inboxItems } from "../src/db/schema-core";
import { DbProjectionReader, derivedEvents } from "../src/events/projection-db";
import { reduceProcessEvent } from "../src/events/reducer/process";
import { EventStore } from "../src/events/store";
import type { RunnerPort } from "../src/services/runner-port";
import type { SessionLauncher } from "../src/services/sessions/launcher";
import { SessionRecovery } from "../src/services/sessions/recovery";
import { SessionRepo, type StoredStartMeta } from "../src/services/sessions/repo";
import type { SessionService } from "../src/services/sessions/session-service";
import { sampleSession } from "./helpers";
import { MemoryProjection } from "./support/memory-projection";
import { removeTree } from "./support/remove-tree";

describe("process reducer af_run and afScope handling", () => {
  let p: MemoryProjection;

  beforeEach(() => {
    p = new MemoryProjection();
  });

  it("af session exit is not run_failed on process crash", () => {
    p.addSession({ ...sampleSession, id: "s-af-crash", af_run: "run-test-1", status: "running" });
    const mutations = p.applyProcess(
      {
        kind: "session.process",
        sessionId: "s-af-crash",
        state: "crashed",
        error: { code: "crash", message: "SIGKILL" },
      },
      1,
    );
    expect(mutations.length).toBeGreaterThan(0);
    const session = p.session("s-af-crash");
    expect(session.status).toBe("stopped");
    expect(session.status).not.toBe("failed");
    const inboxItemsList = [...p.inbox.values()].filter((item) => item.sessionId === "s-af-crash");
    expect(inboxItemsList.length).toBe(0);
  });

  it("af session exit is not run_failed on process exit", () => {
    p.addSession({
      ...sampleSession,
      id: "s-af-exit",
      afScope: { run: "r2", task: "t1", attempt: 1, statusFile: "/tmp/status.json" },
      status: "running",
    });
    p.applyProcess(
      { kind: "session.process", sessionId: "s-af-exit", state: "exited", exitCode: 0 },
      2,
    );
    const session = p.session("s-af-exit");
    expect(session.status).toBe("stopped");
    expect(session.status).not.toBe("failed");
    const inboxItemsList = [...p.inbox.values()].filter((item) => item.sessionId === "s-af-exit");
    expect(inboxItemsList.length).toBe(0);
  });

  it("regular non-af session crash fails and creates run_failed inbox item", () => {
    p.addSession({ ...sampleSession, id: "s-normal", status: "running" });
    p.applyProcess(
      {
        kind: "session.process",
        sessionId: "s-normal",
        state: "crashed",
        error: { code: "crash", message: "OOM" },
      },
      3,
    );
    const session = p.session("s-normal");
    expect(session.status).toBe("failed");
    const inboxItemsList = [...p.inbox.values()].filter((item) => item.sessionId === "s-normal");
    expect(inboxItemsList.length).toBe(1);
    expect(inboxItemsList[0]?.kind).toBe("run_failed");
  });

  it("disable proof: non-af handling turns crash into failure and inbox notice", () => {
    const nonAfSession = {
      ...sampleSession,
      id: "s-proof",
      af_run: undefined,
      afScope: undefined,
      status: "running" as const,
    };
    p.addSession(nonAfSession);
    const mutations = reduceProcessEvent(
      p,
      {
        kind: "session.process",
        sessionId: "s-proof",
        state: "crashed",
        error: { code: "err", message: "boom" },
      },
      4,
      new Date().toISOString(),
    );
    const sessionMutation = mutations.find(
      (m) => m.type === "session" && m.session.id === "s-proof",
    );
    expect(sessionMutation).toBeDefined();
    if (sessionMutation && sessionMutation.type === "session") {
      expect(sessionMutation.session.status).toBe("failed");
    }
    const inboxMutation = mutations.find((m) => m.type === "inbox");
    expect(inboxMutation).toBeDefined();
    if (inboxMutation && inboxMutation.type === "inbox") {
      expect(inboxMutation.item.kind).toBe("run_failed");
    }
  });
});

describe("real SQLite integration for af_run and afScope", () => {
  let dir: string;
  let database: Database;
  let store: EventStore;
  let repo: SessionRepo;

  beforeEach(() => {
    dir = mkdtempSync(join(tmpdir(), "codeden-af-db-"));
    database = openDatabase(join(dir, "codeden.db"));
    store = new EventStore(database.db);
    repo = new SessionRepo(database.db, store);
  });

  afterEach(async () => {
    database.close();
    await removeTree(dir);
  });

  it("hydrates af_run and afScope from real SQLite startMeta across repo and DbProjectionReader", () => {
    const afSession: Session = {
      ...sampleSession,
      id: "s-af-sql-1",
      af_run: "run-sqlite-alpha",
      afScope: {
        run: "run-sqlite-alpha",
        task: "t1",
        attempt: 1,
        statusFile: "/tmp/status.json",
      },
      status: "running",
    };

    repo.create(afSession, {
      workspaceMode: "worktree",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });

    const loaded = repo.get("s-af-sql-1");
    expect(loaded.af_run).toBe("run-sqlite-alpha");
    expect(loaded.afScope).toBeDefined();
    expect(loaded.afScope?.run).toBe("run-sqlite-alpha");
    expect(loaded.afScope?.task).toBe("t1");

    const listed = repo.list({ status: ["running"] });
    const inList = listed.find((s) => s.id === "s-af-sql-1");
    expect(inList).toBeDefined();
    expect(inList?.af_run).toBe("run-sqlite-alpha");
    expect(inList?.afScope).toBeDefined();

    database.db.transaction((tx) => {
      const reader = new DbProjectionReader(tx);
      const record = reader.getSession("s-af-sql-1");
      expect(record).toBeDefined();
      expect(record?.session.af_run).toBe("run-sqlite-alpha");
      expect(record?.session.afScope?.run).toBe("run-sqlite-alpha");
    });
  });

  it("reduceProcessEvent on real SQLite stops af session and creates 0 inbox items on crash", () => {
    const afSession: Session = {
      ...sampleSession,
      id: "s-af-crash-sql",
      af_run: "run-crash-test",
      status: "running",
    };

    repo.create(afSession, {
      workspaceMode: "worktree",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });

    store.appendFrom((reader) =>
      derivedEvents(
        reduceProcessEvent(
          reader,
          {
            kind: "session.process",
            sessionId: "s-af-crash-sql",
            state: "crashed",
            error: { code: "crash", message: "SIGKILL" },
          },
          store.listAfter(0).length + 1,
          new Date().toISOString(),
        ),
      ),
    );

    const updated = repo.get("s-af-crash-sql");
    expect(updated.status).toBe("stopped");
    expect(updated.status).not.toBe("failed");

    const rows = database.db
      .select()
      .from(inboxItems)
      .where(eq(inboxItems.sessionId, "s-af-crash-sql"))
      .all();
    expect(rows.length).toBe(0);
  });

  it("SessionRecovery resumes the cut-off regular session and leaves the af session alone on real SQLite", async () => {
    const meta: StoredStartMeta = {
      workspaceMode: "worktree",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    };
    repo.create(
      {
        ...sampleSession,
        id: "s-af-cutoff",
        af_run: "run-cutoff-alpha",
        status: "running",
        provider: "fake",
        resumeToken: "tok-af",
      },
      meta,
    );
    repo.create(
      {
        ...sampleSession,
        id: "s-normal-cutoff",
        status: "running",
        provider: "fake",
        resumeToken: "tok-normal",
      },
      meta,
    );
    const continueAfterRestart = vi.fn(async (_id: string, _text: string): Promise<void> => {});
    const fail = vi.fn();
    const runner = {
      request: vi.fn(async () => ({
        sessions: [],
        ptys: [],
        journal: { lastSeq: 0, unacked: 0 },
        draining: false,
      })),
      providers: () => [{ id: "fake", capabilities: { resume: true } }],
    } as unknown as RunnerPort;
    const recovery = new SessionRecovery({
      repo,
      sessions: {
        launching: new Map<string, Promise<void>>(),
        isDelivering: () => false,
        continueAfterRestart,
        sessionsWithQueuedMessages: () => [],
        releaseOutboxes: () => undefined,
      } as unknown as SessionService,
      launcher: { fail } as unknown as SessionLauncher,
      runner,
    });

    await recovery.onRunnerReady();

    expect(continueAfterRestart.mock.calls.map((call) => call[0])).toEqual(["s-normal-cutoff"]);
    expect(fail).not.toHaveBeenCalled();
    expect(repo.get("s-af-cutoff").status).toBe("running");
  });

  it("keeps a regular session's start metadata free of af keys through updates", () => {
    const regular: Session = { ...sampleSession, id: "s-regular-meta", status: "running" };
    repo.create(regular, {
      workspaceMode: "existing",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });
    repo.update("s-regular-meta", (s) => ({ ...s, status: "idle" }));

    const found = repo.find("s-regular-meta");
    expect(found?.startMeta?.workspaceMode).toBe("existing");
    expect(found?.startMeta).not.toHaveProperty("af_run");
    expect(found?.startMeta).not.toHaveProperty("afScope");
    expect(found?.session.af_run).toBeUndefined();
    expect(found?.session.afScope).toBeUndefined();
  });

  const turnFailsThenExits = (sessionId: string, code: string) => {
    store.append(
      [
        { type: "thread.started", thread: { id: "t-root" } },
        { type: "turn.started", threadId: "t-root", turnId: "u1" },
        {
          type: "turn.failed",
          threadId: "t-root",
          turnId: "u1",
          error: { code, message: `worker ${code}`, retryable: false, kind: "fatal" },
        },
      ].map((e) => agentEventToNewEvent(sessionId, e as AgentEvent)),
    );
    store.appendFrom((reader) =>
      derivedEvents(
        reduceProcessEvent(
          reader,
          { kind: "session.process", sessionId, state: "exited", exitCode: 1, reason: "ended" },
          store.listAfter(0).length + 1,
          new Date().toISOString(),
        ),
      ),
    );
  };

  const runFailedRows = (sessionId: string) =>
    database.db.select().from(inboxItems).where(eq(inboxItems.sessionId, sessionId)).all();

  it("a worker killed or refused mid-turn leaves an af session stopped with no run_failed row", () => {
    for (const code of ["provider_exited", "scope_refused"]) {
      const id = `s-af-turn-${code}`;
      repo.create(
        { ...sampleSession, id, af_run: `run-${code}`, status: "running" },
        { workspaceMode: "worktree", workspaceFallback: null, forced: null, queuedBehind: [] },
      );

      turnFailsThenExits(id, code);

      const session = repo.get(id);
      expect(session.status).toBe("stopped");
      expect(session.endedAt).not.toBeNull();
      expect(runFailedRows(id)).toHaveLength(0);
    }
  });

  it("an af session non-exit turn failure transitions to idle without failing or raising run_failed", () => {
    const id = "s-af-turn-other";
    repo.create(
      { ...sampleSession, id, af_run: "run-other", status: "running" },
      { workspaceMode: "worktree", workspaceFallback: null, forced: null, queuedBehind: [] },
    );

    store.append(
      [
        { type: "thread.started", thread: { id: "t-root" } },
        { type: "turn.started", threadId: "t-root", turnId: "u1" },
        {
          type: "turn.failed",
          threadId: "t-root",
          turnId: "u1",
          error: {
            code: "context_window_exceeded",
            message: "too long",
            retryable: false,
            kind: "fatal",
          },
        },
      ].map((e) => agentEventToNewEvent(id, e as AgentEvent)),
    );

    expect(repo.get(id).status).toBe("idle");
    expect(runFailedRows(id)).toHaveLength(0);
  });

  it("disable proof: the same fatal turn failure of a regular session fails it and raises run_failed", () => {
    repo.create(
      { ...sampleSession, id: "s-regular-turn", status: "running" },
      { workspaceMode: "worktree", workspaceFallback: null, forced: null, queuedBehind: [] },
    );

    turnFailsThenExits("s-regular-turn", "provider_exited");

    expect(repo.get("s-regular-turn").status).toBe("failed");
    expect(runFailedRows("s-regular-turn").map((row) => row.kind)).toEqual(["run_failed"]);
  });

  it("disable proof: non-af session crash on real SQLite marks failed and creates run_failed inbox item", () => {
    const normalSession: Session = {
      ...sampleSession,
      id: "s-normal-crash-sql",
      status: "running",
    };

    repo.create(normalSession, {
      workspaceMode: "worktree",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });

    store.appendFrom((reader) =>
      derivedEvents(
        reduceProcessEvent(
          reader,
          {
            kind: "session.process",
            sessionId: "s-normal-crash-sql",
            state: "crashed",
            error: { code: "crash", message: "SIGSEGV" },
          },
          store.listAfter(0).length + 1,
          new Date().toISOString(),
        ),
      ),
    );

    const updated = repo.get("s-normal-crash-sql");
    expect(updated.status).toBe("failed");

    const rows = database.db
      .select()
      .from(inboxItems)
      .where(eq(inboxItems.sessionId, "s-normal-crash-sql"))
      .all();
    expect(rows.length).toBe(1);
    expect(rows[0]?.kind).toBe("run_failed");
  });
});

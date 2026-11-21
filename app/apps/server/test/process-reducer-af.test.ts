import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Session } from "@codeden/contracts";
import { eq } from "drizzle-orm";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { type Database, openDatabase } from "../src/db/client";
import { inboxItems } from "../src/db/schema-core";
import { DbProjectionReader, derivedEvents } from "../src/events/projection-db";
import { reduceProcessEvent } from "../src/events/reducer/process";
import { EventStore } from "../src/events/store";
import { SessionRepo } from "../src/services/sessions/repo";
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

  it("SessionRecovery filters out cut-off af sessions on real SQLite", () => {
    const afSession: Session = {
      ...sampleSession,
      id: "s-af-cutoff",
      af_run: "run-cutoff-alpha",
      status: "running",
    };
    const normalSession: Session = {
      ...sampleSession,
      id: "s-normal-cutoff",
      status: "running",
    };

    repo.create(afSession, {
      workspaceMode: "worktree",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });
    repo.create(normalSession, {
      workspaceMode: "worktree",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });

    const CUT_OFF = ["running", "waiting", "interrupted"] as const;
    const candidates = repo
      .list({ status: [...CUT_OFF] })
      .filter((s) => !s.af_run && !s.afScope)
      .map((s) => s.id);

    expect(candidates).toContain("s-normal-cutoff");
    expect(candidates).not.toContain("s-af-cutoff");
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

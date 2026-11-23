import { mkdirSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  CreateProjectResponse,
  EventEnvelope,
  SessionSnapshot,
  Snapshot,
  UiServerMessage,
} from "@codeden/contracts";
import type { WSContext } from "hono/ws";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import WebSocket from "ws";
import { createLiveAfLegacyGuard, type RunningServer, startServer } from "../../src";
import { ProjectionDb, projectionDbPath } from "../../src/af/projection-db";
import { presentAfDomainEvents } from "../../src/af/realtime";
import type { AfCall, AfResult } from "../../src/af/routes-table";
import { type Db, openDatabase } from "../../src/db/client";
import { rowToProject } from "../../src/db/rows";
import { projects as projectsTable, sessions as sessionsTable } from "../../src/db/schema";
import { applyProjection } from "../../src/events/projector";
import { EventStore } from "../../src/events/store";
import { WsHub } from "../../src/realtime/hub";
import { afProjectDefaults, afProjectView } from "../../src/services/projects/af-projects";
import {
  archivedSessionCounts,
  archivedSessionsPage,
  snapshotSessions,
} from "../../src/services/sessions/archived";
import { sampleSession } from "../helpers";
import { removeTree } from "../support/remove-tree";

const TOKEN = "a".repeat(64);
const auth = { authorization: `Bearer ${TOKEN}`, "content-type": "application/json" };

describe("server af assembly and integration", () => {
  let home: string;
  let server: RunningServer;
  let projectionDb: ProjectionDb;
  const calls: AfCall[] = [];
  let incompleteCleanup: boolean;

  const fakeInvoker = async (call: AfCall): Promise<AfResult> => {
    calls.push(call);
    if (incompleteCleanup && (call.argv[0] === "abort" || call.argv.includes("--end-workers"))) {
      return { code: 4, stdout: '{"pending":["workers"]}', stderr: "", timedOut: false };
    }
    if (call.argv[0] === "start") {
      const reqIdx = call.argv.indexOf("--request-id");
      const reqId = reqIdx >= 0 ? call.argv[reqIdx + 1] : "req-1";
      const origin = call.argv[call.argv.indexOf("--origin") + 1];
      const line = `${JSON.stringify({ requested: reqId, origin, run: "run-123" })}\n`;
      call.onLine?.(line);
      return {
        code: 0,
        stdout: line,
        stderr: "",
        timedOut: false,
      };
    }
    if (call.argv[0] === "host" && call.argv[1] === "id") {
      return {
        code: 0,
        stdout: "host-1\n",
        stderr: "",
        timedOut: false,
      };
    }
    if (call.argv[0] === "project" && call.argv[1] === "add") {
      const projPath = call.argv[2] || "/project";
      return {
        code: 0,
        stdout: JSON.stringify({
          project: { id: "p1", path: projPath },
          added: true,
          kit: { action: "current", version: "0.2.0", capabilities: [] },
        }),
        stderr: "",
        timedOut: false,
      };
    }
    return {
      code: 0,
      stdout: '{"ok":true}\n',
      stderr: "",
      timedOut: false,
    };
  };

  beforeEach(async () => {
    incompleteCleanup = false;
    home = mkdtempSync(join(tmpdir(), "codeden-af-assembly-"));
    const projectDir = join(home, "my-project");
    mkdirSync(projectDir, { recursive: true });

    const dbPath = projectionDbPath(home);
    projectionDb = new ProjectionDb(dbPath);
    projectionDb.applySnapshot({
      schema: "af-board/1",
      state_root: "/var/af/state",
      projects: [
        {
          id: "p1",
          path: projectDir,
          kit: {
            version: "0.1.0",
            digest: "sha256-test",
            capabilities: ["run"],
            differs_from_machine: true,
          },
          board: {
            cards: [
              {
                key: "card-1",
                origin: "card:card-1",
                title: "Test Card 1",
                provider: "claude",
                host: "host-1",
                request_id: "req-1",
                run: "run-1",
                card_state: "NEEDS_YOU",
              },
              {
                key: "run:run-orphan",
                origin: null,
                title: "Terminal Run",
                provider: "codex",
                host: "host-1",
                request_id: null,
                run: "run-orphan",
                card_state: "WORKING",
              },
            ],
            runs: [
              {
                run: "run-1",
                desired: "live",
                intent_pending: false,
                origin: "card:card-1",
                request_id: "req-1",
                attempt: { task: "t1", n: 1 },
                waiting_on: "human_approval",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: true, pid: 1234, verb: "test" },
                card_state: "NEEDS_YOU",
                actions: [
                  {
                    op: "approve",
                    label: "승인",
                    argv: ["approve", "--run", "run-1"],
                  },
                ],
              },
              {
                run: "run-orphan",
                worktree: join(projectDir, "wt", "run-orphan"),
                desired: "live",
                intent_pending: false,
                origin: null,
                request_id: null,
                attempt: null,
                waiting_on: "none",
                scope: {
                  frozen: false,
                  leaves: [{ leaf: "leaf-1", members: 1, supervisor_alive: true }],
                },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                card_state: "WORKING",
              },
            ],
            scope: { grade: "A", containment: "landlock", root: projectDir },
            control: { hold: null },
          },
        },
      ],
      global: {
        hold: { gen: 1, mode: "pause", scope: "global" },
      },
    });

    server = await startServer({
      port: 0,
      dataDir: home,
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      projectionDb,
      afInvoker: fakeInvoker,
      testMode: true,
    });
  });

  afterEach(async () => {
    await server.close();
    projectionDb.close();
    await removeTree(home);
  });

  it("mounts /api/af/:op and executes operations via afInvoker", async () => {
    const res = await fetch(`${server.url}/api/af/start`, {
      method: "POST",
      headers: auth,
      body: JSON.stringify({
        project: "p1",
        card: "c-new",
        title: "New Start",
        provider: "claude",
        task: "Implement feature",
        composition: "single",
        request_id: "11111111-1111-1111-1111-111111111111",
      }),
    });
    expect(res.status).toBe(200);
    const body = (await res.json()) as { requested: string; run: string };
    expect(body.requested).toBe("11111111-1111-1111-1111-111111111111");
    expect(body.run).toBe("run-123");
    expect(calls.length).toBeGreaterThan(0);
    expect(calls.some((c) => c.argv.includes("start"))).toBe(true);
  });

  it("exposes /api/af/state with board details and state root", async () => {
    const res = await fetch(`${server.url}/api/af/state`, {
      headers: auth,
    });
    expect(res.status).toBe(200);
    const state = (await res.json()) as {
      state_root: string | null;
      hold: unknown;
      projects: Array<{ id: string; cards: unknown[]; runs: unknown[] }>;
      cards: Array<{ key: string }>;
    };
    expect(state.state_root).toBe("/var/af/state");
    expect(state.projects).toHaveLength(1);
    expect(state.projects[0]?.cards).toHaveLength(2);
    expect(state.cards.some((c) => c.key === "run:run-orphan")).toBe(true);
  });

  it("includes af state and merged inbox in /api/snapshot", async () => {
    const res = await fetch(`${server.url}/api/snapshot`, {
      headers: auth,
    });
    expect(res.status).toBe(200);
    const snapshot = (await res.json()) as {
      af: { state_root: string | null; projects: unknown[] };
      inbox: Array<{ id: string; kind: string }>;
      projects: Array<{ id: string; name: string }>;
    };
    expect(snapshot.af).toBeDefined();
    expect(snapshot.af.state_root).toBe("/var/af/state");
    expect(snapshot.projects.some((p) => p.id === "p1")).toBe(true);
    expect(snapshot.inbox.some((item) => item.id.startsWith("af:p1:card-1"))).toBe(true);
  });

  it("keeps legacy session and archive IDs linked across an AF rebind in snapshots and events", async () => {
    const oldPath = join(home, "my-project");
    const created = await fetch(`${server.url}/api/projects`, {
      method: "POST",
      headers: auth,
      body: JSON.stringify({ source: { type: "local", path: oldPath } }),
    });
    expect(created.status).toBe(201);
    const { project } = CreateProjectResponse.parse(await created.json());
    expect(project.id).toBe("p1");

    const session = {
      ...sampleSession,
      projectId: project.id,
      scope: { projectId: project.id },
      cwd: oldPath,
    };
    server.services.sessionRepo.create(session, {
      workspaceMode: "repo_root",
      workspaceFallback: null,
      forced: null,
      queuedBehind: [],
    });
    const readSnapshot = async () =>
      Snapshot.parse(await (await fetch(`${server.url}/api/snapshot`, { headers: auth })).json());
    const before = await readSnapshot();
    expect(before.sessions.find((entry) => entry.id === session.id)?.projectId).toBe("p1");

    const newPath = join(home, "rebound-project");
    projectionDb.replaceProject({ id: "p1", path: newPath, board: { cards: [], runs: [] } });
    projectionDb.replaceProject({ id: "p2", path: oldPath, board: { cards: [], runs: [] } });
    const ws = new WebSocket(`${server.url.replace("http", "ws")}/ws`, { headers: auth });
    try {
      const event = await new Promise<unknown>((resolve, reject) => {
        ws.once("error", reject);
        ws.on("message", (data) => {
          const message = UiServerMessage.parse(JSON.parse(data.toString()));
          if (message.type === "hello") {
            ws.send(JSON.stringify({ type: "subscribe", fromSeq: before.seq }));
            server.services.sessionRepo.update(session.id, (entry) => ({
              ...entry,
              archivedAt: new Date().toISOString(),
            }));
          }
          if (message.type === "events") {
            const found = message.events.find((entry) => entry.type === "session.updated");
            if (found) resolve(found);
          }
        });
      });
      expect(event).toMatchObject({
        payload: { session: { projectId: "p1", scope: { projectId: "p1" } } },
      });
      const after = await readSnapshot();
      expect(after.projects).toMatchObject([
        { id: "p1", path: newPath },
        { id: "p2", path: oldPath },
      ]);
      expect(after.sessions.find((entry) => entry.id === session.id)?.projectId).toBe("p1");
      expect(after.archivedSessionCounts).toEqual({ p1: 1 });
      const transcript = await fetch(`${server.url}/api/sessions/${session.id}/snapshot`, {
        headers: auth,
      });
      expect(SessionSnapshot.parse(await transcript.json()).session.projectId).toBe("p1");
      const archive = await fetch(`${server.url}/api/projects/p1/sessions/archived`, {
        headers: auth,
      });
      expect(archive.status).toBe(200);
      expect(await archive.json()).toMatchObject({
        sessions: [{ id: session.id, projectId: "p1" }],
      });
      const p2Archive = await fetch(`${server.url}/api/projects/p2/sessions/archived`, {
        headers: auth,
      });
      expect(p2Archive.status).toBe(200);
      expect(await p2Archive.json()).toMatchObject({ sessions: [] });

      projectionDb.applySnapshot({
        schema: "af-board/1",
        projects: [{ id: "p2", path: oldPath, board: { cards: [], runs: [] } }],
      });
      calls.length = 0;
      const unregisteredHold = await fetch(`${server.url}/api/af/hold`, {
        method: "POST",
        headers: auth,
        body: JSON.stringify({ project: "p1", mode: "pause" }),
      });
      expect(unregisteredHold.status).toBe(404);
      expect(await unregisteredHold.json()).toMatchObject({
        error: { code: "project_not_found" },
      });
      expect(calls).toHaveLength(0);
    } finally {
      ws.close();
    }

    projectionDb.applySnapshot({ schema: "af-board/1", projects: [] });
    const empty = await readSnapshot();
    expect(empty.projects).toEqual([]);
    expect(empty.af?.projects).toEqual([]);
  });

  it("reports a partial Stop and keeps an archive open while close is incomplete", async () => {
    const run = projectionDb.getRun("p1", "run-1");
    if (!run) throw new Error("Missing fixture AF run");
    projectionDb.replaceProject({
      id: "p1",
      path: join(home, "my-project"),
      board: { cards: [], runs: [{ ...run.row, desired: "done", card_state: "READY_TO_MERGE" }] },
    });
    server.services.sessionRepo.create(
      { ...sampleSession, af_run: run.run },
      { workspaceMode: "repo_root", workspaceFallback: null, forced: null, queuedBehind: [] },
    );
    incompleteCleanup = true;

    const stop = await fetch(`${server.url}/api/sessions/${sampleSession.id}/stop`, {
      method: "POST",
      headers: auth,
    });
    expect(stop.status).toBe(202);
    expect(await stop.json()).toMatchObject({ status: "running" });

    const archive = await fetch(`${server.url}/api/sessions/${sampleSession.id}/archive`, {
      method: "POST",
      headers: auth,
      body: "{}",
    });
    expect(archive.status).toBe(409);
    expect(await archive.json()).toMatchObject({ error: { code: "af_cleanup_pending" } });
    expect(server.services.sessionRepo.get(sampleSession.id).archivedAt).toBeNull();
  });

  it("orders snapshots generated in the same clock millisecond", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    try {
      const read = async () =>
        Snapshot.parse(await (await fetch(`${server.url}/api/snapshot`, { headers: auth })).json());
      const first = await read();
      const second = await read();
      expect(second.seq).toBe(first.seq);
      expect(second.generatedAt > first.generatedAt).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  it("counts open af inbox items in /api/activity", async () => {
    const res = await fetch(`${server.url}/api/activity`, {
      headers: auth,
    });
    expect(res.status).toBe(200);
    const activity = (await res.json()) as { inbox: number };
    expect(activity.inbox).toBeGreaterThan(0);
  });

  it("blocks resolve on af inbox items with 409 conflict", async () => {
    const res = await fetch(`${server.url}/api/inbox/af:p1:card-1:approval:0/resolve`, {
      method: "POST",
      headers: auth,
      body: JSON.stringify({ status: "resolved" }),
    });
    expect(res.status).toBe(409);
  });

  it("returns getProjectionSnapshot formatted snapshot", () => {
    const snap = server.getProjectionSnapshot?.();
    expect(snap).toBeDefined();
    expect(snap?.schema).toBe("af-board/1");
    expect(snap?.projects).toHaveLength(1);
    expect(snap?.projects[0]?.id).toBe("p1");
  });

  it("resyncs projection_updated on reconnect subscribe even when headSeq is unchanged", () => {
    const store = {
      headSeq: () => 42,
      subscribe: () => () => {},
      listAfter: () => [],
    } as unknown as EventStore;
    const db = {} as Db;
    const hub = new WsHub(store, db, () => ({
      runner: {
        state: "disconnected",
        runnerId: null,
        version: null,
        providers: [],
        lastError: null,
      },
      runners: [],
    }));

    const sent1: string[] = [];
    const ws1 = {
      readyState: 1,
      send: (data: string) => sent1.push(data),
      close: () => {},
    } as unknown as WSContext;

    const handlers = hub.handlers();
    handlers.onOpen?.({} as never, ws1);
    handlers.onMessage?.(
      { data: JSON.stringify({ type: "subscribe", fromSeq: 42 }) } as never,
      ws1,
    );

    hub.broadcastResync("projection_updated");
    expect(sent1.some((msg) => msg.includes('"projection_updated"'))).toBe(true);

    const sent2: string[] = [];
    const ws2 = {
      readyState: 1,
      send: (data: string) => sent2.push(data),
      close: () => {},
    } as unknown as WSContext;

    const reconnectHandlers = hub.handlers();
    reconnectHandlers.onOpen?.({} as never, ws2);
    reconnectHandlers.onMessage?.(
      { data: JSON.stringify({ type: "subscribe", fromSeq: 42 }) } as never,
      ws2,
    );

    expect(sent2.some((msg) => msg.includes('"projection_updated"'))).toBe(true);
    hub.close();
  });

  it("differentiates hold.scope === 'global' from per-project hold in /api/af/state", async () => {
    const customDb = new ProjectionDb(join(home, "custom-projection.db"));
    customDb.applySnapshot({
      schema: "af-board/1",
      state_root: "/var/af/state",
      projects: [
        {
          id: "p-global-held",
          path: "/work/p-global",
          kit: {
            version: "0.2.0",
            digest: "sha256-test",
            capabilities: [],
            differs_from_machine: false,
          },
          board: {
            cards: [],
            runs: [],
            scope: { grade: "A", containment: "landlock", root: "/work/p-global" },
            control: { hold: { gen: 1, mode: "pause", scope: "global" } },
          },
        },
        {
          id: "p-repo-held",
          path: "/work/p-repo",
          kit: {
            version: "0.2.0",
            digest: "sha256-test",
            capabilities: [],
            differs_from_machine: false,
          },
          board: {
            cards: [],
            runs: [],
            scope: { grade: "A", containment: "landlock", root: "/work/p-repo" },
            control: { hold: { gen: 2, mode: "pause", scope: "repo" } },
          },
        },
      ],
      global: { hold: null },
    });

    const s = await startServer({
      port: 0,
      dataDir: mkdtempSync(join(tmpdir(), "afdesk-srv-hold-")),
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      projectionDb: customDb,
      testMode: true,
    });

    try {
      const res = await fetch(`${s.url}/api/af/state`, { headers: auth });
      expect(res.status).toBe(200);
      const state = (await res.json()) as {
        hold: { scope: string; gen: number; mode: string } | null;
        projects: Array<{ id: string; hold: { scope: string; gen: number; mode: string } | null }>;
      };
      expect(state.hold).toBeNull();
      const pGlobal = state.projects.find((p) => p.id === "p-global-held");
      const pRepo = state.projects.find((p) => p.id === "p-repo-held");
      expect(pGlobal?.hold).toEqual({ gen: 1, mode: "pause", scope: "global" });
      expect(pRepo?.hold).toEqual({ gen: 2, mode: "pause", scope: "repo" });
    } finally {
      await s.close();
      customDb.close();
    }
  });
});

it("verifies createLiveAfLegacyGuard checks a hosted worker and ignores diagnostic leaves", async () => {
  const customDb = new ProjectionDb(":memory:");
  customDb.applySnapshot({
    schema: "af-board/1",
    state_root: "/var/af/state",
    projects: [
      {
        id: "p-guard",
        path: "/work/p-guard",
        kit: { version: "0.2.0", digest: "test", capabilities: [], differs_from_machine: false },
        board: {
          cards: [
            {
              key: "run:run-control-only",
              origin: null,
              title: "Run Control Only",
              provider: "codex",
              host: "host-1",
              request_id: null,
              run: "run-control-only",
              card_state: "WORKING",
            },
            {
              key: "run:run-control-pid",
              origin: null,
              title: "Run Control PID",
              provider: "codex",
              host: "host-1",
              request_id: null,
              run: "run-control-pid",
              card_state: "WORKING",
            },
            {
              key: "run:run-with-worker",
              origin: null,
              title: "Run With Worker",
              provider: "codex",
              host: "host-1",
              request_id: null,
              run: "run-with-worker",
              card_state: "WORKING",
            },
          ],
          runs: [
            {
              run: "run-control-only",
              worktree: "/tmp/p1/wt/run-control-only",
              desired: "live",
              intent_pending: false,
              origin: null,
              request_id: null,
              attempt: null,
              waiting_on: "none",
              card_state: "WORKING",
              scope: {
                frozen: false,
                leaves: [{ leaf: "control", members: 1, supervisor_alive: true }],
              },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
            },
            {
              run: "run-control-pid",
              worktree: "/tmp/p1/wt/run-control-pid",
              desired: "live",
              intent_pending: false,
              origin: null,
              request_id: null,
              attempt: null,
              waiting_on: "none",
              card_state: "WORKING",
              scope: {
                frozen: false,
                leaves: [
                  { leaf: "control-4321", members: 1, supervisor_alive: true },
                  { leaf: "verify-1", members: 1, supervisor_alive: true },
                ],
              },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
            },
            {
              run: "run-with-worker",
              worktree: "/tmp/p1/wt/run-with-worker",
              desired: "live",
              intent_pending: false,
              origin: null,
              request_id: null,
              attempt: null,
              waiting_on: "none",
              card_state: "WORKING",
              scope: {
                frozen: false,
                leaves: [
                  { leaf: "control", members: 1, supervisor_alive: true },
                  { leaf: "verify-2", members: 1, supervisor_alive: true },
                ],
              },
              cleanup: { pending: [], recovery: [] },
              lock: { held: false },
            },
          ],
        },
      },
    ],
    global: { hold: null },
  });

  try {
    const guard = createLiveAfLegacyGuard(
      customDb,
      async () => ({ code: 0, stdout: "", stderr: "", timedOut: false }),
      "/",
      async (session) => session.id === "hosted-worker",
    );
    const session = (id: string, run: string) =>
      ({
        id,
        af_run: run,
        status: "running",
      }) as Parameters<typeof guard.canAutoDeliverQueue>[0];

    expect(await guard.canAutoDeliverQueue(session("control", "run-control-only"))).toBe(false);
    expect(await guard.canAutoDeliverQueue(session("verify", "run-control-pid"))).toBe(false);
    expect(await guard.canAutoDeliverQueue(session("hosted-worker", "run-with-worker"))).toBe(true);
    expect(await guard.canAutoDeliverQueue(session("stale-worker", "run-with-worker"))).toBe(false);
  } finally {
    customDb.close();
  }
});

it("preserves session attribution and archive counts across rebind, projection.db rebuild, unregister, old-path reuse, and re-registration", async () => {
  const dir = mkdtempSync(join(tmpdir(), "codeden-af-rebind-"));
  const projPath = projectionDbPath(dir);
  const projection = new ProjectionDb(projPath);
  let rebuilt: ProjectionDb | undefined;
  const app = openDatabase(":memory:");
  const oldPath = join(dir, "old");
  const newPath = join(dir, "rebound");
  const thirdPath = join(dir, "reregistered");
  const board = { cards: [], runs: [] };
  const readStored = () => app.db.select().from(projectsTable).all().map(rowToProject);
  try {
    expect(
      app.client
        .prepare(
          "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'af_project_bindings'",
        )
        .get(),
    ).toBeUndefined();

    const legacyUuid = "11111111-1111-4111-8111-111111111111";
    const project = afProjectDefaults({ id: legacyUuid, path: oldPath, kit: null }, []);
    const archivedLegacy = {
      ...sampleSession,
      id: "sess-legacy-1",
      projectId: project.id,
      scope: { projectId: project.id },
      archivedAt: new Date().toISOString(),
    };
    new EventStore(app.db).append([
      { type: "project.created", sessionId: null, payload: { project } },
      {
        type: "session.created",
        sessionId: archivedLegacy.id,
        payload: { session: archivedLegacy },
      },
    ]);
    projection.replaceProject({ id: "af-a", path: oldPath, board });
    afProjectView([project], projection, app.db).saveLinks();

    expect(
      app.db
        .select()
        .from(projectsTable)
        .all()
        .map((r) => r.id),
    ).toEqual(["af-a"]);
    expect(app.db.select().from(sessionsTable).all()).toMatchObject([
      { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
    ]);

    const reboundSnapshot = {
      schema: "af-board/1" as const,
      projects: [
        { id: "af-b", path: oldPath, board },
        { id: "af-a", path: newPath, board },
      ],
    };
    projection.applySnapshot(reboundSnapshot);
    afProjectView(readStored(), projection, app.db).saveLinks();
    expect(readStored().find((p) => p.id === "af-a")?.path).toBe(newPath);

    projection.close();
    await removeTree(projPath);
    rebuilt = new ProjectionDb(projPath);
    rebuilt.applySnapshot(reboundSnapshot);

    const rebuiltView = afProjectView(readStored(), rebuilt, app.db);
    const rebuiltCounts = Object.fromEntries(
      Object.entries(archivedSessionCounts(app.db)).map(([id, count]) => [
        rebuiltView.publicId(id),
        count,
      ]),
    );
    expect(rebuiltCounts).toEqual({ "af-a": 1 });
    expect(snapshotSessions(app.db).map(rebuiltView.publicSession)).toMatchObject([
      { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
    ]);
    expect(rebuiltView.storageIds("af-b")).toEqual(["af-b"]);
    expect(rebuiltView.storageIds("af-a")).toEqual(["af-a"]);
    expect(
      archivedSessionsPage(app.db, rebuiltView.storageIds("af-b"), { limit: 10 }).sessions,
    ).toEqual([]);
    expect(
      archivedSessionsPage(app.db, rebuiltView.storageIds("af-a"), { limit: 10 }).sessions,
    ).toMatchObject([{ id: archivedLegacy.id }]);
    expect(rebuiltView.get("af-a")).toMatchObject({ id: "af-a", path: newPath });
    expect(rebuiltView.list().map((entry) => entry.id)).toEqual(["af-b", "af-a"]);

    const reusedOldPathSnapshot = {
      schema: "af-board/1" as const,
      projects: [{ id: "af-b", path: oldPath, board }],
    };
    rebuilt.applySnapshot(reusedOldPathSnapshot);
    const reusedView = afProjectView(readStored(), rebuilt, app.db);
    reusedView.saveLinks();
    expect(reusedView.storageIds("af-b")).toEqual(["af-b"]);
    expect(reusedView.storageIds("af-a")).toEqual(["af-a"]);
    expect(
      archivedSessionsPage(app.db, reusedView.storageIds("af-b"), { limit: 10 }).sessions,
    ).toEqual([]);
    expect(snapshotSessions(app.db).map(reusedView.publicSession)).toMatchObject([
      { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
    ]);

    const reregisteredSnapshot = {
      schema: "af-board/1" as const,
      projects: [
        { id: "af-b", path: oldPath, board },
        { id: "af-a", path: thirdPath, board },
      ],
    };
    rebuilt.applySnapshot(reregisteredSnapshot);
    const restoredView = afProjectView(readStored(), rebuilt, app.db);
    restoredView.saveLinks();
    expect(readStored().find((p) => p.id === "af-a")?.path).toBe(thirdPath);
    expect(restoredView.get("af-a")).toMatchObject({ id: "af-a", path: thirdPath });
    expect(
      archivedSessionsPage(app.db, restoredView.storageIds("af-a"), { limit: 10 }).sessions,
    ).toMatchObject([{ id: archivedLegacy.id, projectId: "af-a" }]);
    expect(
      archivedSessionsPage(app.db, restoredView.storageIds("af-b"), { limit: 10 }).sessions,
    ).toEqual([]);
    expect(snapshotSessions(app.db).map(restoredView.publicSession)).toMatchObject([
      { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
    ]);

    const replayed = openDatabase(":memory:");
    try {
      const log = new EventStore(app.db).listAfter(0, 10_000);
      replayed.db.transaction((tx) => {
        for (const raw of log) applyProjection(tx, EventEnvelope.parse(raw));
      });
      expect(
        replayed.db
          .select()
          .from(projectsTable)
          .all()
          .map((r) => ({ id: r.id, path: r.path })),
      ).toEqual([{ id: "af-a", path: thirdPath }]);
      expect(replayed.db.select().from(sessionsTable).all()).toMatchObject([
        { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
      ]);
      expect(archivedSessionCounts(replayed.db)).toEqual({ "af-a": 1 });
    } finally {
      replayed.close();
    }
  } finally {
    app.close();
    rebuilt?.close();
    projection.close();
    await removeTree(dir);
  }
});

it("upgrades R11 af_project_bindings without schema drift, preserves af-a across empty rebuild/unregister/replay, and canonicalizes WS replay", async () => {
  const dir = mkdtempSync(join(tmpdir(), "codeden-af-r11-upgrade-"));
  const projPath = projectionDbPath(dir);
  const emptyProjection = new ProjectionDb(projPath);
  let rebuilt: ProjectionDb | undefined;
  let rebuiltEmpty: ProjectionDb | undefined;
  const app = openDatabase(":memory:");
  const directSaveApp = openDatabase(":memory:");
  const replayed = openDatabase(":memory:");
  const oldPath = join(dir, "old");
  const newPath = join(dir, "moved");
  const thirdPath = join(dir, "restored");
  const board = { cards: [], runs: [] };
  const legacyUuid = "22222222-2222-4222-8222-222222222222";
  const readStored = (db: Db) => db.select().from(projectsTable).all().map(rowToProject);

  try {
    const project = afProjectDefaults({ id: legacyUuid, path: oldPath, kit: null }, []);
    const legacyNamed = { ...project, name: "Legacy Alpha" };
    const archivedLegacy = {
      ...sampleSession,
      id: "sess-r11-1",
      projectId: legacyUuid,
      scope: { projectId: legacyUuid },
      archivedAt: new Date().toISOString(),
    };
    const store = new EventStore(app.db);
    store.append([
      { type: "project.created", sessionId: null, payload: { project: legacyNamed } },
      {
        type: "session.created",
        sessionId: archivedLegacy.id,
        payload: { session: archivedLegacy },
      },
    ]);

    app.client.exec(
      "CREATE TABLE `af_project_bindings` (`stored_project_id` text PRIMARY KEY, `af_project_id` text NOT NULL);",
    );
    app.client
      .prepare("INSERT INTO af_project_bindings (stored_project_id, af_project_id) VALUES (?, ?)")
      .run(legacyUuid, "af-a");
    app.client
      .prepare(
        "INSERT INTO __drizzle_migrations (hash, created_at, name) VALUES ('r11-hash', 1, '20261122163108_af_project_bindings')",
      )
      .run();

    const preMigrationMoved = new ProjectionDb(":memory:");
    try {
      preMigrationMoved.applySnapshot({
        schema: "af-board/1",
        projects: [
          { id: "af-b", path: oldPath, board },
          { id: "af-a", path: newPath, board },
        ],
      });
      const preView = afProjectView(readStored(app.db), preMigrationMoved, app.db, store);
      expect(preView.publicId(legacyUuid)).toBe("af-a");
      expect(preView.storageIds("af-b")).toEqual(["af-b"]);
      expect(preView.storageIds("af-a")).toContain(legacyUuid);
    } finally {
      preMigrationMoved.close();
    }

    afProjectView(readStored(app.db), emptyProjection, app.db, store).migrateLegacyLinks();
    expect(
      app.client
        .prepare(
          "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'af_project_bindings'",
        )
        .get(),
    ).toBeUndefined();
    expect(
      app.client
        .prepare(
          "SELECT name FROM __drizzle_migrations WHERE name = '20261122163108_af_project_bindings'",
        )
        .get(),
    ).toBeUndefined();
    expect(readStored(app.db).map((p) => p.id)).toEqual(["af-a"]);
    expect(archivedSessionCounts(app.db)).toEqual({ "af-a": 1 });

    new EventStore(directSaveApp.db).append([
      { type: "project.created", sessionId: null, payload: { project: legacyNamed } },
      {
        type: "session.created",
        sessionId: archivedLegacy.id,
        payload: { session: archivedLegacy },
      },
    ]);
    directSaveApp.client.exec(
      "CREATE TABLE `af_project_bindings` (`stored_project_id` text PRIMARY KEY, `af_project_id` text NOT NULL);",
    );
    directSaveApp.client
      .prepare("INSERT INTO af_project_bindings (stored_project_id, af_project_id) VALUES (?, ?)")
      .run(legacyUuid, "af-a");
    afProjectView(readStored(directSaveApp.db), emptyProjection, directSaveApp.db).saveLinks();
    expect(
      directSaveApp.client
        .prepare(
          "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'af_project_bindings'",
        )
        .get(),
    ).toBeUndefined();
    expect(readStored(directSaveApp.db).map((p) => p.id)).toEqual(["af-a"]);

    emptyProjection.close();
    await removeTree(projPath);
    rebuilt = new ProjectionDb(projPath);
    rebuilt.applySnapshot({
      schema: "af-board/1",
      projects: [
        { id: "af-b", path: oldPath, board },
        { id: "af-a", path: newPath, board },
      ],
    });
    const movedView = afProjectView(readStored(app.db), rebuilt, app.db, store);
    movedView.saveLinks();
    expect(readStored(app.db).find((p) => p.id === "af-a")?.path).toBe(newPath);
    expect(archivedSessionCounts(app.db)).toEqual({ "af-a": 1 });
    expect(
      archivedSessionsPage(app.db, movedView.storageIds("af-b"), { limit: 10 }).sessions,
    ).toEqual([]);
    expect(
      archivedSessionsPage(app.db, movedView.storageIds("af-a"), { limit: 10 }).sessions,
    ).toMatchObject([{ id: archivedLegacy.id, projectId: "af-a" }]);

    rebuilt.close();
    await removeTree(projPath);
    rebuiltEmpty = new ProjectionDb(projPath);
    rebuiltEmpty.applySnapshot({
      schema: "af-board/1",
      projects: [{ id: "af-b", path: oldPath, board }],
    });
    const unregisteredView = afProjectView(readStored(app.db), rebuiltEmpty, app.db, store);
    unregisteredView.saveLinks();
    expect(archivedSessionCounts(app.db)).toEqual({ "af-a": 1 });
    expect(
      archivedSessionsPage(app.db, unregisteredView.storageIds("af-b"), { limit: 10 }).sessions,
    ).toEqual([]);
    expect(snapshotSessions(app.db).map(unregisteredView.publicSession)).toMatchObject([
      { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
    ]);

    const presentedReplay = presentAfDomainEvents(store.listAfter(0, 10_000), rebuiltEmpty, {
      db: app.db,
      store,
      projects: { list: () => readStored(app.db) },
    } as never);
    const replayedCreated = presentedReplay.find((e) => e.type === "project.created");
    const replayedSession = presentedReplay.find((e) => e.type === "session.created");
    expect(replayedCreated).toMatchObject({
      payload: { project: { id: "af-a", path: newPath } },
    });
    expect(replayedSession).toMatchObject({
      payload: {
        session: { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
      },
    });

    const replayHub = new WsHub(
      store,
      app.db,
      () => ({
        runner: {
          state: "disconnected",
          runnerId: null,
          version: null,
          providers: [],
          lastError: null,
        },
        runners: [],
      }),
      {
        presentDomainEvents: (evts) =>
          presentAfDomainEvents(evts, rebuiltEmpty ?? null, {
            db: app.db,
            store,
            projects: { list: () => readStored(app.db) },
          } as never),
      },
    );
    const wsSent: string[] = [];
    const replayWs = {
      readyState: 1,
      send: (data: string) => wsSent.push(data),
      close: () => {},
    } as unknown as WSContext;
    const replayHandlers = replayHub.handlers();
    replayHandlers.onOpen?.({} as never, replayWs);
    replayHandlers.onMessage?.(
      { data: JSON.stringify({ type: "subscribe", fromSeq: 0 }) } as never,
      replayWs,
    );
    replayHub.close();
    const wsCatchupEvents = wsSent
      .map((raw) => UiServerMessage.parse(JSON.parse(raw)))
      .filter((m): m is Extract<UiServerMessage, { type: "events" }> => m.type === "events")
      .flatMap((m) => m.events);
    expect(wsCatchupEvents.find((e) => e.type === "project.created")).toMatchObject({
      payload: { project: { id: "af-a", path: newPath } },
    });
    expect(wsCatchupEvents.find((e) => e.type === "session.created")).toMatchObject({
      payload: {
        session: { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
      },
    });

    rebuiltEmpty.applySnapshot({
      schema: "af-board/1",
      projects: [
        { id: "af-b", path: oldPath, board },
        { id: "af-a", path: thirdPath, board },
      ],
    });
    const restoredView = afProjectView(readStored(app.db), rebuiltEmpty, app.db, store);
    restoredView.saveLinks();
    expect(readStored(app.db).find((p) => p.id === "af-a")?.path).toBe(thirdPath);
    expect(restoredView.get("af-a")).toMatchObject({ id: "af-a", path: thirdPath });
    expect(archivedSessionCounts(app.db)).toEqual({ "af-a": 1 });

    const log = store.listAfter(0, 10_000);
    replayed.db.transaction((tx) => {
      for (const raw of log) applyProjection(tx, EventEnvelope.parse(raw));
    });
    expect(readStored(replayed.db).map((p) => ({ id: p.id, path: p.path }))).toEqual([
      { id: "af-a", path: thirdPath },
    ]);
    expect(replayed.db.select().from(sessionsTable).all()).toMatchObject([
      { id: archivedLegacy.id, projectId: "af-a", scope: { projectId: "af-a" } },
    ]);
    expect(archivedSessionCounts(replayed.db)).toEqual({ "af-a": 1 });
  } finally {
    app.close();
    directSaveApp.close();
    replayed.close();
    rebuilt?.close();
    rebuiltEmpty?.close();
    emptyProjection.close();
    await removeTree(dir);
  }
});

it("fails closed with 503 and zero CLI calls on hold before initial AF projection completes", async () => {
  const dir = mkdtempSync(join(tmpdir(), "codeden-af-preinit-hold-"));
  const oldPath = join(dir, "old-repo");
  mkdirSync(oldPath, { recursive: true });
  const unreadyProjection = new ProjectionDb(projectionDbPath(dir));
  const invokedCalls: AfCall[] = [];
  const srv = await startServer({
    port: 0,
    dataDir: dir,
    token: TOKEN,
    runner: false,
    secrets: "memory",
    checkSetupOnStart: false,
    projectionDb: unreadyProjection,
    afInvoker: async (call) => {
      invokedCalls.push(call);
      if (call.argv[0] === "host" && call.argv[1] === "id") {
        return { code: 0, stdout: "host-preinit\n", stderr: "", timedOut: false };
      }
      if (call.argv[0] === "status" && call.argv.includes("--board")) {
        return { code: 1, stdout: "", stderr: "board unavailable", timedOut: false };
      }
      return { code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false };
    },
    testMode: true,
  });

  try {
    const legacyAfA = { ...afProjectDefaults({ id: "af-a", path: oldPath, kit: null }, []) };
    srv.store.append([
      { type: "project.created", sessionId: null, payload: { project: legacyAfA } },
    ]);
    expect(unreadyProjection.isInitialized()).toBe(false);

    invokedCalls.length = 0;
    const preInitHold = await fetch(`${srv.url}/api/af/hold`, {
      method: "POST",
      headers: auth,
      body: JSON.stringify({ project: "af-a", mode: "pause" }),
    });
    expect(preInitHold.status).toBe(503);
    expect(await preInitHold.json()).toMatchObject({ error: { code: "projection_unavailable" } });
    expect(invokedCalls.filter((c) => c.argv[0] === "hold")).toHaveLength(0);

    unreadyProjection.applySnapshot({
      schema: "af-board/1",
      projects: [{ id: "af-b", path: oldPath, board: { cards: [], runs: [] } }],
    });
    const postInitHold = await fetch(`${srv.url}/api/af/hold`, {
      method: "POST",
      headers: auth,
      body: JSON.stringify({ project: "af-a", mode: "pause" }),
    });
    expect(postInitHold.status).toBe(404);
    expect(await postInitHold.json()).toMatchObject({ error: { code: "project_not_found" } });
    expect(invokedCalls.filter((c) => c.argv[0] === "hold")).toHaveLength(0);
  } finally {
    await srv.close();
    unreadyProjection.close();
    await removeTree(dir);
  }
});

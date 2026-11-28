import { mkdirSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  CreateProjectResponse,
  SessionSnapshot,
  Snapshot,
  UiServerMessage,
} from "@codeden/contracts";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import WebSocket from "ws";
import { type RunningServer, startServer } from "../../src";
import { ProjectionDb, projectionDbPath } from "../../src/af/projection-db";
import { projectionSnapshot } from "../../src/af/projection-snapshot";
import type { AfCall, AfResult } from "../../src/af/routes-table";
import { sampleSession } from "../helpers";
import { afAssemblyBoard } from "../support/af-assembly-board";
import { removeTree } from "../support/remove-tree";

const TOKEN = "a".repeat(64);
const auth = { authorization: `Bearer ${TOKEN}`, "content-type": "application/json" };

function boardResult(db: ProjectionDb): AfResult {
  return {
    code: 0,
    stdout: JSON.stringify(projectionSnapshot(db, () => {})),
    stderr: "",
    timedOut: false,
  };
}

describe("server af assembly and integration", () => {
  let home: string;
  let server: RunningServer;
  let projectionDb: ProjectionDb;
  const calls: AfCall[] = [];
  let incompleteCleanup: boolean;

  const fakeInvoker = async (call: AfCall): Promise<AfResult> => {
    calls.push(call);
    if (call.argv[0] === "status" && call.argv.includes("--board")) {
      return boardResult(projectionDb);
    }
    if (call.argv.includes("--watch")) return new Promise(() => {});
    if (call.argv[0] === "doctor") {
      return {
        code: 0,
        stdout: JSON.stringify({ doctor: { scope: { containment: "landlock" } } }),
        stderr: "",
        timedOut: false,
      };
    }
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
    calls.length = 0;
    incompleteCleanup = false;
    home = mkdtempSync(join(tmpdir(), "codeden-af-assembly-"));
    const projectDir = join(home, "my-project");
    mkdirSync(projectDir, { recursive: true });

    const dbPath = projectionDbPath(home);
    projectionDb = new ProjectionDb(dbPath);
    projectionDb.applySnapshot(afAssemblyBoard(projectDir));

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
    await vi.waitFor(() => expect(server.getProjectionSnapshot?.()).not.toBeNull());
  });

  afterEach(async () => {
    await server.close();
    projectionDb.close();
    await removeTree(home);
  });

  it("bootstraps the host before serving and invokes AF once for the first start", async () => {
    expect(calls.filter((call) => call.argv[0] === "host")).toMatchObject([
      { argv: ["host", "id"], kind: "read" },
    ]);
    const before = calls.length;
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
    const actionCalls = calls
      .slice(before)
      .filter((call) => call.human || call.argv[0] === "host" || call.argv[0] === "start");
    expect(actionCalls).toMatchObject([
      { argv: expect.arrayContaining(["start", "--host", "host-1"]), human: true },
    ]);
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
            scope: { grade: "A", root: "/work/p-global" },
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
            scope: { grade: "A", root: "/work/p-repo" },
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
      afInvoker: async (call) =>
        call.argv.includes("--board") ? boardResult(customDb) : fakeInvoker(call),
      testMode: true,
    });

    try {
      await vi.waitFor(() => expect(s.getProjectionSnapshot?.()).not.toBeNull());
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

  it("install runs af install --root <projectDir> and awaits projection refresh before returning 200", async () => {
    const projectDir = join(home, "my-project");
    let currentCapabilities = ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4"];
    const refreshRelease = createDeferredLike();
    let installRefreshBlocked = false;

    const customDb = new ProjectionDb(join(home, "install-projection.db"));
    const applyBoard = (caps: string[]) =>
      customDb.applySnapshot({
        schema: "af-board/1",
        state_root: "/var/af/state",
        projects: [
          {
            id: "p1",
            path: projectDir,
            kit: {
              version: caps.includes("afdesk/5") ? "2.0.0-alpha.5" : "2.0.0-alpha.2",
              digest: caps.includes("afdesk/5") ? "sha256-new" : "sha256-old",
              capabilities: caps,
              differs_from_machine: !caps.includes("afdesk/5"),
            },
            board: { cards: [], runs: [] },
          },
        ],
      });
    applyBoard(currentCapabilities);

    const installCalls: AfCall[] = [];
    const s = await startServer({
      port: 0,
      dataDir: join(home, "srv-install-data"),
      token: TOKEN,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      projectionDb: customDb,
      afInvoker: async (call) => {
        installCalls.push(call);
        if (call.argv[0] === "install") {
          currentCapabilities = ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4", "afdesk/5"];
          installRefreshBlocked = true;
          return { code: 0, stdout: "installed\n", stderr: "", timedOut: false };
        }
        if (call.argv[0] === "status" && call.argv.includes("--board")) {
          if (installRefreshBlocked) {
            await refreshRelease.promise;
          }
          applyBoard(currentCapabilities);
          return boardResult(customDb);
        }
        return fakeInvoker(call);
      },
      testMode: true,
    });

    try {
      await vi.waitFor(() => expect(s.getProjectionSnapshot?.()).not.toBeNull());

      const beforeRes = await fetch(`${s.url}/api/af/compositions?project=p1`, { headers: auth });
      expect(beforeRes.status).toBe(200);
      const beforeJson = (await beforeRes.json()) as {
        kit: { supportsCustomWorkflows: boolean; capabilities: string[] };
      };
      expect(beforeJson.kit.supportsCustomWorkflows).toBe(false);

      let installSettled = false;
      const installPromise = fetch(`${s.url}/api/af/install`, {
        method: "POST",
        headers: auth,
        body: JSON.stringify({ project: "p1" }),
      }).then((res) => {
        installSettled = true;
        return res;
      });

      await vi.waitFor(() => expect(installRefreshBlocked).toBe(true));
      await Promise.resolve();
      expect(installSettled).toBe(false);

      refreshRelease.resolve();
      const installRes = await installPromise;
      expect(installRes.status).toBe(200);
      expect(installCalls.find((c) => c.argv[0] === "install")).toMatchObject({
        argv: ["install", "--root", projectDir],
        cwd: projectDir,
        kind: "write",
        human: true,
      });

      const afterRes = await fetch(`${s.url}/api/af/compositions?project=p1`, { headers: auth });
      expect(afterRes.status).toBe(200);
      const afterJson = (await afterRes.json()) as {
        kit: {
          supportsCustomWorkflows: boolean;
          capabilities: string[];
          differsFromMachine: boolean | null;
        };
      };
      expect(afterJson.kit.supportsCustomWorkflows).toBe(true);
      expect(afterJson.kit.capabilities).toContain("afdesk/5");
      expect(afterJson.kit.differsFromMachine).toBe(false);
    } finally {
      refreshRelease.resolve();
      await s.close();
      customDb.close();
    }
  });
});

function createDeferredLike(): { promise: Promise<void>; resolve: () => void } {
  let resolve!: () => void;
  const promise = new Promise<void>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

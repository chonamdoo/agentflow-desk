import { mkdirSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { type RunningServer, startServer } from "../../src";
import { ProjectionDb, projectionDbPath } from "../../src/af/projection-db";
import type { AfCall, AfResult } from "../../src/af/routes-table";
import { removeTree } from "../support/remove-tree";

const TOKEN = "a".repeat(64);
const auth = { authorization: `Bearer ${TOKEN}`, "content-type": "application/json" };

describe("server af assembly and integration", () => {
  let home: string;
  let server: RunningServer;
  let projectionDb: ProjectionDb;
  const calls: AfCall[] = [];

  const fakeInvoker = async (call: AfCall): Promise<AfResult> => {
    calls.push(call);
    if (call.argv[0] === "start") {
      const reqIdx = call.argv.indexOf("--request-id");
      const reqId = reqIdx >= 0 ? call.argv[reqIdx + 1] : "req-1";
      const line = `{"requested":"${reqId}","run":"run-123"}\n`;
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
      return {
        code: 0,
        stdout: JSON.stringify({ kit: { action: "installed", version: "0.2.0" } }),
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
});

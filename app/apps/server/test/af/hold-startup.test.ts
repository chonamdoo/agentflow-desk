import { mkdirSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Snapshot } from "@codeden/contracts";
import { expect, it } from "vitest";
import { computeAfInboxItems } from "../../src/af/inbox";
import { ProjectionDb, projectionDbPath } from "../../src/af/projection-db";
import type { AfCall, AfResult } from "../../src/af/routes-table";
import { openDatabase } from "../../src/db/client";
import { afProjectDefaults } from "../../src/services/projects/af-projects";
import { mountAfApi } from "../support/af-api";
import { afAssemblyBoard } from "../support/af-assembly-board";
import { removeTree } from "../support/remove-tree";

const headers = { "content-type": "application/json" };

it.each([false, true])(
  "rejects an unregistered hold while initial sync is pending (cached=%s)",
  async (cached) => {
    const dir = mkdtempSync(join(tmpdir(), "codeden-af-preinit-hold-"));
    const oldPath = join(dir, "old-repo");
    mkdirSync(oldPath, { recursive: true });
    const unreadyProjection = new ProjectionDb(projectionDbPath(dir));
    const board = (id: string) => ({
      schema: "af-board/1" as const,
      projects: [{ id, path: oldPath, board: { cards: [], runs: [] } }],
    });
    if (cached) {
      const previous = afAssemblyBoard(oldPath);
      unreadyProjection.applySnapshot({
        ...previous,
        projects: previous.projects.map((project) => ({ ...project, id: "af-a" })),
      });
      expect(computeAfInboxItems(unreadyProjection)).not.toHaveLength(0);
    }
    const first = Promise.withResolvers<AfResult>();
    const invokedCalls: AfCall[] = [];
    const db = openDatabase(":memory:");
    const { app, wiring, services } = mountAfApi(
      { home: dir, db, projection: unreadyProjection },
      (call) => {
        invokedCalls.push(call);
        if (call.argv[0] === "status" && call.argv.includes("--board")) return first.promise;
        if (call.argv.includes("--watch")) return new Promise(() => {});
        return Promise.resolve({ code: 0, stdout: '{"ok":true}\n', stderr: "", timedOut: false });
      },
    );
    wiring.start();

    try {
      const legacyAfA = { ...afProjectDefaults({ id: "af-a", path: oldPath, kit: null }, []) };
      services.store.append([
        { type: "project.created", sessionId: null, payload: { project: legacyAfA } },
      ]);
      expect(unreadyProjection.isInitialized()).toBe(cached);

      invokedCalls.length = 0;
      const preInitHold = await app.request("/api/af/hold", {
        method: "POST",
        headers,
        body: JSON.stringify({ project: "af-a", mode: "pause" }),
      });
      expect(preInitHold.status).toBe(404);
      expect(await preInitHold.json()).toMatchObject({ error: { code: "project_not_found" } });
      expect(invokedCalls.filter((c) => c.argv[0] === "hold")).toHaveLength(0);

      const snapshot = await app.request("/api/snapshot");
      const startup = Snapshot.parse(await snapshot.json());
      expect(startup.af).toBeUndefined();
      expect(startup.inbox).toEqual([]);
      const activity = await app.request("/api/activity");
      expect(await activity.json()).toMatchObject({ inbox: 0 });

      first.resolve({
        code: 0,
        stdout: JSON.stringify(board("af-b")),
        stderr: "",
        timedOut: false,
      });
      await wiring.projector?.refresh();
      expect(unreadyProjection.getProjects()).toMatchObject([{ id: "af-b" }]);

      const postInitHold = await app.request("/api/af/hold", {
        method: "POST",
        headers,
        body: JSON.stringify({ project: "af-a", mode: "pause" }),
      });
      expect(postInitHold.status).toBe(404);
      expect(await postInitHold.json()).toMatchObject({ error: { code: "project_not_found" } });
      expect(invokedCalls.filter((c) => c.argv[0] === "hold")).toHaveLength(0);
      const currentHold = await app.request("/api/af/hold", {
        method: "POST",
        headers,
        body: JSON.stringify({ project: "af-b", mode: "pause" }),
      });
      expect(currentHold.status).toBe(200);
      expect(invokedCalls.filter((c) => c.argv[0] === "hold")).toMatchObject([
        { argv: ["hold", "--pause"], cwd: oldPath },
      ]);
    } finally {
      wiring.stop();
      db.close();
      unreadyProjection.close();
      await removeTree(dir);
    }
  },
);

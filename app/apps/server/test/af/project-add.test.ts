import { mkdirSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CloneProjectResponse, Snapshot } from "@codeden/contracts";
import { expect, it, vi } from "vitest";
import { type AfBoardAllSnapshot, ProjectionDb } from "../../src/af/projection-db";
import { openDatabase } from "../../src/db/client";
import type { Exec } from "../../src/services/exec";
import { mountAfApi } from "../support/af-api";
import { removeTree } from "../support/remove-tree";

it.each(["folder", "clone", "clone then AF rejection"])(
  "registers %s without a server project write",
  async (source) => {
    const home = mkdtempSync(join(tmpdir(), "codeden-af-project-add-"));
    const db = openDatabase(":memory:");
    const projection = new ProjectionDb(":memory:");
    const path = source === "folder" ? join(home, "repo") : join(home, "clones", "repo");
    const board: AfBoardAllSnapshot = { schema: "af-board/1", projects: [] };
    const rejection = source === "clone then AF rejection";
    const exec = vi.fn<Exec>(async () => {
      mkdirSync(path);
      return { code: 0, stdout: "", stderr: "", notFound: false, timedOut: false, path: "git" };
    });
    const invoke = vi.fn(async ({ argv }: { argv: string[] }) => {
      if (argv.includes("--watch")) return new Promise<never>(() => {});
      if (argv.includes("--board")) {
        return { code: 0, stdout: JSON.stringify(board), stderr: "", timedOut: false };
      }
      if (rejection) return { code: 2, stdout: "", stderr: "project moved", timedOut: false };
      board.projects.push({ id: "af-new", path, board: { cards: [], runs: [] } });
      return {
        code: 0,
        stdout: JSON.stringify({
          project: { id: "af-new", path },
          added: true,
          kit: { action: "installed", version: "0.2.0", capabilities: [] },
        }),
        stderr: "",
        timedOut: false,
      };
    });
    const { app, wiring, services } = mountAfApi({ home, db, projection, exec }, invoke);
    const post = (route: string, data: object) =>
      app.request(route, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(data),
      });
    try {
      wiring.start();
      await wiring.projector?.refresh();
      const seq = services.store.headSeq();
      if (source === "folder") {
        mkdirSync(path);
        expect(exec).not.toHaveBeenCalled();
      } else {
        const response = await post("/api/projects/clone", { url: "owner/repo" });
        expect(response.status).toBe(201);
        expect(CloneProjectResponse.parse(await response.json())).toEqual({ path });
        expect(exec).toHaveBeenCalledExactlyOnceWith(
          "git",
          ["clone", "--", "https://github.com/owner/repo.git", path],
          expect.anything(),
        );
        expect(services.projects.list({ includeArchived: true })).toEqual([]);
      }

      const response = await post("/api/af/project-add", { path });
      expect(await response.json()).toMatchObject(
        rejection
          ? { code: 2 }
          : {
              registration: { project: { id: "af-new", path } },
            },
      );
      expect(invoke).toHaveBeenCalledWith(
        expect.objectContaining({ argv: ["project", "add", path] }),
      );
      await wiring.projector?.refresh();
      const snapshot = Snapshot.parse(await (await app.request("/api/snapshot")).json());
      if (rejection) expect(snapshot.projects).toEqual([]);
      else {
        expect(snapshot.projects).toMatchObject([{ id: "af-new", path }]);
        for (const resource of ["files", "checks", "sessions/archived"]) {
          const response = await app.request(`/api/projects/af-new/${resource}`);
          expect(response.status).toBe(200);
        }
      }
      expect(services.projects.list({ includeArchived: true })).toEqual([]);
      expect(services.store.headSeq()).toBe(seq);
    } finally {
      wiring.stop();
      projection.close();
      db.close();
      await removeTree(home);
    }
  },
);

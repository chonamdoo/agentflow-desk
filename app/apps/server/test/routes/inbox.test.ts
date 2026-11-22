import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, it, vi } from "vitest";
import { AfPrObserver } from "../../src/af/pr-observer";
import { ProjectionDb } from "../../src/af/projection-db";
import { startInProcessServer } from "../support/in-process-server";

it("serves the current run's PR outage in inbox list, counts, detail, snapshot and tray", async () => {
  const dir = mkdtempSync(join(tmpdir(), "af-pr-inbox-"));
  const projectionDb = ProjectionDb.forHome(dir);
  const token = "s".repeat(64);
  const projectId = "project-pr";
  const itemId = `af:${projectId}:feature:pr_unreachable`;
  const detailPath = `/inbox/${encodeURIComponent(itemId)}`;
  let now = 0;
  const readPr = vi.fn(async () => new Response(null, { status: 503 }));
  const invoker = vi.fn(async () => ({ code: 0, stdout: "", stderr: "", timedOut: false }));
  const prObserver = new AfPrObserver(
    { invoker, db: projectionDb, fetch: readPr },
    { now: () => now },
  );

  function publishBoard(run: string) {
    projectionDb.applySnapshot({
      schema: "af-board/1",
      projects: [
        {
          id: projectId,
          path: dir,
          board: {
            runs: [],
            cards: [
              {
                key: "feature",
                title: "Feature",
                origin: "card:feature",
                host: null,
                provider: null,
                request_id: null,
                run,
                card_state: "PR_OPEN",
              },
            ],
            prs: [
              { run, sha: "abc123", url: "https://github.com/acme/widgets/pull/42", merged: false },
            ],
          },
        },
      ],
    });
  }

  try {
    publishBoard("run-1");
    const server = await startInProcessServer({
      dataDir: dir,
      port: 0,
      token,
      runner: false,
      secrets: "memory",
      checkSetupOnStart: false,
      github: { sync: false },
      projectionDb,
      prObserver,
      invoker,
    });

    try {
      async function get(path: string, status = 200): Promise<unknown> {
        const res = await server.request(`/api${path}`, {
          headers: { authorization: `Bearer ${token}` },
        });
        expect(res.status).toBe(status);
        return res.json();
      }

      for (const retryAt of [0, 60_000, 180_000, 420_000]) {
        now = retryAt;
        await prObserver.tick();
      }
      expect(readPr).toHaveBeenCalledTimes(4);
      expect(prObserver.getPollState(projectId, "run-1")?.backoffUntil).toBe(900_000);

      now = 600_000;
      expect(await get("/inbox")).toEqual([]);
      expect(await get("/inbox/counts")).toMatchObject({ open: 0 });
      await get(detailPath, 404);

      now += 1;
      const item = {
        id: itemId,
        kind: "run_failed",
        projectId,
        status: "open",
        attempts: 4,
        resolution: { af: { run: "run-1" } },
      };
      expect(await get(`/inbox?status=open&projectId=${projectId}`)).toMatchObject([item]);
      expect(await get("/inbox?status=dismissed")).toEqual([]);
      expect(await get("/inbox?projectId=other")).toEqual([]);
      expect(await get("/inbox/counts")).toMatchObject({
        open: 1,
        byKind: { run_failed: 1 },
        byProject: { [projectId]: 1 },
      });
      expect(await get(detailPath)).toMatchObject(item);
      expect(await get("/activity")).toMatchObject({ inbox: 1 });
      expect(await get("/snapshot")).toMatchObject({ inbox: [item] });
      expect(readPr).toHaveBeenCalledTimes(4);

      publishBoard("run-2");
      expect(await get("/inbox")).toEqual([]);
      expect(await get("/inbox/counts")).toMatchObject({ open: 0 });
      expect(await get("/activity")).toMatchObject({ inbox: 0 });
      await get(detailPath, 404);
      expect(invoker).not.toHaveBeenCalled();
    } finally {
      await server.close();
    }
  } finally {
    projectionDb.close();
    rmSync(dir, { recursive: true, force: true });
  }
});

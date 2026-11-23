import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { AfStateSchema, Snapshot } from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ProjectionDb } from "../../src/af/projection-db";
import { openDatabase } from "../../src/db/client";
import { mountAfApi } from "../support/af-api";

const temps: string[] = [];

afterEach(() => {
  while (temps.length > 0) {
    const dir = temps.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("M4 C23 af doctor scope.grade and recovery.timer propagation", () => {
  it("exposes doctor scope.grade, containment, recovery.timer, and aborting_since in /api/snapshot and /api/af/state", async () => {
    const home = mkdtempSync(join(tmpdir(), "af-m4-c23-doctor-"));
    temps.push(home);
    const repo = mkdtempSync(join(tmpdir(), "af-m4-c23-repo-"));
    temps.push(repo);

    const projection = new ProjectionDb(join(home, "projection.db"));
    const db = openDatabase(":memory:");
    const boardPayload = {
      schema: "af-board/1",
      state_root: join(home, "machine"),
      self: { exe: "/bin/af", sha256: "abc", version: "1.0.0" },
      global: { hold: null, roles: [] },
      projects: [
        {
          id: "proj-grade-c",
          path: repo,
          kit: {
            version: "1",
            digest: "sha256:1",
            capabilities: ["afdesk/1"],
            differs_from_machine: false,
          },
          board: {
            control: { hold: null },
            scope: { grade: "C", root: null },
            requests: [],
            prs: [],
            roles: [],
            cards: [
              {
                key: "card:slow",
                origin: "card:slow",
                title: "Slow abort",
                provider: "claude",
                host: "test-host",
                request_id: "req-slow",
                run: "run-slow",
                card_state: "ABORTING",
              },
            ],
            runs: [
              {
                run: "run-slow",
                origin: "card:slow",
                desired: "aborted",
                card_state: "ABORTING",
                scope: { grade: "C", root: null },
                cleanup: { pending: ["workers"], recovery: ["af reconcile --run run-slow"] },
              },
            ],
          },
        },
      ],
    };

    const invoke = vi.fn(async (call: { argv: string[] }) => {
      if (call.argv.includes("--board")) {
        return { code: 0, stdout: JSON.stringify(boardPayload), stderr: "", timedOut: false };
      }
      if (call.argv[0] === "doctor") {
        return {
          code: 1,
          stdout: JSON.stringify({
            doctor: {
              scope: {
                grade: "C",
                root: null,
                can_freeze: false,
                can_kill: false,
                lock_evidence: false,
                containment: "none",
              },
              recovery: { timer: false },
            },
          }),
          stderr: "",
          timedOut: false,
        };
      }
      return { code: 0, stdout: "{}", stderr: "", timedOut: false };
    });

    const { app, wiring } = mountAfApi({ home, db, projection }, invoke);
    wiring.start();
    try {
      await wiring.projector?.refresh();

      await vi.waitFor(async () => {
        const res = await app.request("/api/snapshot");
        const parsed = Snapshot.parse(await res.json());
        expect(parsed.af?.scope).toEqual({ grade: "C", containment: "none", root: null });
        expect(parsed.af?.recovery).toEqual({ timer: false });
        expect(parsed.af?.projects[0]?.recovery).toEqual({ timer: false });
        expect(parsed.af?.projects[0]?.cards[0]?.aborting_since).toEqual(expect.any(Number));
      });

      const afState = AfStateSchema.parse(await (await app.request("/api/af/state")).json());
      expect(afState.scope).toEqual({ grade: "C", containment: "none", root: null });
      expect(afState.recovery).toEqual({ timer: false });
    } finally {
      wiring.stop();
      wiring.close();
      db.close();
    }
  });
});

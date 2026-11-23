import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { AfConflictTracker } from "../../src/af/conflict";
import { ProjectionDb } from "../../src/af/projection-db";
import type { Exec, ExecOptions } from "../../src/services/exec";

const dirs: string[] = [];

afterEach(() => {
  while (dirs.length > 0) {
    const dir = dirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

function readGitConfigEntries(env: NodeJS.ProcessEnv | undefined): Map<string, string> {
  const entries = new Map<string, string>();
  const count = Number.parseInt(env?.GIT_CONFIG_COUNT ?? "", 10);
  if (!Number.isInteger(count) || count <= 0) return entries;
  for (let i = 0; i < count; i += 1) {
    const key = env?.[`GIT_CONFIG_KEY_${i}`];
    const value = env?.[`GIT_CONFIG_VALUE_${i}`];
    if (key !== undefined && value !== undefined) entries.set(key.toLowerCase(), value);
  }
  return entries;
}

describe("AfConflictTracker git maintenance suppression", () => {
  it("passes maintenance.auto=false and gc.auto=0 via GIT_CONFIG_COUNT to git diff", async () => {
    const root = mkdtempSync(join(tmpdir(), "af-conflict-env-"));
    dirs.push(root);
    const projectPath = join(root, "repo");
    const wtA = join(root, "wt-a");
    const wtB = join(root, "wt-b");
    mkdirSync(projectPath, { recursive: true });
    mkdirSync(wtA, { recursive: true });
    mkdirSync(wtB, { recursive: true });

    const db = new ProjectionDb(join(root, "projection.sqlite"));
    db.applySnapshot({
      schema: "af-board/1",
      projects: [
        {
          id: "proj-1",
          path: projectPath,
          board: {
            schema: "af-board/1",
            cards: [
              {
                key: "card:a",
                origin: "card:a",
                title: "A",
                provider: "claude",
                host: "host-a",
                request_id: "req-a",
                run: "run-a",
                card_state: "WORKING",
              },
              {
                key: "card:b",
                origin: "card:b",
                title: "B",
                provider: "claude",
                host: "host-a",
                request_id: "req-b",
                run: "run-b",
                card_state: "WORKING",
              },
            ],
            runs: [
              {
                run: "run-a",
                desired: "live",
                intent_pending: false,
                origin: "card:a",
                request_id: "req-a",
                attempt: null,
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                card_state: "WORKING",
                base: "main",
                worktree: wtA,
              },
              {
                run: "run-b",
                desired: "live",
                intent_pending: false,
                origin: "card:b",
                request_id: "req-b",
                attempt: null,
                waiting_on: "none",
                scope: { frozen: false, leaves: [] },
                cleanup: { pending: [], recovery: [] },
                lock: { held: false },
                card_state: "WORKING",
                base: "main",
                worktree: wtB,
              },
            ],
            prs: [],
          },
        },
      ],
    });

    const recordedOpts: Array<ExecOptions | undefined> = [];
    const exec: Exec = async (_command, _args, opts) => {
      recordedOpts.push(opts);
      return {
        code: 0,
        stdout: "src/shared.ts\n",
        stderr: "",
        notFound: false,
        timedOut: false,
        path: "git",
      };
    };

    try {
      const tracker = new AfConflictTracker({ db, exec });
      const overlaps = await tracker.refresh();
      expect(overlaps).toHaveLength(1);
      expect(recordedOpts).toHaveLength(2);
      for (const opts of recordedOpts) {
        const cfg = readGitConfigEntries(opts?.env);
        expect(cfg.get("maintenance.auto")).toBe("false");
        expect(cfg.get("gc.auto")).toBe("0");
      }
    } finally {
      db.close();
    }
  });
});

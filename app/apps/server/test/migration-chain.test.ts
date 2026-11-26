import { cpSync, existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { findMigrationsDir, openDatabase } from "../src/db/client";

/** The parent drizzle-kit gives the first snapshot. */
const ROOT = "00000000-0000-0000-0000-000000000000";

interface Snapshot {
  /** The migration's folder name, `<14-digit timestamp>_<name>`. */
  folder: string;
  id: string;
  prevIds: string[];
}

const REGENERATE =
  "delete the newer migration's folder and run `pnpm db:generate` again on top of main";

/**
 * Every way the snapshot chain can stop being one line that drizzle-kit can generate on top of:
 * a fork (two migrations made from the same main, merged one after the other), a merge, a parent
 * that doesn't exist, more than one head, or a parent newer than its child (the runtime migrator
 * applies folders in timestamp order, so the chain must follow it). Empty when the chain is good.
 */
function chainProblems(snapshots: Snapshot[]): string[] {
  const problems: string[] = [];
  const byId = new Map<string, Snapshot>();
  for (const s of snapshots) {
    const other = byId.get(s.id);
    if (other) problems.push(`${s.folder} and ${other.folder} share the snapshot id ${s.id}`);
    byId.set(s.id, s);
  }
  const children = new Map<string, Snapshot[]>();
  for (const s of snapshots) {
    if (s.prevIds.length !== 1) {
      problems.push(
        `${s.folder} has ${s.prevIds.length} parents (${s.prevIds.join(", ")}); a snapshot needs exactly one: ${REGENERATE}`,
      );
    }
    for (const parentId of s.prevIds) {
      children.set(parentId, [...(children.get(parentId) ?? []), s]);
      if (parentId === ROOT) continue;
      const parent = byId.get(parentId);
      if (!parent) {
        problems.push(`${s.folder}: its parent snapshot ${parentId} does not exist`);
      } else if (parent.folder.slice(0, 14) >= s.folder.slice(0, 14)) {
        problems.push(`${s.folder} is not newer than its parent ${parent.folder}: ${REGENERATE}`);
      }
    }
  }
  for (const [parentId, kids] of children) {
    if (kids.length < 2) continue;
    const parent = parentId === ROOT ? "the start" : (byId.get(parentId)?.folder ?? parentId);
    problems.push(
      `the chain forks after ${parent} into ${kids.map((k) => k.folder).join(", ")}: ${REGENERATE}`,
    );
  }
  const heads = snapshots.filter((s) => !children.has(s.id));
  if (heads.length !== 1) {
    problems.push(
      `the chain has ${heads.length} heads (${heads.map((h) => h.folder).join(", ")}); it needs exactly one`,
    );
  }
  return problems;
}

function readSnapshots(dir: string): { snapshots: Snapshot[]; problems: string[] } {
  const snapshots: Snapshot[] = [];
  const problems: string[] = [];
  for (const folder of readdirSync(dir).filter((n) => /^\d{14}_/.test(n))) {
    const file = join(dir, folder, "snapshot.json");
    if (!existsSync(file)) {
      problems.push(`${folder} has no snapshot.json`);
      continue;
    }
    const { id, prevIds } = JSON.parse(readFileSync(file, "utf8")) as Snapshot;
    snapshots.push({ folder, id, prevIds });
  }
  return { snapshots, problems };
}

/** A fixture snapshot whose id is its folder name. */
const snap = (folder: string, ...prevIds: string[]): Snapshot => ({ folder, id: folder, prevIds });
const A = "20260101000000_a";
const B = "20260102000000_b";
const C = "20260103000000_c";

describe("migration snapshot chain", () => {
  it("is one line with one head, in timestamp order", () => {
    const { snapshots, problems } = readSnapshots(findMigrationsDir());
    expect(snapshots.length).toBeGreaterThan(1);
    expect([...problems, ...chainProblems(snapshots)]).toEqual([]);
  });

  it("accepts a straight chain", () => {
    expect(chainProblems([snap(A, ROOT), snap(B, A), snap(C, B)])).toEqual([]);
  });

  it("rejects two migrations made from the same parent", () => {
    const D = "20260104000000_d";
    expect(chainProblems([snap(A, ROOT), snap(B, A), snap(C, B), snap(D, B)])).toEqual([
      expect.stringContaining(`forks after ${B} into ${C}, ${D}`),
      expect.stringContaining(`2 heads (${C}, ${D})`),
    ]);
  });

  it("rejects a parent that does not exist", () => {
    expect(chainProblems([snap(A, ROOT), snap(B, "gone")])).toEqual([
      `${B}: its parent snapshot gone does not exist`,
      expect.stringContaining("2 heads"),
    ]);
  });

  it("rejects a merge of two parents", () => {
    expect(chainProblems([snap(A, ROOT), snap(B, A), snap(C, A, B)])).toEqual([
      expect.stringContaining(`${C} has 2 parents`),
      expect.stringContaining(`forks after ${A} into ${B}, ${C}`),
    ]);
  });

  it("rejects a child older than its parent", () => {
    expect(chainProblems([snap(B, ROOT), snap(A, B)])).toEqual([
      expect.stringContaining(`${A} is not newer than its parent ${B}`),
    ]);
  });

  it("migrates existing DBs with bots and route steps referencing provider_bindings without FK failures", () => {
    const targetMigration = "20261126061435_http_media_bindings_and_route_params";
    const fullMigrationsDir = findMigrationsDir();
    const tmpRoot = mkdtempSync(join(tmpdir(), "af-migration-fk-"));
    const preMigrationsDir = join(tmpRoot, "pre-migrations");
    const dbPath = join(tmpRoot, "existing.db");

    try {
      const preFolders = readdirSync(fullMigrationsDir)
        .filter((name) => /^\d{14}_/.test(name) && name < targetMigration)
        .sort();
      expect(preFolders.length).toBeGreaterThan(0);

      for (const folder of preFolders) {
        cpSync(join(fullMigrationsDir, folder), join(preMigrationsDir, folder), {
          recursive: true,
        });
      }

      const preDb = openDatabase(dbPath, preMigrationsDir);
      try {
        const now = 1_760_000_000_000;
        preDb.client
          .prepare(
            `INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint)
             VALUES (?, ?, ?, ?, ?, ?)`,
          )
          .run("bind-existing-1", "claude-code", "claude-sonnet-4-6", "host_cli_login", null, null);
        preDb.client
          .prepare(
            `INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, binding_id, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
          )
          .run(
            "bot-existing-1",
            "existing-bot",
            "Existing Bot",
            "specialist",
            "Helper role",
            "a".repeat(64),
            "bind-existing-1",
            now,
            now,
          );
        preDb.client
          .prepare(
            `INSERT INTO bot_route_steps (bot_id, routine_key, seq, step_key, slot, binding_id, required_caps_json, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
          )
          .run("bot-existing-1", "", 1, "draft", "bot_draft", "bind-existing-1", "[]", now, now);
      } finally {
        preDb.close();
      }

      const upgraded = openDatabase(dbPath, fullMigrationsDir);
      try {
        const binding = upgraded.client
          .prepare(
            "SELECT binding_id, harness, model, adapter FROM provider_bindings WHERE binding_id = ?",
          )
          .get("bind-existing-1") as
          | { binding_id: string; harness: string; model: string; adapter: string | null }
          | undefined;
        expect(binding).toEqual({
          binding_id: "bind-existing-1",
          harness: "claude-code",
          model: "claude-sonnet-4-6",
          adapter: null,
        });

        const bot = upgraded.client
          .prepare("SELECT bot_id, binding_id FROM bots WHERE bot_id = ?")
          .get("bot-existing-1") as { bot_id: string; binding_id: string } | undefined;
        expect(bot).toEqual({
          bot_id: "bot-existing-1",
          binding_id: "bind-existing-1",
        });

        const step = upgraded.client
          .prepare(
            "SELECT bot_id, seq, step_key, binding_id, params_json FROM bot_route_steps WHERE bot_id = ?",
          )
          .get("bot-existing-1") as
          | {
              bot_id: string;
              seq: number;
              step_key: string;
              binding_id: string;
              params_json: string;
            }
          | undefined;
        expect(step).toEqual({
          bot_id: "bot-existing-1",
          seq: 1,
          step_key: "draft",
          binding_id: "bind-existing-1",
          params_json: "{}",
        });

        const fkPragma = upgraded.client.prepare("PRAGMA foreign_keys;").get() as {
          foreign_keys: number;
        };
        expect(fkPragma.foreign_keys).toBe(1);
        expect(upgraded.client.prepare("PRAGMA foreign_key_check;").all()).toEqual([]);
      } finally {
        upgraded.close();
      }
    } finally {
      rmSync(tmpRoot, { recursive: true, force: true });
    }
  });

  it("upgrades DBs where runtime ALTER already added af_delegation_approvals.run_id and step_id without duplicate column errors", () => {
    const targetMigration = "20261126121645_af_delegation_approvals_run_step";
    const fullMigrationsDir = findMigrationsDir();
    const tmpRoot = mkdtempSync(join(tmpdir(), "af-migration-runstep-"));
    const preMigrationsDir = join(tmpRoot, "pre-migrations");
    const dbPath = join(tmpRoot, "pre-altered.db");

    try {
      const preFolders = readdirSync(fullMigrationsDir)
        .filter((name) => /^\d{14}_/.test(name) && name < targetMigration)
        .sort();
      expect(preFolders.length).toBeGreaterThan(0);

      for (const folder of preFolders) {
        cpSync(join(fullMigrationsDir, folder), join(preMigrationsDir, folder), {
          recursive: true,
        });
      }

      const preDb = openDatabase(dbPath, preMigrationsDir);
      try {
        preDb.client.exec("ALTER TABLE af_delegation_approvals ADD COLUMN run_id TEXT");
        preDb.client.exec("ALTER TABLE af_delegation_approvals ADD COLUMN step_id TEXT");
        preDb.client
          .prepare(
            `INSERT INTO af_delegation_approvals (approval_id, bot_id, run_id, step_id, repo_id, task_sha256, expires_at, consumed_at)
             VALUES (?, ?, ?, ?, ?, ?, NULL, NULL)`,
          )
          .run("apr-legacy-1", "bot-1", "run-legacy-1", "step-legacy-1", "repo-1", "a".repeat(64));
      } finally {
        preDb.close();
      }

      const upgraded = openDatabase(dbPath, fullMigrationsDir);
      try {
        const preserved = upgraded.client
          .prepare(
            "SELECT approval_id, bot_id, run_id, step_id, repo_id FROM af_delegation_approvals WHERE approval_id = ?",
          )
          .get("apr-legacy-1") as
          | {
              approval_id: string;
              bot_id: string;
              run_id: string | null;
              step_id: string | null;
              repo_id: string;
            }
          | undefined;
        expect(preserved).toEqual({
          approval_id: "apr-legacy-1",
          bot_id: "bot-1",
          run_id: "run-legacy-1",
          step_id: "step-legacy-1",
          repo_id: "repo-1",
        });
      } finally {
        upgraded.close();
      }
    } finally {
      rmSync(tmpRoot, { recursive: true, force: true });
    }
  });
});

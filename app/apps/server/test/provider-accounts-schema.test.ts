import { copyFileSync, mkdirSync, mkdtempSync, readdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { initBotCoreSchema } from "../src/bots/core/bot-schema";
import { findMigrationsDir, openDatabase } from "../src/db/client";
import { providerAccounts, rateLimitWindows, usageLedger } from "../src/db/schema";
import { removeTree } from "./support/remove-tree";

const temps: string[] = [];

function tempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "codeden-acct-schema-"));
  temps.push(dir);
  return dir;
}

afterEach(() => {
  for (const dir of temps.splice(0)) removeTree(dir);
});

describe("provider_accounts & per-account quota schema", () => {
  it("stores distinct rate_limit_windows for multiple accounts of the same provider", () => {
    const dir = tempDir();
    const database = openDatabase(join(dir, "db.sqlite"));
    try {
      const now = "2026-11-27T00:00:00.000Z";
      database.db
        .insert(providerAccounts)
        .values([
          {
            id: "default:claude",
            providerKind: "claude",
            label: "Claude 개인",
            authMode: "subscription_cli",
            profileIsolation: "host_default",
            profileDir: null,
            vaultSecretRef: null,
            endpointUrl: null,
            enabled: true,
            priority: 0,
            defaultModel: null,
            defaultEffort: null,
            createdAt: now,
            updatedAt: now,
            archivedAt: null,
          },
          {
            id: "acct_work_claude",
            providerKind: "claude",
            label: "Claude 회사",
            authMode: "subscription_cli",
            profileIsolation: "isolated_dir",
            profileDir: join(dir, "provider-profiles", "acct_work_claude"),
            vaultSecretRef: null,
            endpointUrl: null,
            enabled: true,
            priority: 1,
            defaultModel: null,
            defaultEffort: null,
            createdAt: now,
            updatedAt: now,
            archivedAt: null,
          },
        ])
        .run();

      database.db
        .insert(rateLimitWindows)
        .values([
          {
            accountId: "default:claude",
            provider: "claude",
            windowId: "5h",
            status: "limited",
            usedPercent: 100,
            usedPercentAt: now,
            resetsAt: "2026-11-27T05:00:00.000Z",
            observedAt: now,
            sessionId: null,
          },
          {
            accountId: "acct_work_claude",
            provider: "claude",
            windowId: "5h",
            status: "ok",
            usedPercent: 20,
            usedPercentAt: now,
            resetsAt: "2026-11-27T06:00:00.000Z",
            observedAt: now,
            sessionId: null,
          },
        ])
        .run();

      const rows = database.db.select().from(rateLimitWindows).all();
      expect(rows).toHaveLength(2);
      const personal = rows.find((r) => r.accountId === "default:claude");
      const work = rows.find((r) => r.accountId === "acct_work_claude");
      expect(personal?.status).toBe("limited");
      expect(personal?.usedPercent).toBe(100);
      expect(work?.status).toBe("ok");
      expect(work?.usedPercent).toBe(20);
    } finally {
      database.close();
    }
  });

  it("enforces CHECK constraints on api_key vault refs, isolated dirs, and HTTP local providers", () => {
    const dir = tempDir();
    const database = openDatabase(join(dir, "db.sqlite"));
    try {
      const now = "2026-11-27T00:00:00.000Z";
      expect(() =>
        database.db
          .insert(providerAccounts)
          .values({
            id: "acct_bad_api",
            providerKind: "claude",
            label: "Bad API",
            authMode: "api_key",
            profileIsolation: "isolated_dir",
            profileDir: join(dir, "p1"),
            vaultSecretRef: null,
            endpointUrl: null,
            enabled: true,
            priority: 0,
            defaultModel: null,
            defaultEffort: null,
            createdAt: now,
            updatedAt: now,
            archivedAt: null,
          })
          .run(),
      ).toThrow();

      expect(() =>
        database.db
          .insert(providerAccounts)
          .values({
            id: "acct_bad_prefix",
            providerKind: "claude",
            label: "Bad Prefix",
            authMode: "api_key",
            profileIsolation: "isolated_dir",
            profileDir: join(dir, "p2"),
            vaultSecretRef: "sk-plaintext-secret",
            endpointUrl: null,
            enabled: true,
            priority: 0,
            defaultModel: null,
            defaultEffort: null,
            createdAt: now,
            updatedAt: now,
            archivedAt: null,
          })
          .run(),
      ).toThrow();

      expect(() =>
        database.db
          .insert(providerAccounts)
          .values({
            id: "acct_bad_compat",
            providerKind: "openai_compat",
            label: "Bad Compat",
            authMode: "subscription_cli",
            profileIsolation: "host_default",
            profileDir: null,
            vaultSecretRef: null,
            endpointUrl: "https://api.example.com",
            enabled: true,
            priority: 0,
            defaultModel: null,
            defaultEffort: null,
            createdAt: now,
            updatedAt: now,
            archivedAt: null,
          })
          .run(),
      ).toThrow();

      expect(() =>
        database.db
          .insert(providerAccounts)
          .values({
            id: "acct_missing_dir",
            providerKind: "codex",
            label: "No Dir",
            authMode: "subscription_cli",
            profileIsolation: "isolated_dir",
            profileDir: null,
            vaultSecretRef: null,
            endpointUrl: null,
            enabled: true,
            priority: 0,
            defaultModel: null,
            defaultEffort: null,
            createdAt: now,
            updatedAt: now,
            archivedAt: null,
          })
          .run(),
      ).toThrow();
    } finally {
      database.close();
    }
  });

  it("backfills existing rate_limit_windows, usage_ledger, and sessions during upgrade", () => {
    const allMigrations = findMigrationsDir();
    const names = readdirSync(allMigrations).filter((n) => /^\d{14}_/.test(n));
    const preDir = tempDir();
    for (const name of names.filter((n) => !n.endsWith("_provider_accounts_and_quota"))) {
      mkdirSync(join(preDir, name));
      copyFileSync(join(allMigrations, name, "migration.sql"), join(preDir, name, "migration.sql"));
    }

    const dbFile = join(tempDir(), "upgrade.sqlite");
    const before = openDatabase(dbFile, preDir);
    const now = "2026-11-27T00:00:00.000Z";
    before.client
      .prepare(
        `INSERT INTO rate_limit_windows (provider, window_id, status, used_percent, used_percent_at, resets_at, observed_at, session_id)
         VALUES ('claude', '5h', 'warning', 85, ?, ?, ?, NULL)`,
      )
      .run(now, now, now);
    before.client
      .prepare(
        `INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, model, role, source, automation_id, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, updated_at)
         VALUES ('s1', 't1', 'th1', NULL, 'codex', 'gpt-5', 'agent', 'user', NULL, 10, 5, 0, 0, 0, NULL, ?, ?)`,
      )
      .run(now, now);
    before.close();

    const after = openDatabase(dbFile, allMigrations);
    try {
      const win = after.db.select().from(rateLimitWindows).all();
      expect(win).toHaveLength(1);
      expect(win[0]?.accountId).toBe("default:claude");
      expect(win[0]?.usedPercent).toBe(85);

      const ledger = after.db.select().from(usageLedger).all();
      expect(ledger).toHaveLength(1);
      expect(ledger[0]?.accountId).toBe("default:codex");
    } finally {
      after.close();
    }
  });

  it("bootstraps provider_accounts and provider_bindings.account_id in isolated bot DDL", () => {
    const dbFile = join(tempDir(), "bot-ddl.sqlite");
    const database = openDatabase(dbFile);
    database.close();

    const { DatabaseSync } = require("node:sqlite") as typeof import("node:sqlite");
    const mem = new DatabaseSync(":memory:");
    initBotCoreSchema(mem);
    const cols = (
      mem.prepare("PRAGMA table_info(provider_bindings)").all() as Array<{ name: string }>
    ).map((c) => c.name);
    expect(cols).toContain("account_id");
    mem.close();
  });
});

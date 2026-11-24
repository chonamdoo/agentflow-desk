import type { DatabaseSync } from "node:sqlite";

export const BOT_CORE_SCHEMA_STATEMENTS: readonly string[] = [
  `CREATE TABLE IF NOT EXISTS provider_bindings (
    binding_id TEXT PRIMARY KEY,
    harness TEXT NOT NULL CHECK (harness IN ('claude-code','codex','gemini','grok','ollama','lmstudio','acp')),
    model TEXT NOT NULL,
    auth_mode TEXT NOT NULL CHECK (auth_mode IN ('host_cli_login','vault_ref','none')),
    vault_ref TEXT,
    endpoint TEXT,
    CHECK ((auth_mode = 'vault_ref') = (vault_ref IS NOT NULL))
  );`,
  `CREATE TABLE IF NOT EXISTS bots (
    bot_id TEXT PRIMARY KEY,
    slug TEXT NOT NULL UNIQUE,
    display_name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('primary','specialist','ephemeral')),
    role TEXT NOT NULL,
    soul_sha256 TEXT NOT NULL CHECK (length(soul_sha256) = 64 AND soul_sha256 NOT GLOB '*[^0-9a-f]*'),
    autonomy_level INTEGER NOT NULL DEFAULT 0 CHECK (autonomy_level BETWEEN 0 AND 3),
    exec_tier INTEGER NOT NULL DEFAULT 1 CHECK (exec_tier IN (1, 2)),
    binding_id TEXT NOT NULL REFERENCES provider_bindings(binding_id),
    policy_epoch INTEGER NOT NULL DEFAULT 1 CHECK (policy_epoch >= 1),
    state TEXT NOT NULL DEFAULT 'active' CHECK (state IN ('active','paused','estopped','archived')),
    parent_bot_id TEXT REFERENCES bots(bot_id),
    expires_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    CHECK ((kind = 'ephemeral') = (parent_bot_id IS NOT NULL AND expires_at IS NOT NULL))
  );`,
  `CREATE UNIQUE INDEX IF NOT EXISTS bots_one_primary
    ON bots(kind) WHERE kind = 'primary' AND state != 'archived';`,
  `CREATE TABLE IF NOT EXISTS bot_capabilities (
    bot_id TEXT NOT NULL REFERENCES bots(bot_id),
    capability TEXT NOT NULL,
    scope_json TEXT NOT NULL,
    PRIMARY KEY (bot_id, capability)
  );`,
  `CREATE TABLE IF NOT EXISTS bot_connections (
    bot_id TEXT NOT NULL REFERENCES bots(bot_id),
    connector_id TEXT NOT NULL,
    tool_manifest_sha256 TEXT NOT NULL CHECK (length(tool_manifest_sha256) = 64 AND tool_manifest_sha256 NOT GLOB '*[^0-9a-f]*'),
    verified_read_only INTEGER NOT NULL DEFAULT 0 CHECK (verified_read_only IN (0, 1)),
    vault_ref TEXT,
    PRIMARY KEY (bot_id, connector_id)
  );`,
  `CREATE TABLE IF NOT EXISTS bot_skills (
    bot_id TEXT NOT NULL REFERENCES bots(bot_id),
    skill_id TEXT NOT NULL,
    git_commit TEXT NOT NULL CHECK (length(git_commit) = 40 AND git_commit NOT GLOB '*[^0-9a-f]*'),
    tree_sha256 TEXT NOT NULL CHECK (length(tree_sha256) = 64 AND tree_sha256 NOT GLOB '*[^0-9a-f]*'),
    pinned_by TEXT NOT NULL CHECK (pinned_by = 'owner'),
    pinned_at INTEGER NOT NULL,
    PRIMARY KEY (bot_id, skill_id)
  );`,
  `CREATE TABLE IF NOT EXISTS bot_guards (
    bot_id TEXT NOT NULL REFERENCES bots(bot_id),
    guard TEXT NOT NULL,
    mode TEXT NOT NULL CHECK (mode IN ('ask_every_time','daily_allowance','deny')),
    daily_cap INTEGER,
    per_action_cap_minor INTEGER,
    tz TEXT NOT NULL,
    PRIMARY KEY (bot_id, guard),
    CHECK (guard NOT IN ('financial','destructive') OR mode IN ('ask_every_time','deny')),
    CHECK ((mode = 'daily_allowance') = (daily_cap IS NOT NULL AND daily_cap > 0))
  );`,
  `CREATE TABLE IF NOT EXISTS bot_guard_ledger (
    bot_id TEXT NOT NULL REFERENCES bots(bot_id),
    guard TEXT NOT NULL,
    day_key TEXT NOT NULL,
    used INTEGER NOT NULL DEFAULT 0 CHECK (used >= 0),
    PRIMARY KEY (bot_id, guard, day_key)
  );`,
  `CREATE TABLE IF NOT EXISTS bot_approvals (
    approval_id TEXT PRIMARY KEY,
    bot_id TEXT NOT NULL REFERENCES bots(bot_id),
    run_id TEXT NOT NULL,
    action_id TEXT NOT NULL,
    action_class TEXT NOT NULL,
    payload_sha256 TEXT NOT NULL CHECK (length(payload_sha256) = 64 AND payload_sha256 NOT GLOB '*[^0-9a-f]*'),
    policy_epoch INTEGER NOT NULL CHECK (policy_epoch >= 1),
    status TEXT NOT NULL CHECK (status IN ('pending','approved','denied','consumed','expired','void')),
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    approved_at INTEGER,
    consumed_at INTEGER,
    approved_by TEXT,
    channel TEXT,
    CHECK ((status = 'consumed') = (consumed_at IS NOT NULL))
  );`,
  `CREATE INDEX IF NOT EXISTS bot_approvals_bot_status_idx
    ON bot_approvals(bot_id, status);`,
  `CREATE TABLE IF NOT EXISTS desk_flags (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at INTEGER NOT NULL
  );`,
];

export function initBotCoreSchema(db: DatabaseSync, nowMs = Date.now()): void {
  db.exec("PRAGMA foreign_keys = ON;");
  for (const stmt of BOT_CORE_SCHEMA_STATEMENTS) {
    db.exec(stmt);
  }
  db.prepare(
    "INSERT OR IGNORE INTO desk_flags (key, value, updated_at) VALUES ('estop', '0', ?)",
  ).run(nowMs);
}

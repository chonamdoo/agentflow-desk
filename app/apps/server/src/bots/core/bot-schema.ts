import type { DatabaseSync } from "node:sqlite";
import { bootstrapBotSchemaIfMissing } from "./ddl-bootstrap";

const BOT_CORE_TABLES = [
  "provider_accounts",
  "provider_bindings",
  "bots",
  "bot_capabilities",
  "bot_connections",
  "bot_skills",
  "bot_guards",
  "bot_guard_ledger",
  "bot_approvals",
  "bot_route_steps",
  "desk_flags",
] as const;

const HTTP_SCHEME_SQL = `'http:' || char(47) || char(47) || '%'`;
const HTTPS_SCHEME_SQL = `'https:' || char(47) || char(47) || '%'`;

export const BOT_CORE_SCHEMA_STATEMENTS: readonly string[] = [
  `CREATE TABLE IF NOT EXISTS provider_accounts (
    id TEXT PRIMARY KEY,
    provider_kind TEXT NOT NULL,
    label TEXT NOT NULL,
    auth_mode TEXT NOT NULL CHECK (auth_mode IN ('subscription_cli','api_key','local_none')),
    profile_isolation TEXT NOT NULL CHECK (profile_isolation IN ('host_default','isolated_dir')),
    profile_dir TEXT,
    vault_secret_ref TEXT,
    endpoint_url TEXT,
    enabled INTEGER NOT NULL DEFAULT 1,
    priority INTEGER NOT NULL DEFAULT 0,
    default_model TEXT,
    default_effort TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    archived_at TEXT,
    CHECK ((auth_mode = 'api_key') = (vault_secret_ref IS NOT NULL)),
    CHECK (vault_secret_ref IS NULL OR vault_secret_ref GLOB 'vault:*'),
    CHECK (provider_kind NOT IN ('openai_compat','ollama','lmstudio') OR auth_mode != 'subscription_cli'),
    CHECK ((profile_isolation = 'isolated_dir') = (profile_dir IS NOT NULL))
  );`,
  `CREATE TABLE IF NOT EXISTS provider_bindings (
    binding_id TEXT PRIMARY KEY,
    harness TEXT NOT NULL CHECK (harness IN ('claude-code','codex','agy','gemini','grok','ollama','lmstudio','acp','openai-compat','http-media')),
    model TEXT NOT NULL,
    auth_mode TEXT NOT NULL CHECK (auth_mode IN ('host_cli_login','vault_ref','none')),
    vault_ref TEXT,
    endpoint TEXT,
    adapter TEXT,
    account_id TEXT REFERENCES provider_accounts(id),
    CHECK (harness NOT IN ('openai-compat','http-media') OR auth_mode != 'host_cli_login'),
    CHECK ((auth_mode = 'vault_ref') = (vault_ref IS NOT NULL)),
    CHECK (vault_ref IS NULL OR vault_ref GLOB 'vault:*'),
    CHECK (endpoint IS NULL OR harness IN ('ollama','lmstudio','acp','openai-compat','http-media')),
    CHECK (harness NOT IN ('openai-compat','http-media') OR endpoint IS NOT NULL),
    CHECK (
      endpoint IS NULL OR (
        (endpoint LIKE ${HTTP_SCHEME_SQL} OR endpoint LIKE ${HTTPS_SCHEME_SQL})
        AND instr(endpoint, '@') = 0
        AND instr(endpoint, '?') = 0
        AND instr(endpoint, '#') = 0
      )
    ),
    CHECK ((harness = 'http-media') = (adapter IS NOT NULL)),
    CHECK (
      adapter IS NULL OR (
        length(adapter) BETWEEN 1 AND 63
        AND substr(adapter, 1, 1) GLOB '[a-z0-9]'
        AND adapter NOT GLOB '*[^a-z0-9-]*'
      )
    )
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
    binding_id TEXT REFERENCES provider_bindings(binding_id),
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
    scope_json TEXT NOT NULL CHECK (json_valid(scope_json)),
    PRIMARY KEY (bot_id, capability)
  );`,
  `CREATE TABLE IF NOT EXISTS bot_connections (
    bot_id TEXT NOT NULL REFERENCES bots(bot_id),
    connector_id TEXT NOT NULL,
    tool_manifest_sha256 TEXT NOT NULL CHECK (length(tool_manifest_sha256) = 64 AND tool_manifest_sha256 NOT GLOB '*[^0-9a-f]*'),
    verified_read_only INTEGER NOT NULL DEFAULT 0 CHECK (verified_read_only IN (0, 1)),
    vault_ref TEXT,
    PRIMARY KEY (bot_id, connector_id),
    CHECK (vault_ref IS NULL OR vault_ref GLOB 'vault:*')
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
    guard TEXT NOT NULL CHECK (guard NOT GLOB '*[A-Z]*'),
    mode TEXT NOT NULL CHECK (mode IN ('ask_every_time','daily_allowance','deny')),
    daily_cap INTEGER,
    per_action_cap_minor INTEGER,
    tz TEXT NOT NULL,
    PRIMARY KEY (bot_id, guard),
    CHECK (
      (lower(guard) NOT IN ('financial','destructive')
        AND lower(guard) NOT LIKE 'financial:%'
        AND lower(guard) NOT LIKE 'destructive:%')
      OR mode IN ('ask_every_time','deny')
    ),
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
    action_class TEXT NOT NULL CHECK (action_class IN (
      'read_local','read_remote_verified','read_remote','draft_local','write_scoped',
      'write_external','send','financial','destructive','bot_contact','credential_fill','af_delegate',
      'deliverable_signoff','resume_run'
    )),
    reversible INTEGER NOT NULL DEFAULT 0 CHECK (reversible IN (0, 1)),
    tainted INTEGER NOT NULL DEFAULT 1 CHECK (tainted IN (0, 1)),
    payload_sha256 TEXT NOT NULL CHECK (length(payload_sha256) = 64 AND payload_sha256 NOT GLOB '*[^0-9a-f]*'),
    policy_epoch INTEGER NOT NULL CHECK (policy_epoch >= 1),
    status TEXT NOT NULL CHECK (status IN ('pending','approved','denied','consumed','expired','void')),
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    approved_at INTEGER,
    consumed_at INTEGER,
    approved_by TEXT,
    channel TEXT,
    CHECK (expires_at > created_at),
    CHECK ((status = 'consumed') = (consumed_at IS NOT NULL))
  );`,
  `CREATE INDEX IF NOT EXISTS bot_approvals_bot_status_idx
    ON bot_approvals(bot_id, status);`,
  `CREATE TABLE IF NOT EXISTS bot_route_steps (
    bot_id TEXT NOT NULL REFERENCES bots(bot_id),
    routine_key TEXT NOT NULL DEFAULT '',
    seq INTEGER NOT NULL CHECK (seq >= 1),
    step_key TEXT NOT NULL CHECK (length(trim(step_key)) > 0),
    slot TEXT NOT NULL CHECK (slot IN ('bot_turn','bot_draft','bot_polish','bot_media')),
    binding_id TEXT NOT NULL REFERENCES provider_bindings(binding_id),
    required_caps_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(required_caps_json)),
    params_json TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(params_json)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (bot_id, routine_key, seq)
  );`,
  `CREATE INDEX IF NOT EXISTS idx_bot_route_steps_binding
    ON bot_route_steps(binding_id);`,
  `CREATE TABLE IF NOT EXISTS desk_flags (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at INTEGER NOT NULL
  );`,
];

export function initBotCoreSchema(db: DatabaseSync, nowMs = Date.now()): void {
  db.exec("PRAGMA foreign_keys = ON;");
  db.exec("PRAGMA busy_timeout = 5000;");
  bootstrapBotSchemaIfMissing(db, BOT_CORE_TABLES, (database) => {
    for (const stmt of BOT_CORE_SCHEMA_STATEMENTS) {
      database.exec(stmt);
    }
    database
      .prepare("INSERT OR IGNORE INTO desk_flags (key, value, updated_at) VALUES ('estop', '0', ?)")
      .run(nowMs);
  });
}

ALTER TABLE provider_accounts ADD COLUMN default_display_number INTEGER NOT NULL DEFAULT 0;
ALTER TABLE provider_accounts ADD COLUMN display_alias TEXT;
ALTER TABLE provider_accounts ADD COLUMN auth_generation INTEGER NOT NULL DEFAULT 1;
UPDATE provider_accounts
SET default_display_number = (
    SELECT COUNT(*)
    FROM provider_accounts p2
    WHERE p2.provider_kind = provider_accounts.provider_kind
      AND (
          p2.priority < provider_accounts.priority
          OR (
              p2.priority = provider_accounts.priority
              AND (
                  p2.created_at < provider_accounts.created_at
                  OR (
                      p2.created_at = provider_accounts.created_at
                      AND p2.id <= provider_accounts.id
                  )
              )
          )
      )
)
WHERE default_display_number <= 0;
ALTER TABLE projects ADD COLUMN default_accounts_json TEXT NOT NULL DEFAULT '{}';
CREATE TABLE IF NOT EXISTS account_audit_log (
    audit_id TEXT PRIMARY KEY NOT NULL,
    at TEXT NOT NULL,
    actor_kind TEXT NOT NULL,
    device_id TEXT,
    provider TEXT NOT NULL,
    account_id TEXT,
    project_id TEXT,
    session_id TEXT,
    action TEXT NOT NULL,
    outcome TEXT NOT NULL,
    reason_code TEXT,
    auth_generation INTEGER
);
CREATE INDEX IF NOT EXISTS idx_account_audit_log_account ON account_audit_log(account_id, at);
CREATE TABLE IF NOT EXISTS session_account_versions (
    session_id TEXT PRIMARY KEY NOT NULL,
    version INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS provider_display_counters (
    provider_kind TEXT PRIMARY KEY NOT NULL,
    next_number INTEGER NOT NULL DEFAULT 1
);
INSERT OR REPLACE INTO provider_display_counters (provider_kind, next_number)
SELECT LOWER(TRIM(provider_kind)), COALESCE(MAX(default_display_number), 0) + 1
FROM provider_accounts
GROUP BY LOWER(TRIM(provider_kind));

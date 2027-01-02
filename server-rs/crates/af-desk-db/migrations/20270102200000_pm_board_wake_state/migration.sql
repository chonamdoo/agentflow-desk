CREATE TABLE IF NOT EXISTS pm_board_wake_state (
    project_id TEXT PRIMARY KEY,
    epoch INTEGER NOT NULL DEFAULT 0,
    active_keys_json TEXT NOT NULL DEFAULT '[]'
);

CREATE TABLE IF NOT EXISTS pm_board_wake_claims (
    session_id TEXT NOT NULL,
    turn_id TEXT NOT NULL,
    project_id TEXT NOT NULL,
    slice_id TEXT NOT NULL,
    wake_key TEXT NOT NULL,
    PRIMARY KEY (session_id, turn_id, wake_key)
);
CREATE INDEX IF NOT EXISTS idx_pm_board_wake_claims_project_key
    ON pm_board_wake_claims (project_id, wake_key);

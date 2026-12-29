CREATE TABLE IF NOT EXISTS session_flows (
  session_id TEXT PRIMARY KEY NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  steps_json TEXT NOT NULL CHECK (json_valid(steps_json) AND json_type(steps_json) = 'array')
);--> statement-breakpoint
CREATE INDEX idx_sessions_parent_active ON sessions (parent_session_id, created_at, id) WHERE parent_session_id IS NOT NULL AND deleted_at IS NULL;

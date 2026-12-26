CREATE TABLE IF NOT EXISTS session_todo_plans (
  session_id TEXT PRIMARY KEY NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  plan_id TEXT NOT NULL,
  root_thread_id TEXT NOT NULL,
  generation INTEGER NOT NULL DEFAULT 1,
  plan_revision INTEGER NOT NULL DEFAULT 1,
  active INTEGER NOT NULL DEFAULT 0 CHECK (active IN (0, 1)),
  source TEXT NOT NULL CHECK (source IN ('native_tool', 'fallback_mcp', 'observed_provisional', 'legacy_migrated')),
  tracking_mode TEXT NOT NULL DEFAULT 'observe_only' CHECK (tracking_mode IN ('native_structured_plan_tool', 'fallback_mcp_todo_tool', 'observe_only', 'disabled')),
  turn_id TEXT NOT NULL,
  attempt_id TEXT NOT NULL,
  last_seq INTEGER NOT NULL DEFAULT 0,
  source_cursor TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  CHECK (generation >= 1),
  CHECK (plan_revision >= 1),
  CHECK (last_seq >= 0)
);--> statement-breakpoint
CREATE TABLE IF NOT EXISTS session_todos (
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  todo_id TEXT NOT NULL,
  plan_id TEXT NOT NULL,
  native_id TEXT,
  position INTEGER NOT NULL CHECK (position >= 0),
  entry_revision INTEGER NOT NULL DEFAULT 1 CHECK (entry_revision >= 1),
  text TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('pending', 'in_progress', 'completed')),
  source TEXT NOT NULL CHECK (source IN ('native_tool', 'fallback_mcp', 'observed_provisional', 'legacy_migrated')),
  supersedes_id TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  deleted_at TEXT,
  PRIMARY KEY (session_id, todo_id)
);--> statement-breakpoint
CREATE TABLE IF NOT EXISTS session_todo_history (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  plan_id TEXT NOT NULL,
  plan_revision INTEGER NOT NULL CHECK (plan_revision >= 1),
  operation_id TEXT NOT NULL,
  payload_sha256 TEXT NOT NULL,
  semantics TEXT NOT NULL CHECK (semantics IN ('replace_complete', 'patch', 'clear', 'split')),
  source TEXT NOT NULL CHECK (source IN ('native_tool', 'fallback_mcp', 'observed_provisional', 'legacy_migrated')),
  tracking_mode TEXT NOT NULL CHECK (tracking_mode IN ('native_structured_plan_tool', 'fallback_mcp_todo_tool', 'observe_only', 'disabled')),
  turn_id TEXT NOT NULL,
  attempt_id TEXT NOT NULL,
  generation INTEGER NOT NULL CHECK (generation >= 1),
  correlation_id TEXT NOT NULL,
  changed INTEGER NOT NULL CHECK (changed IN (0, 1)),
  active_count INTEGER NOT NULL CHECK (active_count >= 0),
  entries_json TEXT NOT NULL,
  remove_json TEXT NOT NULL,
  created_at TEXT NOT NULL,
  UNIQUE (session_id, operation_id)
);--> statement-breakpoint
CREATE INDEX IF NOT EXISTS session_todos_session_active_pos_idx
  ON session_todos (session_id, position, todo_id)
  WHERE deleted_at IS NULL;--> statement-breakpoint
CREATE INDEX IF NOT EXISTS session_todos_session_deleted_idx
  ON session_todos (session_id, deleted_at);--> statement-breakpoint
CREATE INDEX IF NOT EXISTS session_todo_history_session_rev_idx
  ON session_todo_history (session_id, plan_revision DESC);

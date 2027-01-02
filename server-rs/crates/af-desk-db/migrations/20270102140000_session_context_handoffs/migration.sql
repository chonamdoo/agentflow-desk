CREATE TABLE IF NOT EXISTS session_context_handoffs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  turn_id TEXT,
  item_id TEXT,
  seq_index INTEGER NOT NULL CHECK (seq_index >= 1),
  sources_json TEXT NOT NULL CHECK (json_valid(sources_json) AND json_type(sources_json) = 'array'),
  target_json TEXT NOT NULL CHECK (json_valid(target_json) AND json_type(target_json) = 'object'),
  note TEXT,
  summary_hash TEXT,
  created_at TEXT NOT NULL,
  UNIQUE(session_id, seq_index)
);--> statement-breakpoint
CREATE INDEX IF NOT EXISTS idx_session_context_handoffs_session
  ON session_context_handoffs (session_id, seq_index);

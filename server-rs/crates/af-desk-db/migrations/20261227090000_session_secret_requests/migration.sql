CREATE TABLE IF NOT EXISTS session_secret_requests (
  request_id TEXT PRIMARY KEY NOT NULL,
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  project_id TEXT,
  turn_id TEXT NOT NULL,
  client_request_id TEXT,
  label TEXT NOT NULL,
  reason TEXT NOT NULL,
  url TEXT,
  placeholder TEXT,
  delivery TEXT NOT NULL CHECK (delivery IN ('secretRef', 'file')),
  fields_json TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('pending', 'saved', 'declined', 'cancelled', 'timed_out')),
  card_json TEXT NOT NULL,
  surface_id TEXT NOT NULL,
  template_id TEXT NOT NULL,
  close_reason TEXT,
  expires_at_ms INTEGER NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  answered_at TEXT,
  UNIQUE (session_id, client_request_id)
);--> statement-breakpoint
CREATE TABLE IF NOT EXISTS session_secret_refs (
  handle TEXT PRIMARY KEY NOT NULL,
  request_id TEXT NOT NULL REFERENCES session_secret_requests(request_id) ON DELETE CASCADE,
  session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
  project_id TEXT,
  field_name TEXT NOT NULL,
  vault_key TEXT NOT NULL,
  delivery TEXT NOT NULL CHECK (delivery IN ('secretRef', 'file')),
  file_path TEXT,
  expires_at_ms INTEGER NOT NULL,
  consumed_at TEXT,
  created_at TEXT NOT NULL
);--> statement-breakpoint
CREATE INDEX IF NOT EXISTS session_secret_requests_session_idx
  ON session_secret_requests (session_id, created_at);--> statement-breakpoint
CREATE INDEX IF NOT EXISTS session_secret_requests_pending_turn_idx
  ON session_secret_requests (session_id, turn_id, status);--> statement-breakpoint
CREATE INDEX IF NOT EXISTS session_secret_refs_expiry_idx
  ON session_secret_refs (expires_at_ms, consumed_at);

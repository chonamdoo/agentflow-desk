CREATE TABLE completion_check_chains (
  id TEXT PRIMARY KEY NOT NULL,
  project_id TEXT NOT NULL,
  session_id TEXT NOT NULL,
  origin_turn_id TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('check_pending','check_running','retry_queued','retry_running','reported')),
  commands_hash TEXT NOT NULL,
  returned_count INTEGER NOT NULL DEFAULT 0 CHECK (returned_count BETWEEN 0 AND 3),
  last_return_code_fingerprint TEXT,
  last_return_failure_signature TEXT,
  estop_epoch INTEGER NOT NULL,
  stopped_by TEXT CHECK (stopped_by IS NULL OR stopped_by IN ('user_message','cancel','estop','project_paused','provider_disabled','usage_limit','approval_changed')),
  status TEXT CHECK (status IS NULL OR status IN ('passed','failed','not_run')),
  reason TEXT,
  check_pgid INTEGER,
  last_result_json TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  reported_at TEXT,
  CHECK ((state = 'reported') = (status IS NOT NULL))
);--> statement-breakpoint
CREATE UNIQUE INDEX completion_check_chains_origin_turn ON completion_check_chains(session_id, origin_turn_id);--> statement-breakpoint
CREATE INDEX completion_check_chains_open ON completion_check_chains(project_id, state) WHERE state <> 'reported';

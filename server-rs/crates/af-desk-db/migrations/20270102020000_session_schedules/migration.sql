CREATE TABLE session_schedules (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    state TEXT NOT NULL CHECK (state IN ('active', 'paused')),
    pause_reason TEXT CHECK (
        pause_reason IN ('user', 'session_archived', 'project_archived', 'host_restored')
    ),
    revision TEXT NOT NULL,
    title TEXT NOT NULL,
    prompt_md TEXT NOT NULL,
    schedule_json TEXT NOT NULL,
    autonomy TEXT NOT NULL CHECK (autonomy IN ('read_only', 'supervised', 'auto', 'full')),
    elevation_grant TEXT NOT NULL,
    next_slot_ms INTEGER,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    CHECK ((state = 'paused') = (pause_reason IS NOT NULL)),
    CHECK (state = 'paused' OR next_slot_ms IS NOT NULL)
);
--> statement-breakpoint
CREATE INDEX session_schedules_session_idx ON session_schedules(session_id, created_at_ms);
--> statement-breakpoint
CREATE INDEX session_schedules_due_idx ON session_schedules(next_slot_ms) WHERE state = 'active';
--> statement-breakpoint
CREATE TABLE session_schedule_drafts (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    state TEXT NOT NULL CHECK (state IN ('open', 'confirmed', 'cancelled')),
    proposed_by TEXT NOT NULL CHECK (proposed_by IN ('person', 'agent')),
    source_message_id TEXT,
    revision TEXT NOT NULL,
    title TEXT NOT NULL,
    prompt_md TEXT NOT NULL,
    schedule_json TEXT,
    question TEXT CHECK (
        question IN (
            'missing_cycle', 'missing_time', 'missing_weekday', 'missing_day',
            'one_time', 'unsupported_cycle'
        )
    ),
    schedule_id TEXT,
    created_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    CHECK ((schedule_json IS NULL) = (question IS NOT NULL)),
    CHECK ((state = 'confirmed') = (schedule_id IS NOT NULL)),
    CHECK (state <> 'confirmed' OR schedule_json IS NOT NULL)
);
--> statement-breakpoint
CREATE INDEX session_schedule_drafts_open_idx
ON session_schedule_drafts(session_id, created_at_ms)
WHERE state = 'open';
--> statement-breakpoint
CREATE TABLE session_schedule_requests (
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    request_id TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    result_id TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    PRIMARY KEY (session_id, request_id)
) WITHOUT ROWID;
--> statement-breakpoint
CREATE TABLE session_schedule_runs (
    id TEXT PRIMARY KEY NOT NULL,
    schedule_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    run_key TEXT NOT NULL,
    trigger TEXT NOT NULL CHECK (trigger IN ('schedule', 'manual')),
    slot_ms INTEGER,
    decision TEXT NOT NULL CHECK (decision IN ('started', 'skipped', 'rejected')),
    reason TEXT,
    missed_count INTEGER NOT NULL DEFAULT 0 CHECK (missed_count >= 0),
    autonomy TEXT NOT NULL,
    turn_id TEXT,
    resumed_turn_id TEXT,
    settled_status TEXT,
    settled_at TEXT,
    created_at_ms INTEGER NOT NULL,
    CHECK ((trigger = 'schedule') = (slot_ms IS NOT NULL)),
    CHECK ((decision = 'started') = (turn_id IS NOT NULL)),
    CHECK ((decision = 'started') = (reason IS NULL)),
    CHECK (trigger = 'schedule' OR decision <> 'skipped'),
    CHECK (trigger = 'manual' OR decision <> 'rejected'),
    UNIQUE (schedule_id, run_key)
);
--> statement-breakpoint
CREATE INDEX session_schedule_runs_recent_idx
ON session_schedule_runs(schedule_id, created_at_ms DESC, id DESC);
--> statement-breakpoint
CREATE INDEX session_schedule_runs_turn_idx
ON session_schedule_runs(session_id, turn_id)
WHERE turn_id IS NOT NULL;
--> statement-breakpoint
CREATE TRIGGER session_schedules_pause_on_session_archive
AFTER UPDATE OF archived_at ON sessions
WHEN OLD.archived_at IS NULL AND NEW.archived_at IS NOT NULL
BEGIN
    UPDATE session_schedules
    SET state = 'paused', pause_reason = 'session_archived',
        revision = lower(hex(randomblob(8))), updated_at_ms = CAST(unixepoch('subsec') * 1000 AS INTEGER)
    WHERE session_id = NEW.id AND state = 'active';
END;
--> statement-breakpoint
CREATE TRIGGER session_schedules_pause_on_project_archive
AFTER UPDATE OF archived_at ON projects
WHEN OLD.archived_at IS NULL AND NEW.archived_at IS NOT NULL
BEGIN
    UPDATE session_schedules
    SET state = 'paused', pause_reason = 'project_archived',
        revision = lower(hex(randomblob(8))), updated_at_ms = CAST(unixepoch('subsec') * 1000 AS INTEGER)
    WHERE state = 'active'
      AND session_id IN (SELECT id FROM sessions WHERE project_id = NEW.id);
END;

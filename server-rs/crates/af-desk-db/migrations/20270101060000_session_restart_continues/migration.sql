CREATE TABLE session_restart_continues (
    session_id TEXT PRIMARY KEY NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    cut_turn_id TEXT NOT NULL,
    turn_id TEXT,
    state TEXT NOT NULL CHECK (state IN ('pending', 'started', 'closed')),
    reason TEXT CHECK (
        reason IN (
            'waiting_for_person',
            'start_limit',
            'budget',
            'stopped',
            'replaced',
            'account_changed',
            'device_removed',
            'setting_off',
            'policy_denied',
            'unavailable'
        )
    ),
    starts INTEGER NOT NULL DEFAULT 0 CHECK (starts >= 0),
    first_started_at INTEGER,
    provider TEXT NOT NULL,
    account_id TEXT,
    sender_device_id TEXT,
    estop_epoch INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    CHECK (state <> 'closed' OR reason IS NOT NULL),
    CHECK (state <> 'started' OR (turn_id IS NOT NULL AND reason IS NULL))
);
--> statement-breakpoint
CREATE INDEX session_restart_continues_pending_idx
ON session_restart_continues(created_at, session_id)
WHERE state = 'pending';

CREATE TABLE __new_session_limit_resumes (
    session_id TEXT PRIMARY KEY NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    failed_turn_id TEXT NOT NULL,
    resume_at TEXT,
    reason TEXT CHECK (
        reason IN (
            'setting_off',
            'reset_unknown',
            'attempts_exhausted',
            'stopped',
            'expired',
            'account_changed',
            'policy_denied',
            'notify_only',
            'cancelled'
        )
    ),
    estop_epoch INTEGER NOT NULL,
    provider TEXT NOT NULL,
    model TEXT,
    account_id TEXT,
    resolved_account_id TEXT,
    auth_generation INTEGER,
    provenance TEXT NOT NULL,
    turn_wake TEXT,
    revision TEXT NOT NULL DEFAULT '',
    single_exec_grant INTEGER NOT NULL DEFAULT 0 CHECK (single_exec_grant IN (0, 1)),
    CHECK ((resume_at IS NULL) <> (reason IS NULL)),
    CHECK (resume_at IS NOT NULL OR single_exec_grant = 0)
);
--> statement-breakpoint
INSERT INTO __new_session_limit_resumes (
    session_id,
    failed_turn_id,
    resume_at,
    reason,
    estop_epoch,
    provider,
    model,
    account_id,
    resolved_account_id,
    auth_generation,
    provenance,
    turn_wake,
    revision,
    single_exec_grant
)
SELECT
    session_id,
    failed_turn_id,
    resume_at,
    reason,
    estop_epoch,
    provider,
    model,
    account_id,
    resolved_account_id,
    auth_generation,
    provenance,
    turn_wake,
    lower(hex(randomblob(16))),
    0
FROM session_limit_resumes;
--> statement-breakpoint
DROP TABLE session_limit_resumes;
--> statement-breakpoint
ALTER TABLE __new_session_limit_resumes RENAME TO session_limit_resumes;
--> statement-breakpoint
CREATE INDEX session_limit_resumes_due_idx
ON session_limit_resumes(resume_at, session_id)
WHERE resume_at IS NOT NULL;
--> statement-breakpoint
CREATE TABLE session_limit_notifications (
    session_id TEXT PRIMARY KEY NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    failed_turn_id TEXT NOT NULL,
    notify_at TEXT,
    notified_at TEXT,
    reason TEXT CHECK (
        reason IN (
            'setting_off',
            'reset_unknown',
            'cancelled',
            'stopped',
            'expired',
            'account_changed',
            'policy_denied',
            'auto_resume_active'
        )
    ),
    estop_epoch INTEGER NOT NULL,
    provider TEXT NOT NULL,
    model TEXT,
    account_id TEXT,
    resolved_account_id TEXT,
    auth_generation INTEGER,
    provenance TEXT NOT NULL DEFAULT '',
    turn_wake TEXT,
    revision TEXT NOT NULL DEFAULT '',
    single_notify_grant INTEGER NOT NULL DEFAULT 0 CHECK (single_notify_grant IN (0, 1)),
    CHECK (
        (notify_at IS NOT NULL AND notified_at IS NULL AND reason IS NULL)
        OR (notify_at IS NULL AND notified_at IS NOT NULL AND reason IS NULL)
        OR (notify_at IS NULL AND notified_at IS NULL AND reason IS NOT NULL)
    ),
    CHECK (notify_at IS NOT NULL OR single_notify_grant = 0)
);
--> statement-breakpoint
CREATE INDEX session_limit_notifications_due_idx
ON session_limit_notifications(notify_at, session_id)
WHERE notify_at IS NOT NULL;

CREATE TABLE session_limit_resumes (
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
            'policy_denied'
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
    CHECK ((resume_at IS NULL) <> (reason IS NULL))
);

CREATE INDEX session_limit_resumes_due_idx
ON session_limit_resumes(resume_at, session_id)
WHERE resume_at IS NOT NULL;

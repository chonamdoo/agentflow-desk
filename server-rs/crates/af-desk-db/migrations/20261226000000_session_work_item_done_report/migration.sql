CREATE TABLE IF NOT EXISTS session_work_items (
    id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    project_id TEXT,
    origin_turn_seq INTEGER NOT NULL,
    title TEXT NOT NULL,
    assignee TEXT,
    depends_on_json TEXT NOT NULL DEFAULT '[]',
    verbatim_constraint TEXT,
    status TEXT NOT NULL,
    evidence_ref TEXT,
    done_report_evidence TEXT,
    done_report_at TEXT,
    revision INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (session_id, id),
    CHECK (status IN ('open', 'in_progress', 'blocked', 'verified_done', 'dropped_by_user')),
    CHECK (status != 'verified_done' OR (evidence_ref IS NOT NULL AND length(trim(evidence_ref)) > 0)),
    CHECK (revision >= 1)
);
--> statement-breakpoint
ALTER TABLE session_work_items ADD COLUMN done_report_evidence TEXT;
--> statement-breakpoint
ALTER TABLE session_work_items ADD COLUMN done_report_at TEXT;

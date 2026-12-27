CREATE TABLE session_human_check_requests (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('list', 'ask_fix')),
    request_id TEXT NOT NULL CHECK (length(trim(request_id)) > 0 AND length(request_id) <= 128),
    check_id TEXT,
    result_seq INTEGER,
    list_id TEXT,
    status TEXT NOT NULL CHECK (status IN ('waiting', 'ready', 'failed')),
    reason TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    completed_at TEXT,
    CHECK (
        (kind = 'list' AND check_id IS NULL AND result_seq IS NULL)
        OR (kind = 'ask_fix' AND check_id IS NOT NULL AND result_seq IS NOT NULL)
    ),
    CHECK ((kind = 'list' AND status = 'ready') = (list_id IS NOT NULL)),
    UNIQUE (session_id, id),
    UNIQUE (session_id, kind, request_id),
    FOREIGN KEY (session_id, check_id) REFERENCES session_human_checks(session_id, id) ON DELETE CASCADE,
    FOREIGN KEY (session_id, check_id, result_seq) REFERENCES session_human_check_results(session_id, check_id, seq) ON DELETE CASCADE
);--> statement-breakpoint
CREATE TABLE session_human_checks (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    list_id TEXT NOT NULL,
    list_seq INTEGER NOT NULL CHECK (list_seq >= 1),
    request_row_id TEXT NOT NULL,
    position INTEGER NOT NULL CHECK (position BETWEEN 0 AND 9),
    question TEXT NOT NULL CHECK (length(trim(question)) > 0 AND length(question) <= 200),
    how TEXT CHECK (how IS NULL OR length(how) <= 200),
    device TEXT CHECK (device IS NULL OR length(device) <= 64),
    created_at TEXT NOT NULL,
    UNIQUE (session_id, id),
    UNIQUE (request_row_id, position),
    UNIQUE (session_id, list_seq, position),
    FOREIGN KEY (session_id, request_row_id) REFERENCES session_human_check_requests(session_id, id) ON DELETE CASCADE
);--> statement-breakpoint
CREATE TABLE session_human_check_results (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    check_id TEXT NOT NULL,
    result TEXT NOT NULL CHECK (result IN ('matches', 'differs', 'skipped')),
    note TEXT CHECK (note IS NULL OR (length(note) <= 400 AND instr(note, char(10)) = 0 AND instr(note, char(13)) = 0)),
    attachment_ids_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(attachment_ids_json) AND json_type(attachment_ids_json) = 'array'),
    commit_sha TEXT,
    code_state TEXT,
    approved_by TEXT NOT NULL CHECK (length(trim(approved_by)) > 0),
    approved_by_kind TEXT NOT NULL CHECK (approved_by_kind IN ('desktop_owner', 'mobile_standard', 'ssh_attach')),
    created_at TEXT NOT NULL,
    UNIQUE (session_id, check_id, seq),
    FOREIGN KEY (session_id, check_id) REFERENCES session_human_checks(session_id, id) ON DELETE CASCADE
);--> statement-breakpoint
CREATE INDEX idx_session_human_check_requests_session_kind_seq
    ON session_human_check_requests (session_id, kind, seq DESC);--> statement-breakpoint
CREATE INDEX idx_session_human_check_requests_waiting_session
    ON session_human_check_requests (session_id)
    WHERE kind = 'list' AND status = 'waiting';--> statement-breakpoint
CREATE INDEX idx_session_human_checks_session_list
    ON session_human_checks (session_id, list_seq DESC, position ASC);--> statement-breakpoint
CREATE INDEX idx_session_human_check_results_check_seq
    ON session_human_check_results (check_id, seq DESC);--> statement-breakpoint
CREATE INDEX idx_session_human_check_results_session_seq
    ON session_human_check_results (session_id, seq DESC);

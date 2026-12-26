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
    revision INTEGER NOT NULL DEFAULT 1,
    pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
    human_protected INTEGER NOT NULL DEFAULT 1 CHECK (human_protected IN (0, 1)),
    last_editor TEXT NOT NULL DEFAULT 'human' CHECK (last_editor IN ('human', 'agent', 'system')),
    ai_edit_allowed INTEGER NOT NULL DEFAULT 0 CHECK (ai_edit_allowed IN (0, 1)),
    last_human_edit_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (session_id, id),
    CHECK (status IN ('open', 'in_progress', 'blocked', 'verified_done', 'dropped_by_user')),
    CHECK (status != 'verified_done' OR (evidence_ref IS NOT NULL AND length(trim(evidence_ref)) > 0)),
    CHECK (revision >= 1)
);--> statement-breakpoint
ALTER TABLE session_work_items ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1));--> statement-breakpoint
ALTER TABLE session_work_items ADD COLUMN human_protected INTEGER NOT NULL DEFAULT 1 CHECK (human_protected IN (0, 1));--> statement-breakpoint
ALTER TABLE session_work_items ADD COLUMN last_editor TEXT NOT NULL DEFAULT 'human' CHECK (last_editor IN ('human', 'agent', 'system'));--> statement-breakpoint
ALTER TABLE session_work_items ADD COLUMN ai_edit_allowed INTEGER NOT NULL DEFAULT 0 CHECK (ai_edit_allowed IN (0, 1));--> statement-breakpoint
ALTER TABLE session_work_items ADD COLUMN last_human_edit_at TEXT;--> statement-breakpoint
CREATE TABLE IF NOT EXISTS session_work_item_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    session_id TEXT NOT NULL,
    work_item_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    action TEXT NOT NULL,
    actor TEXT NOT NULL,
    from_status TEXT,
    to_status TEXT NOT NULL,
    title TEXT NOT NULL,
    assignee TEXT,
    depends_on_json TEXT NOT NULL DEFAULT '[]',
    verbatim_constraint TEXT,
    evidence_ref TEXT,
    idempotency_key TEXT,
    created_at TEXT NOT NULL,
    CHECK (action IN ('created', 'updated', 'transitioned')),
    CHECK (actor IN ('user_host', 'agent_mcp')),
    CHECK (revision >= 1)
);--> statement-breakpoint
UPDATE session_work_items
SET
    human_protected = CASE
        WHEN EXISTS (
            SELECT 1 FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
              AND h.actor != 'agent_mcp'
        ) THEN 1
        WHEN EXISTS (
            SELECT 1 FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
        ) THEN 0
        ELSE 1
    END,
    ai_edit_allowed = CASE
        WHEN EXISTS (
            SELECT 1 FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
              AND h.actor != 'agent_mcp'
        ) THEN 0
        WHEN EXISTS (
            SELECT 1 FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
        ) THEN 1
        ELSE 0
    END,
    last_editor = CASE
        WHEN EXISTS (
            SELECT 1 FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
              AND h.actor != 'agent_mcp'
        ) THEN COALESCE(
            (SELECT CASE h.actor
                WHEN 'agent_mcp' THEN 'agent'
                WHEN 'user_host' THEN 'human'
                ELSE 'system'
            END
            FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
            ORDER BY h.revision DESC, h.id DESC
            LIMIT 1),
            'human'
        )
        WHEN EXISTS (
            SELECT 1 FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
        ) THEN 'agent'
        ELSE 'human'
    END,
    last_human_edit_at = CASE
        WHEN EXISTS (
            SELECT 1 FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
              AND h.actor != 'agent_mcp'
        ) THEN COALESCE(
            (SELECT h.created_at
            FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
              AND h.actor != 'agent_mcp'
            ORDER BY h.revision DESC, h.id DESC
            LIMIT 1),
            updated_at
        )
        WHEN EXISTS (
            SELECT 1 FROM session_work_item_history h
            WHERE h.session_id = session_work_items.session_id
              AND h.work_item_id = session_work_items.id
        ) THEN NULL
        ELSE updated_at
    END
WHERE last_human_edit_at IS NULL AND ai_edit_allowed = 0;--> statement-breakpoint
CREATE INDEX IF NOT EXISTS idx_session_work_items_session_protected
    ON session_work_items (session_id, pinned, human_protected);

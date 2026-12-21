ALTER TABLE sessions
ADD COLUMN worktree_origin TEXT NOT NULL DEFAULT 'unknown'
CHECK (worktree_origin IN ('desk_created', 'external', 'unknown'));

ALTER TABLE sessions
ADD COLUMN worktree_retire_state TEXT NOT NULL DEFAULT 'idle'
CHECK (worktree_retire_state IN ('idle', 'pending', 'missing', 'replaced'));

CREATE INDEX sessions_worktree_retirement_idx
ON sessions(worktree_retire_state, updated_at, id)
WHERE worktree_origin = 'desk_created'
  AND archived_at IS NOT NULL
  AND worktree_removed_at IS NULL;

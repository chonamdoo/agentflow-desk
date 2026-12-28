ALTER TABLE projects ADD COLUMN project_mode TEXT NOT NULL DEFAULT 'general'
  CHECK (project_mode IN ('coding', 'general', 'mixed'));
ALTER TABLE projects ADD COLUMN code_scope_globs TEXT;
UPDATE projects SET project_mode = CASE WHEN is_git_repo = 1 THEN 'coding' ELSE 'general' END;

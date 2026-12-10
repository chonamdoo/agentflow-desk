CREATE INDEX IF NOT EXISTS `automation_runs_session` ON `automation_runs` (`session_id`, `started_at`);

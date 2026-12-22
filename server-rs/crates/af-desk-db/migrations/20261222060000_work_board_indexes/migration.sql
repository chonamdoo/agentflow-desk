CREATE INDEX IF NOT EXISTS `bot_runs_updated_run` ON `bot_runs` (`updated_at`, `run_id`);--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `bot_runs_state_bot` ON `bot_runs` (`state`, `bot_id`);--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `bot_deliverables_run` ON `bot_deliverables` (`run_id`);

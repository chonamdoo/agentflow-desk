ALTER TABLE `automation_runs` ADD COLUMN `admission_state` text NOT NULL DEFAULT 'reserved' CHECK (`admission_state` IN ('waiting', 'reserved', 'released'));--> statement-breakpoint
UPDATE `automation_runs` SET `admission_state` = 'waiting' WHERE `status` = 'queued' AND `session_id` IS NULL;--> statement-breakpoint
ALTER TABLE `automation_runs` ADD COLUMN `slot_started_at_ms` integer;--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `automation_runs_guard_admission` ON `automation_runs` (`automation_id`, `status`, `started_at`);--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `automation_schedule_cursors` (
	`automation_id` text NOT NULL,
	`project_scope_key` text NOT NULL,
	`schedule_version` text NOT NULL,
	`evaluated_through_ms` integer NOT NULL,
	`last_claimed_slot_ms` integer,
	`pending_slot_ms` integer,
	`updated_at` text NOT NULL,
	CONSTRAINT `automation_schedule_cursors_pk` PRIMARY KEY(`automation_id`, `project_scope_key`)
);--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `session_pr_links` (
	`session_id` text NOT NULL,
	`repository` text NOT NULL,
	`pr_number` integer NOT NULL CHECK (`pr_number` > 0),
	`created_at` text NOT NULL,
	`closed_at` text,
	CONSTRAINT `session_pr_links_pk` PRIMARY KEY(`session_id`, `repository`, `pr_number`)
);--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `session_pr_links_active_idx` ON `session_pr_links` (`closed_at`, `repository`, `pr_number`);--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `session_pr_feedback_deliveries` (
	`session_id` text NOT NULL,
	`repository` text NOT NULL,
	`pr_number` integer NOT NULL CHECK (`pr_number` > 0),
	`head_sha` text NOT NULL,
	`inbox_item_id` text NOT NULL,
	`category` text NOT NULL CHECK (`category` IN ('ci_failure', 'changes_requested', 'merge_conflict')),
	`summary_json` text NOT NULL CHECK (json_valid(`summary_json`)),
	`created_at` text NOT NULL,
	`updated_at` text NOT NULL,
	CONSTRAINT `session_pr_feedback_deliveries_pk` PRIMARY KEY(`session_id`, `repository`, `pr_number`, `head_sha`)
);--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `session_pr_feedback_pr_idx` ON `session_pr_feedback_deliveries` (`session_id`, `repository`, `pr_number`);

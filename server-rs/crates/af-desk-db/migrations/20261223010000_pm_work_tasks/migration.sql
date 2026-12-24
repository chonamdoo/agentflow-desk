ALTER TABLE `pm_swarm_slices` ADD COLUMN `executor` text DEFAULT 'af_run' NOT NULL CHECK (`executor` IN ('af_run', 'desk_session'));--> statement-breakpoint
ALTER TABLE `pm_swarm_slices` ADD COLUMN `completion_kind` text DEFAULT 'checks' NOT NULL CHECK (`completion_kind` IN ('checks', 'human_choice', 'human_approval') AND (`executor` = 'af_run') = (`completion_kind` = 'checks'));--> statement-breakpoint
ALTER TABLE `pm_swarm_slices` ADD COLUMN `task_kind` text;--> statement-breakpoint
ALTER TABLE `pm_swarm_slices` ADD COLUMN `title` text;--> statement-breakpoint
ALTER TABLE `pm_swarm_slices` ADD COLUMN `depends_on_json` text DEFAULT '[]' NOT NULL CHECK (json_valid(`depends_on_json`));--> statement-breakpoint
ALTER TABLE `pm_swarm_slices` ADD COLUMN `parent_session_id` text;--> statement-breakpoint
ALTER TABLE `pm_swarm_slices` ADD COLUMN `session_id` text;--> statement-breakpoint
ALTER TABLE `pm_swarm_slices` ADD COLUMN `started_at` text;--> statement-breakpoint
ALTER TABLE `pm_swarm_slices` ADD COLUMN `stopped_at` text;--> statement-breakpoint
ALTER TABLE `pm_swarm_slices` ADD COLUMN `stop_reason` text;--> statement-breakpoint
ALTER TABLE `pm_swarm_slices` ADD COLUMN `outbox_json` text CHECK (`outbox_json` IS NULL OR json_valid(`outbox_json`));--> statement-breakpoint
ALTER TABLE `pm_swarm_slices` ADD COLUMN `request_json` text CHECK (`request_json` IS NULL OR json_valid(`request_json`));--> statement-breakpoint
ALTER TABLE `pm_swarm_slices` ADD COLUMN `result_json` text CHECK (`result_json` IS NULL OR json_valid(`result_json`));--> statement-breakpoint
ALTER TABLE `pm_swarm_slices` ADD COLUMN `accepted_at` text CHECK (`accepted_at` IS NULL OR `executor` = 'desk_session');--> statement-breakpoint
ALTER TABLE `pm_swarm_slices` ADD COLUMN `failure_code` text;--> statement-breakpoint
CREATE UNIQUE INDEX `uq_pm_swarm_slices_session_id` ON `pm_swarm_slices` (`session_id`) WHERE `session_id` IS NOT NULL;--> statement-breakpoint
CREATE INDEX `idx_pm_swarm_slices_parent_session` ON `pm_swarm_slices` (`parent_session_id`) WHERE `parent_session_id` IS NOT NULL;

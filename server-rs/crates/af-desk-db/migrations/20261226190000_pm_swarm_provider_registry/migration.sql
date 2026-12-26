PRAGMA foreign_keys=OFF;--> statement-breakpoint
CREATE TABLE `__new_pm_swarm_slices` (
	`slice_id` text PRIMARY KEY NOT NULL,
	`project_id` text NOT NULL,
	`mode` text NOT NULL,
	`state` text NOT NULL,
	`provenance` text NOT NULL,
	`declared_owned_paths_json` text NOT NULL,
	`plan_id` text,
	`plan_sha` text,
	`authorized_estop_epoch` integer NOT NULL,
	`start_attempted` integer DEFAULT 0 NOT NULL,
	`request_id` text NOT NULL,
	`af_run_id` text,
	`pinned_provider` text NOT NULL,
	`pinned_model` text NOT NULL,
	`pinned_effort` text,
	`model_observation_status` text DEFAULT 'none' NOT NULL,
	`created_at` text NOT NULL,
	`updated_at` text NOT NULL,
	`executor` text DEFAULT 'af_run' NOT NULL CHECK (`executor` IN ('af_run', 'desk_session')),
	`completion_kind` text DEFAULT 'checks' NOT NULL CHECK (`completion_kind` IN ('checks', 'human_choice', 'human_approval') AND (`executor` = 'af_run') = (`completion_kind` = 'checks')),
	`task_kind` text,
	`title` text,
	`depends_on_json` text DEFAULT '[]' NOT NULL CHECK (json_valid(`depends_on_json`)),
	`parent_session_id` text,
	`session_id` text,
	`started_at` text,
	`stopped_at` text,
	`stop_reason` text,
	`outbox_json` text CHECK (`outbox_json` IS NULL OR json_valid(`outbox_json`)),
	`request_json` text CHECK (`request_json` IS NULL OR json_valid(`request_json`)),
	`result_json` text CHECK (`result_json` IS NULL OR json_valid(`result_json`)),
	`accepted_at` text CHECK (`accepted_at` IS NULL OR `executor` = 'desk_session'),
	`failure_code` text,
	CONSTRAINT `pm_swarm_slices_mode_chk` CHECK(`mode` IN ('single', 'plan')),
	CONSTRAINT `pm_swarm_slices_state_chk` CHECK(`state` IN ('draft', 'scoped', 'approved', 'submitting', 'submitted', 'withdrawn', 'unknown')),
	CONSTRAINT `pm_swarm_slices_provenance_chk` CHECK(`provenance` IN ('user', 'transition_notice', 'relay')),
	CONSTRAINT `pm_swarm_slices_start_attempted_chk` CHECK(`start_attempted` IN (0, 1)),
	CONSTRAINT `pm_swarm_slices_provider_chk` CHECK(length(`pinned_provider`) BETWEEN 1 AND 63 AND substr(`pinned_provider`, 1, 1) GLOB '[a-z0-9]' AND `pinned_provider` NOT GLOB '*[^a-z0-9-]*' AND instr(`pinned_provider`, char(0)) = 0),
	CONSTRAINT `pm_swarm_slices_observation_chk` CHECK(`model_observation_status` IN ('none', 'match', 'mismatch', 'flagged')),
	CONSTRAINT `pm_swarm_slices_paths_json_chk` CHECK(json_valid(`declared_owned_paths_json`))
);
--> statement-breakpoint
INSERT INTO `__new_pm_swarm_slices`(`slice_id`, `project_id`, `mode`, `state`, `provenance`, `declared_owned_paths_json`, `plan_id`, `plan_sha`, `authorized_estop_epoch`, `start_attempted`, `request_id`, `af_run_id`, `pinned_provider`, `pinned_model`, `pinned_effort`, `model_observation_status`, `created_at`, `updated_at`, `executor`, `completion_kind`, `task_kind`, `title`, `depends_on_json`, `parent_session_id`, `session_id`, `started_at`, `stopped_at`, `stop_reason`, `outbox_json`, `request_json`, `result_json`, `accepted_at`, `failure_code`) SELECT `slice_id`, `project_id`, `mode`, `state`, `provenance`, `declared_owned_paths_json`, `plan_id`, `plan_sha`, `authorized_estop_epoch`, `start_attempted`, `request_id`, `af_run_id`, `pinned_provider`, `pinned_model`, `pinned_effort`, `model_observation_status`, `created_at`, `updated_at`, `executor`, `completion_kind`, `task_kind`, `title`, `depends_on_json`, `parent_session_id`, `session_id`, `started_at`, `stopped_at`, `stop_reason`, `outbox_json`, `request_json`, `result_json`, `accepted_at`, `failure_code` FROM `pm_swarm_slices`;--> statement-breakpoint
DROP TABLE `pm_swarm_slices`;--> statement-breakpoint
ALTER TABLE `__new_pm_swarm_slices` RENAME TO `pm_swarm_slices`;--> statement-breakpoint
CREATE UNIQUE INDEX `uq_pm_swarm_slices_request_id` ON `pm_swarm_slices` (`request_id`);--> statement-breakpoint
CREATE INDEX `idx_pm_swarm_slices_project_state` ON `pm_swarm_slices` (`project_id`, `state`);--> statement-breakpoint
CREATE UNIQUE INDEX `uq_pm_swarm_slices_session_id` ON `pm_swarm_slices` (`session_id`) WHERE `session_id` IS NOT NULL;--> statement-breakpoint
CREATE INDEX `idx_pm_swarm_slices_parent_session` ON `pm_swarm_slices` (`parent_session_id`) WHERE `parent_session_id` IS NOT NULL;--> statement-breakpoint
PRAGMA foreign_keys=ON;

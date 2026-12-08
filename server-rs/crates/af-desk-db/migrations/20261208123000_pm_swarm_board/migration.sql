CREATE TABLE IF NOT EXISTS `pm_swarm_slices` (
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
	CONSTRAINT `pm_swarm_slices_mode_chk` CHECK(`mode` IN ('single', 'plan')),
	CONSTRAINT `pm_swarm_slices_state_chk` CHECK(`state` IN ('draft', 'scoped', 'approved', 'submitting', 'submitted', 'withdrawn', 'unknown')),
	CONSTRAINT `pm_swarm_slices_provenance_chk` CHECK(`provenance` IN ('user', 'transition_notice', 'relay')),
	CONSTRAINT `pm_swarm_slices_start_attempted_chk` CHECK(`start_attempted` IN (0, 1)),
	CONSTRAINT `pm_swarm_slices_provider_chk` CHECK(`pinned_provider` IN ('claude', 'codex')),
	CONSTRAINT `pm_swarm_slices_observation_chk` CHECK(`model_observation_status` IN ('none', 'match', 'mismatch', 'flagged')),
	CONSTRAINT `pm_swarm_slices_paths_json_chk` CHECK(json_valid(`declared_owned_paths_json`))
);
--> statement-breakpoint
CREATE UNIQUE INDEX IF NOT EXISTS `uq_pm_swarm_slices_request_id` ON `pm_swarm_slices` (`request_id`);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `idx_pm_swarm_slices_project_state` ON `pm_swarm_slices` (`project_id`, `state`);
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `pm_swarm_notes` (
	`note_id` text PRIMARY KEY NOT NULL,
	`project_id` text NOT NULL,
	`kind` text NOT NULL,
	`body_json` text NOT NULL,
	`plan_id` text,
	`plan_sha` text,
	`approved_at` text,
	`approved_estop_epoch` integer,
	`consumed_at` text,
	`created_at` text NOT NULL,
	`updated_at` text NOT NULL,
	CONSTRAINT `pm_swarm_notes_kind_chk` CHECK(`kind` IN ('note', 'plan')),
	CONSTRAINT `pm_swarm_notes_body_json_chk` CHECK(json_valid(`body_json`))
);
--> statement-breakpoint
CREATE UNIQUE INDEX IF NOT EXISTS `uq_pm_swarm_notes_plan_id` ON `pm_swarm_notes` (`plan_id`);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `idx_pm_swarm_notes_project_kind` ON `pm_swarm_notes` (`project_id`, `kind`);
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `home_target_bindings` (
	`binding_id` text PRIMARY KEY NOT NULL,
	`home_message_id` text NOT NULL,
	`target_project_id` text,
	`target_epoch` text,
	`request_id` text NOT NULL,
	`raw_sha256` text NOT NULL,
	`status` text NOT NULL,
	`candidates_json` text DEFAULT '[]' NOT NULL,
	`turn_count` integer DEFAULT 0 NOT NULL,
	`wake_estop_epoch` integer,
	`consumed_at` text,
	`created_at` text NOT NULL,
	`updated_at` text NOT NULL,
	CONSTRAINT `home_target_bindings_status_chk` CHECK(`status` IN ('pending_confirmation', 'bound', 'consumed', 'rejected')),
	CONSTRAINT `home_target_bindings_candidates_json_chk` CHECK(json_valid(`candidates_json`))
);
--> statement-breakpoint
CREATE UNIQUE INDEX IF NOT EXISTS `uq_home_target_bindings_home_message_id` ON `home_target_bindings` (`home_message_id`);
--> statement-breakpoint
CREATE UNIQUE INDEX IF NOT EXISTS `uq_home_target_bindings_request_id` ON `home_target_bindings` (`request_id`);

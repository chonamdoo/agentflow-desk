CREATE TABLE IF NOT EXISTS `workflow_trials` (
	`trial_id` text PRIMARY KEY NOT NULL,
	`bot_id` text NOT NULL REFERENCES `bots`(`bot_id`),
	`project_id` text,
	`request_id` text NOT NULL,
	`request_sha256` text NOT NULL CHECK (length(`request_sha256`) = 64 AND `request_sha256` NOT GLOB '*[^0-9a-f]*'),
	`source_workflow_id` text,
	`source_expected_version` integer CHECK (`source_expected_version` IS NULL OR `source_expected_version` >= 1),
	`source_expected_sha256` text CHECK (`source_expected_sha256` IS NULL OR (length(`source_expected_sha256`) = 64 AND `source_expected_sha256` NOT GLOB '*[^0-9a-f]*')),
	`status` text NOT NULL CHECK (`status` IN (
		'drafting',
		'awaiting_confirmation',
		'running',
		'repairing',
		'confirming',
		'passed',
		'adopted',
		'needs_human_review',
		'exhausted',
		'blocked',
		'cancelled',
		'interrupted',
		'expired',
		'failed'
	)),
	`reason_code` text,
	`revision` integer NOT NULL DEFAULT 1 CHECK (`revision` >= 1),
	`generation` integer NOT NULL DEFAULT 1 CHECK (`generation` >= 1),
	`trigger_profile` text NOT NULL CHECK (`trigger_profile` IN ('manual', 'schedule', 'event', 'watch')),
	`policy_epoch` integer NOT NULL CHECK (`policy_epoch` >= 1),
	`tools_json` text NOT NULL CHECK (json_valid(`tools_json`)),
	`tools_sha256` text NOT NULL CHECK (length(`tools_sha256`) = 64 AND `tools_sha256` NOT GLOB '*[^0-9a-f]*'),
	`draft_definition_json` text CHECK (`draft_definition_json` IS NULL OR json_valid(`draft_definition_json`)),
	`initial_state_json` text NOT NULL DEFAULT '{}' CHECK (json_valid(`initial_state_json`)),
	`stubs_json` text NOT NULL DEFAULT '{}' CHECK (json_valid(`stubs_json`)),
	`locked_spec_json` text CHECK (`locked_spec_json` IS NULL OR json_valid(`locked_spec_json`)),
	`locked_spec_sha256` text CHECK (`locked_spec_sha256` IS NULL OR (length(`locked_spec_sha256`) = 64 AND `locked_spec_sha256` NOT GLOB '*[^0-9a-f]*')),
	`model_calls` integer NOT NULL DEFAULT 0 CHECK (`model_calls` BETWEEN 0 AND 24),
	`tokens_used` integer,
	`elapsed_ms` integer CHECK (`elapsed_ms` IS NULL OR `elapsed_ms` >= 0),
	`deadline_at` integer,
	`created_at` integer NOT NULL CHECK (`created_at` >= 0),
	`updated_at` integer NOT NULL CHECK (`updated_at` >= 0),
	UNIQUE (`bot_id`, `request_id`),
	CHECK ((`locked_spec_json` IS NULL) = (`locked_spec_sha256` IS NULL)),
	CHECK (`status` NOT IN ('running', 'repairing', 'confirming', 'passed', 'adopted') OR `locked_spec_json` IS NOT NULL)
);
--> statement-breakpoint
CREATE UNIQUE INDEX IF NOT EXISTS `workflow_trials_one_active`
	ON `workflow_trials` (`bot_id`)
	WHERE `status` IN ('drafting', 'running', 'repairing', 'confirming');
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `workflow_trial_attempts` (
	`trial_id` text NOT NULL REFERENCES `workflow_trials`(`trial_id`) ON DELETE CASCADE,
	`attempt` integer NOT NULL CHECK (`attempt` BETWEEN 1 AND 3),
	`input_role` text NOT NULL CHECK (`input_role` IN ('visible', 'hidden')),
	`steps_json` text NOT NULL CHECK (json_valid(`steps_json`)),
	`behavior_sha256` text NOT NULL CHECK (length(`behavior_sha256`) = 64 AND `behavior_sha256` NOT GLOB '*[^0-9a-f]*'),
	`status` text NOT NULL CHECK (`status` IN ('running', 'passed', 'failed', 'rejected', 'cancelled', 'interrupted')),
	`observation_json` text CHECK (`observation_json` IS NULL OR json_valid(`observation_json`)),
	`evidence_json` text NOT NULL DEFAULT '[]' CHECK (json_valid(`evidence_json`)),
	`acceptance_json` text NOT NULL DEFAULT '[]' CHECK (json_valid(`acceptance_json`)),
	`started_at` integer NOT NULL CHECK (`started_at` >= 0),
	`ended_at` integer,
	PRIMARY KEY (`trial_id`, `attempt`, `input_role`)
);
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `workflow_trial_steps` (
	`trial_id` text NOT NULL,
	`attempt` integer NOT NULL,
	`input_role` text NOT NULL,
	`step_index` integer NOT NULL CHECK (`step_index` >= 0),
	`step_kind` text NOT NULL,
	`step_name` text NOT NULL,
	`evidence_mode` text NOT NULL CHECK (`evidence_mode` IN ('real', 'pure', 'overlay', 'assumed', 'simulated', 'blocked', 'skipped')),
	`status` text NOT NULL CHECK (`status` IN ('succeeded', 'failed', 'skipped', 'blocked')),
	`input_sha256` text NOT NULL CHECK (length(`input_sha256`) = 64 AND `input_sha256` NOT GLOB '*[^0-9a-f]*'),
	`output_json` text NOT NULL CHECK (json_valid(`output_json`)),
	`error_code` text,
	`started_at` integer NOT NULL CHECK (`started_at` >= 0),
	`ended_at` integer NOT NULL CHECK (`ended_at` >= 0),
	PRIMARY KEY (`trial_id`, `attempt`, `input_role`, `step_index`),
	FOREIGN KEY (`trial_id`, `attempt`, `input_role`)
		REFERENCES `workflow_trial_attempts`(`trial_id`, `attempt`, `input_role`) ON DELETE CASCADE
);
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `workflow_trial_effects` (
	`trial_id` text NOT NULL,
	`attempt` integer NOT NULL,
	`input_role` text NOT NULL,
	`step_index` integer NOT NULL,
	`effect_index` integer NOT NULL DEFAULT 0,
	`generation` integer NOT NULL CHECK (`generation` >= 1),
	`effect_kind` text NOT NULL CHECK (`effect_kind` IN ('file.write', 'mail.send', 'channel.send', 'site.publish', 'af.delegate')),
	`disposition` text NOT NULL CHECK (`disposition` IN ('overlay', 'simulated', 'blocked')),
	`target_label` text NOT NULL,
	`payload_sha256` text NOT NULL CHECK (length(`payload_sha256`) = 64 AND `payload_sha256` NOT GLOB '*[^0-9a-f]*'),
	`payload_bytes` integer NOT NULL CHECK (`payload_bytes` >= 0),
	`dispatchable` integer NOT NULL DEFAULT 0 CHECK (`dispatchable` = 0),
	`captured_at` integer NOT NULL CHECK (`captured_at` >= 0),
	PRIMARY KEY (`trial_id`, `attempt`, `input_role`, `step_index`, `effect_index`),
	FOREIGN KEY (`trial_id`, `attempt`, `input_role`)
		REFERENCES `workflow_trial_attempts`(`trial_id`, `attempt`, `input_role`) ON DELETE CASCADE
);
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `workflow_trial_receipts` (
	`receipt_id` text PRIMARY KEY NOT NULL,
	`trial_id` text NOT NULL UNIQUE,
	`bot_id` text NOT NULL REFERENCES `bots`(`bot_id`),
	`workflow_id` text,
	`verdict` text NOT NULL CHECK (`verdict` IN ('passed_wiring_only', 'passed_with_simulation', 'passed_real')),
	`behavior_sha256` text NOT NULL CHECK (length(`behavior_sha256`) = 64 AND `behavior_sha256` NOT GLOB '*[^0-9a-f]*'),
	`locked_spec_sha256` text NOT NULL CHECK (length(`locked_spec_sha256`) = 64 AND `locked_spec_sha256` NOT GLOB '*[^0-9a-f]*'),
	`tools_sha256` text NOT NULL CHECK (length(`tools_sha256`) = 64 AND `tools_sha256` NOT GLOB '*[^0-9a-f]*'),
	`policy_epoch` integer NOT NULL CHECK (`policy_epoch` >= 1),
	`generation` integer NOT NULL CHECK (`generation` >= 1),
	`receipt_json` text NOT NULL CHECK (json_valid(`receipt_json`)),
	`receipt_sha256` text NOT NULL CHECK (length(`receipt_sha256`) = 64 AND `receipt_sha256` NOT GLOB '*[^0-9a-f]*'),
	`issued_at` integer NOT NULL CHECK (`issued_at` >= 0),
	`adoption_expires_at` integer NOT NULL CHECK (`adoption_expires_at` > `issued_at`),
	`badge_expires_at` integer NOT NULL CHECK (`badge_expires_at` >= `adoption_expires_at`),
	`consumed_at` integer
);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `workflow_trial_receipts_workflow`
	ON `workflow_trial_receipts` (`workflow_id`, `issued_at` DESC);

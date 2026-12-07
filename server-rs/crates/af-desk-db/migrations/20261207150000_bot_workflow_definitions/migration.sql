CREATE TABLE IF NOT EXISTS `workflow_definitions` (
	`workflow_id` text PRIMARY KEY NOT NULL CHECK (length(trim(`workflow_id`)) > 0),
	`bot_id` text NOT NULL CHECK (length(trim(`bot_id`)) > 0),
	`version` integer DEFAULT 1 NOT NULL CHECK (`version` >= 1),
	`definition_sha256` text NOT NULL CHECK (length(`definition_sha256`) = 64 AND `definition_sha256` NOT GLOB '*[^0-9a-f]*'),
	`name` text NOT NULL CHECK (length(trim(`name`)) > 0),
	`description` text DEFAULT '' NOT NULL,
	`enabled` integer DEFAULT 0 NOT NULL CHECK (`enabled` IN (0, 1)),
	`trigger_json` text NOT NULL CHECK (json_valid(`trigger_json`)),
	`skill_ids_json` text NOT NULL CHECK (json_valid(`skill_ids_json`)),
	`definition_json` text NOT NULL CHECK (json_valid(`definition_json`)),
	`created_at` integer NOT NULL CHECK (`created_at` >= 0),
	`updated_at` integer NOT NULL CHECK (`updated_at` >= 0)
);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `idx_workflow_definitions_bot_updated` ON `workflow_definitions` (`bot_id`, `updated_at` DESC);

CREATE TABLE IF NOT EXISTS `workflow_definition_versions` (
	`workflow_id` text NOT NULL,
	`definition_sha256` text NOT NULL CHECK (length(`definition_sha256`) = 64 AND `definition_sha256` NOT GLOB '*[^0-9a-f]*'),
	`version` integer NOT NULL CHECK (`version` >= 1),
	`bot_id` text NOT NULL CHECK (length(trim(`bot_id`)) > 0),
	`definition_json` text NOT NULL CHECK (json_valid(`definition_json`)),
	`behavior_sha256` text NOT NULL CHECK (length(`behavior_sha256`) = 64 AND `behavior_sha256` NOT GLOB '*[^0-9a-f]*'),
	`receipt_id` text,
	`created_at` integer NOT NULL CHECK (`created_at` >= 0),
	PRIMARY KEY (`workflow_id`, `definition_sha256`),
	FOREIGN KEY (`workflow_id`) REFERENCES `workflow_definitions`(`workflow_id`) ON DELETE CASCADE
);
--> statement-breakpoint
ALTER TABLE `workflow_runs` ADD COLUMN `run_number` integer DEFAULT 0 NOT NULL CHECK (`run_number` >= 0);
--> statement-breakpoint
UPDATE `workflow_runs`
SET `run_number` = (
	SELECT COUNT(*)
	FROM `workflow_runs` AS prev
	WHERE prev.`workflow_id` = `workflow_runs`.`workflow_id`
		AND (
			prev.`created_at` < `workflow_runs`.`created_at`
			OR (prev.`created_at` = `workflow_runs`.`created_at` AND prev.`workflow_run_id` <= `workflow_runs`.`workflow_run_id`)
		)
)
WHERE `run_number` = 0;
--> statement-breakpoint
CREATE UNIQUE INDEX IF NOT EXISTS `idx_workflow_runs_wf_run_number`
	ON `workflow_runs` (`workflow_id`, `run_number`)
	WHERE `run_number` > 0;

ALTER TABLE `factory_items` ADD COLUMN `rev` integer DEFAULT 0 NOT NULL;
--> statement-breakpoint
UPDATE `factory_items`
SET `work_key` = 'issue-dup:' || substr(`work_key`, 7) || ':' || `id`
WHERE `work_key` GLOB 'issue:*'
	AND EXISTS (
		SELECT 1 FROM `factory_items` AS `newer`
		WHERE `newer`.`project_id` = `factory_items`.`project_id`
			AND `newer`.`work_key` = `factory_items`.`work_key`
			AND (
				`newer`.`updated_at` > `factory_items`.`updated_at`
				OR (`newer`.`updated_at` = `factory_items`.`updated_at` AND `newer`.`id` > `factory_items`.`id`)
			)
	);
--> statement-breakpoint
CREATE UNIQUE INDEX `factory_items_project_issue_uniq` ON `factory_items` (`project_id`,`work_key`) WHERE `work_key` GLOB 'issue:*';
--> statement-breakpoint
CREATE TABLE `factory_item_events` (
	`project_id` text NOT NULL,
	`item_id` text NOT NULL,
	`seq` integer NOT NULL,
	`event` text NOT NULL,
	`at` text NOT NULL,
	PRIMARY KEY (`project_id`, `item_id`, `seq`),
	CONSTRAINT `factory_item_events_event_json_chk` CHECK(json_valid(`event`))
);
--> statement-breakpoint
CREATE INDEX `factory_item_events_project_at` ON `factory_item_events` (`project_id`,`at`);
--> statement-breakpoint
CREATE TABLE `factory_review_gate_reports` (
	`project_id` text NOT NULL,
	`item_id` text NOT NULL,
	`run_id` text NOT NULL,
	`head_sha` text NOT NULL,
	`round` integer NOT NULL,
	`manifest_sha256` text NOT NULL,
	`report` text NOT NULL,
	`mode` text NOT NULL,
	`created_at` text NOT NULL,
	PRIMARY KEY (`project_id`, `item_id`, `run_id`, `head_sha`, `round`),
	CONSTRAINT `factory_review_gate_reports_report_json_chk` CHECK(json_valid(`report`))
);

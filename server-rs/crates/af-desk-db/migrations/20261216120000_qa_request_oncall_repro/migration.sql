ALTER TABLE `qa_requests` ADD COLUMN `kind` text NOT NULL DEFAULT 'af_run' CHECK(`kind` IN ('af_run', 'oncall_repro'));--> statement-breakpoint
ALTER TABLE `qa_requests` ADD COLUMN `target_node_id` text;--> statement-breakpoint
CREATE UNIQUE INDEX `qa_requests_oncall_plan_uniq` ON `qa_requests` (`af_run`) WHERE `kind` = 'oncall_repro';

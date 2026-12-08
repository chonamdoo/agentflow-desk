ALTER TABLE `af_delegations` ADD COLUMN `estop_epoch` integer;
--> statement-breakpoint
ALTER TABLE `af_delegations` ADD COLUMN `start_attempted` integer DEFAULT 0 NOT NULL;
--> statement-breakpoint
ALTER TABLE `af_delegations` ADD COLUMN `submit_json` text;

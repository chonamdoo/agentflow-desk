ALTER TABLE `mobile_push_tokens` ADD COLUMN `quiet_hours_enabled` integer;
--> statement-breakpoint
ALTER TABLE `mobile_push_tokens` ADD COLUMN `quiet_hours_start` text;
--> statement-breakpoint
ALTER TABLE `mobile_push_tokens` ADD COLUMN `quiet_hours_end` text;
--> statement-breakpoint
ALTER TABLE `mobile_push_tokens` ADD COLUMN `quiet_hours_timezone` text;

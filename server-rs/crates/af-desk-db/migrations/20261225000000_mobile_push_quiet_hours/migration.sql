ALTER TABLE `mobile_push_tokens` ADD COLUMN `quiet_hours_enabled` integer;
ALTER TABLE `mobile_push_tokens` ADD COLUMN `quiet_hours_start` text;
ALTER TABLE `mobile_push_tokens` ADD COLUMN `quiet_hours_end` text;
ALTER TABLE `mobile_push_tokens` ADD COLUMN `quiet_hours_timezone` text;

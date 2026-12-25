ALTER TABLE `turns` ADD COLUMN `held_state` text;
--> statement-breakpoint
ALTER TABLE `turns` ADD COLUMN `held_reason` text;
--> statement-breakpoint
ALTER TABLE `turns` ADD COLUMN `sender_device_id` text;
--> statement-breakpoint
ALTER TABLE `turns` ADD COLUMN `sender_device_name` text;
--> statement-breakpoint
ALTER TABLE `queued_messages` ADD COLUMN `held_state` text;
--> statement-breakpoint
ALTER TABLE `queued_messages` ADD COLUMN `held_reason` text;
--> statement-breakpoint
ALTER TABLE `queued_messages` ADD COLUMN `sender_device_id` text;
--> statement-breakpoint
ALTER TABLE `queued_messages` ADD COLUMN `sender_device_name` text;
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `mobile_device_state` (
	`device_id` text PRIMARY KEY,
	`device_name` text,
	`scope` text NOT NULL,
	`state` text NOT NULL CHECK (`state` IN ('active', 'revoked')),
	`revoked_at` text,
	`updated_at` text NOT NULL
);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `turns_session_held_status` ON `turns` (`session_id`, `status`, `held_state`);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `turns_sender_device_queued` ON `turns` (`sender_device_id`, `status`, `held_state`);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `queued_messages_sender_device` ON `queued_messages` (`sender_device_id`, `held_state`);

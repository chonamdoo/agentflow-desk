CREATE TABLE IF NOT EXISTS `mobile_push_tokens` (
	`device_id` text PRIMARY KEY NOT NULL,
	`platform` text NOT NULL,
	`token` text NOT NULL,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `mobile_push_tokens_platform_chk` CHECK(`platform` IN ('apns', 'fcm'))
);

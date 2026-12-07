CREATE TABLE IF NOT EXISTS `channel_action_tickets` (
	`action_id` text PRIMARY KEY NOT NULL,
	`record_id` text NOT NULL,
	`provider` text NOT NULL,
	`channel_id` text NOT NULL,
	`project` text NOT NULL,
	`run` text NOT NULL,
	`action_key` text NOT NULL,
	`op` text NOT NULL,
	`choice_index` integer,
	`choice_key` text,
	`status` text DEFAULT 'pending' NOT NULL,
	`created_at` text NOT NULL,
	`expires_at` text NOT NULL,
	`consumed_at` text,
	`revoked_at` text,
	CONSTRAINT `channel_action_tickets_op_chk` CHECK(`op` IN ('approve', 'decide')),
	CONSTRAINT `channel_action_tickets_status_chk` CHECK(`status` IN ('pending', 'consumed', 'revoked'))
);
CREATE INDEX IF NOT EXISTS `idx_channel_action_tickets_status_created` ON `channel_action_tickets` (`status`, `created_at`);
CREATE INDEX IF NOT EXISTS `idx_channel_action_tickets_provider_channel` ON `channel_action_tickets` (`provider`, `channel_id`);

CREATE TABLE IF NOT EXISTS `bot_genui_blocks` (
	`bot_id` text NOT NULL,
	`block_id` text NOT NULL,
	`run_id` text,
	`conversation_id` text,
	`kind` text NOT NULL,
	`block_json` text NOT NULL,
	`status` text DEFAULT 'open' NOT NULL,
	`submitted_values_json` text,
	`approval_id` text,
	`delivered_at` integer,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `bot_genui_blocks_pk` PRIMARY KEY(`bot_id`, `block_id`),
	CONSTRAINT `fk_bot_genui_blocks_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`) ON DELETE CASCADE,
	CONSTRAINT `bot_genui_blocks_status_chk` CHECK(`status` IN ('open', 'submitting', 'submitted', 'dismissed', 'closed', 'expired', 'cancelled')),
	CONSTRAINT `bot_genui_blocks_block_json_chk` CHECK(json_valid(`block_json`)),
	CONSTRAINT `bot_genui_blocks_submitted_json_chk` CHECK(`submitted_values_json` IS NULL OR json_valid(`submitted_values_json`))
);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `idx_bot_genui_blocks_bot_status` ON `bot_genui_blocks` (`bot_id`, `status`, `created_at`);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `idx_bot_genui_blocks_approval` ON `bot_genui_blocks` (`approval_id`);

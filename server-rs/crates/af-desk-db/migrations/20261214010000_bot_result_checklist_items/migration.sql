CREATE TABLE IF NOT EXISTS `bot_result_checklist_items` (
	`bot_id` text NOT NULL,
	`block_id` text NOT NULL,
	`item_id` text NOT NULL,
	`conversation_id` text,
	`checked` integer NOT NULL,
	`updated_at` text NOT NULL,
	`updated_by_actor` text NOT NULL,
	CONSTRAINT `bot_result_checklist_items_pk` PRIMARY KEY(`bot_id`, `block_id`, `item_id`),
	CONSTRAINT `fk_bot_result_checklist_items_bot_id` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`) ON DELETE CASCADE,
	CONSTRAINT `bot_result_checklist_items_checked_chk` CHECK(`checked` IN (0, 1))
);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `idx_bot_result_checklist_bot_block` ON `bot_result_checklist_items` (`bot_id`, `block_id`, `updated_at`);

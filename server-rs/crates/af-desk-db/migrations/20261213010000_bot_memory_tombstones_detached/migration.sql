CREATE TABLE `__new_bot_memory_tombstones` (
	`bot_id` text NOT NULL,
	`note_id` text NOT NULL,
	`rev` integer NOT NULL,
	`forgotten_at` integer NOT NULL,
	CONSTRAINT `bot_memory_tombstones_pk` PRIMARY KEY(`bot_id`, `note_id`),
	CONSTRAINT "bot_memory_tombstones_rev_chk" CHECK("rev" >= 1),
	CONSTRAINT "bot_memory_tombstones_forgotten_at_chk" CHECK("forgotten_at" >= 0)
);
--> statement-breakpoint
INSERT INTO `__new_bot_memory_tombstones`(`bot_id`, `note_id`, `rev`, `forgotten_at`) SELECT `bot_id`, `note_id`, `rev`, `forgotten_at` FROM `bot_memory_tombstones`;
--> statement-breakpoint
DROP TABLE `bot_memory_tombstones`;
--> statement-breakpoint
ALTER TABLE `__new_bot_memory_tombstones` RENAME TO `bot_memory_tombstones`;

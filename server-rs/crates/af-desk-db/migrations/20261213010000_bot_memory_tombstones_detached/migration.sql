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
--> statement-breakpoint
CREATE TABLE `bot_memory_generation_floors` (
	`bot_id` text PRIMARY KEY NOT NULL,
	`min_generation` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT "bot_memory_generation_floors_gen_chk" CHECK("min_generation" >= 1),
	CONSTRAINT "bot_memory_generation_floors_updated_chk" CHECK("updated_at" >= 0)
);
--> statement-breakpoint
INSERT INTO `bot_memory_generation_floors`(`bot_id`, `min_generation`, `updated_at`) SELECT `bot_id`, MAX(1, COALESCE(`memory_generation`, 1)), MAX(0, COALESCE(`updated_at`, 0)) FROM `bots`;
--> statement-breakpoint
CREATE TABLE `bot_conversation_resume_floors` (
	`conversation_id` text PRIMARY KEY NOT NULL,
	`min_resume_epoch` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT "bot_conversation_resume_floors_epoch_chk" CHECK("min_resume_epoch" >= 0),
	CONSTRAINT "bot_conversation_resume_floors_updated_chk" CHECK("updated_at" >= 0)
);
--> statement-breakpoint
INSERT INTO `bot_conversation_resume_floors`(`conversation_id`, `min_resume_epoch`, `updated_at`) SELECT `conversation_id`, MAX(0, COALESCE(`resume_epoch`, 0)), MAX(0, COALESCE(`updated_at`, 0)) FROM `bot_conversations`;

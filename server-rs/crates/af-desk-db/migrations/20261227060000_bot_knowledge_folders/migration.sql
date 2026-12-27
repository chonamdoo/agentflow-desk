CREATE TABLE IF NOT EXISTS `bot_knowledge_folders` (
	`folder_id` text PRIMARY KEY NOT NULL,
	`label` text NOT NULL,
	`root_path` text NOT NULL UNIQUE,
	`default_access` text NOT NULL DEFAULT 'none',
	`owner_confirmed` integer NOT NULL DEFAULT 0,
	`created_by_actor` text NOT NULL,
	`created_at` text NOT NULL,
	`updated_at` text NOT NULL,
	CONSTRAINT `bot_knowledge_folders_default_access_chk` CHECK(`default_access` IN ('none', 'read_only')),
	CONSTRAINT `bot_knowledge_folders_owner_confirmed_chk` CHECK(`owner_confirmed` IN (0, 1))
);
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `bot_knowledge_folder_bindings` (
	`folder_id` text NOT NULL,
	`bot_id` text NOT NULL,
	`access` text NOT NULL,
	`allowed_subpaths_json` text NOT NULL DEFAULT '[]',
	`owner_confirmed` integer NOT NULL DEFAULT 0,
	`updated_by_actor` text NOT NULL,
	`updated_at` text NOT NULL,
	CONSTRAINT `bot_knowledge_folder_bindings_pk` PRIMARY KEY(`folder_id`, `bot_id`),
	CONSTRAINT `fk_bot_kf_bindings_folder_id` FOREIGN KEY (`folder_id`) REFERENCES `bot_knowledge_folders`(`folder_id`) ON DELETE CASCADE,
	CONSTRAINT `fk_bot_kf_bindings_bot_id` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`) ON DELETE CASCADE,
	CONSTRAINT `bot_kf_bindings_access_chk` CHECK(`access` IN ('none', 'read_only', 'read_write')),
	CONSTRAINT `bot_kf_bindings_owner_confirmed_chk` CHECK(`owner_confirmed` IN (0, 1))
);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `idx_bot_kf_bindings_bot` ON `bot_knowledge_folder_bindings` (`bot_id`, `folder_id`);

ALTER TABLE `bot_conversations` ADD COLUMN `resume_token` text;
--> statement-breakpoint
ALTER TABLE `bot_conversations` ADD COLUMN `resume_binding_hash` text;
--> statement-breakpoint
ALTER TABLE `bot_conversations` ADD COLUMN `resume_epoch` integer DEFAULT 0 NOT NULL;

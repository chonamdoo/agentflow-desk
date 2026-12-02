CREATE UNIQUE INDEX IF NOT EXISTS `p4_room_messages_room_seq_uniq` ON `p4_room_messages` (`room_id`, `seq_order`);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `p4_room_messages_chain_seq_idx` ON `p4_room_messages` (`room_id`, `chain_id`, `seq_order`);
--> statement-breakpoint
ALTER TABLE `bot_conversations` ADD COLUMN `archived_at` integer;
--> statement-breakpoint
ALTER TABLE `bot_chat_messages` ADD COLUMN `content_revision` integer NOT NULL DEFAULT 0;
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `bot_chat_messages_bot_conv_seq_idx` ON `bot_chat_messages` (`bot_id`, `conversation_id`, `seq`);
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `bot_page` (
	`page_seq` integer PRIMARY KEY AUTOINCREMENT NOT NULL,
	`message_id` text NOT NULL UNIQUE,
	`bot_id` text NOT NULL,
	`conversation_id` text NOT NULL,
	CONSTRAINT `fk_bot_page_message_id` FOREIGN KEY (`message_id`) REFERENCES `bot_chat_messages`(`message_id`) ON DELETE CASCADE
);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `bot_page_bot_seq_idx` ON `bot_page` (`bot_id`, `page_seq`);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `bot_page_bot_conv_seq_idx` ON `bot_page` (`bot_id`, `conversation_id`, `page_seq`);
--> statement-breakpoint
INSERT OR IGNORE INTO `bot_page` (`message_id`, `bot_id`, `conversation_id`)
SELECT `message_id`, `bot_id`, `conversation_id`
FROM `bot_chat_messages`
ORDER BY `created_at` ASC, `seq` ASC, `message_id` ASC;
--> statement-breakpoint
CREATE TRIGGER IF NOT EXISTS `trg_bot_chat_messages_after_insert`
AFTER INSERT ON `bot_chat_messages`
BEGIN
	INSERT OR IGNORE INTO `bot_page` (`message_id`, `bot_id`, `conversation_id`)
	VALUES (NEW.`message_id`, NEW.`bot_id`, NEW.`conversation_id`);
END;
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `bot_stream` (
	`stream_id` integer PRIMARY KEY AUTOINCREMENT NOT NULL,
	`run_id` text NOT NULL,
	`seq` integer NOT NULL,
	CONSTRAINT `bot_stream_run_seq_uniq` UNIQUE(`run_id`, `seq`),
	CONSTRAINT `fk_bot_stream_run_event` FOREIGN KEY (`run_id`, `seq`) REFERENCES `bot_run_events`(`run_id`, `seq`)
);
--> statement-breakpoint
INSERT OR IGNORE INTO `bot_stream` (`stream_id`, `run_id`, `seq`)
SELECT `rowid`, `run_id`, `seq`
FROM `bot_run_events`
ORDER BY `rowid` ASC;
--> statement-breakpoint
CREATE TRIGGER IF NOT EXISTS `trg_bot_run_events_after_insert`
AFTER INSERT ON `bot_run_events`
BEGIN
	INSERT OR IGNORE INTO `bot_stream` (`run_id`, `seq`)
	VALUES (NEW.`run_id`, NEW.`seq`);
END;
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `tool_output_blobs` (
	`blob_id` text PRIMARY KEY NOT NULL,
	`owner_kind` text NOT NULL,
	`owner_id` text NOT NULL,
	`source_bytes` integer NOT NULL,
	`stored_bytes` integer NOT NULL,
	`truncated` integer NOT NULL DEFAULT 0,
	`body` text NOT NULL,
	`body_sha256` text NOT NULL,
	`created_at` integer NOT NULL,
	CONSTRAINT "tool_output_blobs_owner_kind_chk" CHECK("owner_kind" IN ('bot_chat_message','room_message','item')),
	CONSTRAINT "tool_output_blobs_source_bytes_chk" CHECK("source_bytes" >= 0),
	CONSTRAINT "tool_output_blobs_stored_bytes_chk" CHECK("stored_bytes" >= 0 AND "stored_bytes" <= 65536),
	CONSTRAINT "tool_output_blobs_truncated_chk" CHECK("truncated" IN (0, 1)),
	CONSTRAINT "tool_output_blobs_body_len_chk" CHECK(length(CAST("body" AS BLOB)) <= 65536)
);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `tool_output_blobs_owner_idx` ON `tool_output_blobs` (`owner_kind`, `owner_id`);
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `prompt_checkpoint` (
	`kind` text NOT NULL,
	`scope_id` text NOT NULL,
	`through_seq` integer NOT NULL,
	`source_hash` text NOT NULL,
	`mask_version` integer NOT NULL DEFAULT 1,
	`summary` text NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `prompt_checkpoint_pk` PRIMARY KEY(`kind`, `scope_id`),
	CONSTRAINT "prompt_checkpoint_kind_chk" CHECK("kind" IN ('conversation','chain')),
	CONSTRAINT "prompt_checkpoint_summary_len_chk" CHECK(length(CAST("summary" AS BLOB)) <= 8192),
	CONSTRAINT "prompt_checkpoint_chain_len_chk" CHECK("kind" <> 'chain' OR length(CAST("summary" AS BLOB)) <= 1536)
);
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `chain_pass` (
	`pass_id` text PRIMARY KEY NOT NULL,
	`chain_id` text NOT NULL,
	`reserved` integer NOT NULL,
	`actual` integer,
	`created_at` integer NOT NULL,
	`settled_at` integer,
	CONSTRAINT `fk_chain_pass_chain` FOREIGN KEY (`chain_id`) REFERENCES `p4_room_chains`(`chain_id`),
	CONSTRAINT "chain_pass_reserved_chk" CHECK("reserved" >= 0),
	CONSTRAINT "chain_pass_actual_chk" CHECK("actual" IS NULL OR "actual" >= 0)
);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `chain_pass_pending_idx` ON `chain_pass` (`chain_id`) WHERE `actual` IS NULL;
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `projection_mark` (
	`consumer` text PRIMARY KEY NOT NULL,
	`through_seq` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT "projection_mark_seq_chk" CHECK("through_seq" >= 0)
);
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `session_event_head` (
	`session_id` text PRIMARY KEY NOT NULL,
	`seq` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT "session_event_head_seq_chk" CHECK("seq" >= 0)
);
--> statement-breakpoint
INSERT OR IGNORE INTO `session_event_head` (`session_id`, `seq`, `updated_at`)
SELECT `session_id`, MAX(`seq`), CAST(strftime('%s', 'now') AS integer) * 1000
FROM `events`
WHERE `session_id` IS NOT NULL
GROUP BY `session_id`;
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `temp_blob` (
	`id` text PRIMARY KEY NOT NULL,
	`relpath` text NOT NULL UNIQUE,
	`kind` text NOT NULL,
	`expires_ms` integer NOT NULL,
	`phase` text NOT NULL DEFAULT 'live',
	`created_at` integer NOT NULL,
	CONSTRAINT "temp_blob_kind_chk" CHECK("kind" IN ('chat_attachment','upload_part','bot_screenshot')),
	CONSTRAINT "temp_blob_phase_chk" CHECK("phase" IN ('live','deleting'))
);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `temp_blob_due_idx` ON `temp_blob` (`phase`, `expires_ms`, `id`);
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `blob_pin` (
	`blob_id` text NOT NULL,
	`kind` text NOT NULL,
	`owner_id` text NOT NULL,
	`created_at` integer NOT NULL,
	CONSTRAINT `blob_pin_pk` PRIMARY KEY(`blob_id`, `kind`, `owner_id`),
	CONSTRAINT `fk_blob_pin_temp_blob` FOREIGN KEY (`blob_id`) REFERENCES `temp_blob`(`id`) ON DELETE CASCADE
);
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `history_purge` (
	`kind` text NOT NULL,
	`owner_id` text NOT NULL,
	`cursor_seq` integer NOT NULL DEFAULT -1,
	`requested_ms` integer NOT NULL,
	`done` integer NOT NULL DEFAULT 0,
	`finished_ms` integer,
	CONSTRAINT `history_purge_pk` PRIMARY KEY(`kind`, `owner_id`),
	CONSTRAINT "history_purge_kind_chk" CHECK("kind" IN ('room','bot_conversation')),
	CONSTRAINT "history_purge_done_chk" CHECK("done" IN (0, 1))
);

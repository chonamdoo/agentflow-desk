ALTER TABLE `bot_chat_messages` ADD COLUMN `phase` text DEFAULT 'done' NOT NULL;
--> statement-breakpoint
UPDATE `bot_chat_messages`
SET `phase` = 'failed',
    `reason_code` = COALESCE(`reason_code`, 'orphaned_backfill'),
    `content_revision` = `content_revision` + 1
WHERE `role` = 'assistant'
  AND `content` IN ('', '1단계 심화 프롬프트 재작성 중…', '생각 중…');
--> statement-breakpoint
CREATE INDEX `idx_bot_chat_messages_open_phase`
ON `bot_chat_messages` (`conversation_id`, `seq`)
WHERE `phase` NOT IN ('done', 'failed');
--> statement-breakpoint
CREATE TRIGGER `trg_bot_chat_messages_phase_insert_domain`
BEFORE INSERT ON `bot_chat_messages`
FOR EACH ROW
WHEN NEW.`phase` NOT IN ('pending', 'pass1', 'pass2', 'done', 'failed')
BEGIN
  SELECT RAISE(ABORT, 'bot_message_phase_domain');
END;
--> statement-breakpoint
CREATE TRIGGER `trg_bot_chat_messages_phase_update_guard`
BEFORE UPDATE OF `phase` ON `bot_chat_messages`
FOR EACH ROW
WHEN NEW.`phase` NOT IN ('pending', 'pass1', 'pass2', 'done', 'failed')
  OR (OLD.`phase` IN ('done', 'failed') AND NEW.`phase` <> OLD.`phase`)
BEGIN
  SELECT RAISE(ABORT, 'bot_message_phase_terminal');
END;

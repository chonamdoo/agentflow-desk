ALTER TABLE `bot_chat_messages` ADD COLUMN `resumed_from` text;
--> statement-breakpoint
CREATE UNIQUE INDEX `bot_chat_messages_resumed_from_uniq`
ON `bot_chat_messages` (`resumed_from`)
WHERE `resumed_from` IS NOT NULL;
--> statement-breakpoint
ALTER TABLE `bot_runs` ADD COLUMN `resumed_from` text;
--> statement-breakpoint
CREATE UNIQUE INDEX `bot_runs_resumed_from_uniq`
ON `bot_runs` (`resumed_from`)
WHERE `resumed_from` IS NOT NULL;
--> statement-breakpoint
CREATE TABLE `bot_restart_continues` (
    `kind` text NOT NULL CHECK (`kind` IN ('bot_message', 'routine_run')),
    `cut_id` text NOT NULL,
    `resumed_id` text,
    `bot_id` text NOT NULL REFERENCES `bots`(`bot_id`) ON DELETE CASCADE,
    `conversation_id` text,
    `routine_id` text,
    `state` text NOT NULL CHECK (`state` IN ('pending', 'started', 'closed')),
    `reason` text CHECK (
        `reason` IS NULL OR `reason` IN (
            'waiting_for_person',
            'start_limit',
            'stopped',
            'replaced',
            'account_changed',
            'setting_off',
            'external_effect',
            'policy_denied',
            'unavailable'
        )
    ),
    `starts` integer NOT NULL DEFAULT 0 CHECK (`starts` >= 0),
    `provider` text NOT NULL,
    `account_id` text,
    `estop_epoch` integer NOT NULL,
    `created_at_ms` integer NOT NULL,
    CHECK (`state` <> 'closed' OR `reason` IS NOT NULL),
    CHECK (`state` <> 'started' OR (`resumed_id` IS NOT NULL AND `reason` IS NULL)),
    CHECK (`kind` <> 'bot_message' OR `conversation_id` IS NOT NULL),
    CHECK (`kind` <> 'routine_run' OR `routine_id` IS NOT NULL),
    PRIMARY KEY (`kind`, `cut_id`)
);
--> statement-breakpoint
CREATE INDEX `bot_restart_continues_pending_idx`
ON `bot_restart_continues` (`created_at_ms`, `kind`, `cut_id`)
WHERE `state` = 'pending';

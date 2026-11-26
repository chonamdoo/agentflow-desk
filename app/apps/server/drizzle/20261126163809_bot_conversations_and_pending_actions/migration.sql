CREATE TABLE `bot_chat_messages` (
	`message_id` text PRIMARY KEY,
	`conversation_id` text NOT NULL,
	`bot_id` text NOT NULL,
	`seq` integer NOT NULL,
	`role` text NOT NULL,
	`content` text NOT NULL,
	`client_message_id` text,
	`linked_run_id` text,
	`linked_approval_id` text,
	`linked_project_id` text,
	`status_code` text,
	`reason_code` text,
	`tool_events_json` text,
	`created_at` integer NOT NULL,
	CONSTRAINT `fk_bot_chat_messages_conversation_id_bot_conversations_conversation_id_fk` FOREIGN KEY (`conversation_id`) REFERENCES `bot_conversations`(`conversation_id`),
	CONSTRAINT `fk_bot_chat_messages_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `bot_chat_messages_conv_seq_uniq` UNIQUE(`conversation_id`,`seq`),
	CONSTRAINT "bot_chat_messages_seq_chk" CHECK("seq" >= 1),
	CONSTRAINT "bot_chat_messages_role_chk" CHECK("role" IN ('user','assistant','system','tool')),
	CONSTRAINT "bot_chat_messages_tool_events_json_chk" CHECK("tool_events_json" IS NULL OR json_valid("tool_events_json"))
);
--> statement-breakpoint
CREATE TABLE `bot_conversations` (
	`conversation_id` text PRIMARY KEY,
	`bot_id` text NOT NULL,
	`title` text,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `fk_bot_conversations_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_conversations_id_chk" CHECK(length(trim("conversation_id")) > 0)
);
--> statement-breakpoint
CREATE TABLE `bot_pending_actions` (
	`action_id` text PRIMARY KEY,
	`approval_id` text NOT NULL UNIQUE,
	`bot_id` text NOT NULL,
	`run_id` text NOT NULL,
	`conversation_id` text,
	`tool_name` text NOT NULL,
	`action_class` text NOT NULL,
	`target_kind` text NOT NULL,
	`target_value` text NOT NULL,
	`args_json` text NOT NULL,
	`payload_sha256` text NOT NULL,
	`policy_epoch` integer NOT NULL,
	`status` text NOT NULL,
	`result_json` text,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `fk_bot_pending_actions_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `fk_bot_pending_actions_run_id_bot_runs_run_id_fk` FOREIGN KEY (`run_id`) REFERENCES `bot_runs`(`run_id`),
	CONSTRAINT "bot_pending_actions_args_json_chk" CHECK(json_valid("args_json")),
	CONSTRAINT "bot_pending_actions_result_json_chk" CHECK("result_json" IS NULL OR json_valid("result_json")),
	CONSTRAINT "bot_pending_actions_payload_sha_chk" CHECK(length("payload_sha256") = 64 AND "payload_sha256" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "bot_pending_actions_status_chk" CHECK("status" IN ('waiting','executed','denied','expired','failed','uncertain'))
);
--> statement-breakpoint
CREATE UNIQUE INDEX `bot_chat_messages_client_id_uniq` ON `bot_chat_messages` (`conversation_id`,`client_message_id`) WHERE "bot_chat_messages"."client_message_id" IS NOT NULL;--> statement-breakpoint
CREATE INDEX `idx_bot_chat_messages_bot_created` ON `bot_chat_messages` (`bot_id`,`created_at`);--> statement-breakpoint
CREATE INDEX `idx_bot_conversations_bot` ON `bot_conversations` (`bot_id`,`updated_at`);--> statement-breakpoint
CREATE INDEX `idx_bot_pending_actions_bot_status` ON `bot_pending_actions` (`bot_id`,`status`);--> statement-breakpoint
CREATE INDEX `idx_bot_pending_actions_run` ON `bot_pending_actions` (`run_id`);
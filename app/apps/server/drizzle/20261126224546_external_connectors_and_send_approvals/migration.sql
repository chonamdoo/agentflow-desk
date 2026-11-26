CREATE TABLE `bot_channel_bindings` (
	`bot_id` text NOT NULL,
	`connector_id` text NOT NULL,
	`mode` text DEFAULT 'read_only' NOT NULL,
	`owner_only_chat` integer DEFAULT 0 NOT NULL,
	`allowlist_json` text DEFAULT '{}' NOT NULL,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `bot_channel_bindings_pk` PRIMARY KEY(`bot_id`, `connector_id`),
	CONSTRAINT `fk_bot_channel_bindings_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `fk_bot_channel_bindings_connector_id_external_connectors_id_fk` FOREIGN KEY (`connector_id`) REFERENCES `external_connectors`(`id`),
	CONSTRAINT "bot_channel_bindings_mode_chk" CHECK("mode" IN ('read_only','draft_only','owner_chat','send_with_approval')),
	CONSTRAINT "bot_channel_bindings_owner_chk" CHECK("owner_only_chat" IN (0, 1)),
	CONSTRAINT "bot_channel_bindings_allowlist_json_chk" CHECK(json_valid("allowlist_json"))
);
--> statement-breakpoint
CREATE TABLE `external_connectors` (
	`id` text PRIMARY KEY,
	`kind` text NOT NULL,
	`label` text NOT NULL,
	`transport_mode` text NOT NULL,
	`state` text NOT NULL,
	`vault_ref` text,
	`config_json_nonsecret` text DEFAULT '{}' NOT NULL,
	`cursor_json` text DEFAULT '{}' NOT NULL,
	`allowlist_json` text DEFAULT '{}' NOT NULL,
	`last_inbound_at` text,
	`last_outbound_at` text,
	`last_error` text,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT "external_connectors_kind_chk" CHECK("kind" IN ('slack','telegram','discord','whatsapp','gmail','imap_smtp','x','threads','linkedin')),
	CONSTRAINT "external_connectors_mode_chk" CHECK("transport_mode" IN ('socket','polling','webhook','oauth_polling','imap_smtp','oauth_rest')),
	CONSTRAINT "external_connectors_state_chk" CHECK("state" IN ('connected','reconnecting','paused','disconnected','error')),
	CONSTRAINT "external_connectors_vault_ref_chk" CHECK("vault_ref" IS NULL OR "vault_ref" GLOB 'vault:connector.*'),
	CONSTRAINT "external_connectors_cfg_json_chk" CHECK(json_valid("config_json_nonsecret")),
	CONSTRAINT "external_connectors_cursor_json_chk" CHECK(json_valid("cursor_json")),
	CONSTRAINT "external_connectors_allowlist_json_chk" CHECK(json_valid("allowlist_json"))
);
--> statement-breakpoint
CREATE TABLE `outbound_send_approvals` (
	`approval_id` text PRIMARY KEY,
	`connector_id` text NOT NULL,
	`kind` text NOT NULL,
	`account_label` text NOT NULL,
	`recipients_json` text NOT NULL,
	`subject` text,
	`body_preview` text NOT NULL,
	`attachments_json` text DEFAULT '[]' NOT NULL,
	`thread_id` text,
	`payload_sha256` text NOT NULL,
	`effect_id` text,
	`status` text DEFAULT 'pending' NOT NULL,
	`created_at` integer NOT NULL,
	`executed_at` integer,
	CONSTRAINT `fk_outbound_send_approvals_approval_id_bot_approvals_approval_id_fk` FOREIGN KEY (`approval_id`) REFERENCES `bot_approvals`(`approval_id`),
	CONSTRAINT "outbound_send_approvals_kind_chk" CHECK("kind" IN ('slack','telegram','discord','whatsapp','gmail','imap_smtp','x','threads','linkedin')),
	CONSTRAINT "outbound_send_approvals_recips_chk" CHECK(json_valid("recipients_json")),
	CONSTRAINT "outbound_send_approvals_att_chk" CHECK(json_valid("attachments_json")),
	CONSTRAINT "outbound_send_approvals_sha_chk" CHECK(length("payload_sha256") = 64 AND "payload_sha256" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "outbound_send_approvals_status_chk" CHECK("status" IN ('pending','executed','rejected','void'))
);
--> statement-breakpoint
CREATE INDEX `bot_channel_bindings_connector_idx` ON `bot_channel_bindings` (`connector_id`);--> statement-breakpoint
CREATE INDEX `external_connectors_kind_state_idx` ON `external_connectors` (`kind`,`state`);--> statement-breakpoint
CREATE INDEX `outbound_send_approvals_connector_idx` ON `outbound_send_approvals` (`connector_id`,`status`);
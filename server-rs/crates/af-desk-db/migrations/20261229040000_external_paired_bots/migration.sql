CREATE TABLE IF NOT EXISTS `external_paired_bots` (
	`bot_id` text PRIMARY KEY NOT NULL,
	`display_name` text NOT NULL,
	`role` text NOT NULL,
	`avatar` text,
	`color` text,
	`provider_id` text NOT NULL DEFAULT 'external_paired',
	`endpoint_url` text,
	`allowed_room_ids_json` text NOT NULL DEFAULT '[]',
	`pairing_epoch` integer NOT NULL,
	`status` text NOT NULL DEFAULT 'active',
	`availability` text NOT NULL DEFAULT 'ready',
	`availability_reason` text,
	`retry_after_ms` integer,
	`revoked_at_ms` integer,
	`created_at_ms` integer NOT NULL,
	`updated_at_ms` integer NOT NULL,
	CONSTRAINT `external_paired_bots_epoch_chk` CHECK(`pairing_epoch` >= 1),
	CONSTRAINT `external_paired_bots_status_chk` CHECK(`status` IN ('active', 'revoked')),
	CONSTRAINT `external_paired_bots_availability_chk` CHECK(`availability` IN ('ready', 'quota_cooldown', 'subscription_suspended', 'auth_expired', 'revoked')),
	CONSTRAINT `external_paired_bots_rooms_json_chk` CHECK(json_valid(`allowed_room_ids_json`))
);
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `external_paired_bot_codes` (
	`code_hash` text PRIMARY KEY NOT NULL,
	`code_id` text NOT NULL UNIQUE,
	`grant_type` text NOT NULL,
	`target_bot_id` text,
	`code_challenge_s256` text,
	`allowed_room_ids_json` text NOT NULL DEFAULT '[]',
	`issued_at_ms` integer NOT NULL,
	`expires_at_ms` integer NOT NULL,
	`attempts` integer NOT NULL DEFAULT 0,
	`consumed` integer NOT NULL DEFAULT 0,
	CONSTRAINT `external_paired_bot_codes_grant_chk` CHECK(`grant_type` IN ('urn:nara:bot-pairing', 'authorization_code')),
	CONSTRAINT `external_paired_bot_codes_consumed_chk` CHECK(`consumed` IN (0, 1)),
	CONSTRAINT `external_paired_bot_codes_attempts_chk` CHECK(`attempts` >= 0),
	CONSTRAINT `external_paired_bot_codes_rooms_json_chk` CHECK(json_valid(`allowed_room_ids_json`)),
	CONSTRAINT `external_paired_bot_codes_hash_hex_chk` CHECK(length(`code_hash`) = 64 AND `code_hash` NOT GLOB '*[^0-9a-f]*')
);
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `external_paired_bot_tokens` (
	`token_hash` text PRIMARY KEY NOT NULL,
	`token_kind` text NOT NULL,
	`bot_id` text NOT NULL,
	`pairing_epoch` integer NOT NULL,
	`token_family_id` text NOT NULL,
	`expires_at_ms` integer NOT NULL,
	`consumed` integer NOT NULL DEFAULT 0,
	`revoked` integer NOT NULL DEFAULT 0,
	`created_at_ms` integer NOT NULL,
	CONSTRAINT `fk_external_paired_bot_tokens_bot_id` FOREIGN KEY (`bot_id`) REFERENCES `external_paired_bots`(`bot_id`) ON DELETE CASCADE,
	CONSTRAINT `external_paired_bot_tokens_kind_chk` CHECK(`token_kind` IN ('access', 'refresh')),
	CONSTRAINT `external_paired_bot_tokens_epoch_chk` CHECK(`pairing_epoch` >= 1),
	CONSTRAINT `external_paired_bot_tokens_consumed_chk` CHECK(`consumed` IN (0, 1)),
	CONSTRAINT `external_paired_bot_tokens_revoked_chk` CHECK(`revoked` IN (0, 1)),
	CONSTRAINT `external_paired_bot_tokens_hash_hex_chk` CHECK(length(`token_hash`) = 64 AND `token_hash` NOT GLOB '*[^0-9a-f]*')
);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `idx_external_paired_bot_tokens_bot_epoch` ON `external_paired_bot_tokens` (`bot_id`, `pairing_epoch`);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `idx_external_paired_bot_tokens_family` ON `external_paired_bot_tokens` (`token_family_id`);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `idx_external_paired_bot_codes_expires` ON `external_paired_bot_codes` (`expires_at_ms`);
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `external_paired_bot_state_meta` (
	`singleton` integer PRIMARY KEY NOT NULL,
	`version` integer NOT NULL DEFAULT 0,
	CONSTRAINT `external_paired_bot_state_meta_singleton_chk` CHECK(`singleton` = 1),
	CONSTRAINT `external_paired_bot_state_meta_version_chk` CHECK(`version` >= 0)
);
--> statement-breakpoint
INSERT OR IGNORE INTO `external_paired_bot_state_meta` (`singleton`, `version`) VALUES (1, 0);

CREATE TABLE IF NOT EXISTS `channel_pairing_requests` (
	`pairing_id` text PRIMARY KEY NOT NULL,
	`provider` text NOT NULL,
	`sender_id` text NOT NULL,
	`display_name` text NOT NULL,
	`requested_scopes_json` text NOT NULL,
	`allowed_projects_json` text,
	`confirmation_code_hash` text NOT NULL,
	`failed_attempts` integer DEFAULT 0 NOT NULL,
	`created_at` text NOT NULL,
	`expires_at` text NOT NULL,
	`consumed_at` text,
	CONSTRAINT `channel_pairing_requests_code_hash_len_chk` CHECK(length(`confirmation_code_hash`) = 64),
	CONSTRAINT `channel_pairing_requests_failed_chk` CHECK(`failed_attempts` >= 0),
	CONSTRAINT `channel_pairing_requests_scopes_json_chk` CHECK(json_valid(`requested_scopes_json`)),
	CONSTRAINT `channel_pairing_requests_projects_json_chk` CHECK(`allowed_projects_json` IS NULL OR json_valid(`allowed_projects_json`))
);
CREATE INDEX IF NOT EXISTS `idx_channel_pairing_requests_provider_sender` ON `channel_pairing_requests` (`provider`, `sender_id`, `expires_at`);
CREATE TABLE IF NOT EXISTS `channel_pairings` (
	`id` text PRIMARY KEY NOT NULL,
	`pairing_id` text UNIQUE,
	`provider` text NOT NULL,
	`sender_id` text NOT NULL,
	`display_name` text NOT NULL,
	`provenance` text NOT NULL,
	`scopes_json` text NOT NULL,
	`allowed_projects_json` text,
	`is_owner` integer DEFAULT 0 NOT NULL,
	`token_hash` text NOT NULL UNIQUE,
	`created_at` text NOT NULL,
	`expires_at` text NOT NULL,
	`revoked_at` text,
	CONSTRAINT `channel_pairings_is_owner_chk` CHECK(`is_owner` IN (0, 1)),
	CONSTRAINT `channel_pairings_token_hash_len_chk` CHECK(length(`token_hash`) = 64),
	CONSTRAINT `channel_pairings_scopes_json_chk` CHECK(json_valid(`scopes_json`)),
	CONSTRAINT `channel_pairings_projects_json_chk` CHECK(`allowed_projects_json` IS NULL OR json_valid(`allowed_projects_json`))
);
CREATE INDEX IF NOT EXISTS `idx_channel_pairings_provider_sender` ON `channel_pairings` (`provider`, `sender_id`, `revoked_at`);

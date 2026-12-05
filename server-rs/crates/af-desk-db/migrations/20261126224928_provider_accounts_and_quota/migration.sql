CREATE TABLE `provider_accounts` (
	`id` text PRIMARY KEY,
	`provider_kind` text NOT NULL,
	`label` text NOT NULL,
	`auth_mode` text NOT NULL,
	`profile_isolation` text NOT NULL,
	`profile_dir` text,
	`vault_secret_ref` text,
	`endpoint_url` text,
	`enabled` integer DEFAULT true NOT NULL,
	`priority` integer DEFAULT 0 NOT NULL,
	`default_model` text,
	`default_effort` text,
	`created_at` text NOT NULL,
	`updated_at` text NOT NULL,
	`archived_at` text,
	CONSTRAINT "provider_accounts_auth_mode_chk" CHECK("auth_mode" IN ('subscription_cli','api_key','local_none')),
	CONSTRAINT "provider_accounts_isolation_chk" CHECK("profile_isolation" IN ('host_default','isolated_dir')),
	CONSTRAINT "provider_accounts_vault_ref_chk" CHECK(("auth_mode" = 'api_key') = ("vault_secret_ref" IS NOT NULL)),
	CONSTRAINT "provider_accounts_vault_prefix_chk" CHECK("vault_secret_ref" IS NULL OR "vault_secret_ref" GLOB 'vault:*'),
	CONSTRAINT "provider_accounts_local_isolation_chk" CHECK("provider_kind" NOT IN ('openai_compat','ollama','lmstudio') OR "auth_mode" != 'subscription_cli'),
	CONSTRAINT "provider_accounts_isolated_dir_chk" CHECK(("profile_isolation" = 'isolated_dir') = ("profile_dir" IS NOT NULL))
);
--> statement-breakpoint
ALTER TABLE `sessions` ADD `account_id` text;--> statement-breakpoint
UPDATE `sessions` SET `account_id` = 'default:' || `provider` WHERE `account_id` IS NULL;--> statement-breakpoint
ALTER TABLE `provider_bindings` ADD `account_id` text REFERENCES `provider_accounts`(`id`);--> statement-breakpoint
ALTER TABLE `usage_ledger` ADD `account_id` text;--> statement-breakpoint
UPDATE `usage_ledger` SET `account_id` = 'default:' || `provider` WHERE `account_id` IS NULL;--> statement-breakpoint
PRAGMA foreign_keys=OFF;--> statement-breakpoint
CREATE TABLE `__new_rate_limit_windows` (
	`account_id` text NOT NULL,
	`provider` text NOT NULL,
	`window_id` text NOT NULL,
	`status` text NOT NULL,
	`used_percent` real,
	`used_percent_at` text,
	`resets_at` text,
	`observed_at` text NOT NULL,
	`session_id` text,
	CONSTRAINT `rate_limit_windows_pk` PRIMARY KEY(`account_id`, `window_id`)
);
--> statement-breakpoint
INSERT INTO `__new_rate_limit_windows`(`account_id`, `provider`, `window_id`, `status`, `used_percent`, `used_percent_at`, `resets_at`, `observed_at`, `session_id`) SELECT 'default:' || `provider`, `provider`, `window_id`, `status`, `used_percent`, `used_percent_at`, `resets_at`, `observed_at`, `session_id` FROM `rate_limit_windows`;--> statement-breakpoint
DROP TABLE `rate_limit_windows`;--> statement-breakpoint
ALTER TABLE `__new_rate_limit_windows` RENAME TO `rate_limit_windows`;--> statement-breakpoint
PRAGMA foreign_keys=ON;--> statement-breakpoint
CREATE INDEX `rate_limit_windows_provider` ON `rate_limit_windows` (`provider`,`window_id`);--> statement-breakpoint
CREATE INDEX `provider_accounts_kind_priority` ON `provider_accounts` (`provider_kind`,`priority`);--> statement-breakpoint
CREATE INDEX `usage_ledger_account_ts` ON `usage_ledger` (`account_id`,`ts`);
CREATE TABLE `__new_rate_limit_windows` (
    `account_id` text NOT NULL,
    `provider` text NOT NULL,
    `auth_generation` integer NOT NULL CHECK(`auth_generation` >= 0),
    `window_id` text NOT NULL,
    `status` text NOT NULL,
    `used_percent` real,
    `used_percent_at` text,
    `resets_at` text,
    `observed_at` text NOT NULL,
    `session_id` text,
    `observation_source` text NOT NULL CHECK(`observation_source` IN ('official_cli', 'rate_limit_header', 'synthetic', 'legacy_unverified')),
    CONSTRAINT `rate_limit_windows_pk` PRIMARY KEY(`provider`, `account_id`, `auth_generation`, `window_id`)
);--> statement-breakpoint
CREATE TABLE `rate_limit_window_history` (
    `account_id` text NOT NULL,
    `provider` text NOT NULL,
    `auth_generation` integer,
    `window_id` text NOT NULL,
    `status` text NOT NULL,
    `used_percent` real,
    `used_percent_at` text,
    `resets_at` text,
    `observed_at` text NOT NULL,
    `session_id` text,
    `observation_source` text NOT NULL CHECK(`observation_source` IN ('official_cli', 'rate_limit_header', 'synthetic', 'legacy_unverified')),
    `retired_reason` text NOT NULL
);--> statement-breakpoint
INSERT INTO `rate_limit_window_history` (
    `account_id`,
    `provider`,
    `auth_generation`,
    `window_id`,
    `status`,
    `used_percent`,
    `used_percent_at`,
    `resets_at`,
    `observed_at`,
    `session_id`,
    `observation_source`,
    `retired_reason`
)
SELECT
    `account_id`,
    `provider`,
    NULL,
    `window_id`,
    `status`,
    `used_percent`,
    `used_percent_at`,
    `resets_at`,
    `observed_at`,
    `session_id`,
    'legacy_unverified',
    'migration'
FROM `rate_limit_windows`;--> statement-breakpoint
DROP TABLE `rate_limit_windows`;--> statement-breakpoint
ALTER TABLE `__new_rate_limit_windows` RENAME TO `rate_limit_windows`;--> statement-breakpoint
CREATE INDEX `rate_limit_windows_provider` ON `rate_limit_windows` (`provider`, `window_id`);--> statement-breakpoint
CREATE INDEX `rate_limit_windows_account_generation` ON `rate_limit_windows` (`account_id`, `auth_generation`);--> statement-breakpoint
CREATE INDEX `rate_limit_window_history_account` ON `rate_limit_window_history` (`account_id`, `observed_at`);--> statement-breakpoint
CREATE TABLE `provider_account_auth_epochs` (
    `account_id` text PRIMARY KEY,
    `last_generation` integer NOT NULL CHECK(`last_generation` >= 1)
);--> statement-breakpoint
INSERT INTO `provider_account_auth_epochs` (`account_id`, `last_generation`)
SELECT `id`, MAX(`auth_generation`, 1)
FROM `provider_accounts`;

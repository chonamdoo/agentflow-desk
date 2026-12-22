CREATE TABLE `direct_api_budgets` (
	`bot_id` text PRIMARY KEY CHECK(length(`bot_id`) > 0),
	`cap_micro_usd` integer NOT NULL CHECK(`cap_micro_usd` >= 0),
	`active` integer NOT NULL CHECK(`active` IN (0, 1)),
	`budget_locked` integer NOT NULL DEFAULT 0 CHECK(`budget_locked` IN (0, 1)),
	`revision` integer NOT NULL CHECK(`revision` > 0),
	`updated_at` text NOT NULL CHECK(length(`updated_at`) > 0)
) STRICT;--> statement-breakpoint
CREATE TABLE `direct_api_call_reservations` (
	`bot_id` text NOT NULL REFERENCES `direct_api_budgets`(`bot_id`) ON DELETE RESTRICT,
	`turn_id` text NOT NULL CHECK(length(`turn_id`) > 0),
	`call_index` integer NOT NULL CHECK(`call_index` >= 0),
	`runtime` text NOT NULL CHECK(`runtime` IN ('anthropic-messages', 'openai-responses', 'google-generate-content')),
	`model` text NOT NULL CHECK(length(`model`) > 0 AND lower(`model`) <> 'default'),
	`account_id` text NOT NULL CHECK(length(`account_id`) BETWEEN 1 AND 63),
	`binding_generation` integer NOT NULL CHECK(`binding_generation` > 0),
	`key_generation` integer NOT NULL CHECK(`key_generation` > 0),
	`estop_epoch` integer NOT NULL CHECK(`estop_epoch` >= 0),
	`rate_revision` integer NOT NULL CHECK(`rate_revision` > 0),
	`reserved_micro_usd` integer NOT NULL CHECK(`reserved_micro_usd` > 0),
	`actual_micro_usd` integer CHECK(`actual_micro_usd` >= 0),
	`status` text NOT NULL CHECK(`status` IN ('RESERVED', 'SETTLED', 'RELEASED', 'UNKNOWN_OUTCOME')),
	`release_reason` text CHECK(`release_reason` IS NULL OR `release_reason` = 'never_attempted'),
	`input_tokens` integer CHECK(`input_tokens` >= 0),
	`cache_read_tokens` integer CHECK(`cache_read_tokens` >= 0),
	`cache_write_tokens` integer CHECK(`cache_write_tokens` >= 0),
	`output_tokens` integer CHECK(`output_tokens` >= 0),
	`reasoning_tokens` integer CHECK(`reasoning_tokens` >= 0),
	`created_at` text NOT NULL CHECK(length(`created_at`) > 0),
	`updated_at` text NOT NULL CHECK(length(`updated_at`) > 0),
	PRIMARY KEY(`bot_id`, `turn_id`, `call_index`),
	CHECK((`status` = 'RELEASED') = (`release_reason` IS NOT NULL)),
	CHECK((`status` = 'SETTLED' OR (`status` = 'UNKNOWN_OUTCOME' AND `actual_micro_usd` IS NOT NULL)) = (`input_tokens` IS NOT NULL)),
	CHECK((`status` = 'SETTLED' OR (`status` = 'UNKNOWN_OUTCOME' AND `actual_micro_usd` IS NOT NULL)) = (`cache_read_tokens` IS NOT NULL)),
	CHECK((`status` = 'SETTLED' OR (`status` = 'UNKNOWN_OUTCOME' AND `actual_micro_usd` IS NOT NULL)) = (`cache_write_tokens` IS NOT NULL)),
	CHECK((`status` = 'SETTLED' OR (`status` = 'UNKNOWN_OUTCOME' AND `actual_micro_usd` IS NOT NULL)) = (`output_tokens` IS NOT NULL)),
	CHECK((`status` = 'SETTLED' OR (`status` = 'UNKNOWN_OUTCOME' AND `actual_micro_usd` IS NOT NULL)) = (`reasoning_tokens` IS NOT NULL)),
	CHECK(`status` IN ('SETTLED', 'UNKNOWN_OUTCOME') OR `actual_micro_usd` IS NULL),
	CHECK(`status` <> 'SETTLED' OR (`actual_micro_usd` IS NOT NULL AND `actual_micro_usd` <= `reserved_micro_usd`))
) STRICT;--> statement-breakpoint
CREATE INDEX `direct_api_call_reservations_budget_idx` ON `direct_api_call_reservations` (`bot_id`, `status`, `reserved_micro_usd`, `actual_micro_usd`);--> statement-breakpoint
CREATE INDEX `direct_api_call_reservations_boot_idx` ON `direct_api_call_reservations` (`status`) WHERE `status` = 'RESERVED';

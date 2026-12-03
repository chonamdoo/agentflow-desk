ALTER TABLE `usage_ledger` ADD COLUMN `turn_kind` text DEFAULT 'normal' NOT NULL;
--> statement-breakpoint
ALTER TABLE `usage_ledger` ADD COLUMN `api_request_count` integer DEFAULT 1 NOT NULL;
--> statement-breakpoint
ALTER TABLE `usage_ledger` ADD COLUMN `last_context_tokens` integer DEFAULT 0 NOT NULL;
--> statement-breakpoint
ALTER TABLE `usage_ledger` ADD COLUMN `cache_write_5m_tokens` integer DEFAULT 0 NOT NULL;
--> statement-breakpoint
ALTER TABLE `usage_ledger` ADD COLUMN `cache_write_1h_tokens` integer DEFAULT 0 NOT NULL;
--> statement-breakpoint
ALTER TABLE `usage_ledger` ADD COLUMN `idle_gap_ms` integer;

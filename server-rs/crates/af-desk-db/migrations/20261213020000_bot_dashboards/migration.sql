CREATE TABLE `bot_dashboards` (
	`bot_id` text PRIMARY KEY NOT NULL,
	`goal` text NOT NULL DEFAULT '',
	`milestones_json` text NOT NULL DEFAULT '[]',
	`starter_questions_json` text NOT NULL DEFAULT '[]',
	`layout_preview_json` text,
	`confirmed_layout_json` text,
	`confirmed_version` integer NOT NULL DEFAULT 0,
	`confirmed_at` integer,
	`confirmed_by` text,
	`metrics_json` text NOT NULL DEFAULT '[]',
	`metric_event_keys_json` text NOT NULL DEFAULT '[]',
	`decision_items_json` text NOT NULL DEFAULT '[]',
	`stale_after_sec` integer NOT NULL DEFAULT 900,
	`last_data_updated_at` integer,
	`deleted_at` integer,
	`revoked_at` integer,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `fk_bot_dashboards_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_dashboards_confirmed_version_chk" CHECK("confirmed_version" >= 0),
	CONSTRAINT "bot_dashboards_stale_after_chk" CHECK("stale_after_sec" >= 1)
);
--> statement-breakpoint
CREATE TABLE `bot_dashboard_confirm_receipts` (
	`bot_id` text NOT NULL,
	`request_id` text NOT NULL,
	`preview_sha256` text NOT NULL,
	`confirmed_version` integer NOT NULL,
	`confirmed_layout_json` text NOT NULL DEFAULT '{}',
	`created_at` integer NOT NULL,
	CONSTRAINT `bot_dashboard_confirm_receipts_pk` PRIMARY KEY(`bot_id`, `request_id`),
	CONSTRAINT `fk_bot_dashboard_confirm_receipts_bot_id` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_dashboard_confirm_receipts_version_chk" CHECK("confirmed_version" >= 1)
);

CREATE TABLE IF NOT EXISTS `decision_card_metrics` (
	`card_key` text PRIMARY KEY NOT NULL,
	`surface` text NOT NULL,
	`created_at` integer NOT NULL,
	`option_count` integer NOT NULL,
	`claims_total` integer NOT NULL,
	`claims_grounded` integer NOT NULL,
	`unverified_count` integer NOT NULL,
	`unverified_overflow` integer NOT NULL,
	`evidence_dropped` integer NOT NULL,
	`grounding_skipped` integer NOT NULL,
	`recommendation_state` text NOT NULL,
	`codes_json` text NOT NULL,
	`kinds_json` text NOT NULL,
	`selected_at` integer,
	`selected_index` integer,
	`selected_is_recommended` integer,
	CONSTRAINT `decision_card_metrics_surface_chk` CHECK(`surface` IN ('session', 'bot', 'room')),
	CONSTRAINT `decision_card_metrics_recommendation_chk` CHECK(`recommendation_state` IN ('none', 'kept', 'removed')),
	CONSTRAINT `decision_card_metrics_codes_chk` CHECK(json_valid(`codes_json`)),
	CONSTRAINT `decision_card_metrics_kinds_chk` CHECK(json_valid(`kinds_json`)),
	CONSTRAINT `decision_card_metrics_selected_rec_chk` CHECK(`selected_is_recommended` IS NULL OR `selected_is_recommended` IN (0, 1))
);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `idx_decision_card_metrics_surface_created` ON `decision_card_metrics` (`surface`, `created_at`);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `idx_bot_genui_blocks_conversation` ON `bot_genui_blocks` (`conversation_id`);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `items_session_position` ON `items` (`session_id`, `position`);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `p4_room_owner_cards_room_idx` ON `p4_room_owner_cards` (`room_id`);

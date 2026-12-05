CREATE TABLE `bot_route_steps` (
	`bot_id` text NOT NULL,
	`routine_key` text DEFAULT '' NOT NULL,
	`seq` integer NOT NULL,
	`step_key` text NOT NULL,
	`slot` text NOT NULL,
	`binding_id` text NOT NULL,
	`required_caps_json` text DEFAULT '[]' NOT NULL,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `bot_route_steps_pk` PRIMARY KEY(`bot_id`, `routine_key`, `seq`),
	CONSTRAINT `fk_bot_route_steps_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `fk_bot_route_steps_binding_id_provider_bindings_binding_id_fk` FOREIGN KEY (`binding_id`) REFERENCES `provider_bindings`(`binding_id`),
	CONSTRAINT "bot_route_steps_seq_chk" CHECK("seq" >= 1),
	CONSTRAINT "bot_route_steps_step_key_chk" CHECK(length(trim("step_key")) > 0),
	CONSTRAINT "bot_route_steps_slot_chk" CHECK("slot" IN ('bot_turn','bot_draft','bot_polish')),
	CONSTRAINT "bot_route_steps_required_caps_json_chk" CHECK(json_valid("required_caps_json"))
);
--> statement-breakpoint
CREATE INDEX `idx_bot_route_steps_binding` ON `bot_route_steps` (`binding_id`);
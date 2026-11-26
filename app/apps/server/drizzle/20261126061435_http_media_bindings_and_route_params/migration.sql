ALTER TABLE `provider_bindings` ADD `adapter` text;--> statement-breakpoint
ALTER TABLE `bot_route_steps` ADD `params_json` text DEFAULT '{}' NOT NULL;--> statement-breakpoint
PRAGMA foreign_keys=OFF;--> statement-breakpoint
CREATE TABLE `__new_provider_bindings` (
	`binding_id` text PRIMARY KEY,
	`harness` text NOT NULL,
	`model` text NOT NULL,
	`auth_mode` text NOT NULL,
	`vault_ref` text,
	`endpoint` text,
	`adapter` text,
	CONSTRAINT "provider_bindings_harness_chk" CHECK("harness" IN ('claude-code','codex','agy','gemini','grok','ollama','lmstudio','acp','openai-compat','http-media')),
	CONSTRAINT "provider_bindings_auth_mode_chk" CHECK("auth_mode" IN ('host_cli_login','vault_ref','none')),
	CONSTRAINT "provider_bindings_http_auth_mode_chk" CHECK("harness" NOT IN ('openai-compat','http-media') OR "auth_mode" != 'host_cli_login'),
	CONSTRAINT "provider_bindings_vault_ref_mode_chk" CHECK(("auth_mode" = 'vault_ref') = ("vault_ref" IS NOT NULL)),
	CONSTRAINT "provider_bindings_vault_ref_prefix_chk" CHECK("vault_ref" IS NULL OR "vault_ref" GLOB 'vault:*'),
	CONSTRAINT "provider_bindings_endpoint_harness_chk" CHECK("endpoint" IS NULL OR "harness" IN ('ollama','lmstudio','acp','openai-compat','http-media')),
	CONSTRAINT "provider_bindings_endpoint_required_chk" CHECK("harness" NOT IN ('openai-compat','http-media') OR "endpoint" IS NOT NULL),
	CONSTRAINT "provider_bindings_endpoint_url_chk" CHECK("endpoint" IS NULL OR (("endpoint" LIKE 'http:' || char(47) || char(47) || '%' OR "endpoint" LIKE 'https:' || char(47) || char(47) || '%') AND instr("endpoint", '@') = 0 AND instr("endpoint", '?') = 0 AND instr("endpoint", '#') = 0)),
	CONSTRAINT "provider_bindings_adapter_harness_chk" CHECK(("harness" = 'http-media') = ("adapter" IS NOT NULL)),
	CONSTRAINT "provider_bindings_adapter_slug_chk" CHECK("adapter" IS NULL OR (length("adapter") BETWEEN 1 AND 63 AND substr("adapter", 1, 1) GLOB '[a-z0-9]' AND "adapter" NOT GLOB '*[^a-z0-9-]*'))
);
--> statement-breakpoint
INSERT INTO `__new_provider_bindings`(`binding_id`, `harness`, `model`, `auth_mode`, `vault_ref`, `endpoint`) SELECT `binding_id`, `harness`, `model`, `auth_mode`, `vault_ref`, `endpoint` FROM `provider_bindings`;--> statement-breakpoint
DROP TABLE `provider_bindings`;--> statement-breakpoint
ALTER TABLE `__new_provider_bindings` RENAME TO `provider_bindings`;--> statement-breakpoint
PRAGMA foreign_keys=ON;--> statement-breakpoint
PRAGMA foreign_keys=OFF;--> statement-breakpoint
CREATE TABLE `__new_bot_route_steps` (
	`bot_id` text NOT NULL,
	`routine_key` text DEFAULT '' NOT NULL,
	`seq` integer NOT NULL,
	`step_key` text NOT NULL,
	`slot` text NOT NULL,
	`binding_id` text NOT NULL,
	`required_caps_json` text DEFAULT '[]' NOT NULL,
	`params_json` text DEFAULT '{}' NOT NULL,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `bot_route_steps_pk` PRIMARY KEY(`bot_id`, `routine_key`, `seq`),
	CONSTRAINT `fk_bot_route_steps_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `fk_bot_route_steps_binding_id_provider_bindings_binding_id_fk` FOREIGN KEY (`binding_id`) REFERENCES `provider_bindings`(`binding_id`),
	CONSTRAINT "bot_route_steps_seq_chk" CHECK("seq" >= 1),
	CONSTRAINT "bot_route_steps_step_key_chk" CHECK(length(trim("step_key")) > 0),
	CONSTRAINT "bot_route_steps_slot_chk" CHECK("slot" IN ('bot_turn','bot_draft','bot_polish','bot_media')),
	CONSTRAINT "bot_route_steps_required_caps_json_chk" CHECK(json_valid("required_caps_json")),
	CONSTRAINT "bot_route_steps_params_json_chk" CHECK(json_valid("params_json"))
);
--> statement-breakpoint
INSERT INTO `__new_bot_route_steps`(`bot_id`, `routine_key`, `seq`, `step_key`, `slot`, `binding_id`, `required_caps_json`, `created_at`, `updated_at`) SELECT `bot_id`, `routine_key`, `seq`, `step_key`, `slot`, `binding_id`, `required_caps_json`, `created_at`, `updated_at` FROM `bot_route_steps`;--> statement-breakpoint
DROP TABLE `bot_route_steps`;--> statement-breakpoint
ALTER TABLE `__new_bot_route_steps` RENAME TO `bot_route_steps`;--> statement-breakpoint
PRAGMA foreign_keys=ON;--> statement-breakpoint
CREATE INDEX `idx_bot_route_steps_binding` ON `bot_route_steps` (`binding_id`);
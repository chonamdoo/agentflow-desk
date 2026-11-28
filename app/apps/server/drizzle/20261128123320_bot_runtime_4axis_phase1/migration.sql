CREATE TABLE `bot_memory_tombstones` (
	`bot_id` text NOT NULL,
	`note_id` text NOT NULL,
	`rev` integer NOT NULL,
	`forgotten_at` integer NOT NULL,
	CONSTRAINT `bot_memory_tombstones_pk` PRIMARY KEY(`bot_id`, `note_id`),
	CONSTRAINT `fk_bot_memory_tombstones_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_memory_tombstones_rev_chk" CHECK("rev" >= 1),
	CONSTRAINT "bot_memory_tombstones_forgotten_at_chk" CHECK("forgotten_at" >= 0)
);
--> statement-breakpoint
CREATE TABLE `bot_skill_promotion_sources` (
	`staging_id` text NOT NULL,
	`step_id` text NOT NULL,
	CONSTRAINT `bot_skill_promotion_sources_pk` PRIMARY KEY(`staging_id`, `step_id`),
	CONSTRAINT `fk_bot_skill_promotion_sources_staging_id_bot_skill_staging_staging_id_fk` FOREIGN KEY (`staging_id`) REFERENCES `bot_skill_staging`(`staging_id`),
	CONSTRAINT `fk_bot_skill_promotion_sources_step_id_bot_run_steps_step_id_fk` FOREIGN KEY (`step_id`) REFERENCES `bot_run_steps`(`step_id`)
);
--> statement-breakpoint
CREATE TABLE `bot_tool_intents` (
	`call_id` text PRIMARY KEY,
	`bot_id` text NOT NULL,
	`turn_key` text NOT NULL,
	`slot` integer NOT NULL,
	`step_id` text UNIQUE,
	`tool_name` text NOT NULL,
	`action_class` text NOT NULL,
	`route` text NOT NULL,
	`schema_sha256` text NOT NULL,
	`payload_sha256` text NOT NULL,
	`policy_epoch` integer NOT NULL,
	`binding_generation` integer NOT NULL,
	`created_at` integer NOT NULL,
	CONSTRAINT `fk_bot_tool_intents_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `fk_bot_tool_intents_step_id_bot_run_steps_step_id_fk` FOREIGN KEY (`step_id`) REFERENCES `bot_run_steps`(`step_id`),
	CONSTRAINT `bot_tool_intents_bot_turn_slot_uniq` UNIQUE(`bot_id`,`turn_key`,`slot`),
	CONSTRAINT "bot_tool_intents_slot_chk" CHECK("slot" >= 0),
	CONSTRAINT "bot_tool_intents_action_class_chk" CHECK("action_class" IN ('read_local','read_remote_verified','read_remote','draft_local','write_scoped','write_external','send','financial','destructive','bot_contact','credential_fill','af_delegate')),
	CONSTRAINT "bot_tool_intents_route_chk" CHECK("route" IN ('host','mcp_native','local_shim','af_delegate')),
	CONSTRAINT "bot_tool_intents_schema_sha_chk" CHECK(length("schema_sha256") = 64 AND "schema_sha256" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "bot_tool_intents_payload_sha_chk" CHECK(length("payload_sha256") = 64 AND "payload_sha256" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "bot_tool_intents_epoch_chk" CHECK("policy_epoch" >= 1),
	CONSTRAINT "bot_tool_intents_binding_gen_chk" CHECK("binding_generation" >= 1),
	CONSTRAINT "bot_tool_intents_side_effect_step_chk" CHECK("action_class" NOT IN ('write_scoped','write_external','send','financial','destructive','bot_contact','credential_fill','af_delegate') OR "step_id" IS NOT NULL),
	CONSTRAINT "bot_tool_intents_created_at_chk" CHECK("created_at" >= 0)
);
--> statement-breakpoint
CREATE TABLE `bot_tool_receipts` (
	`call_id` text PRIMARY KEY,
	`outcome` text NOT NULL,
	`result_sha256` text NOT NULL,
	`result_ref` text,
	`external_effect_ref` text,
	`recorded_at` integer NOT NULL,
	CONSTRAINT `fk_bot_tool_receipts_call_id_bot_tool_intents_call_id_fk` FOREIGN KEY (`call_id`) REFERENCES `bot_tool_intents`(`call_id`),
	CONSTRAINT "bot_tool_receipts_outcome_chk" CHECK("outcome" IN ('succeeded','denied','failed')),
	CONSTRAINT "bot_tool_receipts_result_sha_chk" CHECK(length("result_sha256") = 64 AND "result_sha256" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "bot_tool_receipts_recorded_at_chk" CHECK("recorded_at" >= 0)
);
--> statement-breakpoint
CREATE TABLE `bot_turn_contexts` (
	`bot_id` text NOT NULL,
	`turn_key` text NOT NULL,
	`attempt` integer NOT NULL,
	`binding_generation` integer NOT NULL,
	`memory_generation` integer NOT NULL,
	`policy_epoch` integer NOT NULL,
	`memory_pack_sha256` text NOT NULL,
	`rendered_sha256` text NOT NULL,
	`toolset_sha256` text NOT NULL,
	`skillset_sha256` text NOT NULL,
	`counter_revision` integer NOT NULL,
	`input_token_bound` integer NOT NULL,
	CONSTRAINT `bot_turn_contexts_pk` PRIMARY KEY(`bot_id`, `turn_key`, `attempt`),
	CONSTRAINT `fk_bot_turn_contexts_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_turn_contexts_attempt_chk" CHECK("attempt" >= 1),
	CONSTRAINT "bot_turn_contexts_binding_gen_chk" CHECK("binding_generation" >= 1),
	CONSTRAINT "bot_turn_contexts_memory_gen_chk" CHECK("memory_generation" >= 1),
	CONSTRAINT "bot_turn_contexts_policy_epoch_chk" CHECK("policy_epoch" >= 1),
	CONSTRAINT "bot_turn_contexts_memory_pack_sha_chk" CHECK(length("memory_pack_sha256") = 64 AND "memory_pack_sha256" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "bot_turn_contexts_rendered_sha_chk" CHECK(length("rendered_sha256") = 64 AND "rendered_sha256" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "bot_turn_contexts_toolset_sha_chk" CHECK(length("toolset_sha256") = 64 AND "toolset_sha256" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "bot_turn_contexts_skillset_sha_chk" CHECK(length("skillset_sha256") = 64 AND "skillset_sha256" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "bot_turn_contexts_counter_rev_chk" CHECK("counter_revision" >= 0),
	CONSTRAINT "bot_turn_contexts_token_bound_chk" CHECK("input_token_bound" >= 0)
);
--> statement-breakpoint
ALTER TABLE `bots` ADD `binding_generation` integer DEFAULT 1 NOT NULL;--> statement-breakpoint
ALTER TABLE `bots` ADD `memory_generation` integer DEFAULT 1 NOT NULL;--> statement-breakpoint
ALTER TABLE `bots` ADD `memory_token_cap` integer;--> statement-breakpoint
ALTER TABLE `p4_bot_memory_notes` ADD `rev` integer DEFAULT 1 NOT NULL;--> statement-breakpoint
ALTER TABLE `p4_bot_memory_notes` ADD `scope_ref` text;--> statement-breakpoint
PRAGMA foreign_keys=OFF;--> statement-breakpoint
CREATE TABLE `__new_bots` (
	`bot_id` text PRIMARY KEY,
	`slug` text NOT NULL UNIQUE,
	`display_name` text NOT NULL,
	`kind` text NOT NULL,
	`role` text NOT NULL,
	`soul_sha256` text NOT NULL,
	`autonomy_level` integer DEFAULT 0 NOT NULL,
	`exec_tier` integer DEFAULT 1 NOT NULL,
	`binding_id` text,
	`policy_epoch` integer DEFAULT 1 NOT NULL,
	`state` text DEFAULT 'active' NOT NULL,
	`parent_bot_id` text,
	`expires_at` integer,
	`exec_host_id` text,
	`origin_template_id` text,
	`avatar_seed` text,
	`binding_generation` integer DEFAULT 1 NOT NULL,
	`memory_generation` integer DEFAULT 1 NOT NULL,
	`memory_token_cap` integer,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `fk_bots_binding_id_provider_bindings_binding_id_fk` FOREIGN KEY (`binding_id`) REFERENCES `provider_bindings`(`binding_id`),
	CONSTRAINT `fk_bots_parent_bot_id_bots_bot_id_fk` FOREIGN KEY (`parent_bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bots_kind_chk" CHECK("kind" IN ('primary','specialist','ephemeral')),
	CONSTRAINT "bots_soul_sha_chk" CHECK(length("soul_sha256") = 64 AND "soul_sha256" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "bots_autonomy_chk" CHECK("autonomy_level" BETWEEN 0 AND 3),
	CONSTRAINT "bots_exec_tier_chk" CHECK("exec_tier" IN (1, 2)),
	CONSTRAINT "bots_policy_epoch_chk" CHECK("policy_epoch" >= 1),
	CONSTRAINT "bots_binding_gen_chk" CHECK("binding_generation" >= 1),
	CONSTRAINT "bots_memory_gen_chk" CHECK("memory_generation" >= 1),
	CONSTRAINT "bots_memory_token_cap_chk" CHECK("memory_token_cap" IS NULL OR "memory_token_cap" >= 0),
	CONSTRAINT "bots_state_chk" CHECK("state" IN ('active','paused','estopped','archived')),
	CONSTRAINT "bots_ephemeral_chk" CHECK(("kind" = 'ephemeral') = ("parent_bot_id" IS NOT NULL AND "expires_at" IS NOT NULL))
);
--> statement-breakpoint
INSERT INTO `__new_bots`(`bot_id`, `slug`, `display_name`, `kind`, `role`, `soul_sha256`, `autonomy_level`, `exec_tier`, `binding_id`, `policy_epoch`, `state`, `parent_bot_id`, `expires_at`, `exec_host_id`, `origin_template_id`, `avatar_seed`, `created_at`, `updated_at`) SELECT `bot_id`, `slug`, `display_name`, `kind`, `role`, `soul_sha256`, `autonomy_level`, `exec_tier`, `binding_id`, `policy_epoch`, `state`, `parent_bot_id`, `expires_at`, `exec_host_id`, `origin_template_id`, `avatar_seed`, `created_at`, `updated_at` FROM `bots`;--> statement-breakpoint
DROP TABLE `bots`;--> statement-breakpoint
ALTER TABLE `__new_bots` RENAME TO `bots`;--> statement-breakpoint
PRAGMA foreign_keys=ON;--> statement-breakpoint
PRAGMA foreign_keys=OFF;--> statement-breakpoint
CREATE TABLE `__new_p4_bot_memory_notes` (
	`bot_id` text NOT NULL,
	`note_id` text NOT NULL,
	`rev` integer DEFAULT 1 NOT NULL,
	`title` text NOT NULL,
	`body` text NOT NULL,
	`body_sha256` text NOT NULL,
	`provenance` text NOT NULL,
	`status` text NOT NULL,
	`source_run_id` text,
	`source_taint` integer NOT NULL,
	`source_ref` text,
	`scope_ref` text,
	`pinned` integer NOT NULL,
	`priority` integer NOT NULL,
	`expires_at` integer,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	`expiry_notice_emitted` integer NOT NULL,
	CONSTRAINT `p4_bot_memory_notes_pk` PRIMARY KEY(`bot_id`, `note_id`),
	CONSTRAINT `fk_p4_bot_memory_notes_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "p4_mem_notes_rev_chk" CHECK("rev" >= 1),
	CONSTRAINT "p4_mem_notes_source_taint_chk" CHECK("source_taint" IN (0, 1)),
	CONSTRAINT "p4_mem_notes_quarantined_ref_chk" CHECK("status" != 'quarantined' OR "source_ref" IS NOT NULL),
	CONSTRAINT "p4_mem_notes_bot_proposed_active_chk" CHECK(NOT ("provenance" = 'bot_proposed' AND "status" = 'active')),
	CONSTRAINT "p4_mem_notes_verified_exp_chk" CHECK("provenance" != 'verified' OR "expires_at" IS NOT NULL)
);
--> statement-breakpoint
INSERT INTO `__new_p4_bot_memory_notes`(`bot_id`, `note_id`, `title`, `body`, `body_sha256`, `provenance`, `status`, `source_run_id`, `source_taint`, `source_ref`, `pinned`, `priority`, `expires_at`, `created_at`, `updated_at`, `expiry_notice_emitted`) SELECT `bot_id`, `note_id`, `title`, `body`, `body_sha256`, `provenance`, `status`, `source_run_id`, `source_taint`, `source_ref`, `pinned`, `priority`, `expires_at`, `created_at`, `updated_at`, `expiry_notice_emitted` FROM `p4_bot_memory_notes`;--> statement-breakpoint
DROP TABLE `p4_bot_memory_notes`;--> statement-breakpoint
ALTER TABLE `__new_p4_bot_memory_notes` RENAME TO `p4_bot_memory_notes`;--> statement-breakpoint
PRAGMA foreign_keys=ON;--> statement-breakpoint
PRAGMA foreign_keys=OFF;--> statement-breakpoint
CREATE TABLE `__new_provider_bindings` (
	`binding_id` text PRIMARY KEY,
	`harness` text NOT NULL,
	`model` text NOT NULL,
	`auth_mode` text NOT NULL,
	`vault_ref` text,
	`endpoint` text,
	`adapter` text,
	`account_id` text,
	CONSTRAINT `fk_provider_bindings_account_id_provider_accounts_id_fk` FOREIGN KEY (`account_id`) REFERENCES `provider_accounts`(`id`),
	CONSTRAINT "provider_bindings_harness_chk" CHECK("harness" IN ('claude-code','codex','agy','opencode','gemini','grok','ollama','lmstudio','acp','openai-compat','http-media')),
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
INSERT INTO `__new_provider_bindings`(`binding_id`, `harness`, `model`, `auth_mode`, `vault_ref`, `endpoint`, `adapter`, `account_id`) SELECT `binding_id`, `harness`, `model`, `auth_mode`, `vault_ref`, `endpoint`, `adapter`, `account_id` FROM `provider_bindings`;--> statement-breakpoint
DROP TABLE `provider_bindings`;--> statement-breakpoint
ALTER TABLE `__new_provider_bindings` RENAME TO `provider_bindings`;--> statement-breakpoint
PRAGMA foreign_keys=ON;--> statement-breakpoint
CREATE UNIQUE INDEX `bots_one_primary` ON `bots` (`kind`) WHERE "bots"."kind" = 'primary' AND "bots"."state" != 'archived';--> statement-breakpoint
CREATE INDEX `p4_mem_notes_pack_idx` ON `p4_bot_memory_notes` (`bot_id`,`status`,`provenance`);--> statement-breakpoint
CREATE INDEX `p4_mem_notes_expiry_idx` ON `p4_bot_memory_notes` (`expires_at`,`bot_id`) WHERE "p4_bot_memory_notes"."status" = 'active' AND "p4_bot_memory_notes"."expires_at" IS NOT NULL;
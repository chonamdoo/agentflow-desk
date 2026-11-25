CREATE TABLE `bot_exec_hosts` (
	`host_id` text PRIMARY KEY,
	`kind` text NOT NULL,
	`label` text NOT NULL,
	`address` text,
	`state` text NOT NULL,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT "bot_exec_hosts_kind_chk" CHECK("kind" IN ('local', 'ssh', 'remote_agentflow')),
	CONSTRAINT "bot_exec_hosts_state_chk" CHECK("state" IN ('ready', 'server_required', 'unreachable'))
);
--> statement-breakpoint
CREATE TABLE `bot_mcp_file_hosts` (
	`bot_id` text NOT NULL,
	`host` text NOT NULL,
	`created_at` integer NOT NULL,
	CONSTRAINT `bot_mcp_file_hosts_pk` PRIMARY KEY(`bot_id`, `host`),
	CONSTRAINT `fk_bot_mcp_file_hosts_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`)
);
--> statement-breakpoint
CREATE TABLE `bot_mcp_tasks` (
	`server_id` text NOT NULL,
	`task_id` text NOT NULL,
	`bot_id` text NOT NULL,
	`run_id` text NOT NULL,
	`step_id` text NOT NULL,
	`tool_name` text NOT NULL,
	`route_mode` text NOT NULL,
	`shim_id` text,
	`protocol_version` text NOT NULL,
	`status` text NOT NULL,
	`status_message` text,
	`ttl_ms` integer,
	`remote_poll_interval_ms` integer,
	`effective_poll_interval_ms` integer NOT NULL,
	`next_poll_at` integer NOT NULL,
	`expires_at` integer,
	`input_requests_json` text,
	`needs_you_card_id` text,
	`send_intent_id` text,
	`send_intent_state` text,
	`send_intent_payload_sha256` text,
	`send_intent_input_key` text,
	`stop_requested_at` integer,
	`remote_stop_confirmed_at` integer,
	`result_sha256` text,
	`result_is_error` integer DEFAULT 0 NOT NULL,
	`error_json` text,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	`terminal_at` integer,
	CONSTRAINT `bot_mcp_tasks_pk` PRIMARY KEY(`server_id`, `task_id`),
	CONSTRAINT `fk_bot_mcp_tasks_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `fk_bot_mcp_tasks_run_id_bot_runs_run_id_fk` FOREIGN KEY (`run_id`) REFERENCES `bot_runs`(`run_id`),
	CONSTRAINT "bot_mcp_tasks_route_mode_chk" CHECK("route_mode" IN ('native', 'shim')),
	CONSTRAINT "bot_mcp_tasks_protocol_version_chk" CHECK("protocol_version" IN ('2025-11-25', '2026-07-28')),
	CONSTRAINT "bot_mcp_tasks_status_chk" CHECK("status" IN ('working', 'input_required', 'completed', 'failed', 'stopped')),
	CONSTRAINT "bot_mcp_tasks_ttl_ms_chk" CHECK("ttl_ms" IS NULL OR "ttl_ms" > 0),
	CONSTRAINT "bot_mcp_tasks_remote_poll_chk" CHECK("remote_poll_interval_ms" IS NULL OR "remote_poll_interval_ms" >= 0),
	CONSTRAINT "bot_mcp_tasks_effective_poll_chk" CHECK("effective_poll_interval_ms" >= 250),
	CONSTRAINT "bot_mcp_tasks_input_requests_json_chk" CHECK("input_requests_json" IS NULL OR json_valid("input_requests_json")),
	CONSTRAINT "bot_mcp_tasks_send_intent_state_chk" CHECK("send_intent_state" IS NULL OR "send_intent_state" IN ('pending', 'sent', 'acked', 'reconcile_required')),
	CONSTRAINT "bot_mcp_tasks_result_sha_chk" CHECK("result_sha256" IS NULL OR (length("result_sha256") = 64 AND "result_sha256" NOT GLOB '*[^0-9a-f]*')),
	CONSTRAINT "bot_mcp_tasks_result_is_error_chk" CHECK("result_is_error" IN (0, 1)),
	CONSTRAINT "bot_mcp_tasks_error_json_chk" CHECK("error_json" IS NULL OR json_valid("error_json")),
	CONSTRAINT "bot_mcp_tasks_terminal_chk" CHECK(("status" IN ('completed', 'failed', 'stopped')) = ("terminal_at" IS NOT NULL))
);
--> statement-breakpoint
CREATE TABLE `bot_skill_staging` (
	`staging_id` text PRIMARY KEY,
	`bot_id` text NOT NULL,
	`server_id` text NOT NULL,
	`skill_uri` text NOT NULL,
	`manifest_sha256` text NOT NULL,
	`tree_sha256` text NOT NULL,
	`is_dynamic` integer DEFAULT 0 NOT NULL,
	`route_mode` text,
	`shim_id` text,
	`run_id` text,
	`approval_id` text,
	`files_json` text NOT NULL,
	`status` text NOT NULL,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `fk_bot_skill_staging_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `bot_skill_staging_bot_server_uri_tree_uniq` UNIQUE(`bot_id`,`server_id`,`skill_uri`,`tree_sha256`),
	CONSTRAINT "bot_skill_staging_dynamic_chk" CHECK("is_dynamic" IN (0, 1)),
	CONSTRAINT "bot_skill_staging_route_mode_chk" CHECK("route_mode" IS NULL OR "route_mode" IN ('native', 'shim')),
	CONSTRAINT "bot_skill_staging_files_json_chk" CHECK(json_valid("files_json")),
	CONSTRAINT "bot_skill_staging_status_chk" CHECK("status" IN ('staged', 'verified', 'rejected', 'promoted'))
);
--> statement-breakpoint
CREATE TABLE `bot_verification_receipts` (
	`receipt_id` text PRIMARY KEY,
	`bot_id` text NOT NULL,
	`run_id` text NOT NULL,
	`deliverable_id` text,
	`git_sha` text NOT NULL,
	`verified_scope_json` text NOT NULL,
	`unverified_scope_json` text NOT NULL,
	`created_at` integer NOT NULL,
	CONSTRAINT `fk_bot_verification_receipts_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `fk_bot_verification_receipts_run_id_bot_runs_run_id_fk` FOREIGN KEY (`run_id`) REFERENCES `bot_runs`(`run_id`),
	CONSTRAINT `fk_bot_verification_receipts_deliverable_id_bot_deliverables_deliverable_id_fk` FOREIGN KEY (`deliverable_id`) REFERENCES `bot_deliverables`(`deliverable_id`),
	CONSTRAINT "bot_verification_receipts_git_sha_chk" CHECK(length("git_sha") BETWEEN 7 AND 40 AND "git_sha" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "bot_verification_receipts_verified_json_chk" CHECK(json_valid("verified_scope_json")),
	CONSTRAINT "bot_verification_receipts_unverified_json_chk" CHECK(json_valid("unverified_scope_json"))
);
--> statement-breakpoint
CREATE TABLE `p45_install_intent_raw` (
	`intent_id` text PRIMARY KEY,
	`policy_epoch` integer NOT NULL,
	`pack_version` integer,
	`raw_files_json` text NOT NULL,
	CONSTRAINT `fk_p45_install_intent_raw_intent_id_p45_install_intents_intent_id_fk` FOREIGN KEY (`intent_id`) REFERENCES `p45_install_intents`(`intent_id`) ON DELETE CASCADE,
	CONSTRAINT "p45_install_intent_raw_policy_epoch_chk" CHECK("policy_epoch" >= 1),
	CONSTRAINT "p45_install_intent_raw_pack_version_chk" CHECK("pack_version" IS NULL OR "pack_version" >= 1),
	CONSTRAINT "p45_install_intent_raw_files_json_chk" CHECK(json_valid("raw_files_json"))
);
--> statement-breakpoint
CREATE TABLE `shim_firings` (
	`shim_id` text NOT NULL,
	`bucket_day` text NOT NULL,
	`capability` text NOT NULL,
	`category` text NOT NULL,
	`evaluations` integer DEFAULT 0 NOT NULL,
	`bypassed` integer DEFAULT 0 NOT NULL,
	`firings` integer DEFAULT 0 NOT NULL,
	`bucket_complete` integer DEFAULT 0 NOT NULL,
	`last_fired_at` integer,
	CONSTRAINT `shim_firings_pk` PRIMARY KEY(`shim_id`, `bucket_day`),
	CONSTRAINT "shim_firings_category_chk" CHECK("category" IN ('mcp_shim', 'prompt_shim', 'provider_quirk', 'polyfill')),
	CONSTRAINT "shim_firings_evaluations_chk" CHECK("evaluations" >= 0),
	CONSTRAINT "shim_firings_bypassed_chk" CHECK("bypassed" >= 0),
	CONSTRAINT "shim_firings_firings_chk" CHECK("firings" >= 0),
	CONSTRAINT "shim_firings_bucket_complete_chk" CHECK("bucket_complete" IN (0, 1))
);
--> statement-breakpoint
ALTER TABLE `bots` ADD `exec_host_id` text;--> statement-breakpoint
ALTER TABLE `bots` ADD `origin_template_id` text;--> statement-breakpoint
ALTER TABLE `bots` ADD `avatar_seed` text;--> statement-breakpoint
ALTER TABLE `trigger_routine_state` ADD `bot_id` text;--> statement-breakpoint
CREATE INDEX `idx_trigger_routine_state_bot_routine` ON `trigger_routine_state` (`bot_id`,`routine_id`);--> statement-breakpoint
CREATE INDEX `idx_bot_mcp_tasks_poll` ON `bot_mcp_tasks` (`status`,`next_poll_at`);--> statement-breakpoint
CREATE INDEX `idx_bot_mcp_tasks_run` ON `bot_mcp_tasks` (`run_id`,`status`);--> statement-breakpoint
CREATE INDEX `idx_bot_verification_receipts_bot_run` ON `bot_verification_receipts` (`bot_id`,`run_id`,`created_at`);
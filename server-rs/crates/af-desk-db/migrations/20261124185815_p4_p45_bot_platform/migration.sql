CREATE TABLE `action_ticket_approvals` (
	`approval_id` text PRIMARY KEY,
	`card_id` text NOT NULL,
	`bot_id` text NOT NULL,
	`payload_sha256` text NOT NULL,
	`policy_epoch` integer NOT NULL,
	`risk_class` text NOT NULL,
	`status` text NOT NULL,
	CONSTRAINT "action_ticket_approvals_status_chk" CHECK("status" IN ('pending','consumed','void'))
);
--> statement-breakpoint
CREATE TABLE `action_ticket_bot_epochs` (
	`bot_id` text PRIMARY KEY,
	`policy_epoch` integer NOT NULL,
	CONSTRAINT "action_ticket_bot_epochs_chk" CHECK("policy_epoch" >= 1)
);
--> statement-breakpoint
CREATE TABLE `action_tickets` (
	`ticket_id` text PRIMARY KEY,
	`card_id` text NOT NULL,
	`approval_id` text NOT NULL,
	`action` text NOT NULL,
	`payload_sha256` text NOT NULL,
	`bot_id` text NOT NULL,
	`policy_epoch` integer NOT NULL,
	`channel` text NOT NULL,
	`device_binding` text NOT NULL,
	`exp` integer NOT NULL,
	`nonce` text NOT NULL UNIQUE,
	`mac` text NOT NULL,
	`status` text NOT NULL,
	`consumed_at` integer,
	CONSTRAINT "action_tickets_status_chk" CHECK("status" IN ('pending','consumed','void'))
);
--> statement-breakpoint
CREATE TABLE `af_delegation_approvals` (
	`approval_id` text PRIMARY KEY,
	`bot_id` text NOT NULL,
	`repo_id` text NOT NULL,
	`task_sha256` text NOT NULL,
	`expires_at` integer,
	`consumed_at` integer
);
--> statement-breakpoint
CREATE TABLE `af_delegation_failed_tasks` (
	`repeat_key` text PRIMARY KEY
);
--> statement-breakpoint
CREATE TABLE `af_delegations` (
	`delegation_id` text PRIMARY KEY,
	`request_id` text NOT NULL UNIQUE,
	`bot_id` text NOT NULL,
	`run_id` text NOT NULL,
	`step_id` text NOT NULL,
	`repo_id` text NOT NULL,
	`task_sha256` text NOT NULL,
	`repeat_failed_task_key` text NOT NULL,
	`taint` integer NOT NULL,
	`af_run_id` text,
	`status` text NOT NULL,
	`observed_at` integer,
	`run_done_event_sha256` text,
	`tamper_verdict_sha256` text,
	`receipt_json` text,
	CONSTRAINT `af_delegations_run_step_uniq` UNIQUE(`run_id`,`step_id`),
	CONSTRAINT "af_delegations_taint_chk" CHECK("taint" IN (0, 1))
);
--> statement-breakpoint
CREATE TABLE `bot_approvals` (
	`approval_id` text PRIMARY KEY,
	`bot_id` text NOT NULL,
	`run_id` text NOT NULL,
	`action_id` text NOT NULL,
	`action_class` text NOT NULL,
	`reversible` integer DEFAULT 0 NOT NULL,
	`tainted` integer DEFAULT 1 NOT NULL,
	`payload_sha256` text NOT NULL,
	`policy_epoch` integer NOT NULL,
	`status` text NOT NULL,
	`created_at` integer NOT NULL,
	`expires_at` integer NOT NULL,
	`approved_at` integer,
	`consumed_at` integer,
	`approved_by` text,
	`channel` text,
	CONSTRAINT `fk_bot_approvals_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_approvals_action_class_chk" CHECK("action_class" IN ('read_local','read_remote_verified','read_remote','draft_local','write_scoped','write_external','send','financial','destructive','bot_contact','credential_fill','af_delegate','deliverable_signoff','resume_run')),
	CONSTRAINT "bot_approvals_rev_chk" CHECK("reversible" IN (0, 1)),
	CONSTRAINT "bot_approvals_tainted_chk" CHECK("tainted" IN (0, 1)),
	CONSTRAINT "bot_approvals_payload_sha_chk" CHECK(length("payload_sha256") = 64 AND "payload_sha256" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "bot_approvals_epoch_chk" CHECK("policy_epoch" >= 1),
	CONSTRAINT "bot_approvals_status_chk" CHECK("status" IN ('pending','approved','denied','consumed','expired','void')),
	CONSTRAINT "bot_approvals_exp_chk" CHECK("expires_at" > "created_at"),
	CONSTRAINT "bot_approvals_consumed_chk" CHECK(("status" = 'consumed') = ("consumed_at" IS NOT NULL))
);
--> statement-breakpoint
CREATE TABLE `bot_capabilities` (
	`bot_id` text NOT NULL,
	`capability` text NOT NULL,
	`scope_json` text NOT NULL,
	CONSTRAINT `bot_capabilities_pk` PRIMARY KEY(`bot_id`, `capability`),
	CONSTRAINT `fk_bot_capabilities_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_capabilities_scope_json_chk" CHECK(json_valid("scope_json"))
);
--> statement-breakpoint
CREATE TABLE `bot_connections` (
	`bot_id` text NOT NULL,
	`connector_id` text NOT NULL,
	`tool_manifest_sha256` text NOT NULL,
	`verified_read_only` integer DEFAULT 0 NOT NULL,
	`vault_ref` text,
	CONSTRAINT `bot_connections_pk` PRIMARY KEY(`bot_id`, `connector_id`),
	CONSTRAINT `fk_bot_connections_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_connections_manifest_sha_chk" CHECK(length("tool_manifest_sha256") = 64 AND "tool_manifest_sha256" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "bot_connections_ro_chk" CHECK("verified_read_only" IN (0, 1)),
	CONSTRAINT "bot_connections_vault_ref_chk" CHECK("vault_ref" IS NULL OR "vault_ref" GLOB 'vault:*')
);
--> statement-breakpoint
CREATE TABLE `bot_deliverables` (
	`deliverable_id` text PRIMARY KEY,
	`run_id` text NOT NULL,
	`bot_id` text NOT NULL,
	`step_id` text,
	`issuer` text DEFAULT 'bot' NOT NULL,
	`type` text NOT NULL,
	`artifact_sha256` text NOT NULL,
	`bytes` integer NOT NULL,
	`vault_ref` text NOT NULL,
	`receipt_state` text NOT NULL,
	`required` integer DEFAULT 1 NOT NULL,
	`validators_json` text,
	`validators_sha256` text,
	`signoff_required` integer NOT NULL,
	`signoff_approval_id` text,
	`external_effect_ref` text,
	`superseded_by` text,
	`sealed_sha256` text,
	`sealed_at` integer,
	CONSTRAINT `fk_bot_deliverables_run_id_bot_runs_run_id_fk` FOREIGN KEY (`run_id`) REFERENCES `bot_runs`(`run_id`),
	CONSTRAINT `fk_bot_deliverables_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `fk_bot_deliverables_step_id_bot_run_steps_step_id_fk` FOREIGN KEY (`step_id`) REFERENCES `bot_run_steps`(`step_id`),
	CONSTRAINT `fk_bot_deliverables_superseded_by_bot_deliverables_deliverable_id_fk` FOREIGN KEY (`superseded_by`) REFERENCES `bot_deliverables`(`deliverable_id`),
	CONSTRAINT "bot_deliverables_issuer_chk" CHECK("issuer" IN ('bot','desk')),
	CONSTRAINT "bot_deliverables_type_chk" CHECK("type" IN ('csv','pdf','media','image_set','email_draft','post_draft','research_report','ledger_entry','skill_patch','external_effect','af_run','bot_page','calendar_ics')),
	CONSTRAINT "bot_deliverables_state_chk" CHECK("receipt_state" IN ('DRAFT','VALIDATED','INVALID','SIGNED_OFF','SEALED'))
);
--> statement-breakpoint
CREATE TABLE `bot_guard_ledger` (
	`bot_id` text NOT NULL,
	`guard` text NOT NULL,
	`day_key` text NOT NULL,
	`used` integer DEFAULT 0 NOT NULL,
	CONSTRAINT `bot_guard_ledger_pk` PRIMARY KEY(`bot_id`, `guard`, `day_key`),
	CONSTRAINT `fk_bot_guard_ledger_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_guard_ledger_used_chk" CHECK("used" >= 0)
);
--> statement-breakpoint
CREATE TABLE `bot_guards` (
	`bot_id` text NOT NULL,
	`guard` text NOT NULL,
	`mode` text NOT NULL,
	`daily_cap` integer,
	`per_action_cap_minor` integer,
	`tz` text NOT NULL,
	CONSTRAINT `bot_guards_pk` PRIMARY KEY(`bot_id`, `guard`),
	CONSTRAINT `fk_bot_guards_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_guards_lower_chk" CHECK("guard" NOT GLOB '*[A-Z]*'),
	CONSTRAINT "bot_guards_mode_chk" CHECK("mode" IN ('ask_every_time','daily_allowance','deny')),
	CONSTRAINT "bot_guards_high_risk_chk" CHECK((lower("guard") NOT IN ('financial','destructive') AND lower("guard") NOT LIKE 'financial:%' AND lower("guard") NOT LIKE 'destructive:%') OR "mode" IN ('ask_every_time','deny')),
	CONSTRAINT "bot_guards_daily_cap_chk" CHECK(("mode" = 'daily_allowance') = ("daily_cap" IS NOT NULL AND "daily_cap" > 0))
);
--> statement-breakpoint
CREATE TABLE `bot_run_events` (
	`run_id` text NOT NULL,
	`seq` integer NOT NULL,
	`type` text NOT NULL,
	`payload_json` text NOT NULL,
	`prev_sha256` text NOT NULL,
	`sha256` text NOT NULL,
	`at` integer NOT NULL,
	CONSTRAINT `bot_run_events_pk` PRIMARY KEY(`run_id`, `seq`),
	CONSTRAINT `fk_bot_run_events_run_id_bot_runs_run_id_fk` FOREIGN KEY (`run_id`) REFERENCES `bot_runs`(`run_id`),
	CONSTRAINT "bot_run_events_seq_chk" CHECK("seq" >= 1),
	CONSTRAINT "bot_run_events_payload_chk" CHECK(length(CAST("payload_json" AS BLOB)) <= 8192)
);
--> statement-breakpoint
CREATE TABLE `bot_run_steps` (
	`step_id` text PRIMARY KEY,
	`run_id` text NOT NULL,
	`seq` integer NOT NULL,
	`kind` text NOT NULL,
	`action_class` text,
	`side_effect` integer DEFAULT 0 NOT NULL,
	`idempotency_key` text UNIQUE,
	`state` text NOT NULL,
	`input_sha256` text,
	`output_sha256` text,
	`output_ref` text,
	`approval_id` text,
	`memory_pack_sha256` text,
	`started_at` integer,
	`ended_at` integer,
	CONSTRAINT `fk_bot_run_steps_run_id_bot_runs_run_id_fk` FOREIGN KEY (`run_id`) REFERENCES `bot_runs`(`run_id`),
	CONSTRAINT `bot_run_steps_run_seq_uniq` UNIQUE(`run_id`,`seq`),
	CONSTRAINT "bot_run_steps_seq_chk" CHECK("seq" >= 1),
	CONSTRAINT "bot_run_steps_kind_chk" CHECK("kind" IN ('llm_turn','tool','precheck','validate','af_delegate','wait')),
	CONSTRAINT "bot_run_steps_se_chk" CHECK("side_effect" IN (0, 1)),
	CONSTRAINT "bot_run_steps_state_chk" CHECK("state" IN ('planned','gated','executing','succeeded','failed','uncertain','skipped','blocked_wall'))
);
--> statement-breakpoint
CREATE TABLE `bot_runs` (
	`run_id` text PRIMARY KEY,
	`bot_id` text NOT NULL,
	`domain` text NOT NULL,
	`parent_run_id` text,
	`chain_id` text NOT NULL,
	`routine_id` text,
	`studio_id` text,
	`root_principal` text NOT NULL,
	`taint` integer NOT NULL,
	`authority_ceiling` integer NOT NULL,
	`policy_epoch` integer NOT NULL,
	`state` text NOT NULL,
	`consecutive_failures` integer DEFAULT 0 NOT NULL,
	`token_budget` integer NOT NULL,
	`tokens_used` integer DEFAULT 0 NOT NULL,
	`last_event_seq` integer DEFAULT 0 NOT NULL,
	`last_event_sha256` text DEFAULT '0000000000000000000000000000000000000000000000000000000000000000' NOT NULL,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	`finished_at` integer,
	CONSTRAINT `fk_bot_runs_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `fk_bot_runs_parent_run_id_bot_runs_run_id_fk` FOREIGN KEY (`parent_run_id`) REFERENCES `bot_runs`(`run_id`),
	CONSTRAINT "bot_runs_id_chk" CHECK(length(trim("run_id")) > 0),
	CONSTRAINT "bot_runs_bot_id_chk" CHECK(length(trim("bot_id")) > 0),
	CONSTRAINT "bot_runs_domain_chk" CHECK("domain" IN ('research','browser_ops','studio','inbox','calendar','finance','crm','hardware','custom')),
	CONSTRAINT "bot_runs_taint_chk" CHECK("taint" IN (0, 1)),
	CONSTRAINT "bot_runs_ceiling_chk" CHECK("authority_ceiling" BETWEEN 0 AND 3),
	CONSTRAINT "bot_runs_epoch_chk" CHECK("policy_epoch" >= 1),
	CONSTRAINT "bot_runs_state_chk" CHECK("state" IN ('QUEUED','PRECHECK','QUIET_SKIP','RUNNING','WAITING_APPROVAL','WAITING_HUMAN_WALL','WAITING_DELEGATION','VERIFYING','AWAITING_SIGNOFF','DONE','NEEDS_YOU','FAILED','CANCELLED','ESTOPPED')),
	CONSTRAINT "bot_runs_budget_chk" CHECK("token_budget" > 0 AND "tokens_used" >= 0)
);
--> statement-breakpoint
CREATE TABLE `bot_skills` (
	`bot_id` text NOT NULL,
	`skill_id` text NOT NULL,
	`git_commit` text NOT NULL,
	`tree_sha256` text NOT NULL,
	`pinned_by` text NOT NULL,
	`pinned_at` integer NOT NULL,
	CONSTRAINT `bot_skills_pk` PRIMARY KEY(`bot_id`, `skill_id`),
	CONSTRAINT `fk_bot_skills_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_skills_git_commit_chk" CHECK(length("git_commit") = 40 AND "git_commit" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "bot_skills_tree_sha_chk" CHECK(length("tree_sha256") = 64 AND "tree_sha256" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "bot_skills_pinned_by_chk" CHECK("pinned_by" = 'owner')
);
--> statement-breakpoint
CREATE TABLE `bots` (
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
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `fk_bots_binding_id_provider_bindings_binding_id_fk` FOREIGN KEY (`binding_id`) REFERENCES `provider_bindings`(`binding_id`),
	CONSTRAINT `fk_bots_parent_bot_id_bots_bot_id_fk` FOREIGN KEY (`parent_bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bots_kind_chk" CHECK("kind" IN ('primary','specialist','ephemeral')),
	CONSTRAINT "bots_soul_sha_chk" CHECK(length("soul_sha256") = 64 AND "soul_sha256" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "bots_autonomy_chk" CHECK("autonomy_level" BETWEEN 0 AND 3),
	CONSTRAINT "bots_exec_tier_chk" CHECK("exec_tier" IN (1, 2)),
	CONSTRAINT "bots_policy_epoch_chk" CHECK("policy_epoch" >= 1),
	CONSTRAINT "bots_state_chk" CHECK("state" IN ('active','paused','estopped','archived')),
	CONSTRAINT "bots_ephemeral_chk" CHECK(("kind" = 'ephemeral') = ("parent_bot_id" IS NOT NULL AND "expires_at" IS NOT NULL))
);
--> statement-breakpoint
CREATE TABLE `desk_flags` (
	`key` text PRIMARY KEY,
	`value` text NOT NULL,
	`updated_at` integer NOT NULL
);
--> statement-breakpoint
CREATE TABLE `p4_bot_memory_meta` (
	`key` text PRIMARY KEY,
	`value` text NOT NULL
);
--> statement-breakpoint
CREATE TABLE `p4_bot_memory_notes` (
	`bot_id` text NOT NULL,
	`note_id` text NOT NULL,
	`title` text NOT NULL,
	`body` text NOT NULL,
	`body_sha256` text NOT NULL,
	`provenance` text NOT NULL,
	`status` text NOT NULL,
	`source_run_id` text,
	`source_taint` integer NOT NULL,
	`source_ref` text,
	`pinned` integer NOT NULL,
	`priority` integer NOT NULL,
	`expires_at` integer,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	`expiry_notice_emitted` integer NOT NULL,
	CONSTRAINT `p4_bot_memory_notes_pk` PRIMARY KEY(`bot_id`, `note_id`),
	CONSTRAINT "p4_mem_notes_bot_proposed_active_chk" CHECK(NOT ("provenance" = 'bot_proposed' AND "status" = 'active')),
	CONSTRAINT "p4_mem_notes_verified_exp_chk" CHECK("provenance" != 'verified' OR "expires_at" IS NOT NULL)
);
--> statement-breakpoint
CREATE TABLE `p4_bot_memory_run_proposals` (
	`source_run_id` text PRIMARY KEY,
	`bot_id` text NOT NULL,
	`proposal_count` integer NOT NULL
);
--> statement-breakpoint
CREATE TABLE `p4_bot_memory_title_families` (
	`family_key` text PRIMARY KEY,
	`update_count` integer NOT NULL,
	`promoted` integer NOT NULL
);
--> statement-breakpoint
CREATE TABLE `p4_room_approvals` (
	`approval_id` text PRIMARY KEY,
	`room_id` text NOT NULL,
	`chain_id` text NOT NULL,
	`bot_id` text NOT NULL,
	`action_class` text NOT NULL,
	`payload_sha256` text NOT NULL,
	`policy_epoch` integer NOT NULL,
	`status` text NOT NULL,
	`created_at` integer NOT NULL,
	`expires_at` integer NOT NULL,
	`consumed_at` integer
);
--> statement-breakpoint
CREATE TABLE `p4_room_bots` (
	`bot_id` text PRIMARY KEY,
	`slug` text NOT NULL,
	`autonomy_level` integer NOT NULL,
	`is_primary` integer NOT NULL,
	CONSTRAINT "p4_room_bots_autonomy_chk" CHECK("autonomy_level" BETWEEN 0 AND 3),
	CONSTRAINT "p4_room_bots_primary_chk" CHECK("is_primary" IN (0, 1))
);
--> statement-breakpoint
CREATE TABLE `p4_room_chains` (
	`chain_id` text PRIMARY KEY,
	`room_id` text NOT NULL,
	`root_principal` text NOT NULL,
	`taint` integer NOT NULL,
	`authority_ceiling` integer NOT NULL,
	`hop` integer NOT NULL,
	`tokens_used` integer NOT NULL,
	`status` text NOT NULL,
	`created_at` integer NOT NULL,
	`max_hops` integer NOT NULL,
	`token_budget` integer NOT NULL,
	`bot_visit_counts_json` text NOT NULL,
	`seen_edges_json` text NOT NULL,
	`seen_briefs_json` text NOT NULL,
	CONSTRAINT "p4_room_chains_taint_ceiling_chk" CHECK("taint" = 0 OR "authority_ceiling" <= 1)
);
--> statement-breakpoint
CREATE TABLE `p4_room_handoffs` (
	`chain_id` text NOT NULL,
	`hop` integer NOT NULL,
	`from_bot` text NOT NULL,
	`to_bot` text NOT NULL,
	`brief_sha256` text NOT NULL,
	`normalized_brief_sha256` text NOT NULL,
	`envelope_xml` text NOT NULL,
	`created_at` integer NOT NULL,
	CONSTRAINT `p4_room_handoffs_pk` PRIMARY KEY(`chain_id`, `hop`)
);
--> statement-breakpoint
CREATE TABLE `p4_room_members` (
	`room_id` text NOT NULL,
	`bot_id` text NOT NULL,
	`ordinal` integer NOT NULL,
	CONSTRAINT `p4_room_members_pk` PRIMARY KEY(`room_id`, `bot_id`),
	CONSTRAINT `p4_room_members_ordinal_uniq` UNIQUE(`room_id`,`ordinal`)
);
--> statement-breakpoint
CREATE TABLE `p4_room_messages` (
	`msg_id` text PRIMARY KEY,
	`room_id` text NOT NULL,
	`chain_id` text,
	`origin_class` text NOT NULL,
	`author_ref` text NOT NULL,
	`taint` integer NOT NULL,
	`body_ref` text NOT NULL,
	`body_text` text NOT NULL,
	`body_sha256` text NOT NULL,
	`envelope_xml` text,
	`created_at` integer NOT NULL,
	`seq_order` integer NOT NULL
);
--> statement-breakpoint
CREATE TABLE `p4_room_meta` (
	`key` text PRIMARY KEY,
	`value` text NOT NULL
);
--> statement-breakpoint
CREATE TABLE `p4_room_owner_cards` (
	`card_id` text PRIMARY KEY,
	`kind` text NOT NULL,
	`room_id` text NOT NULL,
	`chain_id` text NOT NULL,
	`reason` text NOT NULL,
	`bot_id` text,
	`prompt` text,
	`created_at` integer NOT NULL,
	`seq_order` integer NOT NULL
);
--> statement-breakpoint
CREATE TABLE `p4_rooms` (
	`room_id` text PRIMARY KEY,
	`name` text NOT NULL,
	`mode` text NOT NULL,
	`coordinator_bot_id` text,
	`state` text NOT NULL,
	`turn_owner` text,
	`turn_seq` integer NOT NULL,
	`turn_deadline` integer,
	`policy_epoch` integer NOT NULL,
	`max_hops` integer NOT NULL,
	`chain_token_budget` integer NOT NULL,
	`active_chain_id` text,
	`active_turn_body` text,
	`active_turn_envelope_xml` text,
	`pending_bot_id` text,
	`pending_from_bot_id` text,
	`pending_delivery_body` text,
	`pending_delivery_envelope_xml` text,
	`pending_is_lease_retry` integer NOT NULL,
	`pending_pipeline_targets_json` text NOT NULL,
	`pending_pipeline_index` integer NOT NULL,
	`standup_next_index` integer NOT NULL,
	`lease_retry_bot_id` text,
	`lease_retry_count` integer NOT NULL,
	`interrupt_requested` integer NOT NULL,
	`ingress_queue_json` text NOT NULL,
	`recent_route_timestamps_json` text NOT NULL,
	CONSTRAINT "p4_rooms_mode_chk" CHECK("mode" IN ('pipeline','coordinator','standup')),
	CONSTRAINT "p4_rooms_state_chk" CHECK("state" IN ('IDLE','ROUTING','TURN_ACTIVE','AWAITING_OWNER','HALTED_LOOP','HALTED_BUDGET','ESTOPPED'))
);
--> statement-breakpoint
CREATE TABLE `provider_bindings` (
	`binding_id` text PRIMARY KEY,
	`harness` text NOT NULL,
	`model` text NOT NULL,
	`auth_mode` text NOT NULL,
	`vault_ref` text,
	`endpoint` text,
	CONSTRAINT "provider_bindings_harness_chk" CHECK("harness" IN ('claude-code','codex','gemini','grok','ollama','lmstudio','acp')),
	CONSTRAINT "provider_bindings_auth_mode_chk" CHECK("auth_mode" IN ('host_cli_login','vault_ref','none')),
	CONSTRAINT "provider_bindings_vault_ref_mode_chk" CHECK(("auth_mode" = 'vault_ref') = ("vault_ref" IS NOT NULL)),
	CONSTRAINT "provider_bindings_vault_ref_prefix_chk" CHECK("vault_ref" IS NULL OR "vault_ref" GLOB 'vault:*'),
	CONSTRAINT "provider_bindings_endpoint_harness_chk" CHECK("endpoint" IS NULL OR "harness" IN ('ollama','lmstudio','acp')),
	CONSTRAINT "provider_bindings_endpoint_url_chk" CHECK("endpoint" IS NULL OR (("endpoint" LIKE 'http:' || char(47) || char(47) || '%' OR "endpoint" LIKE 'https:' || char(47) || char(47) || '%') AND instr("endpoint", '@') = 0 AND instr("endpoint", '?') = 0 AND instr("endpoint", '#') = 0))
);
--> statement-breakpoint
CREATE TABLE `trigger_dedup_keys` (
	`dedup_key` text PRIMARY KEY,
	`expires_at` integer NOT NULL
);
--> statement-breakpoint
CREATE TABLE `trigger_routine_state` (
	`routine_id` text PRIMARY KEY,
	`last_precheck_sha256` text,
	`consecutive_precheck_failures` integer DEFAULT 0 NOT NULL,
	`state` text NOT NULL,
	CONSTRAINT "trigger_routine_state_chk" CHECK("state" IN ('enabled','paused','needs_you'))
);
--> statement-breakpoint
CREATE TABLE `trigger_ticks` (
	`id` integer PRIMARY KEY AUTOINCREMENT,
	`routine_id` text NOT NULL,
	`tick_id` text NOT NULL,
	`at` integer NOT NULL,
	`result` text NOT NULL,
	`run_id` text
);
--> statement-breakpoint
CREATE TABLE `bot_external_effects` (
	`effect_id` text PRIMARY KEY,
	`bot_id` text NOT NULL,
	`run_id` text NOT NULL,
	`slot_index` integer NOT NULL,
	`kind` text NOT NULL,
	`state` text NOT NULL,
	`account_id` text NOT NULL,
	`target_channel` text NOT NULL,
	`approved_intent_sha256` text NOT NULL,
	`artifact_sha256` text NOT NULL,
	`estimated_cost_micros` integer NOT NULL,
	`pending_cost_micros` integer NOT NULL,
	`confirmed_cost_micros` integer NOT NULL,
	`remote_job_id` text,
	`remote_receipt_id` text,
	`updated_at` integer NOT NULL,
	CONSTRAINT `fk_bot_external_effects_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `fk_bot_external_effects_run_id_bot_runs_run_id_fk` FOREIGN KEY (`run_id`) REFERENCES `bot_runs`(`run_id`),
	CONSTRAINT `bot_external_effects_run_slot_uniq` UNIQUE(`run_id`,`slot_index`),
	CONSTRAINT "bot_external_effects_state_chk" CHECK("state" IN ('reserved','submitted','committed','uncertain','released')),
	CONSTRAINT "bot_external_effects_committed_chk" CHECK("state" != 'committed' OR ("pending_cost_micros" = 0 AND "remote_receipt_id" IS NOT NULL)),
	CONSTRAINT "bot_external_effects_released_chk" CHECK("state" != 'released' OR ("pending_cost_micros" = 0 AND "confirmed_cost_micros" = 0))
);
--> statement-breakpoint
CREATE TABLE `bot_occurrence_ticks` (
	`tick_id` text PRIMARY KEY,
	`bot_id` text NOT NULL,
	`routine_id` text NOT NULL,
	`occurrence_id` text,
	`result` text NOT NULL,
	`at` integer NOT NULL,
	CONSTRAINT `fk_bot_occurrence_ticks_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_occurrence_ticks_result_chk" CHECK("result" IN ('quiet_skip','run','error','deduped','baseline'))
);
--> statement-breakpoint
CREATE TABLE `bot_occurrences` (
	`occurrence_id` text PRIMARY KEY,
	`bot_id` text NOT NULL,
	`routine_id` text NOT NULL,
	`routine_rev` integer NOT NULL,
	`source` text NOT NULL,
	`external_key` text NOT NULL,
	`taint` integer NOT NULL,
	`authority_ceiling` integer NOT NULL,
	`run_id` text NOT NULL UNIQUE,
	`state` text NOT NULL,
	`payload_json` text NOT NULL,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `fk_bot_occurrences_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_occurrences_source_chk" CHECK("source" IN ('schedule','webhook','mcp_event','email','channel','watch','manual')),
	CONSTRAINT "bot_occurrences_state_chk" CHECK("state" IN ('pending','claimed','completed','quiet_skip','failed')),
	CONSTRAINT "bot_occurrences_watch_taint_chk" CHECK("source" != 'watch' OR ("taint" = 1 AND "authority_ceiling" <= 1)),
	CONSTRAINT "bot_occurrences_taint_ceiling_chk" CHECK("taint" = 0 OR "authority_ceiling" <= 1)
);
--> statement-breakpoint
CREATE TABLE `bot_outbox_deliveries` (
	`delivery_id` text PRIMARY KEY,
	`occurrence_id` text NOT NULL UNIQUE,
	`consumer_lease_owner` text,
	`lease_until` integer,
	`next_attempt_at` integer DEFAULT 0 NOT NULL,
	`attempts` integer DEFAULT 0 NOT NULL,
	`max_attempts` integer DEFAULT 5 NOT NULL,
	`state` text NOT NULL,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `fk_bot_outbox_deliveries_occurrence_id_bot_occurrences_occurrence_id_fk` FOREIGN KEY (`occurrence_id`) REFERENCES `bot_occurrences`(`occurrence_id`),
	CONSTRAINT "bot_outbox_deliveries_state_chk" CHECK("state" IN ('pending','claimed','completed','failed'))
);
--> statement-breakpoint
CREATE TABLE `bot_pages` (
	`page_id` text PRIMARY KEY,
	`bot_id` text NOT NULL,
	`owner_id` text NOT NULL,
	`title` text NOT NULL,
	`source_kind` text NOT NULL,
	`current_version` integer NOT NULL,
	`approved_version` integer,
	`visibility` text DEFAULT 'private' NOT NULL,
	`allowed_readers_json` text DEFAULT '[]' NOT NULL,
	`share_approval_id` text,
	`share_approval_digest` text,
	`bundle_path` text NOT NULL,
	`compiled_sha256` text NOT NULL,
	`source_sha256` text NOT NULL,
	`data_snapshot_sha256` text NOT NULL,
	`assets_sha256` text NOT NULL,
	`style_sha256` text NOT NULL,
	`compiler_version` text NOT NULL,
	`expires_at` integer,
	`revoked_at` integer,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `fk_bot_pages_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_pages_source_kind_chk" CHECK("source_kind" IN ('html_subset','page_blocks_v1')),
	CONSTRAINT "bot_pages_visibility_chk" CHECK("visibility" IN ('private','link','people')),
	CONSTRAINT "bot_pages_share_approval_chk" CHECK("visibility" = 'private' OR ("approved_version" IS NOT NULL AND "approved_version" = "current_version" AND "share_approval_id" IS NOT NULL AND length(trim("share_approval_id")) > 0 AND "share_approval_digest" IS NOT NULL AND length("share_approval_digest") = 64 AND "share_approval_digest" NOT GLOB '*[^0-9a-f]*')),
	CONSTRAINT "bot_pages_people_readers_chk" CHECK("visibility" != 'people' OR json_array_length("allowed_readers_json") >= 1)
);
--> statement-breakpoint
CREATE TABLE `bot_playbooks` (
	`playbook_id` text PRIMARY KEY,
	`bot_id` text NOT NULL,
	`name` text NOT NULL,
	`revision` integer DEFAULT 1 NOT NULL,
	`status` text NOT NULL,
	`parameters_json` text NOT NULL,
	`steps_json` text NOT NULL,
	`playbook_sha256` text NOT NULL,
	`last_dry_run_status` text,
	`dry_run_revision` integer,
	`approval_id` text,
	`supervised_first_run_completed` integer DEFAULT 0 NOT NULL,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `fk_bot_playbooks_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_playbooks_status_chk" CHECK("status" IN ('draft','dry_run_passed','dry_run_failed','owner_approved','needs_reteach','archived')),
	CONSTRAINT "bot_playbooks_approved_chk" CHECK("status" != 'owner_approved' OR ("last_dry_run_status" IS NOT NULL AND "last_dry_run_status" = 'passed' AND "dry_run_revision" IS NOT NULL AND "dry_run_revision" = "revision" AND "approval_id" IS NOT NULL AND length(trim("approval_id")) > 0))
);
--> statement-breakpoint
CREATE TABLE `bot_run_skill_activations` (
	`run_id` text NOT NULL,
	`bot_id` text NOT NULL,
	`seq` integer NOT NULL,
	`skill_id` text NOT NULL,
	`tree_sha256` text NOT NULL,
	`instructions_bytes` integer NOT NULL,
	`activated_at` integer NOT NULL,
	CONSTRAINT `bot_run_skill_activations_pk` PRIMARY KEY(`run_id`, `bot_id`, `seq`),
	CONSTRAINT `fk_bot_run_skill_activations_run_id_bot_runs_run_id_fk` FOREIGN KEY (`run_id`) REFERENCES `bot_runs`(`run_id`),
	CONSTRAINT `fk_bot_run_skill_activations_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `bot_run_skill_activations_uniq` UNIQUE(`run_id`,`bot_id`,`skill_id`),
	CONSTRAINT "bot_run_skill_act_seq_chk" CHECK("seq" >= 1)
);
--> statement-breakpoint
CREATE TABLE `bot_run_skill_ref_reads` (
	`run_id` text NOT NULL,
	`bot_id` text NOT NULL,
	`seq` integer NOT NULL,
	`skill_id` text NOT NULL,
	`rel_path` text NOT NULL,
	`sha256` text NOT NULL,
	`read_at` integer NOT NULL,
	CONSTRAINT `bot_run_skill_ref_reads_pk` PRIMARY KEY(`run_id`, `bot_id`, `seq`),
	CONSTRAINT `fk_bot_run_skill_ref_reads_run_id_bot_runs_run_id_fk` FOREIGN KEY (`run_id`) REFERENCES `bot_runs`(`run_id`),
	CONSTRAINT `fk_bot_run_skill_ref_reads_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_run_skill_ref_path_chk" CHECK(substr("rel_path", 1, 11) = 'references/')
);
--> statement-breakpoint
CREATE TABLE `bot_skill_catalog` (
	`bot_id` text NOT NULL,
	`skill_id` text NOT NULL,
	`git_commit` text NOT NULL,
	`tree_sha256` text NOT NULL,
	`name` text NOT NULL,
	`description` text NOT NULL,
	`triggers_json` text DEFAULT '[]' NOT NULL,
	`allowed_tools_json` text DEFAULT '[]' NOT NULL,
	`version` text,
	`manifest_json` text NOT NULL,
	`instructions_bytes` integer NOT NULL,
	`origin` text NOT NULL,
	`pinned_by` text NOT NULL,
	`pinned_at` integer NOT NULL,
	CONSTRAINT `bot_skill_catalog_pk` PRIMARY KEY(`bot_id`, `skill_id`),
	CONSTRAINT `fk_bot_skill_catalog_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_skill_catalog_commit_chk" CHECK(length("git_commit") = 40 AND "git_commit" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "bot_skill_catalog_tree_chk" CHECK(length("tree_sha256") = 64 AND "tree_sha256" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "bot_skill_catalog_pinned_by_chk" CHECK("pinned_by" = 'owner'),
	CONSTRAINT "bot_skill_catalog_origin_chk" CHECK("origin" IN ('owner','imported','plugin'))
);
--> statement-breakpoint
CREATE TABLE `bot_skill_script_approvals` (
	`bot_id` text NOT NULL,
	`skill_id` text NOT NULL,
	`rel_path` text NOT NULL,
	`tree_sha256` text NOT NULL,
	`script_sha256` text NOT NULL,
	`approval_id` text NOT NULL,
	`approved_by` text NOT NULL,
	`approved_at` integer NOT NULL,
	CONSTRAINT `bot_skill_script_approvals_pk` PRIMARY KEY(`bot_id`, `skill_id`, `rel_path`),
	CONSTRAINT `fk_bot_skill_script_approvals_bot_id_skill_id_bot_skill_catalog_bot_id_skill_id_fk` FOREIGN KEY (`bot_id`,`skill_id`) REFERENCES `bot_skill_catalog`(`bot_id`,`skill_id`),
	CONSTRAINT "bot_skill_script_rel_chk" CHECK(substr("rel_path", 1, 8) = 'scripts/'),
	CONSTRAINT "bot_skill_script_approver_chk" CHECK("approved_by" = 'owner')
);
--> statement-breakpoint
CREATE TABLE `bot_watch_cursors` (
	`watch_id` text PRIMARY KEY,
	`bot_id` text NOT NULL,
	`routine_id` text NOT NULL,
	`baseline_recorded` integer NOT NULL,
	`change_seq` integer DEFAULT 0 NOT NULL,
	`last_digest_sha256` text,
	`watermark_json` text NOT NULL,
	`consecutive_errors` integer DEFAULT 0 NOT NULL,
	`needs_you_card_id` text,
	`watch_disabled` integer DEFAULT 0 NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `fk_bot_watch_cursors_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "bot_watch_cursors_baseline_chk" CHECK("baseline_recorded" IN (0, 1)),
	CONSTRAINT "bot_watch_cursors_disabled_chk" CHECK("watch_disabled" IN (0, 1)),
	CONSTRAINT "bot_watch_cursors_wm_json_chk" CHECK(json_valid("watermark_json"))
);
--> statement-breakpoint
CREATE TABLE `bot_worktree_followups` (
	`follow_up_id` text PRIMARY KEY,
	`worktree_id` text NOT NULL,
	`bot_id` text NOT NULL,
	`repo_id` text NOT NULL,
	`raw_task` text NOT NULL,
	`raw_acceptance` text NOT NULL,
	`brief_sha256` text NOT NULL,
	`taint` integer NOT NULL,
	`approval_id` text,
	`status` text NOT NULL,
	`delegated_request_id` text,
	`created_at` integer NOT NULL,
	`dispatched_at` integer,
	CONSTRAINT `fk_bot_worktree_followups_worktree_id_bot_worktrees_worktree_id_fk` FOREIGN KEY (`worktree_id`) REFERENCES `bot_worktrees`(`worktree_id`) ON DELETE CASCADE,
	CONSTRAINT `fk_bot_worktree_followups_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `bot_worktree_followups_brief_uniq` UNIQUE(`worktree_id`,`brief_sha256`),
	CONSTRAINT "bot_worktree_followups_status_chk" CHECK("status" IN ('queued','dispatching','dispatched','cancelled'))
);
--> statement-breakpoint
CREATE TABLE `bot_worktrees` (
	`worktree_id` text PRIMARY KEY,
	`bot_id` text NOT NULL,
	`run_id` text NOT NULL,
	`repo_id` text NOT NULL,
	`slug` text NOT NULL UNIQUE,
	`canonical_path` text NOT NULL UNIQUE,
	`mirror_repo_path` text NOT NULL,
	`commit_sha` text NOT NULL,
	`status` text NOT NULL,
	`lock_reason` text NOT NULL,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `fk_bot_worktrees_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `fk_bot_worktrees_run_id_bot_runs_run_id_fk` FOREIGN KEY (`run_id`) REFERENCES `bot_runs`(`run_id`),
	CONSTRAINT "bot_worktrees_commit_chk" CHECK(length("commit_sha") = 40),
	CONSTRAINT "bot_worktrees_status_chk" CHECK("status" IN ('PREPARING','ACTIVE','RELEASING','RELEASED','RESTORE_QUARANTINE','FAILED'))
);
--> statement-breakpoint
CREATE TABLE `draft_fence_drafts` (
	`draft_id` text PRIMARY KEY,
	`bot_id` text NOT NULL,
	`run_id` text NOT NULL,
	`account_id` text NOT NULL,
	`kind` text NOT NULL,
	`thread_id` text NOT NULL,
	`body_sha256` text NOT NULL,
	`action_class` text NOT NULL,
	`created_at` integer NOT NULL,
	CONSTRAINT `fk_draft_fence_drafts_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `fk_draft_fence_drafts_run_id_bot_runs_run_id_fk` FOREIGN KEY (`run_id`) REFERENCES `bot_runs`(`run_id`),
	CONSTRAINT `draft_fence_drafts_dedup_uniq` UNIQUE(`bot_id`,`account_id`,`run_id`,`kind`,`thread_id`,`body_sha256`),
	CONSTRAINT "draft_fence_drafts_action_chk" CHECK("action_class" = 'draft_local')
);
--> statement-breakpoint
CREATE TABLE `draft_fence_grants` (
	`grant_id` text PRIMARY KEY,
	`bot_id` text NOT NULL,
	`connector_id` text NOT NULL,
	`account_id` text NOT NULL,
	`kind` text NOT NULL,
	`allowed_actions_json` text NOT NULL,
	CONSTRAINT `fk_draft_fence_grants_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `draft_fence_grants_bot_acct_kind_uniq` UNIQUE(`bot_id`,`account_id`,`kind`),
	CONSTRAINT "draft_fence_grants_kind_chk" CHECK("kind" IN ('email','calendar'))
);
--> statement-breakpoint
CREATE TABLE `draft_fence_seen_threads` (
	`bot_id` text NOT NULL,
	`run_id` text NOT NULL,
	`account_id` text NOT NULL,
	`thread_id` text NOT NULL,
	`original_senders_json` text NOT NULL,
	`observed_at` integer NOT NULL,
	CONSTRAINT `draft_fence_seen_threads_pk` PRIMARY KEY(`bot_id`, `run_id`, `account_id`, `thread_id`),
	CONSTRAINT `fk_draft_fence_seen_threads_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `fk_draft_fence_seen_threads_run_id_bot_runs_run_id_fk` FOREIGN KEY (`run_id`) REFERENCES `bot_runs`(`run_id`)
);
--> statement-breakpoint
CREATE TABLE `owner_install_approvals` (
	`approval_id` text PRIMARY KEY,
	`owner_id` text NOT NULL,
	`intent_id` text NOT NULL,
	`payload_sha256` text NOT NULL,
	`policy_epoch` integer DEFAULT 1 NOT NULL,
	`status` text NOT NULL,
	`created_at` integer NOT NULL,
	`expires_at` integer NOT NULL,
	`approved_at` integer,
	`consumed_at` integer,
	`approved_by` text,
	`channel` text,
	CONSTRAINT `fk_owner_install_approvals_intent_id_p45_install_intents_intent_id_fk` FOREIGN KEY (`intent_id`) REFERENCES `p45_install_intents`(`intent_id`),
	CONSTRAINT "owner_install_approvals_id_chk" CHECK(length(trim("approval_id")) > 0),
	CONSTRAINT "owner_install_approvals_owner_chk" CHECK(length(trim("owner_id")) > 0),
	CONSTRAINT "owner_install_approvals_payload_sha_chk" CHECK(length("payload_sha256") = 64 AND "payload_sha256" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "owner_install_approvals_epoch_chk" CHECK("policy_epoch" >= 1),
	CONSTRAINT "owner_install_approvals_status_chk" CHECK("status" IN ('pending','approved','denied','consumed','expired','void')),
	CONSTRAINT "owner_install_approvals_exp_chk" CHECK("expires_at" > "created_at"),
	CONSTRAINT "owner_install_approvals_consumed_chk" CHECK(("status" = 'consumed') = ("consumed_at" IS NOT NULL))
);
--> statement-breakpoint
CREATE TABLE `p45_install_intents` (
	`intent_id` text PRIMARY KEY,
	`owner_id` text NOT NULL,
	`format` text NOT NULL,
	`importer_version` integer NOT NULL,
	`bundle_sha256` text NOT NULL,
	`preview_sha256` text NOT NULL,
	`pack_sha256` text,
	`pack_json` text,
	`loss_report_json` text NOT NULL,
	`findings_json` text NOT NULL,
	`has_blockers` integer NOT NULL,
	`state` text NOT NULL,
	`provisioned_bot_id` text,
	`approval_id` text,
	`expires_at` integer NOT NULL,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `fk_p45_install_intents_provisioned_bot_id_bots_bot_id_fk` FOREIGN KEY (`provisioned_bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT `p45_install_intents_owner_bundle_preview_uniq` UNIQUE(`owner_id`,`bundle_sha256`,`preview_sha256`),
	CONSTRAINT "p45_intents_state_chk" CHECK("state" IN ('previewed','committed','rejected')),
	CONSTRAINT "p45_intents_committed_chk" CHECK(("state" = 'committed') = ("provisioned_bot_id" IS NOT NULL AND "approval_id" IS NOT NULL AND "pack_sha256" IS NOT NULL)),
	CONSTRAINT "p45_intents_blockers_chk" CHECK("has_blockers" = 0 OR "state" != 'committed')
);
--> statement-breakpoint
CREATE TABLE `p45_scenario_packs` (
	`pack_sha256` text PRIMARY KEY,
	`pack_id` text NOT NULL,
	`pack_version` integer NOT NULL,
	`category` text NOT NULL,
	`domain` text NOT NULL,
	`origin` text NOT NULL,
	`pack_json` text NOT NULL,
	`created_at` integer NOT NULL,
	CONSTRAINT "p45_packs_sha_chk" CHECK(length("pack_sha256") = 64 AND "pack_sha256" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "p45_packs_origin_chk" CHECK("origin" IN ('builtin','imported','owner_built')),
	CONSTRAINT "p45_packs_json_chk" CHECK(json_valid("pack_json") AND length(CAST("pack_json" AS BLOB)) <= 524288)
);
--> statement-breakpoint
CREATE TABLE `retired_worktree_slugs` (
	`slug` text PRIMARY KEY,
	`canonical_path` text NOT NULL UNIQUE,
	`retired_reason` text NOT NULL,
	`retired_at` integer NOT NULL
);
--> statement-breakpoint
CREATE TABLE `workflow_handoffs` (
	`handoff_id` text PRIMARY KEY,
	`workflow_run_id` text NOT NULL,
	`step_index` integer NOT NULL,
	`generation` integer NOT NULL,
	`kind` text NOT NULL,
	`token_sha256` text NOT NULL,
	`goal_json` text NOT NULL,
	`deadline_at` integer NOT NULL,
	`state` text NOT NULL,
	`escalation_card_id` text,
	`result_json` text,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `fk_workflow_handoffs_workflow_run_id_workflow_runs_workflow_run_id_fk` FOREIGN KEY (`workflow_run_id`) REFERENCES `workflow_runs`(`workflow_run_id`),
	CONSTRAINT `workflow_handoffs_gen_uniq` UNIQUE(`workflow_run_id`,`step_index`,`generation`),
	CONSTRAINT "workflow_handoffs_state_chk" CHECK("state" IN ('queued','dispatched','consumed','superseded','expired'))
);
--> statement-breakpoint
CREATE TABLE `workflow_runs` (
	`workflow_run_id` text PRIMARY KEY,
	`workflow_id` text NOT NULL,
	`definition_version` integer DEFAULT 1 NOT NULL,
	`definition_sha256` text NOT NULL,
	`bot_id` text NOT NULL,
	`status` text NOT NULL,
	`step_count` integer NOT NULL,
	`completed_steps` integer DEFAULT 0 NOT NULL,
	`current_step_index` integer DEFAULT 0 NOT NULL,
	`state_seq` integer DEFAULT 0 NOT NULL,
	`state_json` text NOT NULL,
	`state_sha256` text NOT NULL,
	`taint` integer DEFAULT 0 NOT NULL,
	`authority_ceiling` integer DEFAULT 3 NOT NULL,
	`policy_epoch` integer DEFAULT 1 NOT NULL,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `fk_workflow_runs_bot_id_bots_bot_id_fk` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`),
	CONSTRAINT "workflow_runs_status_chk" CHECK("status" IN ('PENDING','RUNNING','WAITING_HANDOFF','SUCCEEDED','FAILED','CANCELLED','NEEDS_YOU')),
	CONSTRAINT "workflow_runs_succeeded_chk" CHECK("status" != 'SUCCEEDED' OR ("step_count" >= 1 AND "completed_steps" = "step_count" AND "state_seq" >= 1)),
	CONSTRAINT "workflow_runs_taint_ceiling_chk" CHECK("taint" = 0 OR "authority_ceiling" <= 1)
);
--> statement-breakpoint
CREATE TABLE `workflow_step_executions` (
	`workflow_run_id` text NOT NULL,
	`step_index` integer NOT NULL,
	`attempt` integer NOT NULL,
	`kind` text NOT NULL,
	`status` text NOT NULL,
	`input_sha256` text NOT NULL,
	`output_sha256` text NOT NULL,
	`output_json` text NOT NULL,
	`llm_calls` integer DEFAULT 0 NOT NULL,
	`started_at` integer NOT NULL,
	`ended_at` integer NOT NULL,
	CONSTRAINT `workflow_step_executions_pk` PRIMARY KEY(`workflow_run_id`, `step_index`, `attempt`),
	CONSTRAINT `fk_workflow_step_executions_workflow_run_id_workflow_runs_workflow_run_id_fk` FOREIGN KEY (`workflow_run_id`) REFERENCES `workflow_runs`(`workflow_run_id`),
	CONSTRAINT "workflow_step_exec_status_chk" CHECK("status" IN ('succeeded','failed','waiting_handoff','skipped'))
);
--> statement-breakpoint
CREATE INDEX `action_ticket_approvals_bot_status_idx` ON `action_ticket_approvals` (`bot_id`,`status`);--> statement-breakpoint
CREATE INDEX `action_tickets_bot_status_idx` ON `action_tickets` (`bot_id`,`status`);--> statement-breakpoint
CREATE INDEX `bot_approvals_bot_status_idx` ON `bot_approvals` (`bot_id`,`status`);--> statement-breakpoint
CREATE UNIQUE INDEX `bot_deliverables_unique_step_desk` ON `bot_deliverables` (`run_id`,`step_id`) WHERE "bot_deliverables"."step_id" IS NOT NULL AND "bot_deliverables"."issuer" = 'desk' AND "bot_deliverables"."receipt_state" != 'INVALID';--> statement-breakpoint
CREATE UNIQUE INDEX `bot_deliverables_unique_effect_ref` ON `bot_deliverables` (`external_effect_ref`) WHERE "bot_deliverables"."external_effect_ref" IS NOT NULL;--> statement-breakpoint
CREATE UNIQUE INDEX `bots_one_primary` ON `bots` (`kind`) WHERE "bots"."kind" = 'primary' AND "bots"."state" != 'archived';--> statement-breakpoint
CREATE INDEX `bot_external_effects_bot_state_idx` ON `bot_external_effects` (`bot_id`,`state`);--> statement-breakpoint
CREATE INDEX `bot_external_effects_run_idx` ON `bot_external_effects` (`run_id`,`slot_index`);--> statement-breakpoint
CREATE INDEX `idx_bot_pages_bot_updated` ON `bot_pages` (`bot_id`,`updated_at`);--> statement-breakpoint
CREATE INDEX `draft_fence_drafts_run_idx` ON `draft_fence_drafts` (`run_id`);--> statement-breakpoint
CREATE INDEX `owner_install_approvals_owner_status_idx` ON `owner_install_approvals` (`owner_id`,`status`);--> statement-breakpoint
CREATE UNIQUE INDEX `idx_p45_scenario_packs_builtin_ver` ON `p45_scenario_packs` (`pack_id`,`pack_version`) WHERE "p45_scenario_packs"."origin" = 'builtin';--> statement-breakpoint
CREATE TRIGGER IF NOT EXISTS `trg_retired_worktree_slugs_no_update`
BEFORE UPDATE ON `retired_worktree_slugs`
BEGIN
  SELECT RAISE(ABORT, 'E_RETIRED_TOMBSTONE_IMMUTABLE');
END;--> statement-breakpoint
CREATE TRIGGER IF NOT EXISTS `trg_retired_worktree_slugs_no_delete`
BEFORE DELETE ON `retired_worktree_slugs`
BEGIN
  SELECT RAISE(ABORT, 'E_RETIRED_TOMBSTONE_IMMUTABLE');
END;--> statement-breakpoint
CREATE TRIGGER IF NOT EXISTS `trg_bot_worktrees_block_retired_insert`
BEFORE INSERT ON `bot_worktrees`
WHEN EXISTS (
  SELECT 1 FROM `retired_worktree_slugs`
  WHERE `slug` = NEW.`slug` OR `canonical_path` = NEW.`canonical_path`
)
BEGIN
  SELECT RAISE(ABORT, 'E_RETIRED_SLUG_OR_PATH_REUSE');
END;--> statement-breakpoint
CREATE TRIGGER IF NOT EXISTS `trg_bot_worktrees_block_retired_update`
BEFORE UPDATE ON `bot_worktrees`
WHEN EXISTS (
  SELECT 1 FROM `retired_worktree_slugs`
  WHERE `slug` = NEW.`slug` OR `canonical_path` = NEW.`canonical_path`
)
BEGIN
  SELECT RAISE(ABORT, 'E_RETIRED_SLUG_OR_PATH_REUSE');
END;--> statement-breakpoint
INSERT OR IGNORE INTO `desk_flags` (`key`, `value`, `updated_at`) VALUES ('estop', '0', 0);
CREATE TABLE `qa_artifacts` (
	`request_id` text NOT NULL,
	`platform` text NOT NULL,
	`attempt` integer NOT NULL,
	`artifact_id` text NOT NULL,
	`kind` text NOT NULL,
	`relative_path` text NOT NULL,
	`sha256` text NOT NULL,
	`bytes` integer NOT NULL,
	`created_at` text NOT NULL,
	CONSTRAINT `qa_artifacts_pk` PRIMARY KEY(`request_id`, `platform`, `attempt`, `artifact_id`),
	CONSTRAINT `fk_qa_artifacts_attempt` FOREIGN KEY (`request_id`,`platform`,`attempt`) REFERENCES `qa_attempts`(`request_id`,`platform`,`attempt`),
	CONSTRAINT "qa_artifacts_platform_chk" CHECK("platform" IN ('android', 'ios')),
	CONSTRAINT "qa_artifacts_attempt_chk" CHECK("attempt" >= 1),
	CONSTRAINT "qa_artifacts_bytes_chk" CHECK("bytes" >= 0),
	CONSTRAINT "qa_artifacts_sha_chk" CHECK(length("sha256") = 64 AND "sha256" NOT GLOB '*[^0-9a-f]*')
);
--> statement-breakpoint
CREATE TABLE `qa_attempts` (
	`request_id` text NOT NULL,
	`platform` text NOT NULL,
	`attempt` integer NOT NULL,
	`cause` text DEFAULT 'initial' NOT NULL,
	`state` text NOT NULL,
	`verdict` text,
	`code` text,
	`lease_id` text,
	`leased_by_node_id` text,
	`lease_granted_at` text,
	`lease_expires_mono_ms` integer,
	`stop_requested_at` text,
	`built_commit_sha` text,
	`artifact_sha256` text,
	`installed_sha256` text,
	`app_qa_run_id` text,
	`device_id` text,
	`device_name` text,
	`os_version` text,
	`required_test_ids_json` text,
	`tests_json` text,
	`summary_json` text,
	`result_sha256` text,
	`failed_step` text,
	`created_at` text NOT NULL,
	`updated_at` text NOT NULL,
	CONSTRAINT `qa_attempts_pk` PRIMARY KEY(`request_id`, `platform`, `attempt`),
	CONSTRAINT `fk_qa_attempts_request_id_qa_requests_request_id_fk` FOREIGN KEY (`request_id`) REFERENCES `qa_requests`(`request_id`),
	CONSTRAINT "qa_attempts_platform_chk" CHECK("platform" IN ('android', 'ios')),
	CONSTRAINT "qa_attempts_attempt_chk" CHECK("attempt" >= 1),
	CONSTRAINT "qa_attempts_cause_chk" CHECK("cause" IN ('initial', 'human_rerun')),
	CONSTRAINT "qa_attempts_state_chk" CHECK("state" IN ('queued', 'leased', 'running', 'reported', 'unknown', 'cancelled')),
	CONSTRAINT "qa_attempts_verdict_chk" CHECK("verdict" IS NULL OR "verdict" IN ('PASS', 'FAIL', 'BLOCKED', 'unknown')),
	CONSTRAINT "qa_attempts_required_tests_json_chk" CHECK("required_test_ids_json" IS NULL OR json_valid("required_test_ids_json")),
	CONSTRAINT "qa_attempts_tests_json_chk" CHECK("tests_json" IS NULL OR json_valid("tests_json")),
	CONSTRAINT "qa_attempts_summary_json_chk" CHECK("summary_json" IS NULL OR json_valid("summary_json"))
);
--> statement-breakpoint
CREATE TABLE `qa_evidence_records` (
	`evidence_id` text PRIMARY KEY,
	`project_id` text NOT NULL,
	`run_id` text,
	`layer` text NOT NULL,
	`host_cli` text NOT NULL,
	`external_manual_handoff` integer NOT NULL,
	`submitted_by` text NOT NULL,
	`submitted_at` text NOT NULL,
	`verdict_status` text NOT NULL,
	`record_json` text NOT NULL,
	`created_seq` integer NOT NULL,
	CONSTRAINT "qa_evidence_records_json_chk" CHECK(json_valid("record_json"))
);
--> statement-breakpoint
CREATE TABLE `qa_nodes` (
	`node_id` text PRIMARY KEY,
	`session_id` text NOT NULL,
	`label` text NOT NULL,
	`platforms_json` text NOT NULL,
	`project_ids_json` text DEFAULT '[]' NOT NULL,
	`state` text DEFAULT 'active' NOT NULL,
	`last_seen_at` text,
	`created_at` text NOT NULL,
	`updated_at` text NOT NULL,
	CONSTRAINT "qa_nodes_state_chk" CHECK("state" IN ('active', 'revoked')),
	CONSTRAINT "qa_nodes_platforms_json_chk" CHECK(json_valid("platforms_json")),
	CONSTRAINT "qa_nodes_project_ids_json_chk" CHECK(json_valid("project_ids_json"))
);
--> statement-breakpoint
CREATE TABLE `qa_requests` (
	`request_id` text PRIMARY KEY,
	`project_id` text NOT NULL,
	`af_run` text NOT NULL,
	`card_key` text NOT NULL,
	`af_request_id` text,
	`commit_sha` text NOT NULL,
	`suite_id` text NOT NULL,
	`suite_version` text NOT NULL,
	`required_platforms_json` text NOT NULL,
	`payload_sha256` text NOT NULL,
	`state` text NOT NULL,
	`requested_by` text,
	`approved_by` text,
	`approved_at` text,
	`created_at` text NOT NULL,
	`updated_at` text NOT NULL,
	CONSTRAINT "qa_requests_state_chk" CHECK("state" IN ('draft', 'approved', 'closed')),
	CONSTRAINT "qa_requests_platforms_json_chk" CHECK(json_valid("required_platforms_json")),
	CONSTRAINT "qa_requests_payload_sha_chk" CHECK(length("payload_sha256") = 64 AND "payload_sha256" NOT GLOB '*[^0-9a-f]*')
);
--> statement-breakpoint
CREATE UNIQUE INDEX `qa_artifacts_relative_path_uniq` ON `qa_artifacts` (`relative_path`);--> statement-breakpoint
CREATE INDEX `idx_qa_artifacts_attempt` ON `qa_artifacts` (`request_id`,`platform`,`attempt`);--> statement-breakpoint
CREATE INDEX `idx_qa_attempts_state_platform` ON `qa_attempts` (`state`,`platform`);--> statement-breakpoint
CREATE INDEX `idx_qa_attempts_lease_id` ON `qa_attempts` (`lease_id`);--> statement-breakpoint
CREATE INDEX `idx_qa_attempts_node` ON `qa_attempts` (`leased_by_node_id`);--> statement-breakpoint
CREATE INDEX `idx_qa_evidence_records_project_layer` ON `qa_evidence_records` (`project_id`,`layer`);--> statement-breakpoint
CREATE INDEX `idx_qa_evidence_records_run` ON `qa_evidence_records` (`run_id`);--> statement-breakpoint
CREATE INDEX `idx_qa_evidence_records_created_seq` ON `qa_evidence_records` (`created_seq`);--> statement-breakpoint
CREATE UNIQUE INDEX `qa_nodes_session_id_uniq` ON `qa_nodes` (`session_id`);--> statement-breakpoint
CREATE INDEX `idx_qa_requests_af_run` ON `qa_requests` (`af_run`);--> statement-breakpoint
CREATE INDEX `idx_qa_requests_project_state` ON `qa_requests` (`project_id`,`state`);
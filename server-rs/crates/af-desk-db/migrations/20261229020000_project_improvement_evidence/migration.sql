CREATE TABLE `improvement_reports` (
	`report_id` text PRIMARY KEY NOT NULL,
	`project_id` text NOT NULL,
	`bot_id` text NOT NULL,
	`conversation_id` text NOT NULL,
	`message_id` text NOT NULL,
	`client_message_id` text NOT NULL,
	`payload_sha256` text NOT NULL,
	`revision` integer NOT NULL DEFAULT 1,
	`status_code` text NOT NULL DEFAULT 'running',
	`base_sha` text,
	`source_kind` text NOT NULL DEFAULT 'structured',
	`source_message_id` text,
	`selected_candidate_id` text,
	`proposal_turn_id` text,
	`report_json` text NOT NULL,
	`evidence_digest` text NOT NULL,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT `fk_improvement_reports_project` FOREIGN KEY (`project_id`) REFERENCES `projects`(`id`) ON DELETE CASCADE,
	CONSTRAINT `fk_improvement_reports_bot` FOREIGN KEY (`bot_id`) REFERENCES `bots`(`bot_id`) ON DELETE CASCADE,
	CONSTRAINT `fk_improvement_reports_conv` FOREIGN KEY (`conversation_id`) REFERENCES `bot_conversations`(`conversation_id`) ON DELETE CASCADE,
	CONSTRAINT `fk_improvement_reports_msg` FOREIGN KEY (`message_id`) REFERENCES `bot_chat_messages`(`message_id`) ON DELETE CASCADE,
	CONSTRAINT `improvement_reports_status_chk` CHECK(`status_code` IN ('running','ready','failed')),
	CONSTRAINT `improvement_reports_revision_chk` CHECK(`revision` >= 1),
	CONSTRAINT `improvement_reports_payload_sha_chk` CHECK(length(`payload_sha256`) = 64 AND `payload_sha256` NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT `improvement_reports_evidence_sha_chk` CHECK(length(`evidence_digest`) = 64 AND `evidence_digest` NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT `improvement_reports_base_sha_chk` CHECK(`base_sha` IS NULL OR (length(`base_sha`) = 40 AND `base_sha` NOT GLOB '*[^0-9a-f]*')),
	CONSTRAINT `improvement_reports_source_kind_chk` CHECK(`source_kind` IN ('structured','message_ref')),
	CONSTRAINT `improvement_reports_json_chk` CHECK(json_valid(`report_json`))
);
--> statement-breakpoint
CREATE UNIQUE INDEX `idx_improvement_reports_idempotency`
ON `improvement_reports` (`project_id`,`bot_id`,`conversation_id`,`client_message_id`);
--> statement-breakpoint
CREATE INDEX `idx_improvement_reports_project_created`
ON `improvement_reports` (`project_id`,`created_at`);
--> statement-breakpoint
CREATE TABLE `improvement_candidates` (
	`report_id` text NOT NULL,
	`revision` integer NOT NULL,
	`candidate_id` text NOT NULL,
	`check_scope` text NOT NULL,
	`check_key` text NOT NULL,
	`action_kind` text NOT NULL,
	`target` text NOT NULL,
	`task` text NOT NULL,
	`risk` text NOT NULL,
	`base_sha` text,
	`evidence_digest` text NOT NULL,
	`measurement_ids_json` text NOT NULL,
	`evidence_refs_json` text NOT NULL,
	`verified_evidence_json` text NOT NULL,
	`proposal_turn_id` text,
	`proposer_id` text NOT NULL,
	`reviewer_id` text,
	`review_turn_id` text,
	`refutation_checks_json` text,
	`counter_evidence_json` text,
	`unchecked_json` text,
	`verdict` text NOT NULL DEFAULT 'needs_check',
	`reason_code` text,
	`approval_id` text,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	PRIMARY KEY(`report_id`,`revision`,`candidate_id`),
	CONSTRAINT `fk_improvement_candidates_report` FOREIGN KEY (`report_id`) REFERENCES `improvement_reports`(`report_id`) ON DELETE CASCADE,
	CONSTRAINT `improvement_candidates_scope_chk` CHECK(`check_scope` IN ('general','coding')),
	CONSTRAINT `improvement_candidates_risk_chk` CHECK(`risk` IN ('low','medium','high')),
	CONSTRAINT `improvement_candidates_verdict_chk` CHECK(`verdict` IN ('proceed','keep','needs_check')),
	CONSTRAINT `improvement_candidates_evidence_sha_chk` CHECK(length(`evidence_digest`) = 64 AND `evidence_digest` NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT `improvement_candidates_base_sha_chk` CHECK(`base_sha` IS NULL OR (length(`base_sha`) = 40 AND `base_sha` NOT GLOB '*[^0-9a-f]*')),
	CONSTRAINT `improvement_candidates_mids_json_chk` CHECK(json_valid(`measurement_ids_json`)),
	CONSTRAINT `improvement_candidates_erefs_json_chk` CHECK(json_valid(`evidence_refs_json`)),
	CONSTRAINT `improvement_candidates_vev_json_chk` CHECK(json_valid(`verified_evidence_json`))
);
--> statement-breakpoint
CREATE UNIQUE INDEX `idx_improvement_candidates_review_turn`
ON `improvement_candidates` (`review_turn_id`)
WHERE `review_turn_id` IS NOT NULL;
--> statement-breakpoint
CREATE UNIQUE INDEX `idx_improvement_candidates_approval`
ON `improvement_candidates` (`approval_id`)
WHERE `approval_id` IS NOT NULL;
--> statement-breakpoint
CREATE TABLE `improvement_refutation_requests` (
	`project_id` text NOT NULL,
	`report_id` text NOT NULL,
	`revision` integer NOT NULL,
	`client_message_id` text NOT NULL,
	`candidate_id` text NOT NULL,
	`expected_revision` integer NOT NULL,
	`payload_sha256` text NOT NULL,
	`review_turn_id` text NOT NULL,
	`created_at` integer NOT NULL,
	PRIMARY KEY(`project_id`,`report_id`,`client_message_id`),
	CONSTRAINT `fk_improvement_refute_req_report` FOREIGN KEY (`report_id`) REFERENCES `improvement_reports`(`report_id`) ON DELETE CASCADE,
	CONSTRAINT `improvement_refute_req_rev_chk` CHECK(`revision` >= 1 AND `expected_revision` >= 1),
	CONSTRAINT `improvement_refute_req_sha_chk` CHECK(length(`payload_sha256`) = 64 AND `payload_sha256` NOT GLOB '*[^0-9a-f]*')
);
--> statement-breakpoint
CREATE UNIQUE INDEX `idx_improvement_refute_req_turn`
ON `improvement_refutation_requests` (`review_turn_id`);

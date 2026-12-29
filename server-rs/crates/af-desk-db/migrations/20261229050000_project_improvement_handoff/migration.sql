CREATE TABLE `improvement_selection_requests` (
	`project_id` text NOT NULL,
	`report_id` text NOT NULL,
	`revision` integer NOT NULL,
	`client_message_id` text NOT NULL,
	`candidate_id` text NOT NULL,
	`expected_revision` integer NOT NULL,
	`request_sha256` text NOT NULL,
	`approval_id` text NOT NULL,
	`run_id` text NOT NULL,
	`step_id` text NOT NULL,
	`action_class` text NOT NULL,
	`policy_epoch` integer NOT NULL,
	`payload_sha256` text NOT NULL,
	`base_sha` text,
	`evidence_digest` text NOT NULL,
	`review_turn_id` text NOT NULL,
	`reviewer_id` text NOT NULL,
	`review_evidence_digest` text NOT NULL,
	`delegation_id` text,
	`handoff_status` text NOT NULL DEFAULT 'pending',
	`handoff_ref` text,
	`created_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	PRIMARY KEY(`project_id`,`report_id`,`client_message_id`),
	CONSTRAINT `fk_improvement_sel_req_report` FOREIGN KEY (`report_id`) REFERENCES `improvement_reports`(`report_id`) ON DELETE CASCADE,
	CONSTRAINT `fk_improvement_sel_req_approval` FOREIGN KEY (`approval_id`) REFERENCES `bot_approvals`(`approval_id`),
	CONSTRAINT `improvement_sel_req_rev_chk` CHECK(`revision` >= 1 AND `expected_revision` >= 1),
	CONSTRAINT `improvement_sel_req_epoch_chk` CHECK(`policy_epoch` >= 1),
	CONSTRAINT `improvement_sel_req_req_sha_chk` CHECK(length(`request_sha256`) = 64 AND `request_sha256` NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT `improvement_sel_req_payload_sha_chk` CHECK(length(`payload_sha256`) = 64 AND `payload_sha256` NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT `improvement_sel_req_ev_sha_chk` CHECK(length(`evidence_digest`) = 64 AND `evidence_digest` NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT `improvement_sel_req_rev_ev_sha_chk` CHECK(length(`review_evidence_digest`) = 64 AND `review_evidence_digest` NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT `improvement_sel_req_base_sha_chk` CHECK(`base_sha` IS NULL OR (length(`base_sha`) = 40 AND `base_sha` NOT GLOB '*[^0-9a-f]*')),
	CONSTRAINT `improvement_sel_req_action_class_chk` CHECK(`action_class` IN ('draft_local','write_scoped','af_delegate')),
	CONSTRAINT `improvement_sel_req_handoff_status_chk` CHECK(`handoff_status` IN ('pending','denied','executed','submitted'))
);
--> statement-breakpoint
CREATE UNIQUE INDEX `idx_improvement_sel_req_report_rev`
ON `improvement_selection_requests` (`report_id`,`revision`);
--> statement-breakpoint
CREATE UNIQUE INDEX `idx_improvement_sel_req_approval`
ON `improvement_selection_requests` (`approval_id`);
--> statement-breakpoint
CREATE UNIQUE INDEX `idx_improvement_sel_req_run`
ON `improvement_selection_requests` (`run_id`);
--> statement-breakpoint
CREATE UNIQUE INDEX `idx_improvement_sel_req_step`
ON `improvement_selection_requests` (`step_id`);
--> statement-breakpoint
CREATE TRIGGER `trg_improvement_reports_before_delete_void_approvals`
BEFORE DELETE ON `improvement_reports`
BEGIN
	UPDATE `bot_approvals`
	SET `status` = 'void'
	WHERE `status` IN ('pending','approved')
		AND `consumed_at` IS NULL
		AND `approval_id` IN (
			SELECT `approval_id` FROM `improvement_selection_requests`
			WHERE `report_id` = OLD.`report_id`
		);
END;
--> statement-breakpoint
CREATE TRIGGER `trg_improvement_candidates_before_delete_void_approvals`
BEFORE DELETE ON `improvement_candidates`
BEGIN
	UPDATE `bot_approvals`
	SET `status` = 'void'
	WHERE `status` IN ('pending','approved')
		AND `consumed_at` IS NULL
		AND `approval_id` IN (
			SELECT `approval_id` FROM `improvement_selection_requests`
			WHERE `report_id` = OLD.`report_id`
				AND `revision` = OLD.`revision`
				AND `candidate_id` = OLD.`candidate_id`
		);
END;

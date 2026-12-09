CREATE TABLE `af_run_seals` (
	`delegation_id` text PRIMARY KEY NOT NULL,
	`step_id` text NOT NULL,
	`af_run_id` text NOT NULL,
	`repo_id` text NOT NULL,
	`head_commit_sha` text NOT NULL,
	`run_done_event_sha256` text NOT NULL,
	`tamper_verdict_sha256` text NOT NULL,
	`scope_exec_output_sha256` text NOT NULL,
	`composite_artifact_sha256` text NOT NULL,
	`artifact_sha256` text NOT NULL,
	`sealed_at` integer NOT NULL,
	CONSTRAINT `fk_af_run_seals_delegation_id_af_delegations_delegation_id_fk` FOREIGN KEY (`delegation_id`) REFERENCES `af_delegations`(`delegation_id`) ON DELETE CASCADE
);
--> statement-breakpoint
CREATE UNIQUE INDEX `af_run_seals_unique_run_step` ON `af_run_seals` (`af_run_id`,`step_id`);

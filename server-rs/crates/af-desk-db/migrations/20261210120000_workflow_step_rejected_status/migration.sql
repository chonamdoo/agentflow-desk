CREATE TABLE `__workflow_step_executions_new` (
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
	CONSTRAINT "workflow_step_exec_status_chk" CHECK("status" IN ('succeeded','failed','waiting_handoff','skipped','rejected'))
);
--> statement-breakpoint
INSERT INTO `__workflow_step_executions_new` (
	`workflow_run_id`, `step_index`, `attempt`, `kind`, `status`,
	`input_sha256`, `output_sha256`, `output_json`, `llm_calls`,
	`started_at`, `ended_at`
)
SELECT
	`workflow_run_id`, `step_index`, `attempt`, `kind`, `status`,
	`input_sha256`, `output_sha256`, `output_json`, `llm_calls`,
	`started_at`, `ended_at`
FROM `workflow_step_executions`;
--> statement-breakpoint
DROP TABLE `workflow_step_executions`;
--> statement-breakpoint
ALTER TABLE `__workflow_step_executions_new` RENAME TO `workflow_step_executions`;

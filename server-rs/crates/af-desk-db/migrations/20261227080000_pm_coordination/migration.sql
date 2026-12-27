CREATE TABLE IF NOT EXISTS `pm_coordination_claims` (
	`project_id` text NOT NULL,
	`user_turn_id` text NOT NULL,
	`pm_session_id` text NOT NULL,
	`execution_generation` integer NOT NULL DEFAULT 1,
	`coordinator` text NOT NULL,
	`status` text NOT NULL,
	`execution_mode` text NOT NULL,
	`decision_reason` text NOT NULL,
	`observability` text NOT NULL,
	`cancel_scope` text NOT NULL,
	`binding_digest` text NOT NULL,
	`authorized_estop_epoch` integer NOT NULL,
	`max_children` integer NOT NULL DEFAULT 0,
	`active_children` integer NOT NULL DEFAULT 0,
	`dispatched_count` integer NOT NULL DEFAULT 0,
	`last_request_id` text,
	`last_outcome` text,
	`created_at` text NOT NULL,
	`updated_at` text NOT NULL,
	`dispatched_at` text,
	`settled_at` text,
	PRIMARY KEY (`project_id`, `user_turn_id`),
	CONSTRAINT `pm_coord_claims_gen_chk` CHECK(`execution_generation` >= 1),
	CONSTRAINT `pm_coord_claims_coordinator_chk` CHECK(`coordinator` IN ('native', 'desk', 'denied')),
	CONSTRAINT `pm_coord_claims_status_chk` CHECK(`status` IN ('claimed', 'dispatched', 'cancel_requested', 'completed', 'aborted', 'unknown', 'denied')),
	CONSTRAINT `pm_coord_claims_exec_mode_chk` CHECK(`execution_mode` IN ('direct_only', 'native_exclusive', 'host_exclusive', 'denied')),
	CONSTRAINT `pm_coord_claims_reason_chk` CHECK(`decision_reason` IN ('native_verified', 'host_harness_verified', 'unknown_capability', 'binding_changed', 'native_uncontrolled', 'budget_unavailable', 'policy_denied', 'host_harness_disabled', 'explicit_direct_only', 'unknown')),
	CONSTRAINT `pm_coord_claims_obs_chk` CHECK(`observability` IN ('observable', 'unobservable', 'unknown')),
	CONSTRAINT `pm_coord_claims_cancel_chk` CHECK(`cancel_scope` IN ('individual_and_turn', 'turn_only', 'none', 'unknown')),
	CONSTRAINT `pm_coord_claims_epoch_chk` CHECK(`authorized_estop_epoch` >= 0),
	CONSTRAINT `pm_coord_claims_max_children_chk` CHECK(`max_children` BETWEEN 0 AND 2),
	CONSTRAINT `pm_coord_claims_active_children_chk` CHECK(`active_children` >= 0 AND `active_children` <= `max_children`),
	CONSTRAINT `pm_coord_claims_dispatched_chk` CHECK(`dispatched_count` >= 0),
	CONSTRAINT `pm_coord_claims_binding_chk` CHECK(length(`binding_digest`) = 64 AND length(CAST(`binding_digest` AS BLOB)) = 64 AND `binding_digest` NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT `pm_coord_claims_coord_mode_chk` CHECK(
		(`coordinator` = 'native' AND `execution_mode` = 'native_exclusive' AND `observability` != 'unobservable' AND `cancel_scope` != 'none')
		OR (`coordinator` = 'desk' AND `execution_mode` = 'host_exclusive' AND `observability` != 'unobservable' AND `cancel_scope` != 'none')
		OR (`coordinator` = 'denied' AND `execution_mode` IN ('direct_only', 'denied') AND `max_children` = 0 AND `active_children` = 0 AND `dispatched_count` = 0)
	),
	CONSTRAINT `pm_coord_claims_status_state_chk` CHECK(
		(`coordinator` = 'denied' AND `status` = 'denied' AND `settled_at` IS NOT NULL)
		OR (`coordinator` IN ('native', 'desk') AND `status` = 'claimed' AND `dispatched_count` = 0 AND `active_children` = 0 AND `settled_at` IS NULL)
		OR (`coordinator` IN ('native', 'desk') AND `status` IN ('dispatched', 'cancel_requested') AND `dispatched_count` > 0 AND `settled_at` IS NULL)
		OR (`coordinator` IN ('native', 'desk') AND `status` = 'completed' AND `dispatched_count` > 0 AND `active_children` = 0 AND `settled_at` IS NOT NULL)
		OR (`coordinator` IN ('native', 'desk') AND `status` = 'aborted' AND `active_children` = 0 AND `settled_at` IS NOT NULL)
		OR (`coordinator` IN ('native', 'desk') AND `status` = 'unknown' AND `dispatched_count` > 0 AND `settled_at` IS NOT NULL)
	),
	CONSTRAINT `pm_coord_claims_dispatch_ts_chk` CHECK(
		(`dispatched_count` = 0 AND `dispatched_at` IS NULL)
		OR (`dispatched_count` > 0 AND `dispatched_at` IS NOT NULL)
	)
);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `idx_pm_coord_claims_session_status`
	ON `pm_coordination_claims` (`pm_session_id`, `status`);
--> statement-breakpoint
CREATE INDEX IF NOT EXISTS `idx_pm_coord_claims_status_active`
	ON `pm_coordination_claims` (`status`)
	WHERE `status` IN ('claimed', 'dispatched', 'cancel_requested');
--> statement-breakpoint
CREATE UNIQUE INDEX IF NOT EXISTS `uq_pm_coord_claims_last_request_id`
	ON `pm_coordination_claims` (`last_request_id`)
	WHERE `last_request_id` IS NOT NULL;

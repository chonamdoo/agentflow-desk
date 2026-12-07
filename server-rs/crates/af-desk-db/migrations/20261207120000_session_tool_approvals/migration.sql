CREATE TABLE IF NOT EXISTS `session_tool_approvals` (
	`approval_id` text PRIMARY KEY NOT NULL,
	`session_id` text NOT NULL,
	`turn_id` text NOT NULL,
	`provider` text NOT NULL,
	`request_id` text NOT NULL,
	`tool_name` text NOT NULL,
	`tool_input_json` text NOT NULL,
	`risk_level` text NOT NULL,
	`action_hash` text NOT NULL,
	`status` text DEFAULT 'pending' NOT NULL,
	`decision` text,
	`decision_reason` text,
	`decided_by` text,
	`created_at` text NOT NULL,
	`expires_at` text NOT NULL,
	`decided_at` text,
	`consumed_at` text,
	UNIQUE(`session_id`, `turn_id`, `provider`, `request_id`),
	CONSTRAINT `session_tool_approvals_risk_chk` CHECK(`risk_level` IN ('low', 'medium', 'high', 'critical')),
	CONSTRAINT `session_tool_approvals_hash_len_chk` CHECK(length(`action_hash`) = 64),
	CONSTRAINT `session_tool_approvals_input_json_chk` CHECK(json_valid(`tool_input_json`)),
	CONSTRAINT `session_tool_approvals_status_chk` CHECK(`status` IN ('pending', 'approved', 'denied', 'expired', 'consumed')),
	CONSTRAINT `session_tool_approvals_decision_chk` CHECK(`decision` IS NULL OR `decision` IN ('approve', 'deny'))
);
CREATE INDEX IF NOT EXISTS `idx_session_tool_approvals_session_status` ON `session_tool_approvals` (`session_id`, `status`, `created_at`);
CREATE INDEX IF NOT EXISTS `idx_session_tool_approvals_status_expires` ON `session_tool_approvals` (`status`, `expires_at`);

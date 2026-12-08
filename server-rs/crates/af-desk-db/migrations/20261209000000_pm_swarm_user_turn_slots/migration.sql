CREATE TABLE IF NOT EXISTS `pm_swarm_user_turn_slots` (
	`user_turn_id` text PRIMARY KEY NOT NULL,
	`slice_id` text NOT NULL,
	`project_id` text NOT NULL,
	`created_at` text NOT NULL
);
--> statement-breakpoint
CREATE UNIQUE INDEX IF NOT EXISTS `uq_pm_swarm_user_turn_slots_slice_id` ON `pm_swarm_user_turn_slots` (`slice_id`);

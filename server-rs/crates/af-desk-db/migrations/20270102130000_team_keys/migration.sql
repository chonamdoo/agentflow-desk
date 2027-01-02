ALTER TABLE `usage_ledger` ADD COLUMN `team_key` text;
--> statement-breakpoint
CREATE INDEX `usage_ledger_team_key_idx` ON `usage_ledger` (`team_key`) WHERE `team_key` IS NOT NULL;
--> statement-breakpoint
ALTER TABLE `pm_swarm_slices` ADD COLUMN `team_key` text;
--> statement-breakpoint
UPDATE `pm_swarm_slices` SET `team_key` = 'plan:' || `plan_id` WHERE `parent_session_id` IS NOT NULL AND `plan_id` IS NOT NULL;
--> statement-breakpoint
ALTER TABLE `turns` ADD COLUMN `team_key` text;
--> statement-breakpoint
CREATE INDEX `turns_team_key_idx` ON `turns` (`team_key`) WHERE `team_key` IS NOT NULL;
--> statement-breakpoint
UPDATE turns SET team_key = s.team_key FROM pm_swarm_slices s
WHERE turns.session_id = s.session_id AND turns.status IN ('running', 'starting') AND s.team_key IS NOT NULL;
--> statement-breakpoint
UPDATE usage_ledger SET team_key = t.team_key FROM turns t
WHERE t.team_key IS NOT NULL AND usage_ledger.session_id = t.session_id
AND (usage_ledger.turn_id = t.id OR substr(usage_ledger.turn_id, 1, length(t.id) + 1) = t.id || ':');

ALTER TABLE `sessions` ADD `af_run` text;--> statement-breakpoint
ALTER TABLE `sessions` ADD `af_task` text;--> statement-breakpoint
ALTER TABLE `sessions` ADD `af_attempt` integer;--> statement-breakpoint
UPDATE `sessions`
SET `af_run` = COALESCE(
      json_extract(`start_meta`, '$.af_run'),
      json_extract(`start_meta`, '$.meta.af_run'),
      json_extract(`start_meta`, '$.afScope.run'),
      json_extract(`start_meta`, '$.meta.afScope.run')
    ),
    `af_task` = COALESCE(
      json_extract(`start_meta`, '$.afScope.task'),
      json_extract(`start_meta`, '$.meta.afScope.task')
    ),
    `af_attempt` = COALESCE(
      json_extract(`start_meta`, '$.afScope.attempt'),
      json_extract(`start_meta`, '$.meta.afScope.attempt')
    )
WHERE json_valid(`start_meta`);

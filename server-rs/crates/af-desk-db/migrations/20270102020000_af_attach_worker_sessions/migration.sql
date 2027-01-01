CREATE TABLE `af_attach_worker_sessions` (
    `run_id` text NOT NULL,
    `owner_session_id` text NOT NULL,
    `provider` text NOT NULL,
    `state` text NOT NULL CHECK (`state` IN ('running', 'ended')),
    `supervisor_pid` integer NOT NULL,
    `supervisor_pgid` integer NOT NULL,
    `supervisor_start_time` text,
    `supervisor_boot_id` text,
    `created_at` text NOT NULL,
    `updated_at` text NOT NULL,
    PRIMARY KEY (`run_id`, `owner_session_id`)
);

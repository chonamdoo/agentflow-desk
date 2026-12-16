CREATE TABLE `approved_recall_memories` (
	`memory_id` text PRIMARY KEY NOT NULL,
	`approved_by` text NOT NULL,
	`source_session_id` text NOT NULL,
	`source_item_id` text NOT NULL,
	`content_revision` integer NOT NULL,
	`content_sha256` text NOT NULL,
	`project_id` text,
	`target_kind` text NOT NULL,
	`visibility_scope` text NOT NULL,
	`pinned` integer DEFAULT 0 NOT NULL,
	`approved_at` text NOT NULL,
	`status` text NOT NULL,
	`supersedes_id` text,
	`status_reason` text,
	`updated_at` text NOT NULL,
	CONSTRAINT "approved_recall_memories_revision_chk" CHECK("content_revision" >= 1),
	CONSTRAINT "approved_recall_memories_status_chk" CHECK("status" IN ('active', 'revoked', 'superseded', 'invalidated'))
);
--> statement-breakpoint
CREATE INDEX `approved_recall_memories_project_idx` ON `approved_recall_memories` (`project_id`,`status`);--> statement-breakpoint
CREATE TABLE `approved_recall_injections` (
	`session_id` text PRIMARY KEY NOT NULL,
	`turn_id` text NOT NULL,
	`memory_ids` text NOT NULL,
	`planned_ids` text NOT NULL
);

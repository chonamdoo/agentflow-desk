ALTER TABLE `sessions` ADD `deleted_at` integer;
--> statement-breakpoint
DROP TRIGGER IF EXISTS p4_room_reply_room_purged;
--> statement-breakpoint
CREATE TABLE `__new_history_purge` (
	`kind` text NOT NULL,
	`owner_id` text NOT NULL,
	`cursor_seq` integer NOT NULL DEFAULT -1,
	`requested_ms` integer NOT NULL,
	`done` integer NOT NULL DEFAULT 0,
	`finished_ms` integer,
	CONSTRAINT `history_purge_pk` PRIMARY KEY(`kind`, `owner_id`),
	CONSTRAINT "history_purge_kind_chk" CHECK("kind" IN ('room','bot_conversation','session')),
	CONSTRAINT "history_purge_done_chk" CHECK("done" IN (0, 1))
);
--> statement-breakpoint
INSERT INTO `__new_history_purge` (`kind`, `owner_id`, `cursor_seq`, `requested_ms`, `done`, `finished_ms`)
SELECT `kind`, `owner_id`, `cursor_seq`, `requested_ms`, `done`, `finished_ms` FROM `history_purge`;
--> statement-breakpoint
DROP TABLE `history_purge`;
--> statement-breakpoint
ALTER TABLE `__new_history_purge` RENAME TO `history_purge`;
--> statement-breakpoint
CREATE TRIGGER p4_room_reply_room_purged AFTER INSERT ON history_purge WHEN NEW.kind='room' BEGIN
    DELETE FROM p4_room_reply_pairs WHERE room_id=NEW.owner_id;
    DELETE FROM p4_room_reply_origins WHERE room_id=NEW.owner_id;
    DELETE FROM p4_room_reply_requests WHERE room_id=NEW.owner_id;
    DELETE FROM p4_room_reply_chains WHERE room_id=NEW.owner_id;
END;

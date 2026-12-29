ALTER TABLE p4_room_reply_pairs ADD COLUMN outcome TEXT NOT NULL DEFAULT 'pending';
--> statement-breakpoint
ALTER TABLE p4_room_reply_pairs ADD COLUMN resolved_at INTEGER;
--> statement-breakpoint
ALTER TABLE p4_room_reply_pairs ADD COLUMN retry_after TEXT;
--> statement-breakpoint
ALTER TABLE p4_room_reply_pairs ADD COLUMN outcome_generation TEXT;

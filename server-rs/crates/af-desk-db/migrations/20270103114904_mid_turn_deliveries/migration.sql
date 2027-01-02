ALTER TABLE turns ADD COLUMN delivery_state TEXT CHECK (delivery_state IN ('delivered','unsure'));
--> statement-breakpoint
ALTER TABLE queued_messages ADD COLUMN delivery_state TEXT CHECK (delivery_state = 'unsure');
--> statement-breakpoint
CREATE TABLE mid_turn_deliveries (
    delivery_id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL,
    target_turn_id TEXT NOT NULL,
    queued_message_id TEXT NOT NULL,
    UNIQUE (session_id, queued_message_id)
);

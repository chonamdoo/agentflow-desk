CREATE INDEX `items_turn` ON `items` (`session_id`,`thread_id`,`turn_id`);--> statement-breakpoint
CREATE INDEX `items_thread_kind` ON `items` (`session_id`,`thread_id`,`kind`);--> statement-breakpoint
CREATE INDEX `threads_parent_item` ON `threads` (`session_id`,`parent_item_id`);--> statement-breakpoint
CREATE INDEX `turns_thread_started` ON `turns` (`session_id`,`thread_id`,`started_at`);
CREATE VIRTUAL TABLE IF NOT EXISTS `item_search_bigram_fts` USING fts5(
	`grams`,
	content='',
	contentless_delete=1,
	detail='none',
	tokenize='ascii'
);
--> statement-breakpoint
CREATE VIRTUAL TABLE IF NOT EXISTS `item_search_trigram_fts` USING fts5(
	`grams`,
	content='',
	contentless_delete=1,
	detail='none',
	tokenize='ascii'
);
--> statement-breakpoint
CREATE TABLE IF NOT EXISTS `item_search_bigram_state` (
	`id` integer PRIMARY KEY CHECK (`id` = 1),
	`unindexed_upper_rowid` integer NOT NULL,
	`target_rowid` integer NOT NULL,
	`done` integer NOT NULL DEFAULT 0
);
--> statement-breakpoint
INSERT OR REPLACE INTO `item_search_bigram_state` (`id`, `unindexed_upper_rowid`, `target_rowid`, `done`)
VALUES (
	1,
	COALESCE((SELECT MAX(rowid) FROM `items`), 0),
	COALESCE((SELECT MAX(rowid) FROM `items`), 0),
	CASE WHEN EXISTS (SELECT 1 FROM `items`) THEN 0 ELSE 1 END
);

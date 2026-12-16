CREATE TABLE `provider_account_key_generations` (
	`account_id` text PRIMARY KEY,
	`generation` integer NOT NULL,
	CONSTRAINT `provider_account_key_generations_positive_chk` CHECK(`generation` >= 1)
);

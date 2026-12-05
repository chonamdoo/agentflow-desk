CREATE TABLE `bot_mcp_attachments` (
	`bot_id` text NOT NULL,
	`install_id` text NOT NULL,
	`enabled` integer DEFAULT 1 NOT NULL,
	`tool_manifest_sha256` text,
	`updated_at` integer NOT NULL,
	CONSTRAINT `bot_mcp_attachments_pk` PRIMARY KEY(`bot_id`, `install_id`),
	CONSTRAINT `fk_bot_mcp_attachments_install_id_mcp_marketplace_installs_install_id_fk` FOREIGN KEY (`install_id`) REFERENCES `mcp_marketplace_installs`(`install_id`) ON DELETE CASCADE,
	CONSTRAINT "bot_mcp_attachments_enabled_chk" CHECK("enabled" IN (0, 1)),
	CONSTRAINT "bot_mcp_attachments_sha_chk" CHECK("tool_manifest_sha256" IS NULL OR (length("tool_manifest_sha256") = 64 AND "tool_manifest_sha256" NOT GLOB '*[^0-9a-f]*'))
);
--> statement-breakpoint
CREATE TABLE `mcp_install_intents` (
	`intent_id` text PRIMARY KEY,
	`intent_hash` text NOT NULL,
	`catalog_id` text NOT NULL,
	`install_id` text NOT NULL,
	`pinned_version` text NOT NULL,
	`resolved_spec_json` text NOT NULL,
	`target_providers_json` text NOT NULL,
	`target_bot_ids_json` text NOT NULL,
	`policy_epoch` integer NOT NULL,
	`status` text DEFAULT 'pending' NOT NULL,
	`created_at` integer NOT NULL,
	`expires_at` integer NOT NULL,
	`consumed_at` integer,
	CONSTRAINT "mcp_intents_hash_chk" CHECK(length("intent_hash") = 64 AND "intent_hash" NOT GLOB '*[^0-9a-f]*'),
	CONSTRAINT "mcp_intents_spec_json_chk" CHECK(json_valid("resolved_spec_json")),
	CONSTRAINT "mcp_intents_providers_json_chk" CHECK(json_valid("target_providers_json")),
	CONSTRAINT "mcp_intents_bots_json_chk" CHECK(json_valid("target_bot_ids_json")),
	CONSTRAINT "mcp_intents_policy_epoch_chk" CHECK("policy_epoch" >= 0),
	CONSTRAINT "mcp_intents_status_chk" CHECK("status" IN ('pending','consumed','expired'))
);
--> statement-breakpoint
CREATE TABLE `mcp_marketplace_installs` (
	`install_id` text PRIMARY KEY,
	`catalog_id` text NOT NULL,
	`name` text NOT NULL,
	`title_ko` text NOT NULL,
	`publisher` text NOT NULL,
	`trust_tier` text NOT NULL,
	`category` text NOT NULL,
	`transport` text NOT NULL,
	`risk_tier` text NOT NULL,
	`pinned_version` text NOT NULL,
	`enabled` integer DEFAULT 1 NOT NULL,
	`spec_without_secrets_json` text NOT NULL,
	`vault_refs_json` text DEFAULT '{}' NOT NULL,
	`required_secrets_json` text DEFAULT '[]' NOT NULL,
	`target_providers_json` text DEFAULT '[]' NOT NULL,
	`target_bot_ids_json` text DEFAULT '[]' NOT NULL,
	`tool_manifest_sha256` text,
	`last_test_ok` integer,
	`last_test_error` text,
	`last_tool_count` integer,
	`discovered_tools_json` text DEFAULT '[]' NOT NULL,
	`installed_at` integer NOT NULL,
	`updated_at` integer NOT NULL,
	CONSTRAINT "mcp_installs_trust_tier_chk" CHECK("trust_tier" IN ('verified_official','verified_partner','community_pinned')),
	CONSTRAINT "mcp_installs_category_chk" CHECK("category" IN ('dev_code','docs_knowledge','collab_messenger','data_db','browser_qa','cloud_infra')),
	CONSTRAINT "mcp_installs_transport_chk" CHECK("transport" IN ('stdio','streamable-http','sse')),
	CONSTRAINT "mcp_installs_risk_tier_chk" CHECK("risk_tier" IN ('read_only','mutating_requires_approval')),
	CONSTRAINT "mcp_installs_enabled_chk" CHECK("enabled" IN (0, 1)),
	CONSTRAINT "mcp_installs_spec_json_chk" CHECK(json_valid("spec_without_secrets_json")),
	CONSTRAINT "mcp_installs_vault_refs_json_chk" CHECK(json_valid("vault_refs_json")),
	CONSTRAINT "mcp_installs_required_secrets_json_chk" CHECK(json_valid("required_secrets_json")),
	CONSTRAINT "mcp_installs_target_providers_json_chk" CHECK(json_valid("target_providers_json")),
	CONSTRAINT "mcp_installs_target_bot_ids_json_chk" CHECK(json_valid("target_bot_ids_json")),
	CONSTRAINT "mcp_installs_discovered_tools_json_chk" CHECK(json_valid("discovered_tools_json")),
	CONSTRAINT "mcp_installs_manifest_sha_chk" CHECK("tool_manifest_sha256" IS NULL OR (length("tool_manifest_sha256") = 64 AND "tool_manifest_sha256" NOT GLOB '*[^0-9a-f]*')),
	CONSTRAINT "mcp_installs_last_test_ok_chk" CHECK("last_test_ok" IS NULL OR "last_test_ok" IN (0, 1)),
	CONSTRAINT "mcp_installs_last_tool_count_chk" CHECK("last_tool_count" IS NULL OR "last_tool_count" >= 0)
);
--> statement-breakpoint
CREATE INDEX `bot_mcp_attachments_install_idx` ON `bot_mcp_attachments` (`install_id`);--> statement-breakpoint
CREATE INDEX `mcp_intents_status_expires_idx` ON `mcp_install_intents` (`status`,`expires_at`);--> statement-breakpoint
CREATE INDEX `mcp_installs_catalog_idx` ON `mcp_marketplace_installs` (`catalog_id`);
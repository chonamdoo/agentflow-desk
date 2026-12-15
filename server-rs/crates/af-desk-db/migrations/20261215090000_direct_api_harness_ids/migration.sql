PRAGMA foreign_keys=OFF;--> statement-breakpoint
CREATE TABLE `__new_provider_bindings` (
	`binding_id` text PRIMARY KEY,
	`harness` text NOT NULL,
	`model` text NOT NULL,
	`auth_mode` text NOT NULL,
	`vault_ref` text,
	`endpoint` text,
	`adapter` text,
	`account_id` text,
	CONSTRAINT "provider_bindings_harness_chk" CHECK("harness" IN ('claude-code','codex','agy','gemini','grok','ollama','lmstudio','acp','openai-compat','http-media','anthropic-messages','openai-responses','google-generate-content')),
	CONSTRAINT "provider_bindings_auth_mode_chk" CHECK("auth_mode" IN ('host_cli_login','vault_ref','none')),
	CONSTRAINT "provider_bindings_http_auth_mode_chk" CHECK("harness" NOT IN ('openai-compat','http-media') OR "auth_mode" != 'host_cli_login'),
	CONSTRAINT "provider_bindings_vault_ref_mode_chk" CHECK(("auth_mode" = 'vault_ref') = ("vault_ref" IS NOT NULL)),
	CONSTRAINT "provider_bindings_vault_ref_prefix_chk" CHECK("vault_ref" IS NULL OR "vault_ref" GLOB 'vault:*'),
	CONSTRAINT "provider_bindings_endpoint_harness_chk" CHECK("endpoint" IS NULL OR "harness" IN ('ollama','lmstudio','acp','openai-compat','http-media')),
	CONSTRAINT "provider_bindings_endpoint_required_chk" CHECK("harness" NOT IN ('openai-compat','http-media') OR "endpoint" IS NOT NULL),
	CONSTRAINT "provider_bindings_endpoint_url_chk" CHECK("endpoint" IS NULL OR (("endpoint" LIKE 'http:' || char(47) || char(47) || '%' OR "endpoint" LIKE 'https:' || char(47) || char(47) || '%') AND instr("endpoint", '@') = 0 AND instr("endpoint", '?') = 0 AND instr("endpoint", '#') = 0)),
	CONSTRAINT "provider_bindings_adapter_harness_chk" CHECK(("harness" = 'http-media') = ("adapter" IS NOT NULL)),
	CONSTRAINT "provider_bindings_adapter_slug_chk" CHECK("adapter" IS NULL OR (length("adapter") BETWEEN 1 AND 63 AND substr("adapter", 1, 1) GLOB '[a-z0-9]' AND "adapter" NOT GLOB '*[^a-z0-9-]*')),
	CONSTRAINT `fk_provider_bindings_account_id_provider_accounts_id_fk` FOREIGN KEY (`account_id`) REFERENCES `provider_accounts`(`id`)
);
--> statement-breakpoint
INSERT INTO `__new_provider_bindings`(`binding_id`, `harness`, `model`, `auth_mode`, `vault_ref`, `endpoint`, `adapter`, `account_id`) SELECT `binding_id`, `harness`, `model`, `auth_mode`, `vault_ref`, `endpoint`, `adapter`, `account_id` FROM `provider_bindings`;--> statement-breakpoint
DROP TABLE `provider_bindings`;--> statement-breakpoint
ALTER TABLE `__new_provider_bindings` RENAME TO `provider_bindings`;--> statement-breakpoint
PRAGMA foreign_keys=ON;

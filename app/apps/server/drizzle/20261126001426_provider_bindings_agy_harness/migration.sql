PRAGMA foreign_keys=OFF;--> statement-breakpoint
CREATE TABLE `__new_provider_bindings` (
	`binding_id` text PRIMARY KEY,
	`harness` text NOT NULL,
	`model` text NOT NULL,
	`auth_mode` text NOT NULL,
	`vault_ref` text,
	`endpoint` text,
	CONSTRAINT "provider_bindings_harness_chk" CHECK("harness" IN ('claude-code','codex','agy','gemini','grok','ollama','lmstudio','acp')),
	CONSTRAINT "provider_bindings_auth_mode_chk" CHECK("auth_mode" IN ('host_cli_login','vault_ref','none')),
	CONSTRAINT "provider_bindings_vault_ref_mode_chk" CHECK(("auth_mode" = 'vault_ref') = ("vault_ref" IS NOT NULL)),
	CONSTRAINT "provider_bindings_vault_ref_prefix_chk" CHECK("vault_ref" IS NULL OR "vault_ref" GLOB 'vault:*'),
	CONSTRAINT "provider_bindings_endpoint_harness_chk" CHECK("endpoint" IS NULL OR "harness" IN ('ollama','lmstudio','acp')),
	CONSTRAINT "provider_bindings_endpoint_url_chk" CHECK("endpoint" IS NULL OR (("endpoint" LIKE 'http:' || char(47) || char(47) || '%' OR "endpoint" LIKE 'https:' || char(47) || char(47) || '%') AND instr("endpoint", '@') = 0 AND instr("endpoint", '?') = 0 AND instr("endpoint", '#') = 0))
);
--> statement-breakpoint
INSERT INTO `__new_provider_bindings`(`binding_id`, `harness`, `model`, `auth_mode`, `vault_ref`, `endpoint`) SELECT `binding_id`, `harness`, `model`, `auth_mode`, `vault_ref`, `endpoint` FROM `provider_bindings`;--> statement-breakpoint
DROP TABLE `provider_bindings`;--> statement-breakpoint
ALTER TABLE `__new_provider_bindings` RENAME TO `provider_bindings`;--> statement-breakpoint
PRAGMA foreign_keys=ON;
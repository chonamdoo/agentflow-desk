import type { AccountAuthMode, ProfileIsolation } from "@codeden/contracts";
import { sql } from "drizzle-orm";
import { check, index, integer, sqliteTable, text } from "drizzle-orm/sqlite-core";

export const providerAccounts = sqliteTable(
  "provider_accounts",
  {
    id: text("id").primaryKey(),
    providerKind: text("provider_kind").notNull(),
    label: text("label").notNull(),
    authMode: text("auth_mode").$type<AccountAuthMode>().notNull(),
    profileIsolation: text("profile_isolation").$type<ProfileIsolation>().notNull(),
    profileDir: text("profile_dir"),
    vaultSecretRef: text("vault_secret_ref"),
    endpointUrl: text("endpoint_url"),
    enabled: integer("enabled", { mode: "boolean" }).notNull().default(true),
    priority: integer("priority").notNull().default(0),
    defaultModel: text("default_model"),
    defaultEffort: text("default_effort"),
    createdAt: text("created_at").notNull(),
    updatedAt: text("updated_at").notNull(),
    archivedAt: text("archived_at"),
  },
  (t) => [
    index("provider_accounts_kind_priority").on(t.providerKind, t.priority),
    check(
      "provider_accounts_auth_mode_chk",
      sql`${t.authMode} IN ('subscription_cli','api_key','local_none')`,
    ),
    check(
      "provider_accounts_isolation_chk",
      sql`${t.profileIsolation} IN ('host_default','isolated_dir')`,
    ),
    check(
      "provider_accounts_vault_ref_chk",
      sql`(${t.authMode} = 'api_key') = (${t.vaultSecretRef} IS NOT NULL)`,
    ),
    check(
      "provider_accounts_vault_prefix_chk",
      sql`${t.vaultSecretRef} IS NULL OR ${t.vaultSecretRef} GLOB 'vault:*'`,
    ),
    check(
      "provider_accounts_local_isolation_chk",
      sql`${t.providerKind} NOT IN ('openai_compat','ollama','lmstudio') OR ${t.authMode} != 'subscription_cli'`,
    ),
    check(
      "provider_accounts_isolated_dir_chk",
      sql`(${t.profileIsolation} = 'isolated_dir') = (${t.profileDir} IS NOT NULL)`,
    ),
  ],
);

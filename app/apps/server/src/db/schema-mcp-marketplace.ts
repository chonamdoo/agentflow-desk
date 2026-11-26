import { sql } from "drizzle-orm";
import { check, index, integer, primaryKey, sqliteTable, text } from "drizzle-orm/sqlite-core";

export const mcpMarketplaceInstalls = sqliteTable(
  "mcp_marketplace_installs",
  {
    installId: text("install_id").primaryKey(),
    catalogId: text("catalog_id").notNull(),
    name: text("name").notNull(),
    titleKo: text("title_ko").notNull(),
    publisher: text("publisher").notNull(),
    trustTier: text("trust_tier").notNull(),
    category: text("category").notNull(),
    transport: text("transport").notNull(),
    riskTier: text("risk_tier").notNull(),
    pinnedVersion: text("pinned_version").notNull(),
    enabled: integer("enabled").notNull().default(1),
    specWithoutSecretsJson: text("spec_without_secrets_json").notNull(),
    vaultRefsJson: text("vault_refs_json").notNull().default("{}"),
    requiredSecretsJson: text("required_secrets_json").notNull().default("[]"),
    targetProvidersJson: text("target_providers_json").notNull().default("[]"),
    targetBotIdsJson: text("target_bot_ids_json").notNull().default("[]"),
    toolManifestSha256: text("tool_manifest_sha256"),
    lastTestOk: integer("last_test_ok"),
    lastTestError: text("last_test_error"),
    lastToolCount: integer("last_tool_count"),
    discoveredToolsJson: text("discovered_tools_json").notNull().default("[]"),
    installedAt: integer("installed_at").notNull(),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    check(
      "mcp_installs_trust_tier_chk",
      sql`${t.trustTier} IN ('verified_official','verified_partner','community_pinned')`,
    ),
    check(
      "mcp_installs_category_chk",
      sql`${t.category} IN ('dev_code','docs_knowledge','collab_messenger','data_db','browser_qa','cloud_infra')`,
    ),
    check("mcp_installs_transport_chk", sql`${t.transport} IN ('stdio','streamable-http','sse')`),
    check(
      "mcp_installs_risk_tier_chk",
      sql`${t.riskTier} IN ('read_only','mutating_requires_approval')`,
    ),
    check("mcp_installs_enabled_chk", sql`${t.enabled} IN (0, 1)`),
    check("mcp_installs_spec_json_chk", sql`json_valid(${t.specWithoutSecretsJson})`),
    check("mcp_installs_vault_refs_json_chk", sql`json_valid(${t.vaultRefsJson})`),
    check("mcp_installs_required_secrets_json_chk", sql`json_valid(${t.requiredSecretsJson})`),
    check("mcp_installs_target_providers_json_chk", sql`json_valid(${t.targetProvidersJson})`),
    check("mcp_installs_target_bot_ids_json_chk", sql`json_valid(${t.targetBotIdsJson})`),
    check("mcp_installs_discovered_tools_json_chk", sql`json_valid(${t.discoveredToolsJson})`),
    check(
      "mcp_installs_manifest_sha_chk",
      sql`${t.toolManifestSha256} IS NULL OR (length(${t.toolManifestSha256}) = 64 AND ${t.toolManifestSha256} NOT GLOB '*[^0-9a-f]*')`,
    ),
    check(
      "mcp_installs_last_test_ok_chk",
      sql`${t.lastTestOk} IS NULL OR ${t.lastTestOk} IN (0, 1)`,
    ),
    check(
      "mcp_installs_last_tool_count_chk",
      sql`${t.lastToolCount} IS NULL OR ${t.lastToolCount} >= 0`,
    ),
    index("mcp_installs_catalog_idx").on(t.catalogId),
  ],
);

export const mcpInstallIntents = sqliteTable(
  "mcp_install_intents",
  {
    intentId: text("intent_id").primaryKey(),
    intentHash: text("intent_hash").notNull(),
    catalogId: text("catalog_id").notNull(),
    installId: text("install_id").notNull(),
    pinnedVersion: text("pinned_version").notNull(),
    resolvedSpecJson: text("resolved_spec_json").notNull(),
    targetProvidersJson: text("target_providers_json").notNull(),
    targetBotIdsJson: text("target_bot_ids_json").notNull(),
    policyEpoch: integer("policy_epoch").notNull(),
    status: text("status").notNull().default("pending"),
    createdAt: integer("created_at").notNull(),
    expiresAt: integer("expires_at").notNull(),
    consumedAt: integer("consumed_at"),
  },
  (t) => [
    check(
      "mcp_intents_hash_chk",
      sql`length(${t.intentHash}) = 64 AND ${t.intentHash} NOT GLOB '*[^0-9a-f]*'`,
    ),
    check("mcp_intents_spec_json_chk", sql`json_valid(${t.resolvedSpecJson})`),
    check("mcp_intents_providers_json_chk", sql`json_valid(${t.targetProvidersJson})`),
    check("mcp_intents_bots_json_chk", sql`json_valid(${t.targetBotIdsJson})`),
    check("mcp_intents_policy_epoch_chk", sql`${t.policyEpoch} >= 0`),
    check("mcp_intents_status_chk", sql`${t.status} IN ('pending','consumed','expired')`),
    index("mcp_intents_status_expires_idx").on(t.status, t.expiresAt),
  ],
);

export const botMcpAttachments = sqliteTable(
  "bot_mcp_attachments",
  {
    botId: text("bot_id").notNull(),
    installId: text("install_id")
      .notNull()
      .references(() => mcpMarketplaceInstalls.installId, { onDelete: "cascade" }),
    enabled: integer("enabled").notNull().default(1),
    toolManifestSha256: text("tool_manifest_sha256"),
    updatedAt: integer("updated_at").notNull(),
  },
  (t) => [
    primaryKey({ columns: [t.botId, t.installId] }),
    check("bot_mcp_attachments_enabled_chk", sql`${t.enabled} IN (0, 1)`),
    check(
      "bot_mcp_attachments_sha_chk",
      sql`${t.toolManifestSha256} IS NULL OR (length(${t.toolManifestSha256}) = 64 AND ${t.toolManifestSha256} NOT GLOB '*[^0-9a-f]*')`,
    ),
    index("bot_mcp_attachments_install_idx").on(t.installId),
  ],
);

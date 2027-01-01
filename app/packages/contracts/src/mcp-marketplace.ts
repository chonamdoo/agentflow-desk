import { z } from "zod";
import { McpServerSpec } from "./agent-config";
import { McpServerTestResult, McpTestTool } from "./agent-config-mcp-test";
import { CANONICAL_ACTION_CLASSES } from "./bots/schemas";

export const MCP_CATALOG_DISPLAY_EXTRA_ACTION_CLASSES = [
  "send_message",
  "browser_read",
  "browser_interact",
] as const;

export const McpCatalogDisplayActionClass = z.enum([
  ...CANONICAL_ACTION_CLASSES,
  ...MCP_CATALOG_DISPLAY_EXTRA_ACTION_CLASSES,
]);
export type McpCatalogDisplayActionClass = z.infer<typeof McpCatalogDisplayActionClass>;

const SHELL_METACHAR_RE = /(?:[;|&`<>]|\$\(|\$(?!\{[A-Za-z_][A-Za-z0-9_]*\})|\r|\n|\0)/;
const UNPINNED_VERSION_RE = /^(?:latest|next|canary|beta|alpha|rc|\*|x)$/i;
const RANGE_PREFIX_RE = /^[\^~><=]/;

export const McpCatalogEntryId = z.string().regex(/^[a-z0-9][a-z0-9-]{1,62}$/);
export type McpCatalogEntryId = z.infer<typeof McpCatalogEntryId>;

export const McpMarketplaceInstallId = z.string().regex(/^[a-z0-9][a-z0-9-]{1,62}$/);
export type McpMarketplaceInstallId = z.infer<typeof McpMarketplaceInstallId>;

export const McpVaultRefSchema = z.string().regex(/^vault:mcp\.[a-z0-9-]+(\.[A-Za-z0-9_-]+)+$/);
export type McpVaultRef = z.infer<typeof McpVaultRefSchema>;

export const McpMarketplaceTrustTier = z.enum([
  "verified_official",
  "verified_partner",
  "community_pinned",
]);
export type McpMarketplaceTrustTier = z.infer<typeof McpMarketplaceTrustTier>;

export const McpMarketplaceCategory = z.enum([
  "dev_code",
  "docs_knowledge",
  "collab_messenger",
  "data_db",
  "browser_qa",
  "cloud_infra",
]);
export type McpMarketplaceCategory = z.infer<typeof McpMarketplaceCategory>;

export const McpMarketplaceTransport = z.enum(["stdio", "streamable-http", "sse"]);
export type McpMarketplaceTransport = z.infer<typeof McpMarketplaceTransport>;

export const McpMarketplaceHostCompat = z.enum(["local_mac", "cloud_vm", "both"]);
export type McpMarketplaceHostCompat = z.infer<typeof McpMarketplaceHostCompat>;

export const McpMarketplaceRiskTier = z.enum(["read_only", "mutating_requires_approval"]);
export type McpMarketplaceRiskTier = z.infer<typeof McpMarketplaceRiskTier>;

export const McpMarketplaceProviderTarget = z.string().min(1);
export type McpMarketplaceProviderTarget = z.infer<typeof McpMarketplaceProviderTarget>;

export const McpMarketplaceHostKind = z.enum(["local_mac", "cloud_vm"]);
export type McpMarketplaceHostKind = z.infer<typeof McpMarketplaceHostKind>;

export function isPinnedExactVersion(version: string): boolean {
  const trimmed = version.trim();
  if (trimmed.length === 0 || /\s/.test(trimmed)) return false;
  if (SHELL_METACHAR_RE.test(trimmed)) return false;
  if (UNPINNED_VERSION_RE.test(trimmed)) return false;
  if (RANGE_PREFIX_RE.test(trimmed)) return false;
  if (trimmed.includes("*") || trimmed.includes("||")) return false;
  return /^[A-Za-z0-9][A-Za-z0-9._-]{0,79}$/.test(trimmed);
}

export function containsShellMetacharacters(value: string): boolean {
  return SHELL_METACHAR_RE.test(value);
}

export const McpMarketplacePinnedPackage = z
  .object({
    registry: z.enum(["npm", "pypi", "oci", "remote"]),
    name: z
      .string()
      .min(1)
      .max(160)
      .refine((v) => !containsShellMetacharacters(v) && !/\s/.test(v), {
        message: "Package name must not contain whitespace or shell metacharacters",
      }),
    exactVersion: z
      .string()
      .min(1)
      .max(80)
      .refine((v) => isPinnedExactVersion(v), {
        message: "Package version must be strictly pinned (no latest, ^, ~, *, or ranges)",
      }),
    integritySha256: z
      .string()
      .regex(/^[0-9a-f]{64}$/)
      .nullable()
      .optional(),
  })
  .strict();
export type McpMarketplacePinnedPackage = z.infer<typeof McpMarketplacePinnedPackage>;

export const McpMarketplaceRequiredSecret = z
  .object({
    envOrHeader: z
      .string()
      .min(1)
      .max(100)
      .regex(/^[A-Za-z_][A-Za-z0-9_-]*$/),
    labelKo: z.string().min(1).max(120),
    kind: z.enum(["env", "bearer", "header"]),
    headerName: z.string().min(1).max(100).nullable().optional(),
    required: z.boolean(),
    helpUrl: z.url().nullable().optional(),
  })
  .strict();
export type McpMarketplaceRequiredSecret = z.infer<typeof McpMarketplaceRequiredSecret>;

export const McpMarketplaceConfigField = z
  .object({
    key: z
      .string()
      .min(1)
      .max(80)
      .regex(/^[A-Za-z_][A-Za-z0-9_]*$/),
    labelKo: z.string().min(1).max(120),
    placeholder: z.string().max(200).optional(),
    defaultValue: z.string().max(400).nullable().optional(),
    required: z.boolean(),
    kind: z.enum(["text", "path", "url"]),
  })
  .strict();
export type McpMarketplaceConfigField = z.infer<typeof McpMarketplaceConfigField>;

export const McpMarketplaceCommandTemplate = z
  .object({
    command: z
      .string()
      .min(1)
      .max(160)
      .refine((v) => !containsShellMetacharacters(v) && !/\s/.test(v), {
        message: "Command must be a single executable without shell metacharacters",
      }),
    args: z
      .array(
        z
          .string()
          .max(400)
          .refine((v) => !containsShellMetacharacters(v), {
            message: "Command arguments must not contain shell metacharacters",
          }),
      )
      .max(32),
    env: z.record(z.string(), z.string()).nullable().optional(),
  })
  .strict();
export type McpMarketplaceCommandTemplate = z.infer<typeof McpMarketplaceCommandTemplate>;

export const McpCatalogEntrySchema = z
  .object({
    id: McpCatalogEntryId,
    name: z.string().min(1).max(80),
    titleKo: z.string().min(1).max(120),
    summaryKo: z.string().min(1).max(300),
    publisher: z.string().min(1).max(100),
    trustTier: McpMarketplaceTrustTier,
    category: McpMarketplaceCategory,
    transport: McpMarketplaceTransport,
    hostCompat: McpMarketplaceHostCompat,
    riskTier: McpMarketplaceRiskTier,
    defaultActionClasses: z.array(McpCatalogDisplayActionClass).min(1).max(12),
    pinnedPackage: McpMarketplacePinnedPackage.optional(),
    commandTemplate: McpMarketplaceCommandTemplate.nullable().optional(),
    urlTemplate: z
      .url()
      .refine((v) => v.startsWith("https://"), {
        message: "Remote MCP endpoint must use https://",
      })
      .nullable()
      .optional(),
    requiredSecrets: z.array(McpMarketplaceRequiredSecret).max(16),
    configFields: z.array(McpMarketplaceConfigField).max(16),
    expectedToolsPreview: z.array(z.string().min(1).max(100)).max(32),
    tags: z.array(z.string().min(1).max(40)).max(16),
  })
  .strict()
  .superRefine((entry, ctx) => {
    if (entry.transport === "stdio") {
      if (!entry.commandTemplate) {
        ctx.addIssue({
          code: "custom",
          path: ["commandTemplate"],
          message: "stdio entry requires commandTemplate",
        });
      }
      if (!entry.pinnedPackage) {
        ctx.addIssue({
          code: "custom",
          path: ["pinnedPackage"],
          message: "stdio entry requires pinnedPackage with exactVersion",
        });
      } else if (entry.pinnedPackage.registry === "remote") {
        ctx.addIssue({
          code: "custom",
          path: ["pinnedPackage", "registry"],
          message: "stdio entry cannot use remote pinnedPackage registry",
        });
      }
    } else if (!entry.urlTemplate) {
      ctx.addIssue({
        code: "custom",
        path: ["urlTemplate"],
        message: "HTTP/SSE entry requires urlTemplate",
      });
    }
  });
export type McpCatalogEntry = z.infer<typeof McpCatalogEntrySchema>;

export const McpMarketplaceRemoteCatalogPayload = z
  .object({
    schemaVersion: z.literal(1),
    generatedAt: z.string().min(1).max(64).optional(),
    entries: z.array(McpCatalogEntrySchema).min(1).max(200),
  })
  .strict();
export type McpMarketplaceRemoteCatalogPayload = z.infer<typeof McpMarketplaceRemoteCatalogPayload>;

export const McpMarketplaceCatalogResponse = z
  .object({
    entries: z.array(z.unknown()),
    source: z.enum(["builtin", "remote_cached"]),
    currentHostKind: McpMarketplaceHostKind,
    remoteUpdatedAt: z.number().int().nonnegative().nullable(),
  })
  .strict()
  .transform(
    (
      catalog,
    ): Omit<typeof catalog, "entries"> & {
      entries: McpCatalogEntry[];
      hiddenEntries?: number;
    } => {
      const entries = catalog.entries.flatMap((entry) => {
        const parsed = McpCatalogEntrySchema.safeParse(entry);
        return parsed.success ? [parsed.data] : [];
      });
      return { ...catalog, entries, hiddenEntries: catalog.entries.length - entries.length };
    },
  );
export type McpMarketplaceCatalogResponse = z.infer<typeof McpMarketplaceCatalogResponse>;

export const McpMarketplacePreviewRequest = z
  .object({
    catalogId: McpCatalogEntryId,
    installId: McpMarketplaceInstallId.optional(),
    configValues: z.record(z.string(), z.string().max(1000)).default({}),
    targetProviders: z.array(McpMarketplaceProviderTarget).optional(),
    targetBotIds: z.array(z.string().min(1).max(128)).default([]),
  })
  .strict();
export type McpMarketplacePreviewRequest = z.infer<typeof McpMarketplacePreviewRequest>;

export const McpMarketplacePreviewResponse = z
  .object({
    intentId: z.string().min(1),
    intentHash: z.string().regex(/^[0-9a-f]{64}$/),
    expiresAt: z.number().int().positive(),
    catalogId: McpCatalogEntryId,
    installId: McpMarketplaceInstallId,
    pinnedVersion: z.string().min(1),
    transport: McpMarketplaceTransport,
    hostCompat: McpMarketplaceHostCompat,
    currentHostKind: McpMarketplaceHostKind,
    hostCompatible: z.boolean(),
    riskTier: McpMarketplaceRiskTier,
    defaultActionClasses: z.array(McpCatalogDisplayActionClass),
    resolvedSpecWithoutSecrets: McpServerSpec,
    requiredSecrets: z.array(McpMarketplaceRequiredSecret),
    targetProviders: z.array(McpMarketplaceProviderTarget),
    targetBotIds: z.array(z.string()),
    policyEpoch: z.number().int().nonnegative(),
  })
  .strict();
export type McpMarketplacePreviewResponse = z.infer<typeof McpMarketplacePreviewResponse>;

export const McpMarketplacePreviewTestRequest = z
  .object({
    catalogId: McpCatalogEntryId,
    configValues: z.record(z.string(), z.string().max(1000)).default({}),
    secrets: z.record(z.string(), z.string().max(8192)).default({}),
    confirmedByOwner: z.boolean(),
  })
  .strict();
export type McpMarketplacePreviewTestRequest = z.infer<typeof McpMarketplacePreviewTestRequest>;

export const McpMarketplaceInstallRequest = z
  .object({
    intentId: z.string().min(1),
    expectedIntentHash: z.string().regex(/^[0-9a-f]{64}$/),
    confirmedByOwner: z.boolean(),
    secrets: z.record(z.string(), z.string().max(8192)).default({}),
    syncNativeFiles: z.boolean().default(false),
    targetProviders: z.array(McpMarketplaceProviderTarget).optional(),
    targetBotIds: z.array(z.string().min(1).max(128)).optional(),
    configValues: z.record(z.string(), z.string().max(1000)).optional(),
  })
  .strict();
export type McpMarketplaceInstallRequest = z.infer<typeof McpMarketplaceInstallRequest>;

export const McpOAuthStatus = z.object({
  authStatus: z.enum(["connected", "expiring", "expired", "needs_reauth"]).catch("needs_reauth"),
  hasRefreshToken: z.boolean(),
  expiresAt: z.number().int().nullable().optional(),
  lastRefreshErrorCode: z.string().nullable().optional(),
});
export type McpOAuthStatus = z.infer<typeof McpOAuthStatus>;

export const McpOAuthTokenInput = z.object({
  accessToken: z.string().min(1),
  refreshToken: z.string().min(1).optional(),
  tokenEndpoint: z.string().min(1).optional(),
  clientId: z.string().min(1).optional(),
  clientSecret: z.string().min(1).optional(),
  expiresIn: z.number().int().nonnegative().optional(),
});
export type McpOAuthTokenInput = z.infer<typeof McpOAuthTokenInput>;

export const McpOAuthTokenRequest = z.object({
  confirmedByOwner: z.literal(true),
  oauth: McpOAuthTokenInput,
  rememberSecrets: z.literal(true).optional(),
});
export type McpOAuthTokenRequest = z.infer<typeof McpOAuthTokenRequest>;

export const McpVaultWarning = z.object({ code: z.string(), message: z.string() });
export type McpVaultWarning = z.infer<typeof McpVaultWarning>;

export const McpOAuthTokenResponse = z.object({
  vaultWarnings: z.array(McpVaultWarning).optional(),
});
export type McpOAuthTokenResponse = z.infer<typeof McpOAuthTokenResponse>;

export const McpCustomSpec = z.discriminatedUnion("type", [
  z.object({
    type: z.literal("stdio"),
    command: z.string().min(1),
    args: z.array(z.string()),
    env: z.record(z.string(), z.string()).optional(),
  }),
  z.object({
    type: z.enum(["http", "sse"]),
    url: z.string().min(1),
    headers: z.record(z.string(), z.string()).optional(),
  }),
]);
export type McpCustomSpec = z.infer<typeof McpCustomSpec>;

export const McpCustomInstallRequest = z.object({
  catalogId: z.literal("custom"),
  installId: McpMarketplaceInstallId,
  name: z.string().min(1),
  transport: McpMarketplaceTransport,
  pinnedVersion: z.string().min(1),
  specWithoutSecrets: McpCustomSpec,
  secrets: z.record(z.string(), z.string()).default({}),
  confirmedByOwner: z.literal(true),
  targetProviders: z.array(McpMarketplaceProviderTarget).min(1),
  targetBotIds: z.array(z.string().min(1).max(128)).default([]),
  rememberSecrets: z.literal(true).optional(),
});
export type McpCustomInstallRequest = z.input<typeof McpCustomInstallRequest>;

export const McpCustomPreviewTestRequest = z.object({
  catalogId: z.literal("custom"),
  spec: McpCustomSpec,
  secrets: z.record(z.string(), z.string()).default({}),
  confirmedByOwner: z.literal(true),
});
export type McpCustomPreviewTestRequest = z.input<typeof McpCustomPreviewTestRequest>;

export const McpMarketplaceInstallView = z.object({
  installId: McpMarketplaceInstallId,
  catalogId: z.string(),
  name: z.string(),
  titleKo: z.string(),
  publisher: z.string(),
  trustTier: McpMarketplaceTrustTier,
  category: McpMarketplaceCategory,
  transport: McpMarketplaceTransport,
  riskTier: McpMarketplaceRiskTier,
  pinnedVersion: z.string(),
  enabled: z.boolean(),
  specWithoutSecrets: McpServerSpec,
  vaultRefs: z.record(z.string(), McpVaultRefSchema),
  targetProviders: z.array(McpMarketplaceProviderTarget),
  targetBotIds: z.array(z.string()),
  toolManifestSha256: z
    .string()
    .regex(/^[0-9a-f]{64}$/)
    .nullable(),
  lastTestOk: z.boolean().nullable(),
  lastTestError: z.string().nullable(),
  lastToolCount: z.number().int().nonnegative().nullable(),
  discoveredTools: z.array(McpTestTool).default([]),
  installedAt: z.number().int().nonnegative(),
  updatedAt: z.number().int().nonnegative(),
  ownerConfirmed: z.boolean().optional(),
  oauth: McpOAuthStatus.optional(),
  blockedProviders: z
    .array(z.object({ provider: z.string(), code: z.string(), reason: z.string() }))
    .optional(),
});
export type McpMarketplaceInstallView = z.infer<typeof McpMarketplaceInstallView>;

export const McpMarketplaceInstallsResponse = z
  .object({
    installs: z.array(McpMarketplaceInstallView),
  })
  .strict();
export type McpMarketplaceInstallsResponse = z.infer<typeof McpMarketplaceInstallsResponse>;

export const McpMarketplaceToggleRequest = z
  .object({
    enabled: z.boolean().optional(),
    targetProviders: z.array(McpMarketplaceProviderTarget).optional(),
    targetBotIds: z.array(z.string().min(1).max(128)).optional(),
    botId: z.string().min(1).max(128).optional(),
    secrets: z.record(z.string(), z.string().max(8192)).optional(),
  })
  .strict();
export type McpMarketplaceToggleRequest = z.infer<typeof McpMarketplaceToggleRequest>;

export const McpMarketplaceRemoteRefreshRequest = z
  .object({
    url: z.url(),
    expectedSha256: z
      .string()
      .regex(/^[0-9a-f]{64}$/)
      .optional(),
  })
  .strict();
export type McpMarketplaceRemoteRefreshRequest = z.infer<typeof McpMarketplaceRemoteRefreshRequest>;

export const McpMarketplaceRemoteRefreshResponse = z
  .object({
    ok: z.boolean(),
    count: z.number().int().nonnegative(),
    source: z.enum(["builtin", "remote_cached"]),
    updatedAt: z.number().int().nonnegative(),
    error: z.string().optional(),
  })
  .strict();
export type McpMarketplaceRemoteRefreshResponse = z.infer<
  typeof McpMarketplaceRemoteRefreshResponse
>;

export const McpMarketplaceInstallEnvelope = z.object({
  install: McpMarketplaceInstallView,
  vaultWarnings: z.array(McpVaultWarning).optional(),
});
export type McpMarketplaceInstallEnvelope = z.infer<typeof McpMarketplaceInstallEnvelope>;

export const McpMarketplaceTestInstallEnvelope = z.object({
  install: McpMarketplaceInstallView,
  result: McpServerTestResult,
});
export type McpMarketplaceTestInstallEnvelope = z.infer<typeof McpMarketplaceTestInstallEnvelope>;

export const McpMarketplaceUninstallResponse = z.union([
  z.object({
    uninstalled: z.literal(true),
    installId: z.string(),
  }),
  z.object({
    ok: z.literal(true),
    installId: z.string().optional(),
  }),
]);
export type McpMarketplaceUninstallResponse = z.infer<typeof McpMarketplaceUninstallResponse>;

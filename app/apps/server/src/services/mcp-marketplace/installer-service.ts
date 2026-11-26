import { createHash, randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import {
  type HostMode,
  type McpCatalogEntry,
  type McpMarketplaceCatalogResponse,
  type McpMarketplaceHostKind,
  type McpMarketplaceInstallRequest,
  type McpMarketplaceInstallView,
  type McpMarketplacePreviewRequest,
  type McpMarketplacePreviewResponse,
  type McpMarketplacePreviewTestRequest,
  type McpMarketplaceProviderTarget,
  type McpMarketplaceRemoteRefreshRequest,
  type McpMarketplaceRemoteRefreshResponse,
  type McpMarketplaceToggleRequest,
  type McpServerConfig,
  McpServerSpec,
  type McpServerTestResult,
  type McpTestTool,
  McpVaultRefSchema,
} from "@codeden/contracts";
import { eq } from "drizzle-orm";
import { scrubSecretsFromText } from "../../bots/box/credential-broker";
import { isEstopFlagActive } from "../../bots/core/bot-validation";
import type { Db } from "../../db/client";
import {
  botMcpAttachments,
  mcpInstallIntents,
  mcpMarketplaceInstalls,
} from "../../db/schema-mcp-marketplace";
import { validateHttpEndpoint } from "../../security/http-endpoint-gate";
import type { PinnedHttpTransport } from "../../security/pinned-https-stream";
import {
  assertLexicalDestinationAllowed,
  type SsrfPolicyOptions,
} from "../../security/ssrf-policy";
import { redactVaultSecrets } from "../../security/vault-crypto";
import type { SettingsStore } from "../../settings-store";
import type { AgentConfigService } from "../agent-config/agent-config-service";
import { ServiceError } from "../errors";
import { type RunnerPort, toServiceError } from "../runner-port";
import { McpMarketplaceCatalogRegistry } from "./remote-registry";
import {
  buildSafeNativeMcpSpec,
  resolveEphemeralSpecWithSecrets,
  resolveSessionMcpServerConfigs,
  resolveSpecWithoutSecrets,
} from "./secret-injector";
import type { McpVaultStore } from "./vault-store";

const INTENT_TTL_MS = 5 * 60_000;
const MCP_TEST_TIMEOUT_MS = 65_000;

export interface InstallerFaults {
  readonly disableOwnerConfirmCheck?: boolean;
  readonly disableIntentHashCheck?: boolean;
}

let activeInstallerFaults: InstallerFaults | undefined;

export function withInstallerFaultsForTest<T>(
  faults: InstallerFaults,
  fn: () => Promise<T>,
): Promise<T> {
  if (process.env.VITEST !== "true") {
    throw new Error("Installer test faults are forbidden outside VITEST");
  }
  const prev = activeInstallerFaults;
  activeInstallerFaults = Object.freeze({ ...faults });
  return fn().finally(() => {
    activeInstallerFaults = prev;
  });
}

export interface McpMarketplaceServiceDeps {
  readonly db: Db;
  readonly botDb?: DatabaseSync;
  readonly vault: McpVaultStore;
  readonly runner: Pick<RunnerPort, "request">;
  readonly settings: SettingsStore;
  readonly agentConfig?: Pick<AgentConfigService, "mcpUpsert">;
  readonly catalogRegistry?: McpMarketplaceCatalogRegistry;
  readonly getHostKind?: () => McpMarketplaceHostKind;
  readonly getHostMode?: () => HostMode;
  readonly ssrfOptions?: SsrfPolicyOptions;
  readonly remoteTransport?: PinnedHttpTransport;
  readonly now?: () => number;
}

function sha256Hex(text: string): string {
  return createHash("sha256").update(text, "utf8").digest("hex");
}

function computeIntentHash(input: {
  readonly catalogId: string;
  readonly pinnedVersion: string;
  readonly resolvedSpecWithoutSecrets: McpServerSpec;
  readonly targetProviders: readonly McpMarketplaceProviderTarget[];
  readonly targetBotIds: readonly string[];
  readonly policyEpoch: number;
}): string {
  return sha256Hex(
    JSON.stringify([
      input.catalogId,
      input.pinnedVersion,
      input.resolvedSpecWithoutSecrets,
      [...input.targetProviders].sort(),
      [...input.targetBotIds].sort(),
      input.policyEpoch,
    ]),
  );
}

export function computeToolManifestSha256(tools: readonly McpTestTool[]): string {
  const canonical = [...tools]
    .map((t) => ({
      name: t.name,
      title: t.title ?? null,
      description: t.description ?? null,
    }))
    .sort((a, b) => a.name.localeCompare(b.name));
  return sha256Hex(JSON.stringify(canonical));
}

function hasSqliteTable(db: DatabaseSync, tableName: string): boolean {
  const row = db
    .prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ? LIMIT 1")
    .get(tableName);
  return Boolean(row);
}

function defaultHostKind(): McpMarketplaceHostKind {
  return process.platform === "darwin" ? "local_mac" : "cloud_vm";
}

function pinnedVersionLabel(entry: McpCatalogEntry): string {
  if (entry.pinnedPackage) {
    return `${entry.pinnedPackage.registry}:${entry.pinnedPackage.name}@${entry.pinnedPackage.exactVersion}`;
  }
  return entry.urlTemplate ?? "pinned";
}

function isHostCompatible(
  compat: McpCatalogEntry["hostCompat"],
  currentHostKind: McpMarketplaceHostKind,
): boolean {
  return compat === "both" || compat === currentHostKind;
}

function parseJsonStringArray<T extends string>(raw: string): T[] {
  const parsed = JSON.parse(raw) as unknown;
  return Array.isArray(parsed) ? parsed.filter((v): v is T => typeof v === "string") : [];
}

export class McpMarketplaceService {
  readonly catalogRegistry: McpMarketplaceCatalogRegistry;
  private readonly now: () => number;

  constructor(private readonly deps: McpMarketplaceServiceDeps) {
    this.catalogRegistry = deps.catalogRegistry ?? new McpMarketplaceCatalogRegistry();
    this.now = deps.now ?? Date.now;
  }

  getHostMode(): HostMode {
    return this.deps.getHostMode?.() ?? "normal";
  }

  isEstopActive(): boolean {
    if (!this.deps.botDb || !this.deps.botDb.isOpen) return false;
    if (!hasSqliteTable(this.deps.botDb, "desk_flags")) return false;
    return isEstopFlagActive(this.deps.botDb);
  }

  private currentHostKind(): McpMarketplaceHostKind {
    return this.deps.getHostKind?.() ?? defaultHostKind();
  }

  private currentPolicyEpoch(): number {
    if (
      !this.deps.botDb ||
      !this.deps.botDb.isOpen ||
      !hasSqliteTable(this.deps.botDb, "desk_flags")
    ) {
      return 1;
    }
    const row = this.deps.botDb
      .prepare(
        "SELECT value FROM desk_flags WHERE key IN ('policy_epoch', 'estop_epoch') ORDER BY CASE key WHEN 'policy_epoch' THEN 0 ELSE 1 END LIMIT 1",
      )
      .get() as { readonly value?: string } | undefined;
    const parsed = row?.value ? Number(row.value) : 1;
    return Number.isInteger(parsed) && parsed >= 1 ? parsed : 1;
  }

  private assertNotBootHold(action: string): void {
    const mode = this.getHostMode();
    if (mode === "boot-hold") {
      throw new ServiceError(
        409,
        "host_boot_hold",
        `Cannot ${action} while host is in boot-hold mode`,
      );
    }
    if (mode === "quarantine") {
      throw new ServiceError(409, "host_quarantine", `Cannot ${action} while host is quarantined`);
    }
  }

  getCatalog(): McpMarketplaceCatalogResponse {
    const state = this.catalogRegistry.getCatalog();
    return {
      entries: [...state.entries],
      source: state.source,
      currentHostKind: this.currentHostKind(),
      remoteUpdatedAt: state.updatedAt,
    };
  }

  listInstalls(): McpMarketplaceInstallView[] {
    const rows = this.deps.db.select().from(mcpMarketplaceInstalls).all();
    return rows.map((row) => ({
      installId: row.installId,
      catalogId: row.catalogId,
      name: row.name,
      titleKo: row.titleKo,
      publisher: row.publisher,
      trustTier: row.trustTier as McpMarketplaceInstallView["trustTier"],
      category: row.category as McpMarketplaceInstallView["category"],
      transport: row.transport as McpMarketplaceInstallView["transport"],
      riskTier: row.riskTier as McpMarketplaceInstallView["riskTier"],
      pinnedVersion: row.pinnedVersion,
      enabled: row.enabled === 1,
      specWithoutSecrets: McpServerSpec.parse(JSON.parse(row.specWithoutSecretsJson)),
      vaultRefs: JSON.parse(row.vaultRefsJson) as Record<string, string>,
      targetProviders: parseJsonStringArray<McpMarketplaceProviderTarget>(row.targetProvidersJson),
      targetBotIds: parseJsonStringArray<string>(row.targetBotIdsJson),
      toolManifestSha256: row.toolManifestSha256,
      lastTestOk: row.lastTestOk === null ? null : row.lastTestOk === 1,
      lastTestError: row.lastTestError,
      lastToolCount: row.lastToolCount,
      discoveredTools: JSON.parse(row.discoveredToolsJson) as McpTestTool[],
      installedAt: row.installedAt,
      updatedAt: row.updatedAt,
    }));
  }

  getInstall(installId: string): McpMarketplaceInstallView | undefined {
    return this.listInstalls().find((item) => item.installId === installId);
  }

  preview(req: McpMarketplacePreviewRequest): McpMarketplacePreviewResponse {
    const entry = this.catalogRegistry.findEntry(req.catalogId);
    if (!entry) {
      throw new ServiceError(
        404,
        "catalog_entry_not_found",
        `Unknown MCP catalog id: ${req.catalogId}`,
      );
    }
    const specWithoutSecrets = resolveSpecWithoutSecrets(entry, req.configValues);
    if (specWithoutSecrets.type !== "stdio") {
      try {
        assertLexicalDestinationAllowed(specWithoutSecrets.url, {
          allowLoopbackNonReserved: false,
        });
      } catch (error) {
        throw new ServiceError(
          403,
          "ssrf_blocked",
          error instanceof Error ? error.message : "Endpoint rejected by SSRF policy",
        );
      }
      if (!specWithoutSecrets.url.startsWith("https://")) {
        throw new ServiceError(400, "scheme_not_allowed", "Remote MCP endpoint must use https://");
      }
    }

    const installId = req.installId ?? entry.id;
    const pinnedVersion = pinnedVersionLabel(entry);
    const targetProviders = [...new Set(req.targetProviders)];
    const targetBotIds = [...new Set(req.targetBotIds)];
    const policyEpoch = this.currentPolicyEpoch();
    const intentHash = computeIntentHash({
      catalogId: entry.id,
      pinnedVersion,
      resolvedSpecWithoutSecrets: specWithoutSecrets,
      targetProviders,
      targetBotIds,
      policyEpoch,
    });
    const createdAt = this.now();
    const expiresAt = createdAt + INTENT_TTL_MS;
    const intentId = `mcpi_${randomUUID()}`;

    this.deps.db
      .insert(mcpInstallIntents)
      .values({
        intentId,
        intentHash,
        catalogId: entry.id,
        installId,
        pinnedVersion,
        resolvedSpecJson: JSON.stringify(specWithoutSecrets),
        targetProvidersJson: JSON.stringify(targetProviders),
        targetBotIdsJson: JSON.stringify(targetBotIds),
        policyEpoch,
        status: "pending",
        createdAt,
        expiresAt,
        consumedAt: null,
      })
      .run();

    const currentHostKind = this.currentHostKind();
    return {
      intentId,
      intentHash,
      expiresAt,
      catalogId: entry.id,
      installId,
      pinnedVersion,
      transport: entry.transport,
      hostCompat: entry.hostCompat,
      currentHostKind,
      hostCompatible: isHostCompatible(entry.hostCompat, currentHostKind),
      riskTier: entry.riskTier,
      defaultActionClasses: [...entry.defaultActionClasses],
      resolvedSpecWithoutSecrets: specWithoutSecrets,
      requiredSecrets: [...entry.requiredSecrets],
      targetProviders,
      targetBotIds,
      policyEpoch,
    };
  }

  async previewTest(req: McpMarketplacePreviewTestRequest): Promise<McpServerTestResult> {
    this.assertNotBootHold("test MCP preview");
    if (!req.confirmedByOwner && activeInstallerFaults?.disableOwnerConfirmCheck !== true) {
      throw new ServiceError(
        403,
        "unconfirmed_install",
        "Owner confirmation is required before running MCP connection test",
      );
    }
    const entry = this.catalogRegistry.findEntry(req.catalogId);
    if (!entry) {
      throw new ServiceError(
        404,
        "catalog_entry_not_found",
        `Unknown MCP catalog id: ${req.catalogId}`,
      );
    }
    const specWithoutSecrets = resolveSpecWithoutSecrets(entry, req.configValues);
    const { spec, resolvedSecretValues } = await resolveEphemeralSpecWithSecrets({
      specWithoutSecrets,
      vaultRefs: {},
      requiredSecrets: entry.requiredSecrets,
      vault: this.deps.vault,
      inlineSecrets: req.secrets,
    });
    return this.runSandboxedRunnerTest(spec, resolvedSecretValues);
  }

  async install(req: McpMarketplaceInstallRequest): Promise<McpMarketplaceInstallView> {
    this.assertNotBootHold("install MCP server");
    if (!req.confirmedByOwner && activeInstallerFaults?.disableOwnerConfirmCheck !== true) {
      throw new ServiceError(
        403,
        "unconfirmed_install",
        "Owner confirmation is required to install an MCP server",
      );
    }

    const nowMs = this.now();
    const intent = this.deps.db
      .select()
      .from(mcpInstallIntents)
      .where(eq(mcpInstallIntents.intentId, req.intentId))
      .get();
    if (!intent) {
      throw new ServiceError(404, "intent_not_found", `Install intent not found: ${req.intentId}`);
    }
    if (intent.status !== "pending") {
      throw new ServiceError(
        409,
        "intent_already_consumed",
        "Install intent has already been consumed or expired",
      );
    }
    if (intent.expiresAt <= nowMs) {
      this.deps.db
        .update(mcpInstallIntents)
        .set({ status: "expired" })
        .where(eq(mcpInstallIntents.intentId, req.intentId))
        .run();
      throw new ServiceError(409, "intent_expired", "Install intent expired; please preview again");
    }

    const entry = this.catalogRegistry.findEntry(intent.catalogId);
    if (!entry) {
      throw new ServiceError(
        404,
        "catalog_entry_not_found",
        `Unknown MCP catalog id: ${intent.catalogId}`,
      );
    }

    const baseSpec = McpServerSpec.parse(JSON.parse(intent.resolvedSpecJson));
    const intentProviders = parseJsonStringArray<McpMarketplaceProviderTarget>(
      intent.targetProvidersJson,
    );
    const intentBotIds = parseJsonStringArray<string>(intent.targetBotIdsJson);

    const effectiveSpec = req.configValues
      ? resolveSpecWithoutSecrets(entry, req.configValues)
      : baseSpec;
    const effectiveProviders = req.targetProviders
      ? [...new Set(req.targetProviders)]
      : intentProviders;
    const effectiveBotIds = req.targetBotIds ? [...new Set(req.targetBotIds)] : intentBotIds;

    const recomputedHash = computeIntentHash({
      catalogId: intent.catalogId,
      pinnedVersion: intent.pinnedVersion,
      resolvedSpecWithoutSecrets: effectiveSpec,
      targetProviders: effectiveProviders,
      targetBotIds: effectiveBotIds,
      policyEpoch: intent.policyEpoch,
    });

    if (activeInstallerFaults?.disableIntentHashCheck !== true) {
      if (req.expectedIntentHash !== intent.intentHash || recomputedHash !== intent.intentHash) {
        throw new ServiceError(
          409,
          "intent_hash_mismatch",
          "Install configuration changed after preview; please preview and confirm again",
        );
      }
    }

    if (effectiveSpec.type !== "stdio") {
      await validateHttpEndpoint(effectiveSpec.url, {
        mode: "external_download",
        allowLoopback: false,
        ssrfOptions: this.deps.ssrfOptions,
      });
    }

    const consumeRes = this.deps.db.$client
      .prepare(
        `UPDATE mcp_install_intents
            SET status = 'consumed', consumed_at = ?
          WHERE intent_id = ? AND status = 'pending' AND expires_at > ? AND intent_hash = ?`,
      )
      .run(nowMs, req.intentId, nowMs, intent.intentHash);
    if (
      Number(consumeRes.changes) !== 1 &&
      activeInstallerFaults?.disableIntentHashCheck !== true
    ) {
      throw new ServiceError(
        409,
        "intent_already_consumed",
        "Install intent could not be atomically consumed",
      );
    }

    const existingInstall = this.deps.db
      .select()
      .from(mcpMarketplaceInstalls)
      .where(eq(mcpMarketplaceInstalls.installId, intent.installId))
      .get();
    const existingVaultRefs: Record<string, string> = existingInstall
      ? (JSON.parse(existingInstall.vaultRefsJson) as Record<string, string>)
      : {};
    const nextVaultRefs: Record<string, string> = { ...existingVaultRefs };

    for (const [key, rawValue] of Object.entries(req.secrets)) {
      const trimmed = rawValue.trim();
      if (trimmed.length === 0) continue;
      const ref = await this.deps.vault.setSecret(intent.installId, key, trimmed);
      nextVaultRefs[key] = McpVaultRefSchema.parse(ref);
    }

    for (const reqSecret of entry.requiredSecrets) {
      if (!reqSecret.required) continue;
      const ref = nextVaultRefs[reqSecret.envOrHeader];
      if (!ref || !this.deps.vault.hasSecret(ref)) {
        throw new ServiceError(
          400,
          "missing_required_secret",
          `Required secret '${reqSecret.envOrHeader}' must be stored in Vault`,
        );
      }
    }

    const installedAt = existingInstall ? existingInstall.installedAt : nowMs;
    const defaultManifestSha = sha256Hex(
      JSON.stringify(entry.expectedToolsPreview.map((name) => ({ name }))),
    );
    const manifestSha = existingInstall?.toolManifestSha256 ?? defaultManifestSha;

    this.deps.db
      .insert(mcpMarketplaceInstalls)
      .values({
        installId: intent.installId,
        catalogId: entry.id,
        name: entry.name,
        titleKo: entry.titleKo,
        publisher: entry.publisher,
        trustTier: entry.trustTier,
        category: entry.category,
        transport: entry.transport,
        riskTier: entry.riskTier,
        pinnedVersion: intent.pinnedVersion,
        enabled: 1,
        specWithoutSecretsJson: JSON.stringify(effectiveSpec),
        vaultRefsJson: JSON.stringify(nextVaultRefs),
        requiredSecretsJson: JSON.stringify(entry.requiredSecrets),
        targetProvidersJson: JSON.stringify(effectiveProviders),
        targetBotIdsJson: JSON.stringify(effectiveBotIds),
        toolManifestSha256: manifestSha,
        lastTestOk: existingInstall?.lastTestOk ?? null,
        lastTestError: existingInstall?.lastTestError ?? null,
        lastToolCount: existingInstall?.lastToolCount ?? null,
        discoveredToolsJson: existingInstall?.discoveredToolsJson ?? "[]",
        installedAt,
        updatedAt: nowMs,
      })
      .onConflictDoUpdate({
        target: mcpMarketplaceInstalls.installId,
        set: {
          catalogId: entry.id,
          name: entry.name,
          titleKo: entry.titleKo,
          publisher: entry.publisher,
          trustTier: entry.trustTier,
          category: entry.category,
          transport: entry.transport,
          riskTier: entry.riskTier,
          pinnedVersion: intent.pinnedVersion,
          enabled: 1,
          specWithoutSecretsJson: JSON.stringify(effectiveSpec),
          vaultRefsJson: JSON.stringify(nextVaultRefs),
          requiredSecretsJson: JSON.stringify(entry.requiredSecrets),
          targetProvidersJson: JSON.stringify(effectiveProviders),
          targetBotIdsJson: JSON.stringify(effectiveBotIds),
          toolManifestSha256: manifestSha,
          updatedAt: nowMs,
        },
      })
      .run();

    this.syncBotAttachmentsAndConnections({
      installId: intent.installId,
      targetBotIds: effectiveBotIds,
      manifestSha,
      verifiedReadOnly: entry.riskTier === "read_only",
      vaultRefs: nextVaultRefs,
      nowMs,
    });

    if (req.syncNativeFiles && this.deps.agentConfig) {
      const knownSecrets = await this.deps.vault.listKnownSecretValues();
      const safeNativeSpec = buildSafeNativeMcpSpec(entry, effectiveSpec, knownSecrets);
      for (const provider of effectiveProviders) {
        if (provider === "claude" || (provider === "codex" && safeNativeSpec.type !== "sse")) {
          this.deps.agentConfig.mcpUpsert({
            provider,
            scope: "user",
            name: entry.name,
            spec: safeNativeSpec,
          });
        }
      }
    }

    const saved = this.getInstall(intent.installId);
    if (!saved) {
      throw new ServiceError(500, "install_persist_failed", "Failed to read installed MCP server");
    }
    return saved;
  }

  async testInstall(installId: string): Promise<{
    readonly install: McpMarketplaceInstallView;
    readonly result: McpServerTestResult;
  }> {
    this.assertNotBootHold("test installed MCP server");
    const existing = this.deps.db
      .select()
      .from(mcpMarketplaceInstalls)
      .where(eq(mcpMarketplaceInstalls.installId, installId))
      .get();
    if (!existing) {
      throw new ServiceError(
        404,
        "install_not_found",
        `Installed MCP server not found: ${installId}`,
      );
    }

    const specWithoutSecrets = McpServerSpec.parse(JSON.parse(existing.specWithoutSecretsJson));
    const vaultRefs = JSON.parse(existing.vaultRefsJson) as Record<string, string>;
    const requiredSecrets = JSON.parse(
      existing.requiredSecretsJson,
    ) as McpCatalogEntry["requiredSecrets"];

    const { spec, resolvedSecretValues } = await resolveEphemeralSpecWithSecrets({
      specWithoutSecrets,
      vaultRefs,
      requiredSecrets,
      vault: this.deps.vault,
    });

    const result = await this.runSandboxedRunnerTest(spec, resolvedSecretValues);
    const nowMs = this.now();
    const knownSecrets = [
      ...resolvedSecretValues,
      ...(await this.deps.vault.listKnownSecretValues()),
    ];

    if (result.ok) {
      const nextManifestSha = computeToolManifestSha256(result.tools);
      const manifestDrifted =
        existing.toolManifestSha256 !== null && existing.toolManifestSha256 !== nextManifestSha;

      this.deps.db
        .update(mcpMarketplaceInstalls)
        .set({
          toolManifestSha256: nextManifestSha,
          lastTestOk: 1,
          lastTestError: null,
          lastToolCount: result.toolCount,
          discoveredToolsJson: JSON.stringify(result.tools),
          updatedAt: nowMs,
        })
        .where(eq(mcpMarketplaceInstalls.installId, installId))
        .run();

      if (manifestDrifted) {
        this.markBotConnectionManifestDrift(installId, nextManifestSha, nowMs);
      }
    } else {
      const scrubbedErr = this.scrubText(result.error, knownSecrets);
      this.deps.db
        .update(mcpMarketplaceInstalls)
        .set({
          lastTestOk: 0,
          lastTestError: scrubbedErr,
          updatedAt: nowMs,
        })
        .where(eq(mcpMarketplaceInstalls.installId, installId))
        .run();
    }

    const updated = this.getInstall(installId);
    if (!updated) {
      throw new ServiceError(
        404,
        "install_not_found",
        `Installed MCP server not found: ${installId}`,
      );
    }
    return { install: updated, result };
  }

  async toggleInstall(
    installId: string,
    patch: McpMarketplaceToggleRequest,
  ): Promise<McpMarketplaceInstallView> {
    if (patch.enabled !== false) {
      this.assertNotBootHold("modify MCP server configuration");
    }
    const existing = this.deps.db
      .select()
      .from(mcpMarketplaceInstalls)
      .where(eq(mcpMarketplaceInstalls.installId, installId))
      .get();
    if (!existing) {
      throw new ServiceError(
        404,
        "install_not_found",
        `Installed MCP server not found: ${installId}`,
      );
    }

    const nowMs = this.now();
    let targetBotIds = parseJsonStringArray<string>(existing.targetBotIdsJson);
    let targetProviders = parseJsonStringArray<McpMarketplaceProviderTarget>(
      existing.targetProvidersJson,
    );

    if (patch.botId !== undefined) {
      const botSet = new Set(targetBotIds);
      if (patch.enabled === false) {
        botSet.delete(patch.botId);
      } else {
        botSet.add(patch.botId);
      }
      targetBotIds = [...botSet];
    } else if (patch.targetBotIds !== undefined) {
      targetBotIds = [...new Set(patch.targetBotIds)];
    }

    if (patch.targetProviders !== undefined) {
      targetProviders = [...new Set(patch.targetProviders)];
    }

    const vaultRefs = JSON.parse(existing.vaultRefsJson) as Record<string, string>;
    if (patch.secrets) {
      for (const [k, v] of Object.entries(patch.secrets)) {
        const trimmed = v.trim();
        if (trimmed.length === 0) continue;
        vaultRefs[k] = await this.deps.vault.setSecret(installId, k, trimmed);
      }
    }

    const nextEnabled =
      patch.botId !== undefined
        ? existing.enabled
        : patch.enabled !== undefined
          ? patch.enabled
            ? 1
            : 0
          : existing.enabled;

    this.deps.db
      .update(mcpMarketplaceInstalls)
      .set({
        enabled: nextEnabled,
        targetProvidersJson: JSON.stringify(targetProviders),
        targetBotIdsJson: JSON.stringify(targetBotIds),
        vaultRefsJson: JSON.stringify(vaultRefs),
        updatedAt: nowMs,
      })
      .where(eq(mcpMarketplaceInstalls.installId, installId))
      .run();

    const manifestSha =
      existing.toolManifestSha256 ?? sha256Hex(JSON.stringify([{ name: existing.name }]));
    this.syncBotAttachmentsAndConnections({
      installId,
      targetBotIds: nextEnabled === 1 ? targetBotIds : [],
      manifestSha,
      verifiedReadOnly: existing.riskTier === "read_only",
      vaultRefs,
      nowMs,
    });

    const updated = this.getInstall(installId);
    if (!updated) {
      throw new ServiceError(
        404,
        "install_not_found",
        `Installed MCP server not found: ${installId}`,
      );
    }
    return updated;
  }

  uninstall(installId: string): { readonly uninstalled: true; readonly installId: string } {
    const existing = this.deps.db
      .select()
      .from(mcpMarketplaceInstalls)
      .where(eq(mcpMarketplaceInstalls.installId, installId))
      .get();
    if (!existing) {
      throw new ServiceError(
        404,
        "install_not_found",
        `Installed MCP server not found: ${installId}`,
      );
    }

    const nowMs = this.now();
    this.syncBotAttachmentsAndConnections({
      installId,
      targetBotIds: [],
      manifestSha: existing.toolManifestSha256 ?? "0".repeat(64),
      verifiedReadOnly: false,
      vaultRefs: {},
      nowMs,
    });
    this.deps.vault.deleteInstallSecrets(installId);
    this.deps.db
      .delete(mcpMarketplaceInstalls)
      .where(eq(mcpMarketplaceInstalls.installId, installId))
      .run();

    return { uninstalled: true, installId };
  }

  async refreshRemoteCatalog(
    req: McpMarketplaceRemoteRefreshRequest,
  ): Promise<McpMarketplaceRemoteRefreshResponse> {
    this.assertNotBootHold("refresh remote MCP catalog");
    const allowedHosts = this.deps.settings.get().mcp.remoteRegistryHosts;
    return this.catalogRegistry.refreshFromRemote({
      url: req.url,
      allowedHosts,
      expectedSha256: req.expectedSha256,
      transport: this.deps.remoteTransport,
      ssrfOptions: this.deps.ssrfOptions,
    });
  }

  async resolveRuntimeMcpForProvider(provider: string): Promise<McpServerConfig[]> {
    if (this.getHostMode() === "boot-hold" || this.getHostMode() === "quarantine") {
      return [];
    }
    const rows = this.deps.db.select().from(mcpMarketplaceInstalls).all();
    const records = rows.map((row) => ({
      installId: row.installId,
      name: row.name,
      enabled: row.enabled === 1,
      specWithoutSecrets: McpServerSpec.parse(JSON.parse(row.specWithoutSecretsJson)),
      vaultRefs: JSON.parse(row.vaultRefsJson) as Record<string, string>,
      requiredSecrets: JSON.parse(row.requiredSecretsJson) as McpCatalogEntry["requiredSecrets"],
      targetProviders: parseJsonStringArray<McpMarketplaceProviderTarget>(row.targetProvidersJson),
    }));
    return resolveSessionMcpServerConfigs({
      provider,
      records,
      vault: this.deps.vault,
    });
  }

  private async runSandboxedRunnerTest(
    spec: McpServerSpec,
    ephemeralSecrets: readonly string[],
  ): Promise<McpServerTestResult> {
    if (spec.type !== "stdio") {
      await validateHttpEndpoint(spec.url, {
        mode: "external_download",
        allowLoopback: false,
        ssrfOptions: this.deps.ssrfOptions,
        hasMockTransport: Boolean(this.deps.remoteTransport),
      });
    }
    const knownSecrets = [...ephemeralSecrets, ...(await this.deps.vault.listKnownSecretValues())];
    let rawResult: McpServerTestResult;
    try {
      rawResult = await this.deps.runner.request(
        {
          name: "mcp.test",
          spec,
          expandEnv: false,
          stdioEnv: "inherit",
          blockLoopback: true,
          ...(knownSecrets.length > 0 ? { redactSecrets: knownSecrets } : {}),
        },
        MCP_TEST_TIMEOUT_MS,
      );
    } catch (error) {
      throw toServiceError(error);
    }
    if (rawResult.ok) {
      return {
        ...rawResult,
        tools: rawResult.tools.map((tool) => ({
          name: tool.name,
          ...(tool.title ? { title: this.scrubText(tool.title, knownSecrets) } : {}),
          ...(tool.description
            ? { description: this.scrubText(tool.description, knownSecrets) }
            : {}),
        })),
      };
    }
    return {
      ...rawResult,
      error: this.scrubText(rawResult.error, knownSecrets),
      ...(rawResult.stderrTail
        ? { stderrTail: this.scrubText(rawResult.stderrTail, knownSecrets) }
        : {}),
      ...(rawResult.note ? { note: this.scrubText(rawResult.note, knownSecrets) } : {}),
    };
  }

  private scrubText(text: string, secrets: readonly string[]): string {
    const firstPass = redactVaultSecrets(text, secrets);
    return scrubSecretsFromText(firstPass, secrets).text;
  }

  private syncBotAttachmentsAndConnections(input: {
    readonly installId: string;
    readonly targetBotIds: readonly string[];
    readonly manifestSha: string;
    readonly verifiedReadOnly: boolean;
    readonly vaultRefs: Readonly<Record<string, string>>;
    readonly nowMs: number;
  }): void {
    const existingRows = this.deps.db
      .select()
      .from(botMcpAttachments)
      .where(eq(botMcpAttachments.installId, input.installId))
      .all();
    const prevBots = new Set(existingRows.map((r) => r.botId));
    const nextBots = new Set(input.targetBotIds);

    this.deps.db
      .delete(botMcpAttachments)
      .where(eq(botMcpAttachments.installId, input.installId))
      .run();
    for (const botId of nextBots) {
      this.deps.db
        .insert(botMcpAttachments)
        .values({
          botId,
          installId: input.installId,
          enabled: 1,
          toolManifestSha256: input.manifestSha,
          updatedAt: input.nowMs,
        })
        .run();
    }

    const botDb = this.deps.botDb;
    if (!botDb || !botDb.isOpen || !hasSqliteTable(botDb, "bot_connections")) {
      return;
    }

    const connectorId = `mcp:${input.installId}`;
    const primaryVaultRef = Object.values(input.vaultRefs)[0] ?? null;
    const touchedBots = new Set<string>([...prevBots, ...nextBots]);

    for (const botId of prevBots) {
      if (!nextBots.has(botId)) {
        botDb
          .prepare("DELETE FROM bot_connections WHERE bot_id = ? AND connector_id = ?")
          .run(botId, connectorId);
      }
    }

    for (const botId of nextBots) {
      const botExists = botDb
        .prepare("SELECT 1 AS hit FROM bots WHERE bot_id = ? LIMIT 1")
        .get(botId);
      if (!botExists) continue;
      const existingConn = botDb
        .prepare(
          "SELECT tool_manifest_sha256 FROM bot_connections WHERE bot_id = ? AND connector_id = ?",
        )
        .get(botId, connectorId) as { readonly tool_manifest_sha256?: string } | undefined;
      const drifted =
        existingConn?.tool_manifest_sha256 !== undefined &&
        existingConn.tool_manifest_sha256 !== input.manifestSha;
      const verifiedFlag = drifted ? 0 : input.verifiedReadOnly ? 1 : 0;

      botDb
        .prepare(
          `INSERT INTO bot_connections (bot_id, connector_id, tool_manifest_sha256, verified_read_only, vault_ref)
           VALUES (?, ?, ?, ?, ?)
           ON CONFLICT(bot_id, connector_id) DO UPDATE SET
             tool_manifest_sha256 = excluded.tool_manifest_sha256,
             verified_read_only = excluded.verified_read_only,
             vault_ref = excluded.vault_ref`,
        )
        .run(botId, connectorId, input.manifestSha, verifiedFlag, primaryVaultRef);
    }

    for (const botId of touchedBots) {
      botDb
        .prepare("UPDATE bots SET policy_epoch = policy_epoch + 1, updated_at = ? WHERE bot_id = ?")
        .run(input.nowMs, botId);
      if (hasSqliteTable(botDb, "bot_approvals")) {
        botDb
          .prepare(
            "UPDATE bot_approvals SET status = 'void' WHERE bot_id = ? AND status IN ('pending', 'approved')",
          )
          .run(botId);
      }
    }
  }

  private markBotConnectionManifestDrift(
    installId: string,
    nextManifestSha: string,
    nowMs: number,
  ): void {
    this.deps.db
      .update(botMcpAttachments)
      .set({ toolManifestSha256: nextManifestSha, updatedAt: nowMs })
      .where(eq(botMcpAttachments.installId, installId))
      .run();

    const botDb = this.deps.botDb;
    if (!botDb || !botDb.isOpen || !hasSqliteTable(botDb, "bot_connections")) {
      return;
    }

    const connectorId = `mcp:${installId}`;
    const affected = botDb
      .prepare("SELECT bot_id FROM bot_connections WHERE connector_id = ?")
      .all(connectorId) as Array<{ readonly bot_id: string }>;
    botDb
      .prepare("UPDATE bot_connections SET verified_read_only = 0 WHERE connector_id = ?")
      .run(connectorId);
    for (const row of affected) {
      botDb
        .prepare("UPDATE bots SET policy_epoch = policy_epoch + 1, updated_at = ? WHERE bot_id = ?")
        .run(nowMs, row.bot_id);
      if (hasSqliteTable(botDb, "bot_approvals")) {
        botDb
          .prepare(
            "UPDATE bot_approvals SET status = 'void' WHERE bot_id = ? AND status IN ('pending', 'approved')",
          )
          .run(row.bot_id);
      }
    }
  }
}

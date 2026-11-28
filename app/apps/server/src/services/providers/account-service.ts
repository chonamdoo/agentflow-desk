import type {
  AccountAuthState,
  AccountLoginCommandResponse,
  AccountQuotaSnapshot,
  CreateProviderAccountRequest,
  HostCompatibility,
  HostDeploymentKind,
  HostMode,
  ProviderAccount,
  ProviderAccountStatus,
  ProviderAccountsListResponse,
  ProviderAccountWithStatus,
  ProviderStatus,
  RateLimitWindow,
  UpdateProviderAccountRequest,
} from "@codeden/contracts";
import { isAfdeskBOff } from "../../afdesk-flags";
import type { Db } from "../../db/client";
import {
  createProviderAccountVault,
  type ProviderAccountVault,
} from "../../security/host-vault-store";
import { redactVaultSecrets } from "../../security/vault-crypto";
import { badRequest, conflict, ServiceError } from "../errors";
import type { RunnerPort } from "../runner-port";
import type { SecretStore } from "../secrets";
import type { UsageService } from "../usage/usage-service";
import { buildAccountLoginCommand, resolveAccountEnv } from "./account-env";
import { DEFAULT_SEEDED_KINDS, ProviderAccountStore } from "./account-store";
import { ensureIsolatedProfileDir } from "./profile-isolation";

interface CachedProbe {
  readonly authState: AccountAuthState;
  readonly accountEmail: string | null;
  readonly loginExpiresAt: string | null;
  readonly lastCheckedAt: string;
  readonly errorMessage: string | null;
}

export interface ProviderAccountServiceDeps {
  readonly db: Db;
  readonly home: string;
  readonly secrets: SecretStore;
  readonly runner: RunnerPort;
  readonly usage: Pick<UsageService, "rateLimitWindows">;
  readonly hostId?: string;
  readonly masterKeyPath?: string;
  readonly getHostMode?: () => HostMode;
  readonly getCooldownUntil?: (accountId: string, providerId: string) => string | null;
  readonly env?: NodeJS.ProcessEnv;
  readonly platform?: NodeJS.Platform;
  readonly now?: () => number;
}

function detectHostDeploymentKind(
  env: NodeJS.ProcessEnv = process.env,
  platform: NodeJS.Platform = process.platform,
): HostDeploymentKind {
  if (env.AFDESK_HOST_KIND === "cloud_vm") return "cloud_vm";
  if (env.AFDESK_HOST_KIND === "local_mac") return "local_mac";
  if (platform === "darwin") return "local_mac";
  if (platform === "linux" && !env.DISPLAY && !env.WAYLAND_DISPLAY) return "cloud_vm";
  return "local_other";
}

function classifyProbeAuthState(account: ProviderAccount, st: ProviderStatus): AccountAuthState {
  const notInstalled =
    st.installed === false ||
    st.issues.some((i) => i.code === "not_installed" || (i.code as string) === "cli_not_found");
  if (notInstalled) {
    return "not_connected";
  }
  if (st.loggedIn === true) {
    return st.issues.some((i) => i.code === "login_expiring") ? "expiring" : "ready";
  }
  const notLoggedInIssue = st.issues.some((i) => i.code === "not_logged_in");
  if (st.loggedIn === false || notLoggedInIssue) {
    if (account.authMode === "api_key") return "missing_key";
    if (account.id.startsWith("default:") && account.authMode === "subscription_cli") {
      return "not_connected";
    }
    return "needs_login";
  }
  if (st.issues.length > 0) {
    return "error";
  }
  return "unknown";
}

function isUninstalledProbeError(message: string): boolean {
  return /not[_ ]installed|cli[_ ]not[_ ]found|unknown[_ ]provider/i.test(message);
}

function quotaSnapshotForWindows(windows: readonly RateLimitWindow[]): AccountQuotaSnapshot {
  const active = windows.filter((w) => !w.stale);
  const limited = active.find((w) => w.status === "limited");
  const warning = active.find((w) => w.status === "warning");
  const status = limited ? "limited" : warning ? "warning" : "ok";
  const remainingVals = active
    .map((w) => (w.usedPercent !== null ? Math.max(0, Math.min(100, 100 - w.usedPercent)) : null))
    .filter((v): v is number => v !== null);
  const worstRemainingPercent = remainingVals.length > 0 ? Math.min(...remainingVals) : null;
  const resetTimestamps = active.map((w) => w.resetsAt).filter((r): r is string => r !== null);
  const resetsAt = resetTimestamps.length > 0 ? (resetTimestamps.sort()[0] ?? null) : null;
  return {
    windows: [...windows],
    worstRemainingPercent,
    status,
    resetsAt,
  };
}

export class ProviderAccountService {
  readonly store: ProviderAccountStore;
  readonly vault: ProviderAccountVault;
  private readonly probes = new Map<string, CachedProbe>();
  private readonly now: () => number;

  constructor(private readonly deps: ProviderAccountServiceDeps) {
    this.now = deps.now ?? Date.now;
    this.store = new ProviderAccountStore(deps.db, deps.home, () =>
      new Date(this.now()).toISOString(),
    );
    this.vault = createProviderAccountVault({
      home: deps.home,
      secrets: deps.secrets,
      hostId: deps.hostId,
      masterKeyPath: deps.masterKeyPath,
    });
    this.store.ensureDefaults(DEFAULT_SEEDED_KINDS);
  }

  hostKind(): HostDeploymentKind {
    return detectHostDeploymentKind(this.deps.env, this.deps.platform);
  }

  private assertHostNotRestricted(action: string): void {
    const mode = this.deps.getHostMode?.();
    if (mode === "boot-hold" || mode === "quarantine") {
      throw new ServiceError(
        423,
        "host_mode_restricted",
        `Cannot ${action} while host is in ${mode} mode`,
      );
    }
  }

  private hostCompatibilityFor(account: ProviderAccount): HostCompatibility {
    if (this.hostKind() === "cloud_vm" && account.authMode === "subscription_cli") {
      return "local_only";
    }
    return "local_and_cloud";
  }

  async redactText(text: string): Promise<string> {
    const values = await this.vault.listKnownValues();
    return redactVaultSecrets(text, values);
  }

  private buildStatus(
    account: ProviderAccount,
    allWindows: readonly RateLimitWindow[],
    hasApiKey: boolean,
  ): ProviderAccountStatus {
    const windows = allWindows.filter((w) =>
      w.accountId ? w.accountId === account.id : account.id === `default:${w.provider}`,
    );
    const cached = this.probes.get(account.id);
    const cooldownUntil = this.deps.getCooldownUntil?.(account.id, account.providerKind) ?? null;

    let authState: AccountAuthState = cached?.authState ?? "unknown";
    if (account.authMode === "api_key") {
      authState = hasApiKey ? (cached?.authState ?? "ready") : "missing_key";
    } else if (account.authMode === "local_none") {
      authState = cached?.authState ?? "ready";
    } else if (!cached) {
      const fromRunner = this.deps.runner.providers().find((p) => p.id === account.providerKind);
      if (account.id === `default:${account.providerKind}`) {
        authState = this.deps.runner.isConnected() && !fromRunner ? "not_connected" : "unknown";
      }
    }

    return {
      accountId: account.id,
      authState,
      accountEmail: cached?.accountEmail ?? null,
      loginExpiresAt: cached?.loginExpiresAt ?? null,
      quotaSnapshot: quotaSnapshotForWindows(windows),
      cooldownUntil,
      lastCheckedAt: cached?.lastCheckedAt ?? null,
      hostCompatibility: this.hostCompatibilityFor(account),
      errorMessage: cached?.errorMessage ?? null,
    };
  }

  async listWithStatus(): Promise<ProviderAccountsListResponse> {
    this.store.ensureDefaults(DEFAULT_SEEDED_KINDS);
    const accounts = this.store.list();
    const windows = this.deps.usage.rateLimitWindows();
    const items: ProviderAccountWithStatus[] = await Promise.all(
      accounts.map(async (account) => {
        const hasKey =
          account.authMode === "api_key"
            ? Boolean((await this.vault.get(account.id))?.trim())
            : false;
        return {
          account,
          status: this.buildStatus(account, windows, hasKey),
        };
      }),
    );
    return {
      accounts: items,
      hostKind: this.hostKind(),
      isBOff: isAfdeskBOff(this.deps.env),
    };
  }

  async getWithStatus(accountId: string): Promise<ProviderAccountWithStatus | undefined> {
    const account = this.store.get(accountId);
    if (!account) return undefined;
    const windows = this.deps.usage.rateLimitWindows();
    const hasKey =
      account.authMode === "api_key" ? Boolean((await this.vault.get(account.id))?.trim()) : false;
    return {
      account,
      status: this.buildStatus(account, windows, hasKey),
    };
  }

  async createAccount(input: CreateProviderAccountRequest): Promise<ProviderAccountWithStatus> {
    this.assertHostNotRestricted("create provider account");
    const account = this.store.create({
      providerKind: input.providerKind,
      label: input.label,
      authMode: input.authMode,
      endpointUrl: input.endpointUrl ?? null,
      defaultModel: input.defaultModel ?? null,
      defaultEffort: input.defaultEffort ?? null,
      enabled: input.enabled,
    });
    if (input.authMode === "api_key" && input.apiKey) {
      try {
        await this.vault.set(account.id, input.apiKey.trim());
      } catch (err) {
        this.store.deleteOrArchive(account.id);
        throw err;
      }
    }
    const created = await this.getWithStatus(account.id);
    if (!created) throw new Error("Failed to read created account");
    return created;
  }

  async updateAccount(
    accountId: string,
    patch: UpdateProviderAccountRequest,
  ): Promise<ProviderAccountWithStatus> {
    this.assertHostNotRestricted("update provider account");
    const existing = this.store.get(accountId);
    if (!existing)
      throw badRequest(`Provider account '${accountId}' not found`, "account_not_found");
    if (patch.apiKey !== undefined) {
      if (existing.authMode !== "api_key") {
        throw badRequest("API key can only be updated on api_key accounts", "invalid_auth_mode");
      }
      await this.vault.set(accountId, patch.apiKey.trim());
    }
    this.store.update(accountId, {
      label: patch.label,
      enabled: patch.enabled,
      defaultModel: patch.defaultModel,
      defaultEffort: patch.defaultEffort,
      endpointUrl: patch.endpointUrl,
    });
    const updated = await this.getWithStatus(accountId);
    if (!updated) throw new Error("Failed to read updated account");
    return updated;
  }

  async deleteAccount(accountId: string): Promise<{ deleted: boolean; archived: boolean }> {
    this.assertHostNotRestricted("delete provider account");
    const res = this.store.deleteOrArchive(accountId);
    if (res.account.authMode === "api_key") {
      await this.vault.delete(accountId);
    }
    this.probes.delete(accountId);
    return { deleted: res.deleted, archived: res.archived };
  }

  async reorderAccounts(orderedIds: readonly string[]): Promise<ProviderAccountsListResponse> {
    this.store.reorder(orderedIds);
    return this.listWithStatus();
  }

  async resolveAccountEnvForExecution(accountId: string): Promise<{
    readonly account: ProviderAccount;
    readonly profileEnv: Record<string, string>;
    readonly secretEnv: Record<string, string>;
  } | null> {
    const account = this.store.get(accountId);
    if (!account?.enabled || account.archivedAt) return null;
    if (account.profileIsolation === "isolated_dir" && account.profileDir) {
      ensureIsolatedProfileDir(this.deps.home, account.id);
    }
    const apiKey = account.authMode === "api_key" ? await this.vault.get(account.id) : null;
    const resolved = resolveAccountEnv(account, apiKey);
    return {
      account,
      profileEnv: resolved.profileEnv,
      secretEnv: resolved.secretEnv,
    };
  }

  async loginCommand(accountId: string): Promise<AccountLoginCommandResponse> {
    this.assertHostNotRestricted("generate login command");
    const account = this.store.get(accountId);
    if (!account) {
      throw badRequest(`Provider account '${accountId}' not found`, "account_not_found");
    }
    if (account.authMode !== "subscription_cli") {
      throw conflict("Login terminal is only for subscription_cli accounts", "invalid_auth_mode");
    }
    const preparedAccount =
      account.profileIsolation === "isolated_dir"
        ? {
            ...account,
            profileDir: ensureIsolatedProfileDir(this.deps.home, account.id),
          }
        : account;
    const cmd = buildAccountLoginCommand(preparedAccount, this.deps.home);
    if (!cmd) {
      throw badRequest(
        `Provider '${account.providerKind}' does not have an interactive CLI login command`,
        "unsupported_provider",
      );
    }
    return cmd;
  }

  async probeAccount(accountId: string): Promise<ProviderAccountWithStatus> {
    this.assertHostNotRestricted("probe provider account");
    const account = this.store.get(accountId);
    if (!account) {
      throw badRequest(`Provider account '${accountId}' not found`, "account_not_found");
    }
    const nowIso = new Date(this.now()).toISOString();
    const apiKey = account.authMode === "api_key" ? await this.vault.get(account.id) : null;
    if (account.authMode === "api_key" && !apiKey?.trim()) {
      this.probes.set(account.id, {
        authState: "missing_key",
        accountEmail: null,
        loginExpiresAt: null,
        lastCheckedAt: nowIso,
        errorMessage: "API key is missing from host vault",
      });
      return (await this.getWithStatus(account.id)) as ProviderAccountWithStatus;
    }

    if (account.profileIsolation === "isolated_dir") {
      ensureIsolatedProfileDir(this.deps.home, account.id);
    }

    const envBundle = resolveAccountEnv(account, apiKey);
    try {
      const res = await this.deps.runner.request({
        name: "provider.detect",
        providerId: account.providerKind,
        accountId: account.id,
        profileEnv: envBundle.profileEnv,
        secretEnv: envBundle.secretEnv,
        refreshModels: false,
      });
      const st = res.statuses[0];
      if (!st) {
        this.probes.set(account.id, {
          authState: account.id.startsWith("default:") ? "not_connected" : "unknown",
          accountEmail: null,
          loginExpiresAt: null,
          lastCheckedAt: nowIso,
          errorMessage: "Runner returned no provider status",
        });
      } else {
        const authState = classifyProbeAuthState(account, st);
        const issueMessage = st.issues[0]?.message ?? null;
        this.probes.set(account.id, {
          authState,
          accountEmail: st.account ?? null,
          loginExpiresAt: st.loginExpiresAt ?? null,
          lastCheckedAt: nowIso,
          errorMessage: issueMessage ? await this.redactText(issueMessage) : null,
        });
      }
    } catch (error) {
      const rawMsg = error instanceof Error ? error.message : String(error);
      this.probes.set(account.id, {
        authState: isUninstalledProbeError(rawMsg) ? "not_connected" : "error",
        accountEmail: null,
        loginExpiresAt: null,
        lastCheckedAt: nowIso,
        errorMessage: await this.redactText(rawMsg),
      });
    }
    return (await this.getWithStatus(account.id)) as ProviderAccountWithStatus;
  }

  async probeAllEnabledAccounts(): Promise<ProviderAccountsListResponse> {
    this.assertHostNotRestricted("probe provider accounts");
    this.store.ensureDefaults(DEFAULT_SEEDED_KINDS);
    const enabled = this.store.list().filter((account) => account.enabled && !account.archivedAt);
    await Promise.allSettled(enabled.map((account) => this.probeAccount(account.id)));
    return this.listWithStatus();
  }
}

import {
  AccountLoginCommandResponse,
  type CreateProviderAccountRequest,
  ProviderAccountsListResponse,
  ProviderAccountWithStatus,
  type UpdateProviderAccountRequest,
} from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { useClient } from "@/lib/api";
import type { createFetcher } from "./http";

export const providerAccountsKey = ["provider-accounts"] as const;

export interface ProviderAccountsApi {
  list(opts?: { includeArchived?: boolean }): Promise<ProviderAccountsListResponse>;
  create(req: CreateProviderAccountRequest): Promise<ProviderAccountWithStatus>;
  update(id: string, req: UpdateProviderAccountRequest): Promise<ProviderAccountWithStatus>;
  remove(id: string): Promise<void>;
  reorder(accountIds: string[]): Promise<ProviderAccountWithStatus[]>;
  probe(id: string): Promise<ProviderAccountWithStatus>;
  loginCommand(id: string): Promise<AccountLoginCommandResponse>;
}

export function createHttpProviderAccountsApi(
  http: ReturnType<typeof createFetcher>,
): ProviderAccountsApi {
  const enc = encodeURIComponent;
  return {
    list: (opts) => {
      const qs = opts?.includeArchived ? "?includeArchived=true" : "";
      return http.get(`/provider-accounts${qs}`, (v) => ProviderAccountsListResponse.parse(v));
    },
    create: (req) =>
      http.post("/provider-accounts", req, (v) =>
        ProviderAccountWithStatus.parse((v as { account: unknown }).account),
      ),
    update: (id, req) =>
      http.call("PATCH", `/provider-accounts/${enc(id)}`, req, (v) =>
        ProviderAccountWithStatus.parse((v as { account: unknown }).account),
      ),
    remove: async (id) => {
      await http.call("DELETE", `/provider-accounts/${enc(id)}`, undefined, (v) => v);
    },
    reorder: (accountIds) =>
      http.post("/provider-accounts/reorder", { accountIds }, (v) =>
        (v as { accounts: unknown[] }).accounts.map((a) => ProviderAccountWithStatus.parse(a)),
      ),
    probe: (id) =>
      http.post(`/provider-accounts/${enc(id)}/probe`, undefined, (v) =>
        ProviderAccountWithStatus.parse((v as { account: unknown }).account),
      ),
    loginCommand: (id) =>
      http.post(`/provider-accounts/${enc(id)}/login-command`, undefined, (v) =>
        AccountLoginCommandResponse.parse(v),
      ),
  };
}

export function createMockProviderAccountsApi(): ProviderAccountsApi {
  const now = new Date().toISOString();
  let items: ProviderAccountWithStatus[] = [
    {
      account: {
        id: "default:claude",
        providerKind: "claude",
        label: "Claude (기본)",
        authMode: "subscription_cli",
        profileIsolation: "host_default",
        profileDir: null,
        vaultSecretRef: null,
        endpointUrl: null,
        enabled: true,
        priority: 0,
        defaultModel: null,
        defaultEffort: null,
        createdAt: now,
        updatedAt: now,
        archivedAt: null,
      },
      status: {
        accountId: "default:claude",
        authState: "ready",
        accountEmail: "personal@example.com",
        loginExpiresAt: null,
        quotaSnapshot: { windows: [], worstRemainingPercent: 72, status: "ok", resetsAt: null },
        cooldownUntil: null,
        lastCheckedAt: now,
        hostCompatibility: "local_and_cloud",
        errorMessage: null,
      },
    },
  ];
  return {
    async list(opts) {
      const filtered = opts?.includeArchived
        ? items
        : items.filter((item) => item.account.archivedAt === null);
      return { accounts: filtered, hostKind: "local_mac", isBOff: false };
    },
    async create(req) {
      const id = `acct_${items.length + 1}`;
      const ts = new Date().toISOString();
      const created: ProviderAccountWithStatus = {
        account: {
          id,
          providerKind: req.providerKind,
          label: req.label,
          authMode: req.authMode,
          profileIsolation: req.authMode === "subscription_cli" ? "isolated_dir" : "host_default",
          profileDir: req.authMode === "subscription_cli" ? `/tmp/mock-profiles/${id}` : null,
          vaultSecretRef: req.authMode === "api_key" ? `vault:provider-account.${id}.apiKey` : null,
          endpointUrl: req.endpointUrl ?? null,
          enabled: true,
          priority: items.length,
          defaultModel: req.defaultModel ?? null,
          defaultEffort: req.defaultEffort ?? null,
          createdAt: ts,
          updatedAt: ts,
          archivedAt: null,
        },
        status: {
          accountId: id,
          authState: req.authMode === "subscription_cli" ? "needs_login" : "ready",
          accountEmail: null,
          loginExpiresAt: null,
          quotaSnapshot: { windows: [], worstRemainingPercent: null, status: "ok", resetsAt: null },
          cooldownUntil: null,
          lastCheckedAt: ts,
          hostCompatibility: req.authMode === "subscription_cli" ? "local_only" : "local_and_cloud",
          errorMessage: null,
        },
      };
      items = [...items, created];
      return created;
    },
    async update(id, req) {
      const ts = new Date().toISOString();
      let updated: ProviderAccountWithStatus | undefined;
      items = items.map((entry) => {
        if (entry.account.id !== id) return entry;
        updated = {
          ...entry,
          account: {
            ...entry.account,
            ...(req.label !== undefined ? { label: req.label } : {}),
            ...(req.enabled !== undefined ? { enabled: req.enabled } : {}),
            ...(req.defaultModel !== undefined ? { defaultModel: req.defaultModel } : {}),
            ...(req.defaultEffort !== undefined ? { defaultEffort: req.defaultEffort } : {}),
            ...(req.endpointUrl !== undefined ? { endpointUrl: req.endpointUrl } : {}),
            updatedAt: ts,
          },
        };
        return updated;
      });
      if (!updated) throw new Error(`Account ${id} not found`);
      return updated;
    },
    async remove(id) {
      const ts = new Date().toISOString();
      items = items.map((entry) =>
        entry.account.id === id
          ? { ...entry, account: { ...entry.account, archivedAt: ts } }
          : entry,
      );
    },
    async reorder(accountIds) {
      const byId = new Map(items.map((entry) => [entry.account.id, entry]));
      items = accountIds
        .map((id, idx) => {
          const hit = byId.get(id);
          return hit ? { ...hit, account: { ...hit.account, priority: idx } } : undefined;
        })
        .filter((x): x is ProviderAccountWithStatus => x !== undefined);
      return items;
    },
    async probe(id) {
      const hit = items.find((entry) => entry.account.id === id);
      if (!hit) throw new Error(`Account ${id} not found`);
      return hit;
    },
    async loginCommand(id) {
      const profileDir = `~/.codeden/provider-profiles/${id}`;
      return {
        accountId: id,
        command: `CLAUDE_CONFIG_DIR=${profileDir} claude auth login`,
        argv: ["claude", "auth", "login"],
        envKeys: ["CLAUDE_CONFIG_DIR"],
        env: { CLAUDE_CONFIG_DIR: profileDir },
        cwd: profileDir,
        profileDir,
      };
    },
  };
}

export function useProviderAccountsList(opts: { enabled?: boolean } = {}) {
  const client = useClient();
  return useQuery({
    queryKey: providerAccountsKey,
    queryFn: () => client.providerAccounts.list(),
    enabled: opts.enabled ?? true,
    staleTime: 30_000,
    retry: false,
  });
}

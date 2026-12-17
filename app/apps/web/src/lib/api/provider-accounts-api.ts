import {
  AccountLoginCommandResponse,
  type CreateProviderAccountRequest,
  ModelRef,
  type ProfileIsolation,
  ProviderAccountsListResponse,
  ProviderAccountWithStatus,
  RateLimitsResponse,
  type RateLimitWindow,
  type UpdateProviderAccountRequest,
} from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { useClient } from "@/lib/api";
import type { createFetcher } from "./http";

export const providerAccountsKey = ["provider-accounts"] as const;
export const failoverSettingsKey = ["provider-accounts", "failover-settings"] as const;
export const providerUsageLimitsKey = ["usage", "limits"] as const;

export const ACCOUNT_FAILOVER_PROVIDERS = ["claude", "codex", "agy"] as const;
export type AccountFailoverProvider = (typeof ACCOUNT_FAILOVER_PROVIDERS)[number];
export const ACCOUNT_FAILOVER_MAX_BACKUPS = 16;

export type CreateProviderAccountPayload = CreateProviderAccountRequest & {
  profileIsolation?: ProfileIsolation;
};

export interface ProviderAccountFailoverPolicy {
  readonly autoSwitchOnLimit: boolean;
  readonly backupAccountIds: readonly string[];
}

export interface AccountFailoverSettings {
  readonly claude: ProviderAccountFailoverPolicy;
  readonly codex: ProviderAccountFailoverPolicy;
  readonly agy: ProviderAccountFailoverPolicy;
}

export interface ProviderFailoverSettingsState {
  readonly autoSwitchOnLimit: boolean;
  readonly returnOnReset: boolean;
  readonly autoFailoverScopes: {
    readonly roles: boolean;
    readonly bots: boolean;
    readonly sessions: boolean;
    readonly afPreStart: boolean;
  };
  readonly failoverChain: readonly ModelRef[];
  readonly accountFailover: AccountFailoverSettings;
}

export interface AccountFailoverPatchInput {
  readonly autoSwitchOnLimit?: boolean;
  readonly backupAccountIds?: readonly string[];
}

export interface PendingAccountFailoverPatch {
  readonly seq: number;
  readonly provider: AccountFailoverProvider;
  readonly patch: AccountFailoverPatchInput;
}

export interface AccountFailoverSyncState {
  readonly confirmed: AccountFailoverSettings;
  readonly pending: readonly PendingAccountFailoverPatch[];
  readonly effective: AccountFailoverSettings;
  readonly nextSeq: number;
}

export interface AccountQuotaSummary {
  readonly remainingPercent: number | null;
  readonly isLimited: boolean;
}

export interface ProviderAccountsApi {
  list(opts?: { includeArchived?: boolean }): Promise<ProviderAccountsListResponse>;
  create(req: CreateProviderAccountPayload): Promise<ProviderAccountWithStatus>;
  update(id: string, req: UpdateProviderAccountRequest): Promise<ProviderAccountWithStatus>;
  remove(id: string): Promise<void>;
  reorder(accountIds: string[]): Promise<ProviderAccountWithStatus[]>;
  probe(id: string, opts?: { refresh?: "manual" }): Promise<ProviderAccountWithStatus>;
  loginCommand(id: string): Promise<AccountLoginCommandResponse>;
  getFailoverSettings(): Promise<ProviderFailoverSettingsState>;
  updateAccountFailover(
    provider: AccountFailoverProvider,
    patch: AccountFailoverPatchInput,
  ): Promise<ProviderFailoverSettingsState>;
  getUsageLimits(): Promise<RateLimitsResponse>;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function normalizeAccountFailoverProvider(raw: string): string {
  const normalized = raw.trim().toLowerCase();
  if (normalized === "claude-code") return "claude";
  if (normalized === "antigravity") return "agy";
  return normalized;
}

export function defaultAccountFailoverSettings(): AccountFailoverSettings {
  return {
    claude: { autoSwitchOnLimit: false, backupAccountIds: [] },
    codex: { autoSwitchOnLimit: false, backupAccountIds: [] },
    agy: { autoSwitchOnLimit: false, backupAccountIds: [] },
  };
}

export function defaultProviderFailoverSettingsState(): ProviderFailoverSettingsState {
  return {
    autoSwitchOnLimit: true,
    returnOnReset: true,
    autoFailoverScopes: {
      roles: true,
      bots: true,
      sessions: true,
      afPreStart: true,
    },
    failoverChain: [],
    accountFailover: defaultAccountFailoverSettings(),
  };
}

function unwrapServerEnvelope(raw: unknown): unknown {
  if (!isRecord(raw)) return raw;
  const hasPayloadRoot =
    "account" in raw || "accounts" in raw || "windows" in raw || "providers" in raw;
  if ("ok" in raw && raw.ok === false && !hasPayloadRoot) {
    const err = raw.error;
    const message =
      typeof err === "string"
        ? err
        : isRecord(err) && typeof err.message === "string"
          ? err.message
          : typeof raw.message === "string"
            ? raw.message
            : "Server returned an error envelope";
    throw new Error(message);
  }
  if ("data" in raw && raw.data !== undefined && !hasPayloadRoot) {
    return raw.data;
  }
  return raw;
}

function normalizeRateLimitWindowRecord(entry: unknown): unknown {
  if (!isRecord(entry)) return entry;
  const next: Record<string, unknown> = { ...entry };
  if (typeof next.stale !== "boolean") {
    next.stale = false;
  }
  const rawStatus = typeof entry.status === "string" ? entry.status.trim().toLowerCase() : "";
  if (rawStatus === "ok" || rawStatus === "warning" || rawStatus === "limited") {
    next.status = rawStatus;
  } else if (rawStatus === "expired" || rawStatus === "stale") {
    next.status = "ok";
    next.stale = true;
  } else if (rawStatus === "restricted") {
    next.status = "limited";
  } else {
    next.status = "ok";
  }
  if ("accountId" in next) {
    const rawAccountId = typeof next.accountId === "string" ? next.accountId.trim() : "";
    if (rawAccountId.length === 0 || rawAccountId.length > 80) {
      delete next.accountId;
    } else {
      next.accountId = rawAccountId;
    }
  }
  if (
    "usedPercent" in next &&
    (typeof next.usedPercent !== "number" || !Number.isFinite(next.usedPercent))
  ) {
    next.usedPercent = null;
  }
  if (
    !("usedPercentAt" in next) ||
    (next.usedPercentAt !== null && typeof next.usedPercentAt !== "string")
  ) {
    next.usedPercentAt = null;
  }
  return next;
}

function normalizeQuotaSnapshotRecord(raw: unknown): Record<string, unknown> {
  if (!isRecord(raw)) {
    return { windows: [], worstRemainingPercent: null, status: "ok", resetsAt: null };
  }
  const rawStatus = typeof raw.status === "string" ? raw.status.trim().toLowerCase() : "";
  const isStaleOrExpired = rawStatus === "stale" || rawStatus === "expired";
  let status: "ok" | "warning" | "limited" = "ok";
  if (rawStatus === "warning") {
    status = "warning";
  } else if (rawStatus === "limited" || rawStatus === "restricted") {
    status = "limited";
  }
  const windows = Array.isArray(raw.windows) ? raw.windows.map(normalizeRateLimitWindowRecord) : [];
  const worstRemainingPercent =
    !isStaleOrExpired &&
    typeof raw.worstRemainingPercent === "number" &&
    Number.isFinite(raw.worstRemainingPercent)
      ? Math.max(0, Math.min(100, raw.worstRemainingPercent))
      : null;
  const resetsAt = typeof raw.resetsAt === "string" ? raw.resetsAt : null;
  return {
    ...raw,
    windows,
    worstRemainingPercent,
    status,
    resetsAt,
  };
}

function normalizeAccountWithStatusRecord(raw: unknown): unknown {
  if (!isRecord(raw)) return raw;
  const candidate =
    "account" in raw && isRecord(raw.account) && "account" in raw.account && "status" in raw.account
      ? raw.account
      : raw;
  if (!isRecord(candidate) || !isRecord(candidate.status)) return candidate;
  return {
    ...candidate,
    status: {
      ...candidate.status,
      quotaSnapshot: normalizeQuotaSnapshotRecord(candidate.status.quotaSnapshot),
    },
  };
}

function decodeProviderAccountWithStatus(raw: unknown): ProviderAccountWithStatus {
  const unwrapped = unwrapServerEnvelope(raw);
  return ProviderAccountWithStatus.parse(normalizeAccountWithStatusRecord(unwrapped));
}

function decodeProviderAccountsListResponse(raw: unknown): ProviderAccountsListResponse {
  const unwrapped = unwrapServerEnvelope(raw);
  if (!isRecord(unwrapped)) {
    return ProviderAccountsListResponse.parse(unwrapped);
  }
  const accounts = Array.isArray(unwrapped.accounts)
    ? unwrapped.accounts.map(normalizeAccountWithStatusRecord)
    : unwrapped.accounts;
  return ProviderAccountsListResponse.parse({
    ...unwrapped,
    accounts,
  });
}

function decodeAccountLoginCommandResponse(raw: unknown): AccountLoginCommandResponse {
  return AccountLoginCommandResponse.parse(unwrapServerEnvelope(raw));
}

function decodeUsageLimitsResponse(raw: unknown): RateLimitsResponse {
  const unwrapped = unwrapServerEnvelope(raw);
  if (!isRecord(unwrapped) || !Array.isArray(unwrapped.windows)) {
    return RateLimitsResponse.parse(unwrapped);
  }
  return RateLimitsResponse.parse({
    ...unwrapped,
    windows: unwrapped.windows.map(normalizeRateLimitWindowRecord),
  });
}

function dedupBackupIds(raw: unknown): string[] {
  if (!Array.isArray(raw)) return [];
  const out: string[] = [];
  for (const entry of raw) {
    if (typeof entry !== "string") continue;
    const trimmed = entry.trim();
    if (!trimmed || out.includes(trimmed)) continue;
    out.push(trimmed);
    if (out.length >= ACCOUNT_FAILOVER_MAX_BACKUPS) break;
  }
  return out;
}

function decodeProviderPolicy(
  section: Record<string, unknown> | null,
  provider: AccountFailoverProvider,
): ProviderAccountFailoverPolicy {
  const entry = section && isRecord(section[provider]) ? section[provider] : null;
  return {
    autoSwitchOnLimit:
      entry && typeof entry.autoSwitchOnLimit === "boolean" ? entry.autoSwitchOnLimit : false,
    backupAccountIds: dedupBackupIds(entry?.backupAccountIds),
  };
}

export function decodeFailoverSettings(raw: unknown): ProviderFailoverSettingsState {
  const unwrapped = unwrapServerEnvelope(raw);
  if (!isRecord(unwrapped)) {
    throw new Error("Invalid settings payload");
  }
  const providers = isRecord(unwrapped.providers) ? unwrapped.providers : {};
  const scopes = isRecord(providers.autoFailoverScopes) ? providers.autoFailoverScopes : {};
  const accountFailoverObj = isRecord(providers.accountFailover) ? providers.accountFailover : null;
  const chainRaw = Array.isArray(providers.failoverChain) ? providers.failoverChain : [];
  const failoverChain: ModelRef[] = [];
  for (const entry of chainRaw) {
    const parsed = ModelRef.safeParse(entry);
    if (parsed.success) {
      failoverChain.push(parsed.data);
      if (failoverChain.length >= 8) break;
    }
  }
  return {
    autoSwitchOnLimit:
      typeof providers.autoSwitchOnLimit === "boolean" ? providers.autoSwitchOnLimit : true,
    returnOnReset: typeof providers.returnOnReset === "boolean" ? providers.returnOnReset : true,
    autoFailoverScopes: {
      roles: typeof scopes.roles === "boolean" ? scopes.roles : true,
      bots: typeof scopes.bots === "boolean" ? scopes.bots : true,
      sessions: typeof scopes.sessions === "boolean" ? scopes.sessions : true,
      afPreStart: typeof scopes.afPreStart === "boolean" ? scopes.afPreStart : true,
    },
    failoverChain,
    accountFailover: {
      claude: decodeProviderPolicy(accountFailoverObj, "claude"),
      codex: decodeProviderPolicy(accountFailoverObj, "codex"),
      agy: decodeProviderPolicy(accountFailoverObj, "agy"),
    },
  };
}

function buildAccountFailoverPatch(
  provider: string,
  patch: AccountFailoverPatchInput,
): {
  providers: {
    accountFailover: Record<string, { autoSwitchOnLimit?: boolean; backupAccountIds?: string[] }>;
  };
} {
  const canonical = normalizeAccountFailoverProvider(provider);
  const entry: { autoSwitchOnLimit?: boolean; backupAccountIds?: string[] } = {};
  if (patch.autoSwitchOnLimit !== undefined) {
    entry.autoSwitchOnLimit = patch.autoSwitchOnLimit;
  }
  if (patch.backupAccountIds !== undefined) {
    entry.backupAccountIds = dedupBackupIds(patch.backupAccountIds);
  }
  return {
    providers: {
      accountFailover: {
        [canonical]: entry,
      },
    },
  };
}

function applyAccountFailoverPatch(
  base: AccountFailoverSettings,
  provider: AccountFailoverProvider,
  patch: AccountFailoverPatchInput,
): AccountFailoverSettings {
  const prev = base[provider];
  return {
    ...base,
    [provider]: {
      autoSwitchOnLimit: patch.autoSwitchOnLimit ?? prev.autoSwitchOnLimit,
      backupAccountIds:
        patch.backupAccountIds !== undefined
          ? dedupBackupIds(patch.backupAccountIds)
          : prev.backupAccountIds,
    },
  };
}

function recomputeEffectiveAccountFailover(
  confirmed: AccountFailoverSettings,
  pending: readonly PendingAccountFailoverPatch[],
): AccountFailoverSettings {
  let state = confirmed;
  for (const item of pending) {
    state = applyAccountFailoverPatch(state, item.provider, item.patch);
  }
  return state;
}

export function createAccountFailoverSyncState(
  confirmed: AccountFailoverSettings = defaultAccountFailoverSettings(),
): AccountFailoverSyncState {
  return {
    confirmed,
    pending: [],
    effective: confirmed,
    nextSeq: 1,
  };
}

export function beginAccountFailoverPatch(
  state: AccountFailoverSyncState,
  provider: AccountFailoverProvider,
  patch: AccountFailoverPatchInput,
): { state: AccountFailoverSyncState; seq: number } {
  const seq = state.nextSeq;
  const pending = [...state.pending, { seq, provider, patch }];
  return {
    seq,
    state: {
      confirmed: state.confirmed,
      pending,
      effective: recomputeEffectiveAccountFailover(state.confirmed, pending),
      nextSeq: seq + 1,
    },
  };
}

export function commitAccountFailoverPatch(
  state: AccountFailoverSyncState,
  seq: number,
  serverConfirmed: AccountFailoverSettings,
): AccountFailoverSyncState {
  const pending = state.pending.filter((item) => item.seq !== seq);
  return {
    confirmed: serverConfirmed,
    pending,
    effective: recomputeEffectiveAccountFailover(serverConfirmed, pending),
    nextSeq: state.nextSeq,
  };
}

export function rollbackAccountFailoverPatch(
  state: AccountFailoverSyncState,
  seq: number,
): AccountFailoverSyncState {
  const pending = state.pending.filter((item) => item.seq !== seq);
  return {
    confirmed: state.confirmed,
    pending,
    effective: recomputeEffectiveAccountFailover(state.confirmed, pending),
    nextSeq: state.nextSeq,
  };
}

export function syncAccountFailoverFromServer(
  state: AccountFailoverSyncState,
  incoming: AccountFailoverSettings,
): AccountFailoverSyncState {
  if (state.pending.length > 0) {
    return state;
  }
  return {
    confirmed: incoming,
    pending: [],
    effective: incoming,
    nextSeq: state.nextSeq,
  };
}

function isWindowExpired(resetsAt: string | null, nowMs: number): boolean {
  if (!resetsAt) return false;
  const parsed = Date.parse(resetsAt);
  return Number.isFinite(parsed) && parsed <= nowMs;
}

export function accountQuotaSummary(
  item: ProviderAccountWithStatus,
  windows: readonly RateLimitWindow[],
  nowMs = Date.now(),
): AccountQuotaSummary {
  const targetProvider = normalizeAccountFailoverProvider(item.account.providerKind);
  const matched: RateLimitWindow[] = [];
  for (const w of item.status.quotaSnapshot.windows) {
    if (
      normalizeAccountFailoverProvider(w.provider) === targetProvider &&
      (!w.accountId || w.accountId === item.account.id)
    ) {
      matched.push(w);
    }
  }
  for (const w of windows) {
    if (
      normalizeAccountFailoverProvider(w.provider) === targetProvider &&
      w.accountId === item.account.id
    ) {
      matched.push(w);
    }
  }

  let remainingPercent: number | null = null;
  let isLimited = false;
  for (const w of matched) {
    if (isWindowExpired(w.resetsAt, nowMs) || w.stale) {
      continue;
    }
    if (w.status === "limited") {
      isLimited = true;
    }
    if (typeof w.usedPercent === "number" && Number.isFinite(w.usedPercent)) {
      const rem = Math.max(0, Math.min(100, Math.round(100 - w.usedPercent)));
      remainingPercent = remainingPercent === null ? rem : Math.min(remainingPercent, rem);
    }
  }

  const snapStatus = item.status.quotaSnapshot.status;
  const snapExpired = isWindowExpired(item.status.quotaSnapshot.resetsAt, nowMs);
  if (matched.length === 0 && !snapExpired) {
    if (
      typeof item.status.quotaSnapshot.worstRemainingPercent === "number" &&
      Number.isFinite(item.status.quotaSnapshot.worstRemainingPercent)
    ) {
      remainingPercent = Math.max(
        0,
        Math.min(100, Math.round(item.status.quotaSnapshot.worstRemainingPercent)),
      );
    }
    if (snapStatus === "limited") {
      isLimited = true;
    }
  }

  return { remainingPercent, isLimited };
}

export function isEligibleForAccountFailover(
  item: ProviderAccountWithStatus,
  provider: AccountFailoverProvider,
  disabledProviders: readonly string[] = [],
): boolean {
  if (!item.account.enabled || item.account.archivedAt !== null) return false;
  if (item.account.authMode !== "subscription_cli") return false;
  if (normalizeAccountFailoverProvider(item.account.providerKind) !== provider) return false;
  if (disabledProviders.some((id) => normalizeAccountFailoverProvider(id) === provider)) {
    return false;
  }
  const auth = item.status.authState;
  return (
    auth !== "not_connected" && auth !== "needs_login" && auth !== "missing_key" && auth !== "error"
  );
}

export function sortBackupCandidates(
  candidates: readonly ProviderAccountWithStatus[],
  windows: readonly RateLimitWindow[],
  isBOff: boolean,
  nowMs = Date.now(),
): ProviderAccountWithStatus[] {
  const copy = [...candidates];
  if (isBOff) {
    return copy.sort(
      (a, b) => a.account.priority - b.account.priority || a.account.id.localeCompare(b.account.id),
    );
  }
  return copy.sort((a, b) => {
    const qa = accountQuotaSummary(a, windows, nowMs);
    const qb = accountQuotaSummary(b, windows, nowMs);
    if (qa.isLimited !== qb.isLimited) return qa.isLimited ? 1 : -1;
    const scoreA = qa.remainingPercent ?? -1;
    const scoreB = qb.remainingPercent ?? -1;
    if (scoreA !== scoreB) return scoreB - scoreA;
    if (a.account.priority !== b.account.priority) return a.account.priority - b.account.priority;
    return a.account.id.localeCompare(b.account.id);
  });
}

export function createHttpProviderAccountsApi(
  http: ReturnType<typeof createFetcher>,
): ProviderAccountsApi {
  const enc = encodeURIComponent;
  return {
    list: (opts) => {
      const qs = opts?.includeArchived ? "?includeArchived=true" : "";
      return http.get(`/provider-accounts${qs}`, decodeProviderAccountsListResponse);
    },
    create: (req) => http.post("/provider-accounts", req, decodeProviderAccountWithStatus),
    update: (id, req) =>
      http.call("PATCH", `/provider-accounts/${enc(id)}`, req, decodeProviderAccountWithStatus),
    remove: async (id) => {
      await http.call("DELETE", `/provider-accounts/${enc(id)}`, undefined, unwrapServerEnvelope);
    },
    reorder: (accountIds) =>
      http.post(
        "/provider-accounts/reorder",
        { orderedIds: accountIds },
        (v) => decodeProviderAccountsListResponse(v).accounts,
      ),
    probe: (id, opts) => {
      const manual = opts?.refresh === "manual";
      const suffix = manual ? "?refresh=manual" : "";
      const body = manual ? { refresh: "manual" } : undefined;
      return http.post(
        `/provider-accounts/${enc(id)}/probe${suffix}`,
        body,
        decodeProviderAccountWithStatus,
      );
    },
    loginCommand: (id) =>
      http.post(
        `/provider-accounts/${enc(id)}/login-command`,
        undefined,
        decodeAccountLoginCommandResponse,
      ),
    getFailoverSettings: () => http.get("/settings", decodeFailoverSettings),
    updateAccountFailover: (provider, patch) =>
      http.call(
        "PATCH",
        "/settings",
        buildAccountFailoverPatch(provider, patch),
        decodeFailoverSettings,
      ),
    getUsageLimits: () => http.get("/usage/limits", decodeUsageLimitsResponse),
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
  let failoverSettings = defaultProviderFailoverSettingsState();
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
      const isolated = req.profileIsolation === "isolated_dir";
      const created: ProviderAccountWithStatus = {
        account: {
          id,
          providerKind: req.providerKind,
          label: req.label,
          authMode: req.authMode,
          profileIsolation: isolated ? "isolated_dir" : "host_default",
          profileDir: isolated ? `/tmp/mock-profiles/${id}` : null,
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
    async getFailoverSettings() {
      return failoverSettings;
    },
    async updateAccountFailover(provider, patch) {
      failoverSettings = {
        ...failoverSettings,
        accountFailover: applyAccountFailoverPatch(
          failoverSettings.accountFailover,
          provider,
          patch,
        ),
      };
      return failoverSettings;
    },
    async getUsageLimits() {
      return { windows: [], warnPercent: 80, billing: {} };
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

export function useProviderFailoverSettings(opts: { enabled?: boolean } = {}) {
  const client = useClient();
  return useQuery({
    queryKey: failoverSettingsKey,
    queryFn: () => client.providerAccounts.getFailoverSettings(),
    enabled: opts.enabled ?? true,
    staleTime: 30_000,
    retry: false,
  });
}

export function useProviderUsageLimits(opts: { enabled?: boolean } = {}) {
  const client = useClient();
  return useQuery({
    queryKey: providerUsageLimitsKey,
    queryFn: () => client.providerAccounts.getUsageLimits(),
    enabled: opts.enabled ?? true,
    staleTime: (q) => (q.state.data?.summary?.refreshAfterSeconds ?? 60) * 1000,
    retry: false,
  });
}

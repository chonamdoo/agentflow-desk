import {
  AccountLoginCommandResponse,
  type CreateProviderAccountRequest,
  OwnerAutoRotatePolicy,
  PROVIDER_LOGIN_DEFAULT_TTL_SECS,
  type ProfileIsolation,
  ProviderAccountImpactResponse,
  ProviderAccountLogoutResponse,
  ProviderAccountsListResponse,
  ProviderAccountWithStatus,
  ProviderLoginCallbackRelayRequest,
  ProviderLoginCallbackRelayResponse,
  ProviderLoginCancelRequest,
  ProviderLoginCopyCommandRequest,
  ProviderLoginSessionResponse,
  ProviderLoginStartRequest,
  ProviderLoginStatusRequest,
  RateLimitsResponse,
  type UpdateProviderAccountRequest,
} from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { z } from "zod";
import { useClient } from "@/lib/api";
import { providerUsageLimitsKey } from "@/lib/usage-limits-key";
import { ApiRequestError, type createFetcher } from "./http";

export const providerAccountsKey = ["provider-accounts"] as const;
export const failoverSettingsKey = ["provider-accounts", "failover-settings"] as const;
export { providerUsageLimitsKey };

export const ACCOUNT_FAILOVER_MAX_BACKUPS = 16;

export type CreateProviderAccountPayload = CreateProviderAccountRequest & {
  profileIsolation?: ProfileIsolation;
};

export interface ProviderAccountFailoverPolicy extends OwnerAutoRotatePolicy {
  readonly autoSwitchOnLimit: boolean;
  readonly backupAccountIds: readonly string[];
}

export type AccountFailoverSettings = Readonly<Record<string, ProviderAccountFailoverPolicy>>;

export interface ProviderFailoverSettingsState {
  readonly autoSwitchOnLimit: boolean;
  readonly autoFailoverScopes: {
    readonly bots: boolean;
    readonly sessions: boolean;
  };
  readonly accountFailover: AccountFailoverSettings;
}

export interface AccountFailoverPatchInput {
  readonly autoSwitchOnLimit?: boolean;
  readonly backupAccountIds?: readonly string[];
  readonly ownerAutoRotate?: boolean;
  readonly proactiveSwitchRemainingPct?: number | null;
}

export interface AccountQuotaSummary {
  readonly remainingPercent: number | null;
  readonly isLimited: boolean;
  readonly isRestricted: boolean;
  readonly isStaleOrExpired: boolean;
  readonly limitingWindowId: string | null;
  readonly limitingResetsAt: string | null;
  readonly limitingUsedPercentAt: string | null;
  readonly earliestResetsAt: string | null;
  readonly hasPairedLimitingSummary: boolean;
}

export interface ProviderAccountsApi {
  list(opts?: { includeArchived?: boolean }): Promise<ProviderAccountsListResponse>;
  create(req: CreateProviderAccountPayload): Promise<ProviderAccountWithStatus>;
  update(id: string, req: UpdateProviderAccountRequest): Promise<ProviderAccountWithStatus>;
  remove(id: string): Promise<void>;
  reorder(accountIds: string[]): Promise<ProviderAccountWithStatus[]>;
  probe(id: string, opts?: { refresh?: "manual" }): Promise<ProviderAccountWithStatus>;
  probeAll(): Promise<ProviderAccountsProbeAllResponse>;
  loginCommand(
    id: string,
    opts?: { rebind?: boolean; signal?: AbortSignal },
  ): Promise<AccountLoginCommandResponse>;
  startLoginSession(
    id: string,
    requestId: string,
    opts?: { rebind?: boolean; signal?: AbortSignal },
  ): Promise<ProviderLoginSessionResponse>;
  getLoginSessionStatus(
    id: string,
    attemptId: string,
    opts?: { signal?: AbortSignal },
  ): Promise<ProviderLoginSessionResponse>;
  cancelLoginSession(
    id: string,
    attemptId: string,
    opts?: { signal?: AbortSignal },
  ): Promise<ProviderLoginSessionResponse>;
  relayLoginCallback(
    attemptId: string,
    payload: { callbackUrl: string },
  ): Promise<ProviderLoginCallbackRelayResponse>;
  getImpact(id: string): Promise<ProviderAccountImpactResponse>;
  logout(id: string): Promise<ProviderAccountLogoutResponse>;
  getFailoverSettings(): Promise<ProviderFailoverSettingsState>;
  updateAccountFailover(
    provider: string,
    patch: AccountFailoverPatchInput,
  ): Promise<ProviderFailoverSettingsState>;
  getUsageLimits(): Promise<RateLimitsResponse>;
}

export const ACCOUNT_ALIAS_MAX_LEN = 14;
const ACCOUNT_ALIAS_PATTERN = /^[\p{L}\p{N} _.-]{1,14}$/u;
const ACCOUNT_NAME_PATTERN = /^[\p{L}\p{N} _.-]+$/u;
const ACCOUNT_NAME_HAS_TEXT_PATTERN = /[\p{L}\p{N}]/u;
const PRIVATE_ACCOUNT_VALUE =
  /^(?:(?:sk-|gh[pousr]_|xox[baprs]-|ya29\.)[a-z0-9._-]{12,}|aiza[a-z0-9_-]{16,}|(?:basic|bearer)\s+[a-z0-9._+/=-]{12,})/i;
const RESERVED_ACCOUNT_NUMBER_PATTERN = /^계정 [0-9]+$/;
const RESERVED_ACCOUNT_NAME_PATTERN = /^(계정|account) *[0-9]+$/i;

export function normalizeAccountName(raw: string): string {
  return String(raw ?? "")
    .normalize("NFC")
    .trim()
    .replace(/ +/g, " ");
}

export function accountBadgeMark(raw: string): string {
  const name = normalizeAccountName(raw);
  return name.match(/^[a-z]{2}/i)?.[0].toUpperCase() ?? Array.from(name)[0] ?? "";
}

export function publicAccountName(entry: ProviderAccountWithStatus): string {
  const name =
    [entry.account.displayAlias ?? "", entry.account.label]
      .map(normalizeAccountName)
      .find(
        (value) => value && !PRIVATE_ACCOUNT_VALUE.test(value) && ACCOUNT_ALIAS_PATTERN.test(value),
      ) ?? "";
  return ACCOUNT_ALIAS_PATTERN.test(name) &&
    ACCOUNT_NAME_HAS_TEXT_PATTERN.test(name) &&
    !RESERVED_ACCOUNT_NAME_PATTERN.test(name)
    ? name
    : "";
}

export function accountPickerName(
  entry: ProviderAccountWithStatus,
  accounts: readonly ProviderAccountWithStatus[],
): string {
  return publicAccountName(entry) || defaultAccountNumberLabel(entry, accounts);
}

export function computeAccountBadges(
  accounts: readonly ProviderAccountWithStatus[],
): ReadonlyMap<string, string> {
  const result = new Map<string, string>();
  if (accounts.length < 2) return result;
  const groups = new Map<string, string[]>();
  const marks = new Map<string, string>();
  for (const entry of accounts) {
    const key = accountBadgeMark(publicAccountName(entry));
    marks.set(entry.account.id, key);
    const ids = groups.get(key);
    if (ids) ids.push(entry.account.id);
    else groups.set(key, [entry.account.id]);
  }
  for (const ids of groups.values()) ids.sort();
  for (const entry of accounts) {
    const key = marks.get(entry.account.id) ?? "";
    const ids = groups.get(key) ?? [];
    const index = ids.indexOf(entry.account.id);
    const badge = key ? (ids.length === 1 ? key : `${key}${index + 1}`) : `#${index + 1}`;
    result.set(entry.account.id, badge);
  }
  return result;
}

export type RequiredAccountNameResult =
  | { readonly ok: true; readonly name: string }
  | {
      readonly ok: false;
      readonly reason: "empty" | "blank" | "invalid" | "reserved" | "duplicate";
      readonly message: string;
    };

export function validateRequiredAccountName(
  rawInput: string,
  sameProviderItems: readonly ProviderAccountWithStatus[],
): RequiredAccountNameResult {
  const name = normalizeAccountName(rawInput);
  if (!name) {
    return {
      ok: false,
      reason: rawInput ? "blank" : "empty",
      message: "계정 이름을 입력해 주세요.",
    };
  }
  if (
    Array.from(name).length > ACCOUNT_ALIAS_MAX_LEN ||
    !ACCOUNT_NAME_HAS_TEXT_PATTERN.test(name) ||
    !ACCOUNT_NAME_PATTERN.test(name) ||
    PRIVATE_ACCOUNT_VALUE.test(name)
  ) {
    return {
      ok: false,
      reason: "invalid",
      message: "글자, 숫자, 공백, 점, 밑줄, 붙임표로 14자까지 입력해 주세요.",
    };
  }
  if (RESERVED_ACCOUNT_NAME_PATTERN.test(name)) {
    return {
      ok: false,
      reason: "reserved",
      message: "자동으로 붙는 번호 대신 직접 정한 이름을 입력해 주세요.",
    };
  }
  const lower = name.toLowerCase();
  const hasConflict = sameProviderItems.some((other) => {
    const display = normalizeAccountName(
      effectiveAccountDisplayName(other, sameProviderItems),
    ).toLowerCase();
    const label = normalizeAccountName(other.account.label).toLowerCase();
    const alias = normalizeAccountName(other.account.displayAlias ?? "").toLowerCase();
    return (
      display === lower || (label !== "" && label === lower) || (alias !== "" && alias === lower)
    );
  });
  if (hasConflict) {
    return {
      ok: false,
      reason: "duplicate",
      message: "이 서비스에서 이미 쓰는 이름이에요. 다른 이름을 입력해 주세요.",
    };
  }
  return { ok: true, name };
}

function defaultAccountNumber(
  item: ProviderAccountWithStatus,
  sameProviderItems: readonly ProviderAccountWithStatus[],
): number {
  if (
    typeof item.account.defaultDisplayNumber === "number" &&
    Number.isInteger(item.account.defaultDisplayNumber) &&
    item.account.defaultDisplayNumber > 0
  ) {
    return item.account.defaultDisplayNumber;
  }
  const ordered = [...sameProviderItems].sort(
    (a, b) => a.account.priority - b.account.priority || a.account.id.localeCompare(b.account.id),
  );
  const idx = ordered.findIndex((entry) => entry.account.id === item.account.id);
  return idx >= 0 ? idx + 1 : 1;
}

export function defaultAccountNumberLabel(
  item: ProviderAccountWithStatus,
  sameProviderItems: readonly ProviderAccountWithStatus[],
): string {
  return `계정 ${defaultAccountNumber(item, sameProviderItems)}`;
}

export function effectiveAccountDisplayName(
  item: ProviderAccountWithStatus,
  sameProviderItems: readonly ProviderAccountWithStatus[] = [item],
): string {
  const alias = item.account.displayAlias?.trim();
  if (alias && !PRIVATE_ACCOUNT_VALUE.test(alias) && !/[@/\\~]/.test(alias)) return alias;
  const label = item.account.label.trim();
  if (label && !PRIVATE_ACCOUNT_VALUE.test(label) && !/[@/\\~]/.test(label)) return label;
  return defaultAccountNumberLabel(item, sameProviderItems);
}

export type AliasValidationResult =
  | { readonly ok: true; readonly alias: string | null; readonly resolvedDisplay: string }
  | {
      readonly ok: false;
      readonly reason: "invalid_format" | "duplicate" | "reserved_number";
      readonly message: string;
    };

export function validateAccountAlias(
  rawInput: string,
  target: ProviderAccountWithStatus | null,
  sameProviderItems: readonly ProviderAccountWithStatus[],
): AliasValidationResult {
  const baseNumber = target
    ? defaultAccountNumber(target, sameProviderItems)
    : sameProviderItems.length + 1;
  const baseLabel = `계정 ${baseNumber}`;
  const normalized = rawInput.trim().replace(/ +/g, " ").normalize("NFC");
  if (normalized.length === 0 || normalized === baseLabel) {
    return { ok: true, alias: null, resolvedDisplay: baseLabel };
  }
  if (!ACCOUNT_ALIAS_PATTERN.test(normalized) || PRIVATE_ACCOUNT_VALUE.test(normalized)) {
    return {
      ok: false,
      reason: "invalid_format",
      message: "글자, 숫자, 공백, 점, 밑줄, 붙임표로 14자까지 입력하세요.",
    };
  }
  if (RESERVED_ACCOUNT_NUMBER_PATTERN.test(normalized) && normalized !== baseLabel) {
    return {
      ok: false,
      reason: "reserved_number",
      message: "이 서비스에서 다른 계정과 겹치지 않는 별칭을 입력하세요.",
    };
  }
  const hasConflict = sameProviderItems.some((other) => {
    if (target && other.account.id === target.account.id) return false;
    const otherDisplay = effectiveAccountDisplayName(other, sameProviderItems).normalize("NFC");
    const otherBase = defaultAccountNumberLabel(other, sameProviderItems).normalize("NFC");
    return otherDisplay === normalized || otherBase === normalized;
  });
  if (hasConflict) {
    return {
      ok: false,
      reason: "duplicate",
      message: "이 서비스에서 다른 계정과 겹치지 않는 별칭을 입력하세요.",
    };
  }
  return { ok: true, alias: normalized, resolvedDisplay: normalized };
}

export type AccountRecoveryKind =
  | "transient"
  | "permission_denied"
  | "login_expired"
  | "account_mismatch"
  | "device_revoked"
  | "usage_failed"
  | "limit_exhausted"
  | "billing_inactive"
  | "unsupported";

export interface AccountRecoveryGuide {
  readonly kind: AccountRecoveryKind;
  readonly dedupeKey: string;
  readonly title: string;
  readonly detail: string;
  readonly actionLabel: string;
  readonly allowCliRelogin: boolean;
}

function accountRecoveryDedupeKey(accountId: string, authGeneration?: number | null): string {
  return `${accountId}:${authGeneration ?? 0}`;
}

export function classifyAccountRecovery(
  item: ProviderAccountWithStatus,
  providerDisplayName: string,
  sameProviderItems: readonly ProviderAccountWithStatus[],
): AccountRecoveryGuide | null {
  const displayName = effectiveAccountDisplayName(item, sameProviderItems);
  const fullLabel = `${providerDisplayName} · ${displayName}`;
  const dedupeKey = accountRecoveryDedupeKey(
    item.account.id,
    item.status.authGeneration ?? item.account.authGeneration,
  );
  const fc: string | null | undefined = item.status.failureClass;
  const vs = item.status.verificationState;

  if (fc === "mobile_unpaired") {
    return {
      kind: "device_revoked",
      dedupeKey,
      title: "이 기기의 연결이 해제됐어요",
      detail: "호스트의 기기 연결 설정에서 다시 페어링하세요.",
      actionLabel: "기기 다시 연결",
      allowCliRelogin: false,
    };
  }
  if (fc === "account_org_mismatch") {
    return {
      kind: "account_mismatch",
      dedupeKey,
      title: "이 대화와 연결된 계정이 달라요",
      detail: `${fullLabel} 계정과 일치하는지 확인될 때까지 전송을 멈춥니다. 초안은 유지됩니다.`,
      actionLabel: "원래 계정 확인",
      allowCliRelogin: false,
    };
  }
  if (fc === "billing_inactive") {
    return {
      kind: "billing_inactive",
      dedupeKey,
      title: `${fullLabel} 결제가 멈췄어요`,
      detail: "이 계정의 구독 결제 상태를 확인한 뒤 다시 확인하세요. 다른 계정은 그대로예요.",
      actionLabel: "다시 확인",
      allowCliRelogin: false,
    };
  }
  if (fc === "workspace_permission_denied" || fc === "model_restricted") {
    return {
      kind: "permission_denied",
      dedupeKey,
      title: "이 계정에는 요청한 작업 권한이 없어요",
      detail: `${fullLabel}의 작업 공간 또는 모델 권한을 확인하세요.`,
      actionLabel: "권한 확인",
      allowCliRelogin: false,
    };
  }
  if (
    fc === "cli_auth_expired" ||
    vs === "needs_login" ||
    item.status.authState === "needs_login"
  ) {
    return {
      kind: "login_expired",
      dedupeKey,
      title: `${fullLabel}에 다시 로그인하세요`,
      detail:
        "다른 계정과 작성 중인 글은 유지됩니다. 공식 CLI에서 같은 계정으로 다시 로그인하세요.",
      actionLabel: "다시 로그인",
      allowCliRelogin: true,
    };
  }
  if (
    fc === "host_disconnect" ||
    fc === "auth_check_delayed" ||
    fc === "network_error" ||
    fc === "os_keychain_locked"
  ) {
    return {
      kind: "transient",
      dedupeKey,
      title: "연결을 다시 확인하고 있어요",
      detail: "화면을 유지합니다. 확인이 끝날 때까지 전송하지 않으며 작성 중인 초안은 보존됩니다.",
      actionLabel: "상태 다시 확인",
      allowCliRelogin: false,
    };
  }
  if (
    fc === "subscription_limit_exhausted" ||
    item.status.quotaSnapshot.status === "limited" ||
    item.status.quotaSnapshot.status === "restricted"
  ) {
    const snap = item.status.quotaSnapshot;
    const usage = item.status.usage;
    const snapHasPaired =
      snap.limitingWindowId !== undefined ||
      snap.limitingRemainingPercent !== undefined ||
      snap.limitingResetsAt !== undefined;
    const usageHasPaired =
      usage?.limitingWindowId !== undefined ||
      usage?.limitingRemainingPercent !== undefined ||
      usage?.limitingResetsAt !== undefined;
    const resetsAt = snapHasPaired
      ? (snap.limitingResetsAt ?? null)
      : usageHasPaired
        ? (usage?.limitingResetsAt ?? null)
        : (snap.resetsAt ?? usage?.resetsAt ?? null);
    return {
      kind: "limit_exhausted",
      dedupeKey,
      title: `${fullLabel} 구독 한도에 도달했어요`,
      detail: resetsAt
        ? `${resetsAt}에 초기화됩니다. 초기화 뒤 같은 계정으로 다시 시도하세요.`
        : "초기화 시각은 미제공입니다. 초기화 뒤 같은 계정으로 다시 시도하세요.",
      actionLabel: "다시 확인",
      allowCliRelogin: false,
    };
  }
  if (fc === "usage_api_failed" || item.status.usage?.unavailableReason === "fetch_failed") {
    const checked = item.status.usage?.fetchedAt ?? item.status.lastCheckedAt;
    return {
      kind: "usage_failed",
      dedupeKey,
      title: "지금은 사용량을 확인할 수 없어요",
      detail: checked ? `마지막 확인 시각: ${checked}` : "마지막 확인 시각 정보 없음",
      actionLabel: "다시 확인",
      allowCliRelogin: false,
    };
  }
  if (vs === "unsupported" || item.status.isolationStatus === "unsupported") {
    return {
      kind: "unsupported",
      dedupeKey,
      title: "다중 프로필 격리를 확인할 수 없어요",
      detail: "이 환경에서는 공식 단일 호스트 로그인만 지원합니다.",
      actionLabel: "연결 확인",
      allowCliRelogin: false,
    };
  }
  return null;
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

const DEFAULT_ACCOUNT_FAILOVER_POLICY: ProviderAccountFailoverPolicy = {
  autoSwitchOnLimit: false,
  backupAccountIds: [],
  ownerAutoRotate: false,
  proactiveSwitchRemainingPct: null,
};

export function accountFailoverPolicy(
  settings: AccountFailoverSettings | undefined,
  provider: string,
): ProviderAccountFailoverPolicy {
  return settings?.[normalizeAccountFailoverProvider(provider)] ?? DEFAULT_ACCOUNT_FAILOVER_POLICY;
}

export function defaultProviderFailoverSettingsState(): ProviderFailoverSettingsState {
  return {
    autoSwitchOnLimit: false,
    autoFailoverScopes: {
      bots: false,
      sessions: false,
    },
    accountFailover: {},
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

const VALID_WINDOW_STATUSES = new Set([
  "ok",
  "warning",
  "limited",
  "restricted",
  "stale",
  "expired",
  "unknown",
]);

const VALID_SNAPSHOT_STATUSES = new Set([
  "ok",
  "warning",
  "limited",
  "restricted",
  "stale",
  "expired",
  "unknown",
  "manual_only",
]);

function normalizeRateLimitWindowRecord(entry: unknown): unknown {
  if (!isRecord(entry)) return entry;
  const next: Record<string, unknown> = { ...entry };
  if (typeof next.stale !== "boolean") {
    next.stale = false;
  }
  const rawStatus = typeof entry.status === "string" ? entry.status.trim().toLowerCase() : "";
  if (VALID_WINDOW_STATUSES.has(rawStatus)) {
    next.status = rawStatus;
    if (rawStatus === "expired" || rawStatus === "stale") {
      next.stale = true;
    }
  } else {
    next.status = "unknown";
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
  if ("windowMinutes" in next) {
    const wm = next.windowMinutes;
    if (typeof wm !== "number" || !Number.isFinite(wm) || !Number.isInteger(wm) || wm <= 0) {
      delete next.windowMinutes;
    }
  }
  return next;
}

function normalizeQuotaSnapshotRecord(raw: unknown): Record<string, unknown> {
  if (!isRecord(raw)) {
    return { windows: [], worstRemainingPercent: null, status: "unknown", resetsAt: null };
  }
  const rawStatus = typeof raw.status === "string" ? raw.status.trim().toLowerCase() : "";
  const status = VALID_SNAPSHOT_STATUSES.has(rawStatus) ? rawStatus : "unknown";
  const isStaleOrExpired = status === "stale" || status === "expired";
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

const ProviderAccountProbeResultSchema = z.object({
  id: z.string(),
  ok: z.boolean(),
  error: z.string().optional(),
});

const ProviderAccountsProbeAllExtraSchema = z.object({
  results: z.array(ProviderAccountProbeResultSchema),
});

export type ProviderAccountProbeResult = z.infer<typeof ProviderAccountProbeResultSchema>;

export interface ProviderAccountsProbeAllResponse extends ProviderAccountsListResponse {
  readonly results: ProviderAccountProbeResult[];
}

function decodeProviderAccountsProbeAllResponse(raw: unknown): ProviderAccountsProbeAllResponse {
  const unwrapped = unwrapServerEnvelope(raw);
  const base = decodeProviderAccountsListResponse(unwrapped);
  const extra = ProviderAccountsProbeAllExtraSchema.parse(unwrapped);
  return {
    ...base,
    results: extra.results,
  };
}

function decodeAccountLoginCommandResponse(raw: unknown): AccountLoginCommandResponse {
  return AccountLoginCommandResponse.parse(unwrapServerEnvelope(raw));
}

export class LegacyLoginCommandFallbackError extends Error {
  readonly command: AccountLoginCommandResponse;
  constructor(command: AccountLoginCommandResponse) {
    super("Server returned legacy login copy command");
    this.name = "LegacyLoginCommandFallbackError";
    this.command = command;
  }
}

function decodeProviderLoginSessionResponse(raw: unknown): ProviderLoginSessionResponse {
  const unwrapped = unwrapServerEnvelope(raw);
  const sessionResult = ProviderLoginSessionResponse.safeParse(unwrapped);
  if (sessionResult.success) return sessionResult.data;
  const legacyResult = AccountLoginCommandResponse.safeParse(unwrapped);
  if (legacyResult.success) {
    throw new LegacyLoginCommandFallbackError(legacyResult.data);
  }
  return ProviderLoginSessionResponse.parse(unwrapped);
}

export function isUnsupportedLoginSessionError(error: unknown): boolean {
  if (error instanceof LegacyLoginCommandFallbackError) return true;
  if (!(error instanceof ApiRequestError)) return false;
  return (
    error.status === 400 ||
    error.status === 404 ||
    error.status === 405 ||
    (error.status === 409 && error.code === "login_unsupported") ||
    error.status === 501 ||
    error.code === "capability_unavailable"
  );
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

function decodeProviderPolicy(entry: Record<string, unknown>): ProviderAccountFailoverPolicy {
  return {
    autoSwitchOnLimit:
      typeof entry.autoSwitchOnLimit === "boolean" ? entry.autoSwitchOnLimit : false,
    backupAccountIds: dedupBackupIds(entry.backupAccountIds),
    ...OwnerAutoRotatePolicy.parse(entry),
  };
}

function decodeAccountFailover(section: unknown): AccountFailoverSettings {
  if (!isRecord(section)) return {};
  const byProvider = new Map<string, ProviderAccountFailoverPolicy>();
  for (const [key, entry] of Object.entries(section)) {
    const provider = normalizeAccountFailoverProvider(key);
    if (!isRecord(entry) || (provider !== key && byProvider.has(provider))) continue;
    byProvider.set(provider, decodeProviderPolicy(entry));
  }
  return Object.fromEntries(byProvider);
}

export function decodeFailoverSettings(raw: unknown): ProviderFailoverSettingsState {
  const unwrapped = unwrapServerEnvelope(raw);
  if (!isRecord(unwrapped)) {
    throw new Error("Invalid settings payload");
  }
  const providers = isRecord(unwrapped.providers) ? unwrapped.providers : {};
  const scopes = isRecord(providers.autoFailoverScopes) ? providers.autoFailoverScopes : {};
  return {
    autoSwitchOnLimit:
      typeof providers.autoSwitchOnLimit === "boolean" ? providers.autoSwitchOnLimit : true,
    autoFailoverScopes: {
      bots: typeof scopes.bots === "boolean" ? scopes.bots : true,
      sessions: typeof scopes.sessions === "boolean" ? scopes.sessions : true,
    },
    accountFailover: decodeAccountFailover(providers.accountFailover),
  };
}

function buildAccountFailoverPatch(
  provider: string,
  patch: AccountFailoverPatchInput,
): { providers: { accountFailover: Record<string, AccountFailoverPatchInput> } } {
  const { backupAccountIds, ...fields } = patch;
  return {
    providers: {
      accountFailover: {
        [normalizeAccountFailoverProvider(provider)]: {
          ...fields,
          ...(backupAccountIds !== undefined
            ? { backupAccountIds: dedupBackupIds(backupAccountIds) }
            : {}),
        },
      },
    },
  };
}

function applyAccountFailoverPatch(
  base: AccountFailoverSettings,
  provider: string,
  patch: AccountFailoverPatchInput,
): AccountFailoverSettings {
  const prev = accountFailoverPolicy(base, provider);
  return {
    ...base,
    [normalizeAccountFailoverProvider(provider)]: {
      ownerAutoRotate: patch.ownerAutoRotate ?? prev.ownerAutoRotate,
      proactiveSwitchRemainingPct:
        patch.proactiveSwitchRemainingPct !== undefined
          ? patch.proactiveSwitchRemainingPct
          : prev.proactiveSwitchRemainingPct,
      autoSwitchOnLimit: patch.autoSwitchOnLimit ?? prev.autoSwitchOnLimit,
      backupAccountIds:
        patch.backupAccountIds !== undefined
          ? dedupBackupIds(patch.backupAccountIds)
          : prev.backupAccountIds,
    },
  };
}

function isWindowExpired(resetsAt: string | null, nowMs: number): boolean {
  if (!resetsAt) return false;
  const parsed = Date.parse(resetsAt);
  return Number.isFinite(parsed) && parsed <= nowMs;
}

export function accountQuotaSummary(
  item: ProviderAccountWithStatus,
  nowMs = Date.now(),
): AccountQuotaSummary {
  const signedOut =
    item.status.authState === "needs_login" ||
    item.status.authState === "not_connected" ||
    item.status.verificationState === "needs_login" ||
    (!!item.status.loginExpiresAt && isWindowExpired(item.status.loginExpiresAt, nowMs));
  if (signedOut) {
    return {
      remainingPercent: null,
      isLimited: false,
      isRestricted: false,
      isStaleOrExpired: false,
      limitingWindowId: null,
      limitingResetsAt: null,
      limitingUsedPercentAt: null,
      earliestResetsAt: null,
      hasPairedLimitingSummary: false,
    };
  }

  const snap = item.status.quotaSnapshot;
  const usage = item.status.usage;
  const snapHasPaired =
    snap.limitingWindowId !== undefined ||
    snap.limitingRemainingPercent !== undefined ||
    snap.limitingResetsAt !== undefined;
  const usageHasPaired =
    usage?.limitingWindowId !== undefined ||
    usage?.limitingRemainingPercent !== undefined ||
    usage?.limitingResetsAt !== undefined;
  const pairedSource = snapHasPaired ? snap : usageHasPaired ? usage : null;
  const hasPairedLimitingSummary = pairedSource !== null;

  const rawLimitingWindowId = pairedSource?.limitingWindowId ?? null;
  const rawLimitingRemaining = pairedSource?.limitingRemainingPercent ?? null;
  const rawLimitingResetsAt = pairedSource?.limitingResetsAt ?? null;
  const rawLimitingUsedPercentAt = pairedSource?.limitingUsedPercentAt ?? null;
  const rawEarliestResetsAt = pairedSource?.earliestResetsAt ?? null;

  const snapStatus = snap.status;
  const validity = usage?.validity;
  const resetExpired = hasPairedLimitingSummary
    ? isWindowExpired(rawLimitingResetsAt, nowMs)
    : isWindowExpired(snap.resetsAt, nowMs);
  const isStaleOrExpired =
    snapStatus === "stale" ||
    snapStatus === "expired" ||
    validity === "stale" ||
    validity === "expired" ||
    resetExpired;

  if (isStaleOrExpired) {
    return {
      remainingPercent: null,
      isLimited: false,
      isRestricted: false,
      isStaleOrExpired: true,
      limitingWindowId: null,
      limitingResetsAt: null,
      limitingUsedPercentAt: rawLimitingUsedPercentAt,
      earliestResetsAt: rawEarliestResetsAt,
      hasPairedLimitingSummary,
    };
  }

  const isRestricted = snapStatus === "restricted";
  const isLimited = snapStatus === "limited" || isRestricted;

  if (hasPairedLimitingSummary) {
    const parsedRemaining =
      typeof rawLimitingRemaining === "number" && Number.isFinite(rawLimitingRemaining)
        ? Math.max(0, Math.min(100, Math.round(rawLimitingRemaining)))
        : null;
    const remainingPercent = isLimited && parsedRemaining !== 0 ? null : parsedRemaining;
    return {
      remainingPercent,
      isLimited,
      isRestricted,
      isStaleOrExpired: false,
      limitingWindowId: remainingPercent !== null ? rawLimitingWindowId : null,
      limitingResetsAt: remainingPercent !== null ? rawLimitingResetsAt : null,
      limitingUsedPercentAt: rawLimitingUsedPercentAt,
      earliestResetsAt: rawEarliestResetsAt,
      hasPairedLimitingSummary: true,
    };
  }

  const parsedLegacy =
    typeof snap.worstRemainingPercent === "number" && Number.isFinite(snap.worstRemainingPercent)
      ? Math.max(0, Math.min(100, Math.round(snap.worstRemainingPercent)))
      : null;
  const legacyRemaining = isLimited && parsedLegacy !== 0 ? null : parsedLegacy;

  return {
    remainingPercent: legacyRemaining,
    isLimited,
    isRestricted,
    isStaleOrExpired: false,
    limitingWindowId: null,
    limitingResetsAt: null,
    limitingUsedPercentAt: null,
    earliestResetsAt: null,
    hasPairedLimitingSummary: false,
  };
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
    probeAll: () =>
      http.post("/provider-accounts/probe-all", {}, decodeProviderAccountsProbeAllResponse),
    loginCommand: (id, opts) => {
      const payload =
        opts?.rebind !== undefined
          ? ProviderLoginCopyCommandRequest.parse({ rebind: opts.rebind })
          : undefined;
      return http.post(
        `/provider-accounts/${enc(id)}/login-command`,
        payload,
        decodeAccountLoginCommandResponse,
        opts?.signal ? { signal: opts.signal } : undefined,
      );
    },
    startLoginSession: (id, requestId, opts) => {
      const payload = ProviderLoginStartRequest.parse({
        action: "start",
        requestId,
        ...(opts?.rebind !== undefined ? { rebind: opts.rebind } : {}),
      });
      return http.post(
        `/provider-accounts/${enc(id)}/login-command`,
        payload,
        decodeProviderLoginSessionResponse,
        opts?.signal ? { signal: opts.signal } : undefined,
      );
    },
    getLoginSessionStatus: (id, attemptId, opts) => {
      const payload = ProviderLoginStatusRequest.parse({
        action: "status",
        attemptId,
      });
      return http.post(
        `/provider-accounts/${enc(id)}/login-command`,
        payload,
        decodeProviderLoginSessionResponse,
        opts?.signal ? { signal: opts.signal } : undefined,
      );
    },
    cancelLoginSession: (id, attemptId, opts) => {
      const payload = ProviderLoginCancelRequest.parse({
        action: "cancel",
        attemptId,
      });
      return http.post(
        `/provider-accounts/${enc(id)}/login-command`,
        payload,
        decodeProviderLoginSessionResponse,
        opts?.signal ? { signal: opts.signal } : undefined,
      );
    },
    relayLoginCallback: (attemptId, payload) =>
      http.post(
        `/provider-accounts/login-sessions/${enc(attemptId)}/callback`,
        ProviderLoginCallbackRelayRequest.parse(payload),
        (v) => ProviderLoginCallbackRelayResponse.parse(unwrapServerEnvelope(v)),
      ),
    getImpact: (id) =>
      http.get(`/provider-accounts/${enc(id)}/impact`, (v) =>
        ProviderAccountImpactResponse.parse(unwrapServerEnvelope(v)),
      ),
    logout: (id) =>
      http.post(`/provider-accounts/${enc(id)}/logout`, undefined, (v) =>
        ProviderAccountLogoutResponse.parse(unwrapServerEnvelope(v)),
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
  const loginAttemptsByRequest = new Map<string, ProviderLoginSessionResponse>();
  const loginAttemptsById = new Map<string, ProviderLoginSessionResponse>();
  let loginSeq = 0;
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
      const sameProviderCount = items.filter(
        (entry) => entry.account.providerKind === req.providerKind,
      ).length;
      const defaultDisplayNumber = sameProviderCount + 1;
      const resolvedLabel = req.label?.trim() || `계정 ${defaultDisplayNumber}`;
      const created: ProviderAccountWithStatus = {
        account: {
          id,
          providerKind: req.providerKind,
          label: resolvedLabel,
          defaultDisplayNumber,
          displayAlias: req.displayAlias ?? null,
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
            ...(req.displayAlias !== undefined ? { displayAlias: req.displayAlias } : {}),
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
      items = items
        .map((entry) => {
          const priority = accountIds.indexOf(entry.account.id);
          return priority < 0 ? entry : { ...entry, account: { ...entry.account, priority } };
        })
        .sort((x, y) => x.account.priority - y.account.priority);
      return items;
    },
    async probe(id) {
      const hit = items.find((entry) => entry.account.id === id);
      if (!hit) throw new Error(`Account ${id} not found`);
      return hit;
    },
    async probeAll() {
      return {
        accounts: items,
        hostKind: "local_mac",
        isBOff: false,
        results: items.map((entry) => ({ id: entry.account.id, ok: true })),
      };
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
    async startLoginSession(id, requestId) {
      const key = `${id}\0${requestId}`;
      const existing = loginAttemptsByRequest.get(key);
      if (existing) {
        return { ...existing, deduplicated: true };
      }
      loginSeq += 1;
      const attemptId = `mock-att-${loginSeq}`;
      const account = items.find((entry) => entry.account.id === id);
      const authGeneration = account?.status.authGeneration ?? account?.account.authGeneration ?? 0;
      const response: ProviderLoginSessionResponse = {
        attemptId,
        accountId: id,
        state: "awaiting_user",
        interaction: "host_browser",
        expiresAt: new Date(Date.now() + PROVIDER_LOGIN_DEFAULT_TTL_SECS * 1000).toISOString(),
        verificationState: "needs_login",
        requestId,
        authGeneration,
      };
      loginAttemptsByRequest.set(key, response);
      loginAttemptsById.set(attemptId, response);
      return response;
    },
    async getLoginSessionStatus(id, attemptId) {
      const existing = loginAttemptsById.get(attemptId);
      if (!existing || existing.accountId !== id) {
        throw new Error(`Login attempt ${attemptId} not found`);
      }
      return existing;
    },
    async cancelLoginSession(id, attemptId) {
      const existing = loginAttemptsById.get(attemptId);
      if (!existing || existing.accountId !== id) {
        throw new Error(`Login attempt ${attemptId} not found`);
      }
      const cancelled: ProviderLoginSessionResponse = {
        ...existing,
        state: "cancelled",
        recheckRequired: true,
      };
      loginAttemptsById.set(attemptId, cancelled);
      return cancelled;
    },
    async relayLoginCallback(attemptId) {
      if (!loginAttemptsById.has(attemptId)) {
        throw new Error(`Login attempt ${attemptId} not found`);
      }
      return { ok: true, attemptId, outcome: "relayed", forwardedStatus: 200 };
    },
    async getImpact(id) {
      const hit = items.find((entry) => entry.account.id === id);
      return {
        accountId: id,
        provider: hit?.account.providerKind ?? "unknown",
        affectedProjects: [],
        affectedScheduledJobs: [],
        affectedAutomations: [],
        blockingWork: { runningTurns: 0, pendingApprovals: 0 },
        preservedRecords: { sessionCount: 0, usageRecordCount: 0, usageRecordsPreserved: true },
        capabilities: {
          individualLogoutSupported: hit?.account.profileIsolation === "isolated_dir",
          disconnectSupported: true,
        },
      };
    },
    async logout(id) {
      const ts = new Date().toISOString();
      let nextGen = 1;
      items = items.map((entry) => {
        if (entry.account.id !== id) return entry;
        nextGen = (entry.account.authGeneration ?? 0) + 1;
        return {
          account: { ...entry.account, authGeneration: nextGen, updatedAt: ts },
          status: {
            ...entry.status,
            authState: "needs_login",
            verificationState: "needs_login",
            authGeneration: nextGen,
            lastCheckedAt: ts,
          },
        };
      });
      return {
        ok: true,
        accountId: id,
        authGeneration: nextGen,
        verificationState: "needs_login",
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

export function useProviderAccountsList(
  opts: { enabled?: boolean; refetchOnMount?: "always"; refetchOnWindowFocus?: "always" } = {},
) {
  const client = useClient();
  return useQuery({
    queryKey: providerAccountsKey,
    queryFn: () => client.providerAccounts.list(),
    enabled: opts.enabled ?? true,
    refetchOnMount: opts.refetchOnMount,
    refetchOnWindowFocus: opts.refetchOnWindowFocus,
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

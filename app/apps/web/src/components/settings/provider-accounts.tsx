import {
  type Project,
  type ProviderAccountImpactResponse,
  type ProviderAccountWithStatus,
  type ProviderInfo,
  type ProviderKind,
  type RateLimitWindow,
  supportsProviderIndividualLogout,
  supportsProviderMultiAccount,
} from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  ChevronRight,
  KeyRound,
  LogOut,
  Pencil,
  Plus,
  RefreshCw,
  Terminal,
  Unlink,
} from "lucide-react";
import { type ReactNode, useMemo, useRef, useState } from "react";
import { toast } from "sonner";
import { ProviderMark } from "@/components/common/bits";
import { SubscriptionStrip } from "@/components/shell/sidebar/subscription-strip";
import { Button } from "@/components/ui/button";
import { Meter } from "@/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";
import { usageKeys } from "@/components/usage/api";
import {
  isFiveHourWindow,
  PROVIDER_NAMES,
  quotaPeriod,
  quotaWindowPeriod,
  remainingLimit,
} from "@/components/usage/format";
import {
  type BillingInactiveState,
  billingInactiveState,
  hasNoUsableAccount,
  isBillingInactive,
  supportsAutoRotate,
} from "@/lib/account-rotation";
import { ApiRequestError, useClient } from "@/lib/api";
import {
  ACCOUNT_ALIAS_MAX_LEN,
  accountFailoverPolicy,
  accountQuotaSummary,
  classifyAccountRecovery,
  defaultAccountNumberLabel,
  effectiveAccountDisplayName,
  failoverSettingsKey,
  isUnsupportedLoginSessionError,
  LegacyLoginCommandFallbackError,
  normalizeAccountFailoverProvider,
  providerAccountsKey,
  providerUsageLimitsKey,
  useProviderAccountsList,
  useProviderUsageLimits,
  validateAccountAlias,
} from "@/lib/api/provider-accounts-api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { type MessageKey, t as translateNow, useI18n } from "@/lib/i18n";
import { snapshotKey, useOptionalSnapshotData } from "@/lib/queries";
import { invalidateLimitResumeSessions } from "@/lib/realtime";
import { isLoginSessionSupported, needsRemoteLoginTerms } from "@/lib/remote-login";
import { describeErrorCode, describeRequestError, type ErrorMessages } from "@/lib/request-error";
import { cn } from "@/lib/utils";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { useConnectionStore } from "@/stores/connection";
import {
  AddAccountDialog,
  findProviderContract,
  resolveProviderAuthSupport,
} from "./add-account-dialog";
import { MobileAccountManagementRow } from "./mobile-account-management-row";
import {
  NoUsableAccountNote,
  OwnerAutoRotateCard,
  useAccountFailoverSettings,
} from "./owner-auto-rotate";
import {
  formatIsolatedLoginCommand,
  type LoginStartOutcome,
  ProviderLoginDialog,
} from "./provider-login-dialog";
import { ProviderRuntimeSettings } from "./provider-runtime-settings";
import { SettingRow, SettingsSection, useSettings } from "./settings-ui";
import { useOwnerSettingsAccess } from "./use-owner-settings-access";

export { formatIsolatedLoginCommand };

const BILLING_COPY: Record<BillingInactiveState, MessageKey> = {
  blocked: "settings.autoRotate.billingBlocked",
  excluded: "settings.autoRotate.billingExcluded",
  continues: "settings.autoRotate.billingContinues",
};

export type ProviderSettingsTab = "accounts" | "cli-updates" | "runtime";

function verificationStatusLabel(item: ProviderAccountWithStatus): string {
  const vs = item.status.verificationState;
  if (vs === "unsupported") return "지원 안 함";
  if (vs === "unverified") return "계정 미확인";
  if (vs === "needs_login") return "다시 로그인";
  if (vs === "verified") return "연결됨";
  switch (item.status.authState) {
    case "ready":
      return "연결됨";
    case "not_connected":
      return "연결 안 함";
    case "needs_login":
      return "다시 로그인";
    case "missing_key":
      return "API 키 없음";
    case "expiring":
      return "만료 임박";
    case "error":
      return "오류";
    default:
      return "계정 미확인";
  }
}

function verificationToneVar(item: ProviderAccountWithStatus): string {
  const vs = item.status.verificationState;
  if (vs === "verified") return "var(--done)";
  if (vs === "needs_login") return "var(--needs)";
  if (vs === "unsupported") return "var(--failed)";
  if (vs === "unverified") return "var(--idle)";
  switch (item.status.authState) {
    case "ready":
      return "var(--done)";
    case "error":
      return "var(--failed)";
    case "not_connected":
    case "unknown":
      return "var(--idle)";
    case "needs_login":
    case "missing_key":
    case "expiring":
      return "var(--needs)";
  }
}

function usageDataSourceLabel(source: string | null | undefined): string {
  switch (source) {
    case "official_cli":
      return "공식 CLI";
    case "rate_limit_header":
      return "응답 헤더";
    case "local_ledger":
      return "로컬 기록";
    case "unavailable":
      return "미제공";
    default:
      return "미확인";
  }
}

function authModeLabel(mode: ProviderAccountWithStatus["account"]["authMode"]): string {
  switch (mode) {
    case "api_key":
      return "API 키";
    case "local_none":
      return "로컬";
    default:
      return "구독 CLI";
  }
}

function isAccountVerifiedForDefault(item: ProviderAccountWithStatus): boolean {
  if (!item.account.enabled || item.account.archivedAt !== null || isBillingInactive(item)) {
    return false;
  }
  if (item.status.verificationState) {
    return item.status.verificationState === "verified";
  }
  return item.status.authState === "ready";
}

function formatClockTime(iso: string | null | undefined): string | null {
  if (!iso) return null;
  const parsed = Date.parse(iso);
  if (!Number.isFinite(parsed)) return iso;
  return new Date(parsed).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

function accountWindows(
  item: ProviderAccountWithStatus,
  allWindows: readonly RateLimitWindow[],
): RateLimitWindow[] {
  const provider = normalizeAccountFailoverProvider(item.account.providerKind);
  const byWindowId = new Map<string, RateLimitWindow>();
  for (const w of item.status.quotaSnapshot.windows) {
    if (!w.accountId || w.accountId === item.account.id) {
      byWindowId.set(w.windowId, w);
    }
  }
  for (const w of allWindows) {
    if (
      normalizeAccountFailoverProvider(w.provider) === provider &&
      w.accountId === item.account.id
    ) {
      const prev = byWindowId.get(w.windowId);
      if (!prev || Date.parse(w.observedAt) >= Date.parse(prev.observedAt)) {
        byWindowId.set(w.windowId, w);
      }
    }
  }
  return [...byWindowId.values()].sort((a, b) => {
    const aFive = isFiveHourWindow(a.windowId) ? 0 : 1;
    const bFive = isFiveHourWindow(b.windowId) ? 0 : 1;
    return aFive - bFive || a.windowId.localeCompare(b.windowId);
  });
}

function usageUnavailableLabel(reason: string | null | undefined): string {
  switch (reason) {
    case "not_supported":
      return "이 제공자는 구독 사용량 조회를 제공하지 않습니다.";
    case "identity_unverified":
      return "계정 신원을 확인한 뒤 사용량을 조회할 수 있습니다.";
    case "auth_failed":
      return "로그인이 필요해 사용량을 확인할 수 없습니다.";
    case "manual_only":
      return "수동 새로고침으로 사용량을 확인할 수 있습니다.";
    case "rate_limited":
      return "조회 빈도 제한으로 잠시 후 다시 확인할 수 있습니다.";
    case "fetch_failed":
      return "지금은 사용량을 확인할 수 없습니다.";
    default:
      return "이 계정의 한도 정보를 확인할 수 없습니다.";
  }
}

const ACCOUNT_ERRORS: ErrorMessages = {
  direct_api_owner_only_chat_required: "providers.err.directApiOwnerOnly",
  subscription_owner_only_required: "providers.err.subscriptionOwnerOnly",
  account_alias_conflict: "providers.err.aliasConflict",
  account_logout_unsupported: "providers.err.logoutUnsupported",
  account_auto_switch_forbidden: "providers.err.autoSwitchForbidden",
  account_switch_retry_transfer_forbidden: "providers.err.retryTransferForbidden",
  account_switch_new_session_required: "providers.err.newSessionRequired",
  account_selection_required: "providers.err.selectionRequired",
  account_unavailable: "providers.err.accountUnavailable",
  account_identity_unverified: "providers.err.identityUnverified",
  account_login_required: "providers.err.loginRequired",
  account_multi_login_unsupported: "providers.err.multiLoginUnsupported",
  account_concurrent_unsupported: "providers.err.concurrentUnsupported",
  mobile_account_switch_forbidden: "providers.err.mobileSwitchForbidden",
  forbidden: "providers.err.forbidden",
};

const SWITCH_BLOCKS: ErrorMessages = {
  turn_running: "providers.err.turnRunning",
  approval_pending: "providers.err.approvalPending",
  provider_update_in_progress: "providers.err.updateInProgress",
  switch_conflict: "providers.err.switchConflict",
};

export function formatProviderAccountMutationError(error: unknown, fallback: string): string {
  if (!(error instanceof ApiRequestError)) return fallback;
  const blocked = error.code === "account_switch_blocked" ? error.blockReason : undefined;
  if (blocked && Object.hasOwn(SWITCH_BLOCKS, blocked)) {
    return describeErrorCode(blocked, translateNow, SWITCH_BLOCKS);
  }
  const detail = describeRequestError(error, translateNow, ACCOUNT_ERRORS);
  if (!Object.hasOwn(ACCOUNT_ERRORS, error.code)) return `${fallback} ${detail}`;
  return error.botId ? `${detail} (${error.botId})` : detail;
}

function ModelSettingsRow() {
  const { t } = useI18n();
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const utility = isCapabilityAvailable(capabilities, "settings.utility_model");
  return (
    <SettingRow
      label={t(utility ? "settings.providers.mediaModels" : "settings.nav.images")}
      help={t(utility ? "settings.providers.mediaModelsHelp" : "settings.desc.images")}
    >
      {utility ? (
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button type="button" variant="field" size="sm">
              {t("settings.providers.modelSettings")}
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="w-max">
            {(["images", "utility"] as const).map((section) => (
              <DropdownMenuItem
                asChild
                key={section}
                className="pointer-coarse:min-h-[var(--sz-control-lg)]"
              >
                <Link to="/settings/$section" params={{ section }} replace>
                  {t(section === "images" ? "settings.nav.images" : "settings.nav.utility")}
                </Link>
              </DropdownMenuItem>
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
      ) : (
        <Button asChild variant="field" size="sm">
          <Link to="/settings/$section" params={{ section: "images" }} replace>
            {t("settings.providers.modelSettings")}
          </Link>
        </Button>
      )}
    </SettingRow>
  );
}

function ImpactPreviewList({
  impact,
  loading,
  error,
}: {
  impact: ProviderAccountImpactResponse | null;
  loading: boolean;
  error: string | null;
}) {
  if (loading) {
    return (
      <p className="text-xs text-muted-foreground" data-testid="account-impact-loading">
        영향 범위를 확인하는 중입니다…
      </p>
    );
  }
  if (error) {
    return (
      <p role="alert" className="text-xs text-[var(--failed)]" data-testid="account-impact-error">
        {error}
      </p>
    );
  }
  if (!impact) return null;
  return (
    <dl
      className="space-y-[var(--s2u)] rounded-md border border-border bg-muted/30 p-[var(--s3u)] text-xs"
      data-testid="account-impact-preview"
    >
      <div
        className="flex items-start justify-between gap-[var(--s2u)]"
        data-testid="impact-projects"
      >
        <dt className="text-muted-foreground">영향받는 프로젝트</dt>
        <dd className="text-right font-medium text-foreground">
          {impact.affectedProjects.length > 0
            ? impact.affectedProjects.map((p) => p.name).join(", ")
            : "없음 (0개)"}
        </dd>
      </div>
      <div
        className="flex items-start justify-between gap-[var(--s2u)]"
        data-testid="impact-scheduled-jobs"
      >
        <dt className="text-muted-foreground">예약 작업</dt>
        <dd className="text-right font-medium text-foreground">
          {impact.affectedScheduledJobs.length > 0
            ? impact.affectedScheduledJobs.map((j) => j.name).join(", ")
            : "없음 (0개)"}
        </dd>
      </div>
      <div
        className="flex items-start justify-between gap-[var(--s2u)]"
        data-testid="impact-automations"
      >
        <dt className="text-muted-foreground">자동화 · 워크플로</dt>
        <dd className="text-right font-medium text-foreground">
          {impact.affectedAutomations.length > 0
            ? impact.affectedAutomations.map((a) => a.name).join(", ")
            : "없음 (0개)"}
        </dd>
      </div>
      <div
        className="flex items-start justify-between gap-[var(--s2u)]"
        data-testid="impact-running-turns"
      >
        <dt className="text-muted-foreground">실행 중인 작업</dt>
        <dd
          className={
            impact.blockingWork.runningTurns > 0
              ? "text-right font-semibold text-[var(--failed)]"
              : "text-right font-medium text-foreground"
          }
        >
          {impact.blockingWork.runningTurns}건
        </dd>
      </div>
      <div
        className="flex items-start justify-between gap-[var(--s2u)]"
        data-testid="impact-pending-approvals"
      >
        <dt className="text-muted-foreground">승인 대기</dt>
        <dd
          className={
            impact.blockingWork.pendingApprovals > 0
              ? "text-right font-semibold text-[var(--needs)]"
              : "text-right font-medium text-foreground"
          }
        >
          {impact.blockingWork.pendingApprovals}건
        </dd>
      </div>
      <div
        className="flex items-start justify-between gap-[var(--s2u)]"
        data-testid="impact-preserved-sessions"
      >
        <dt className="text-muted-foreground">보존되는 대화</dt>
        <dd className="text-right font-medium text-foreground">
          {impact.preservedRecords.sessionCount}건 유지
        </dd>
      </div>
      <div
        className="flex items-start justify-between gap-[var(--s2u)]"
        data-testid="impact-preserved-usage"
      >
        <dt className="text-muted-foreground">보존되는 사용량 기록</dt>
        <dd className="text-right font-medium text-foreground">
          {impact.preservedRecords.usageRecordCount !== undefined
            ? `${impact.preservedRecords.usageRecordCount}건 보존`
            : impact.preservedRecords.usageRecordsPreserved
              ? "보존됨"
              : "기록 없음"}
        </dd>
      </div>
    </dl>
  );
}

const EMPTY_RUNNER_PROVIDERS: ProviderInfo[] = [];

export function ProviderAccountsSettings({
  children,
  disabledProviders,
  initialTab = "accounts",
  cliUpdatesSlot,
}: {
  children?: ReactNode;
  disabledProviders?: ReadonlySet<string>;
  initialTab?: ProviderSettingsTab;
  cliUpdatesSlot?: ReactNode;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { t } = useI18n();
  const { settings, update: updateSettings } = useSettings();
  const [probeAllSummary, setProbeAllSummary] = useState<string | null>(null);
  const probeAllMutation = useMutation({
    mutationFn: () => client.providerAccounts.probeAll(),
    onSuccess: async (res) => {
      const okCount = res.results.filter((r) => r.ok).length;
      const failedCount = res.results.length - okCount;
      const summary = t("providers.probeAllSummary", { ok: okCount, failed: failedCount });
      setProbeAllSummary(summary);
      toast.success(summary);
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: providerAccountsKey }),
        queryClient.invalidateQueries({ queryKey: providerUsageLimitsKey }),
        queryClient.invalidateQueries({ queryKey: usageKeys.all }),
      ]);
    },
    onError: (err) => {
      const message = formatProviderAccountMutationError(err, t("providers.probeAllFailed"));
      setProbeAllSummary(message);
      toast.error(message);
    },
  });
  const reorderMutation = useMutation({
    networkMode: "always",
    mutationFn: (orderedIds: string[]) => client.providerAccounts.reorder(orderedIds),
    onError: (error) =>
      toast.error(formatProviderAccountMutationError(error, t("providers.reorderFailed"))),
    onSettled: () => queryClient.invalidateQueries({ queryKey: providerAccountsKey }),
  });
  const isOwnerRuntimeSettings = useOwnerSettingsAccess() === "owner";
  const [activeTab, setActiveTab] = useState<ProviderSettingsTab>(
    initialTab === "runtime" && !isOwnerRuntimeSettings ? "accounts" : initialTab,
  );
  const [prevInitialTab, setPrevInitialTab] = useState(initialTab);
  if (initialTab !== prevInitialTab) {
    setPrevInitialTab(initialTab);
    setActiveTab(initialTab === "runtime" && !isOwnerRuntimeSettings ? "accounts" : initialTab);
  }
  if (activeTab === "runtime" && !isOwnerRuntimeSettings) {
    setActiveTab("accounts");
  }
  const accountsTabActive = activeTab === "accounts";
  const authEpoch = useComposerDraftAuthEpoch();
  const { data, isLoading, isError } = useProviderAccountsList({ enabled: accountsTabActive });
  const { data: usageLimits } = useProviderUsageLimits({ enabled: accountsTabActive });
  const contractsQuery = useQuery({
    queryKey: ["diagnostics", "provider-contracts", "catalog", authEpoch] as const,
    queryFn: ({ signal }) => client.diagnostics.getProviderContracts({ signal }),
    enabled: accountsTabActive,
    staleTime: 30_000,
    retry: false,
  });
  const providerContracts = contractsQuery.data?.contracts;
  const contractsStatus =
    contractsQuery.data !== undefined
      ? "ready"
      : contractsQuery.isError
        ? "error"
        : contractsQuery.isPending
          ? "loading"
          : "ready";
  const snapshotProjects = useOptionalSnapshotData((s) => s.projects, [] as Project[]);
  const runnerProviders = useOptionalSnapshotData(
    (s) => s.runner.providers,
    EMPTY_RUNNER_PROVIDERS,
  );
  const registeredDescriptors = useOptionalSnapshotData((s) => s.providers, undefined);
  const snapshotProviders = useMemo<ProviderInfo[]>(() => {
    if (registeredDescriptors === undefined) return runnerProviders;
    const runnerById = new Map(
      runnerProviders.map((provider) => [normalizeAccountFailoverProvider(provider.id), provider]),
    );
    return registeredDescriptors.map((descriptor) => {
      const runnerEntry = runnerById.get(normalizeAccountFailoverProvider(descriptor.id));
      return {
        id: descriptor.id,
        displayName: descriptor.displayName || runnerEntry?.displayName || descriptor.id,
        capabilities: {
          resume: false,
          steer: false,
          interrupt: false,
          approvals: false,
          userQuestions: false,
          subagents: false,
          rollback: false,
          fork: false,
          images: false,
          planMode: false,
          reasoningEffort: false,
          mcp: false,
          skills: false,
          ...runnerEntry?.capabilities,
          ...descriptor.capabilities,
        },
        models: runnerEntry?.models ?? [],
      };
    });
  }, [registeredDescriptors, runnerProviders]);
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const multiAccountLoginAvailable = isCapabilityAvailable(
    capabilities,
    "providers.multi_account_login",
  );
  const [selectedProjectId, setSelectedProjectId] = useState<string>("");
  const [focusedProviderId, setFocusedProviderId] = useState<string | null>(null);
  const [addOpen, setAddOpen] = useState(false);
  const [addProvider, setAddProvider] = useState<ProviderKind | undefined>(undefined);
  const [detailAccountId, setDetailAccountId] = useState<string | null>(null);
  const [renameTargetId, setRenameTargetId] = useState<string | null>(null);
  const [renameInput, setRenameInput] = useState<string | null>(null);
  const [renameError, setRenameError] = useState<string | null>(null);
  const [renameBusy, setRenameBusy] = useState(false);
  const [projectPickerOpen, setProjectPickerOpen] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [probingId, setProbingId] = useState<string | null>(null);
  const [loginAttempt, setLoginAttempt] = useState<{
    readonly accountId: string;
    readonly seq: number;
    readonly hostScope: string;
    readonly expectedAuthGeneration: number | null;
    readonly outcome: LoginStartOutcome | null;
    readonly error: unknown;
    readonly recheckFirst: boolean;
  } | null>(null);
  const loginRequestSeqRef = useRef(0);
  const pendingLoginRequestIdRef = useRef<{ accountId: string; requestId: string } | null>(null);
  const viewOnly = useConnectionStore((s) => s.viewOnly);
  const cancelledLoginSeqsRef = useRef(new Set<number>());
  const startedLoginAccountRef = useRef<string | null>(null);
  const recheckAccountIdsRef = useRef(new Set<string>());
  const [impactDialog, setImpactDialog] = useState<{
    accountId: string;
    mode: "logout" | "disconnect";
  } | null>(null);
  const [impactData, setImpactData] = useState<ProviderAccountImpactResponse | null>(null);
  const [impactLoading, setImpactLoading] = useState(false);
  const [impactError, setImpactError] = useState<string | null>(null);
  const [confirmBusy, setConfirmBusy] = useState(false);
  const impactRequestSeqRef = useRef(0);

  const accounts = data?.accounts ?? [];
  const hostKind = data?.hostKind ?? "local_other";
  const isBOff = data?.isBOff ?? false;
  const loginSessionSupported = isLoginSessionSupported(data?.loginSessionSupported, hostKind);
  const canStartLoginSession = loginSessionSupported && !viewOnly;
  const windows = usageLimits?.windows ?? [];
  const failoverSettings = useAccountFailoverSettings(accountsTabActive && data !== undefined);
  const failoverPolicy = (providerId: string) =>
    accountFailoverPolicy(failoverSettings.data?.accountFailover, providerId);
  const autoRotates = (providerId: string) =>
    !isBOff &&
    supportsAutoRotate(data?.accountCapabilitiesByProvider, providerId) &&
    failoverPolicy(providerId).ownerAutoRotate;
  const activeProjects = snapshotProjects.filter((p) => !p.archivedAt);
  const activeProject =
    activeProjects.find((p) => p.id === selectedProjectId) ?? activeProjects[0] ?? null;

  const providerIdsOrdered: string[] = [];
  const seenProviders = new Set<string>();
  for (const p of snapshotProviders) {
    const norm = normalizeAccountFailoverProvider(p.id);
    if (!seenProviders.has(norm)) {
      seenProviders.add(norm);
      providerIdsOrdered.push(norm);
    }
  }
  for (const entry of accounts) {
    const norm = normalizeAccountFailoverProvider(entry.account.providerKind);
    if (!seenProviders.has(norm)) {
      seenProviders.add(norm);
      providerIdsOrdered.push(norm);
    }
  }

  const accountsByProvider = (providerId: string) =>
    accounts
      .filter(
        (entry) =>
          entry.account.archivedAt === null &&
          normalizeAccountFailoverProvider(entry.account.providerKind) === providerId,
      )
      .sort(
        (a, b) =>
          a.account.priority - b.account.priority ||
          (a.account.defaultDisplayNumber ?? 0) - (b.account.defaultDisplayNumber ?? 0) ||
          a.account.id.localeCompare(b.account.id),
      );

  const descriptorFor = (providerId: string) =>
    snapshotProviders.find((p) => normalizeAccountFailoverProvider(p.id) === providerId);

  const providerLabel = (providerId: string) =>
    descriptorFor(providerId)?.displayName ?? PROVIDER_NAMES[providerId] ?? providerId;

  const projectDefaultAccountIds = activeProject?.defaultAccounts ?? {};
  const projectDefaultAccount = (() => {
    const preferredProvider = activeProject?.defaultProvider
      ? normalizeAccountFailoverProvider(activeProject.defaultProvider)
      : null;
    if (preferredProvider && projectDefaultAccountIds[preferredProvider]) {
      return accounts.find((a) => a.account.id === projectDefaultAccountIds[preferredProvider]);
    }
    for (const value of Object.values(projectDefaultAccountIds)) {
      if (value) {
        const hit = accounts.find((a) => a.account.id === value);
        if (hit) return hit;
      }
    }
    return undefined;
  })();

  const isProjectDefault = (item: ProviderAccountWithStatus): boolean => {
    const norm = normalizeAccountFailoverProvider(item.account.providerKind);
    return projectDefaultAccountIds[norm] === item.account.id;
  };

  const detailAccount = detailAccountId
    ? (accounts.find((entry) => entry.account.id === detailAccountId) ?? null)
    : null;
  const detailProviderId = detailAccount
    ? normalizeAccountFailoverProvider(detailAccount.account.providerKind)
    : null;
  const detailSameProvider = detailProviderId ? accountsByProvider(detailProviderId) : [];

  const renameAccount = renameTargetId
    ? (accounts.find((entry) => entry.account.id === renameTargetId) ?? null)
    : null;
  const renameSameProvider = renameAccount
    ? accountsByProvider(normalizeAccountFailoverProvider(renameAccount.account.providerKind))
    : [];
  const renameBaseInput = renameAccount
    ? (() => {
        const base = defaultAccountNumberLabel(renameAccount, renameSameProvider);
        const current = effectiveAccountDisplayName(renameAccount, renameSameProvider);
        return current === base ? "" : current;
      })()
    : "";
  const effectiveRenameInput = renameInput ?? renameBaseInput;

  const impactAccount = impactDialog
    ? (accounts.find((entry) => entry.account.id === impactDialog.accountId) ?? null)
    : null;
  const impactSameProvider = impactAccount
    ? accountsByProvider(normalizeAccountFailoverProvider(impactAccount.account.providerKind))
    : [];

  const refresh = () => {
    void queryClient.invalidateQueries({ queryKey: providerAccountsKey });
    void queryClient.invalidateQueries({ queryKey: failoverSettingsKey });
    void queryClient.invalidateQueries({ queryKey: usageKeys.limits });
    void queryClient.invalidateQueries({ queryKey: snapshotKey });
    invalidateLimitResumeSessions(queryClient);
  };

  const moveAccount = (
    group: readonly ProviderAccountWithStatus[],
    index: number,
    step: 1 | -1,
  ) => {
    const ids = group.map((entry) => entry.account.id);
    const [moved] = ids.splice(index, 1);
    if (!moved) return;
    ids.splice(index + step, 0, moved);
    reorderMutation.mutate(ids);
  };

  const handleToggle = async (item: ProviderAccountWithStatus, enabled: boolean) => {
    try {
      await client.providerAccounts.update(item.account.id, { enabled });
      refresh();
    } catch (error) {
      toast.error(formatProviderAccountMutationError(error, t("providers.toggleFailed")));
    }
  };

  const handleProbe = async (id: string) => {
    setProbingId(id);
    try {
      await client.providerAccounts.probe(id, { refresh: "manual" });
      recheckAccountIdsRef.current.delete(id);
      refresh();
      toast.success("계정 상태를 확인했습니다.");
    } catch (error) {
      toast.error(formatProviderAccountMutationError(error, t("providers.probeFailed")));
    } finally {
      setProbingId(null);
    }
  };

  const hostInstanceId = useConnectionStore((s) => s.hostInstanceId);
  const connectionPeriod = useConnectionStore((s) => s.connectionPeriod);
  const hostScopeKey = `${hostInstanceId ?? ""}:${connectionPeriod}`;
  const loginAbortRef = useRef<AbortController | null>(null);
  const activeLoginAttempt =
    loginAttempt && loginAttempt.hostScope === hostScopeKey ? loginAttempt : null;

  const currentHostScope = () => {
    const conn = useConnectionStore.getState();
    return `${conn.hostInstanceId ?? ""}:${conn.connectionPeriod}`;
  };

  const startLoginMutation = useMutation({
    mutationFn: async ({
      id,
      requestId,
      signal,
    }: {
      id: string;
      requestId: string;
      seq: number;
      startHostScope: string;
      signal: AbortSignal;
      cleanupHostSub: () => void;
    }): Promise<LoginStartOutcome> => {
      try {
        const started = await client.providerAccounts.startLoginSession(id, requestId, { signal });
        return { kind: "session", session: started };
      } catch (error) {
        if (signal.aborted) throw error;
        if (error instanceof LegacyLoginCommandFallbackError) {
          return { kind: "legacy", command: error.command };
        }
        if (isUnsupportedLoginSessionError(error)) {
          const info = await client.providerAccounts.loginCommand(id, { signal });
          return { kind: "legacy", command: info };
        }
        throw error;
      }
    },
    onSuccess: (outcome, { id, requestId, seq, startHostScope, signal, cleanupHostSub }) => {
      cleanupHostSub();
      if (signal.aborted || currentHostScope() !== startHostScope) return;
      if (pendingLoginRequestIdRef.current?.requestId === requestId) {
        pendingLoginRequestIdRef.current = null;
      }
      const cancelledWhilePreparing = cancelledLoginSeqsRef.current.delete(seq);
      if (
        cancelledWhilePreparing &&
        outcome.kind === "session" &&
        startedLoginAccountRef.current !== id
      ) {
        client.providerAccounts
          .cancelLoginSession(id, outcome.session.attemptId)
          .then((ended) => {
            if (currentHostScope() !== startHostScope) return;
            if (ended.recheckRequired) recheckAccountIdsRef.current.add(id);
          })
          .catch((error: unknown) => {
            if (currentHostScope() !== startHostScope) return;
            toast.error(
              formatProviderAccountMutationError(error, t("providers.login.cancelFailed")),
            );
          });
      }
      if (loginRequestSeqRef.current !== seq) return;
      setLoginAttempt((prev) =>
        prev && prev.accountId === id && prev.seq === seq && prev.hostScope === startHostScope
          ? { ...prev, outcome, error: null }
          : prev,
      );
    },
    onError: (error, { id, seq, startHostScope, signal, cleanupHostSub }) => {
      cleanupHostSub();
      cancelledLoginSeqsRef.current.delete(seq);
      if (signal.aborted || currentHostScope() !== startHostScope) return;
      if (loginRequestSeqRef.current !== seq) return;
      setLoginAttempt((prev) =>
        prev && prev.accountId === id && prev.seq === seq && prev.hostScope === startHostScope
          ? { ...prev, outcome: null, error }
          : prev,
      );
    },
  });

  const handleLoginCommand = (id: string, startNew = false) => {
    loginAbortRef.current?.abort();
    const controller = new AbortController();
    loginAbortRef.current = controller;
    const startHostScope = currentHostScope();
    const seq = ++loginRequestSeqRef.current;
    let hostUnsubbed = false;
    const unsubHost = useConnectionStore.subscribe((next) => {
      const nextScope = `${next.hostInstanceId ?? ""}:${next.connectionPeriod}`;
      if (nextScope !== startHostScope) {
        controller.abort();
        if (!hostUnsubbed) {
          hostUnsubbed = true;
          unsubHost();
        }
        pendingLoginRequestIdRef.current = null;
        startedLoginAccountRef.current = null;
        cancelledLoginSeqsRef.current.clear();
        recheckAccountIdsRef.current.clear();
        setLoginAttempt((prev) => (prev?.hostScope === startHostScope ? null : prev));
      }
    });
    const cleanupHostSub = () => {
      if (!hostUnsubbed) {
        hostUnsubbed = true;
        unsubHost();
      }
    };
    controller.signal.addEventListener("abort", cleanupHostSub, { once: true });
    startedLoginAccountRef.current = null;
    if (startNew) recheckAccountIdsRef.current.delete(id);
    const recheckFirst = recheckAccountIdsRef.current.has(id);
    const target = accounts.find((entry) => entry.account.id === id) ?? null;
    const expectedAuthGeneration = target
      ? (target.status.authGeneration ?? target.account.authGeneration ?? null)
      : null;
    setLoginAttempt({
      accountId: id,
      seq,
      hostScope: startHostScope,
      expectedAuthGeneration,
      outcome: null,
      error: null,
      recheckFirst,
    });
    if (!canStartLoginSession || recheckFirst || needsRemoteLoginTerms(hostKind)) return;
    const reusedRequestId =
      pendingLoginRequestIdRef.current?.accountId === id
        ? pendingLoginRequestIdRef.current.requestId
        : null;
    const requestId =
      reusedRequestId ??
      `req-login-${
        globalThis.crypto?.randomUUID?.() ??
        `${Date.now()}-${Math.random().toString(36).slice(2, 10)}`
      }`;
    pendingLoginRequestIdRef.current = { accountId: id, requestId };
    startedLoginAccountRef.current = id;
    startLoginMutation.mutate({
      id,
      requestId,
      seq,
      startHostScope,
      signal: controller.signal,
      cleanupHostSub,
    });
  };

  const closeLogin = () => {
    loginAbortRef.current?.abort();
    loginAbortRef.current = null;
    loginRequestSeqRef.current += 1;
    pendingLoginRequestIdRef.current = null;
    startedLoginAccountRef.current = null;
    setLoginAttempt(null);
  };

  const loginAccount = accounts.find((entry) => entry.account.id === activeLoginAttempt?.accountId);
  const loginProviderId = loginAccount
    ? normalizeAccountFailoverProvider(loginAccount.account.providerKind)
    : null;
  const loginAccountLabel =
    loginAccount && loginProviderId
      ? `${providerLabel(loginProviderId)} · ${effectiveAccountDisplayName(loginAccount, accountsByProvider(loginProviderId))}`
      : null;

  const handleSetProjectDefault = async (project: Project, item: ProviderAccountWithStatus) => {
    const providerKey = normalizeAccountFailoverProvider(item.account.providerKind);
    const nextDefaults = {
      ...(project.defaultAccounts ?? {}),
      [providerKey]: item.account.id,
    };
    try {
      await client.updateProject(project.id, { defaultAccounts: nextDefaults });
      refresh();
      setProjectPickerOpen(false);
      toast.success(
        `${project.name} 프로젝트 기본 계정을 ${providerLabel(providerKey)} · ${effectiveAccountDisplayName(item, accountsByProvider(providerKey))}로 설정했습니다.`,
      );
    } catch (error) {
      toast.error(formatProviderAccountMutationError(error, t("providers.projectDefaultFailed")));
    }
  };

  const openRenameDialog = (item: ProviderAccountWithStatus) => {
    const group = accountsByProvider(normalizeAccountFailoverProvider(item.account.providerKind));
    const base = defaultAccountNumberLabel(item, group);
    const current = effectiveAccountDisplayName(item, group);
    setRenameTargetId(item.account.id);
    setRenameInput(current === base ? "" : current);
    setRenameError(null);
  };

  const handleSaveRename = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!renameAccount) return;
    const validation = validateAccountAlias(
      effectiveRenameInput,
      renameAccount,
      renameSameProvider,
    );
    if (!validation.ok) {
      setRenameError(validation.message);
      return;
    }
    setRenameBusy(true);
    try {
      await client.providerAccounts.update(renameAccount.account.id, {
        label: validation.resolvedDisplay,
        displayAlias: validation.alias,
      });
      refresh();
      setRenameTargetId(null);
      setRenameError(null);
      toast.success(`표시 이름을 ‘${validation.resolvedDisplay}’으로 저장했습니다.`);
    } catch (error) {
      const message = formatProviderAccountMutationError(error, t("providers.renameFailed"));
      setRenameError(message);
    } finally {
      setRenameBusy(false);
    }
  };

  const openImpactDialog = async (accountId: string, mode: "logout" | "disconnect") => {
    const requestSeq = ++impactRequestSeqRef.current;
    setImpactDialog({ accountId, mode });
    setImpactData(null);
    setImpactError(null);
    setImpactLoading(true);
    try {
      const impact = await client.providerAccounts.getImpact(accountId);
      if (impactRequestSeqRef.current !== requestSeq || impact.accountId !== accountId) {
        return;
      }
      setImpactData(impact);
    } catch (error) {
      if (impactRequestSeqRef.current !== requestSeq) {
        return;
      }
      setImpactError(formatProviderAccountMutationError(error, t("providers.impactFailed")));
    } finally {
      if (impactRequestSeqRef.current === requestSeq) {
        setImpactLoading(false);
      }
    }
  };

  const handleConfirmImpactAction = async () => {
    if (!impactDialog || !impactData) return;
    const { accountId, mode } = impactDialog;
    setConfirmBusy(true);
    try {
      const latestImpact = await client.providerAccounts.getImpact(accountId);
      const latestBlocked =
        latestImpact.blockingWork.runningTurns > 0 ||
        latestImpact.blockingWork.pendingApprovals > 0;
      const impactChanged =
        latestImpact.affectedProjects.length !== impactData.affectedProjects.length ||
        latestImpact.affectedScheduledJobs.length !== impactData.affectedScheduledJobs.length ||
        latestImpact.affectedAutomations.length !== impactData.affectedAutomations.length ||
        latestImpact.blockingWork.runningTurns !== impactData.blockingWork.runningTurns ||
        latestImpact.blockingWork.pendingApprovals !== impactData.blockingWork.pendingApprovals ||
        latestImpact.capabilities.individualLogoutSupported !==
          impactData.capabilities.individualLogoutSupported;
      if (latestBlocked || impactChanged) {
        setImpactData(latestImpact);
        toast.warning(
          latestBlocked
            ? "진행 중인 작업 또는 승인 대기가 감지되어 작업을 멈췄습니다. 최신 영향 범위를 확인하세요."
            : "영향 범위가 변경되었습니다. 최신 내용을 확인한 뒤 다시 진행하세요.",
        );
        return;
      }
      if (mode === "logout") {
        await client.providerAccounts.logout(accountId);
        toast.success("이 계정만 공식 로그아웃했습니다. 다른 계정과 기존 대화는 유지됩니다.");
      } else {
        await client.providerAccounts.remove(accountId);
        toast.success("이 앱에서 계정 연결을 해제했습니다. 기존 대화와 사용량 기록은 보존됩니다.");
      }
      setImpactDialog(null);
      setDetailAccountId(null);
      refresh();
    } catch (error) {
      toast.error(
        formatProviderAccountMutationError(
          error,
          mode === "logout" ? t("providers.logoutFailed") : t("providers.disconnectFailed"),
        ),
      );
    } finally {
      setConfirmBusy(false);
    }
  };

  const recoveryIssues = accounts
    .map((item) => {
      const providerId = normalizeAccountFailoverProvider(item.account.providerKind);
      const guide = classifyAccountRecovery(
        item,
        providerLabel(providerId),
        accountsByProvider(providerId),
      );
      return guide ? { item, guide } : null;
    })
    .filter(
      (
        entry,
      ): entry is {
        item: ProviderAccountWithStatus;
        guide: NonNullable<ReturnType<typeof classifyAccountRecovery>>;
      } => entry !== null,
    );

  const uniqueRecoveryIssues = Array.from(
    new Map(recoveryIssues.map((entry) => [entry.guide.dedupeKey, entry])).values(),
  );

  const latestCheckedIso = accounts
    .map((a) => a.status.usage?.fetchedAt ?? a.status.lastCheckedAt)
    .filter((v): v is string => typeof v === "string" && v.length > 0)
    .sort()
    .at(-1);

  const allowMobileSwitch = settings.mobile?.allowConversationAccountSwitch === true;
  const impactBlocked =
    impactData !== null &&
    (impactData.blockingWork.runningTurns > 0 || impactData.blockingWork.pendingApprovals > 0);
  const logoutUnsupported =
    impactDialog?.mode === "logout" &&
    impactData !== null &&
    !impactData.capabilities.individualLogoutSupported;

  return (
    <div data-testid="provider-accounts-section">
      <div
        role="tablist"
        aria-label="모델 및 계정 하위 탭"
        className="mb-[var(--s4u)] flex items-center gap-[var(--s2u)] border-b border-[var(--line)] pb-[var(--s2u)]"
        data-testid="provider-settings-tabs"
      >
        <Button
          type="button"
          role="tab"
          aria-selected={activeTab === "accounts"}
          variant={activeTab === "accounts" ? "default" : "ghost"}
          size="sm"
          data-testid="provider-tab-accounts"
          onClick={() => setActiveTab("accounts")}
        >
          연결 계정
        </Button>
        <Button
          type="button"
          role="tab"
          aria-selected={activeTab === "cli-updates"}
          variant={activeTab === "cli-updates" ? "default" : "ghost"}
          size="sm"
          data-testid="provider-tab-cli-updates"
          onClick={() => setActiveTab("cli-updates")}
        >
          CLI 업데이트
        </Button>
        {isOwnerRuntimeSettings && (
          <Button
            type="button"
            role="tab"
            aria-selected={activeTab === "runtime"}
            variant={activeTab === "runtime" ? "default" : "ghost"}
            size="sm"
            data-testid="provider-tab-runtime"
            onClick={() => setActiveTab("runtime")}
          >
            실행 설정
          </Button>
        )}
      </div>

      {activeTab === "runtime" && isOwnerRuntimeSettings ? (
        <div data-testid="provider-runtime-tab">
          <ProviderRuntimeSettings />
        </div>
      ) : activeTab === "cli-updates" ? (
        <div data-testid="provider-cli-updates-tab">
          {cliUpdatesSlot ?? (
            <SettingsSection
              title="CLI 업데이트"
              description="설치된 공식 CLI 버전과 선택형 자동 업데이트 설정을 관리합니다."
            >
              <div className="p-[var(--s4u)] text-xs text-muted-foreground">
                <p>
                  자동 업데이트는 기본 꺼짐이며, 공식 안정판 배포 24시간 뒤 유휴 시간에만
                  실행됩니다.
                </p>
                <div className="mt-[var(--s3u)]">
                  <Button asChild variant="outline" size="sm">
                    <Link to="/setup">설치 점검 화면 보기</Link>
                  </Button>
                </div>
              </div>
            </SettingsSection>
          )}
        </div>
      ) : (
        <>
          <SettingsSection rows title="연결 계정">
            {!multiAccountLoginAvailable && (
              <p
                data-testid="multi-account-capability-notice"
                className="px-[var(--s4u)] py-[var(--s2_5u)] text-xs text-muted-foreground"
              >
                다중 계정 로그인 기능이 켜지기 전에는 기존 계정 관리와 수동 점검 모드로 동작합니다.
              </p>
            )}
            {activeProject && multiAccountLoginAvailable && (
              <div
                className="flex flex-wrap items-center justify-between gap-[var(--s3u)] px-[var(--s4u)] py-[var(--s3u)]"
                data-testid="project-default-account-bar"
              >
                <div className="flex flex-wrap items-center gap-[var(--s4u)]">
                  <label className="space-y-[var(--s1u)] text-xs">
                    <span className="block text-muted-foreground">프로젝트</span>
                    <select
                      aria-label="프로젝트 선택"
                      data-testid="accounts-project-select"
                      value={activeProject.id}
                      onChange={(e) => setSelectedProjectId(e.target.value)}
                      className="h-8 rounded-md border border-border bg-background px-[var(--s2u)] text-xs text-foreground"
                    >
                      {activeProjects.map((project) => (
                        <option key={project.id} value={project.id}>
                          {project.name}
                        </option>
                      ))}
                    </select>
                  </label>
                  <div className="space-y-[var(--s0_5u)] text-xs">
                    <span className="block text-muted-foreground">새 대화 기본 계정</span>
                    <strong
                      className="block text-sm font-medium text-foreground"
                      data-testid="project-default-account-value"
                    >
                      {projectDefaultAccount && isAccountVerifiedForDefault(projectDefaultAccount)
                        ? `${providerLabel(normalizeAccountFailoverProvider(projectDefaultAccount.account.providerKind))} · ${effectiveAccountDisplayName(
                            projectDefaultAccount,
                            accountsByProvider(
                              normalizeAccountFailoverProvider(
                                projectDefaultAccount.account.providerKind,
                              ),
                            ),
                          )}`
                        : "계정 선택 필요"}
                    </strong>
                  </div>
                </div>
                <Button
                  type="button"
                  variant="field"
                  size="sm"
                  data-testid="change-project-default-account-btn"
                  onClick={() => setProjectPickerOpen(true)}
                >
                  변경
                </Button>
              </div>
            )}
            <SubscriptionStrip bundle />
            <ModelSettingsRow />
            <SettingRow
              label="계정 관리"
              help={
                isLoading
                  ? "불러오는 중"
                  : isError
                    ? "계정 목록을 불러오지 못했습니다."
                    : `계정 ${accounts.length}개 · 수동 계정 선택, 별칭과 사용량${latestCheckedIso ? ` · ${formatClockTime(latestCheckedIso)} 확인` : ""}`
              }
            >
              <div
                className="flex flex-wrap items-center gap-[var(--s2u)]"
                data-testid="settings-account-actions"
              >
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  data-testid="probe-all-provider-accounts-btn"
                  disabled={probeAllMutation.isPending}
                  onClick={() => probeAllMutation.mutate()}
                >
                  <RefreshCw
                    className={`mr-[var(--s1u)] size-[var(--sz-icon-sm)] ${probeAllMutation.isPending ? "animate-spin" : ""}`}
                  />
                  {probeAllMutation.isPending
                    ? t("providers.probeAllRunning")
                    : t("providers.probeAll")}
                </Button>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  data-testid="connection-troubleshoot-btn"
                  onClick={() => setHelpOpen(true)}
                >
                  연결 문제 확인
                  {uniqueRecoveryIssues.length > 0 && (
                    <span className="ml-[var(--s1u)] rounded-full border border-border bg-[var(--s2)] px-[var(--s1_5u)] text-2xs font-semibold text-[var(--needs)] tabular-nums">
                      {uniqueRecoveryIssues.length}
                    </span>
                  )}
                </Button>
                <Button asChild variant="field" size="sm">
                  <Link to="/reports">내 사용량</Link>
                </Button>
                <Button
                  type="button"
                  variant="field"
                  size="sm"
                  data-testid="add-provider-account-btn"
                  onClick={() => {
                    setAddProvider(undefined);
                    setAddOpen(true);
                  }}
                >
                  <Plus className="mr-[var(--s1u)] size-[var(--sz-icon-sm)]" /> 계정 추가
                </Button>
              </div>
              {probeAllSummary && (
                <p
                  role="status"
                  data-testid="probe-all-provider-accounts-summary"
                  className="mt-[var(--s1_5u)] text-2xs text-muted-foreground"
                >
                  {probeAllSummary}
                </p>
              )}
            </SettingRow>
            <SettingRow
              label="휴대폰에서 계정 바꾸기"
              help="연결한 휴대폰에서도 대화에 쓸 계정을 고를 수 있어요. 휴대폰에 허용한 프로젝트에서만 되고, 읽기 전용으로 연결한 휴대폰에서는 안 돼요."
            >
              <Switch
                checked={allowMobileSwitch}
                aria-label="휴대폰에서 계정 바꾸기"
                data-testid="mobile-account-switch-toggle"
                onCheckedChange={(checked) =>
                  updateSettings({ mobile: { allowConversationAccountSwitch: checked } })
                }
              />
            </SettingRow>
            <MobileAccountManagementRow />
          </SettingsSection>

          {children}

          <SettingsSection
            title="서비스별 연결 계정"
            description={t(
              providerIdsOrdered.some(autoRotates)
                ? "settings.autoRotate.sectionOn"
                : "settings.autoRotate.sectionOff",
            )}
          >
            <div className="space-y-[var(--s4u)] p-[var(--s4u)]">
              <p className="text-xs text-muted-foreground">
                {!loginSessionSupported
                  ? t("providers.subscriptionLoginUnavailable")
                  : "공식 CLI로 직접 로그인하며, 서버가 실제 신원을 확인한 계정만 연결됨으로 표시합니다."}
              </p>
              {contractsQuery.isError && (
                <div
                  role="alert"
                  data-testid="provider-contracts-error"
                  className="flex flex-wrap items-center justify-between gap-[var(--s2u)] rounded-md border border-border bg-muted/40 px-[var(--s3u)] py-[var(--s2u)] text-xs text-[var(--failed)]"
                >
                  <span>프로바이더 지원 인증 정보를 불러오지 못했습니다.</span>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    onClick={() => void contractsQuery.refetch()}
                  >
                    다시 시도
                  </Button>
                </div>
              )}
              {isError ? (
                <p role="alert">계정 목록을 불러오지 못했습니다.</p>
              ) : isLoading ? (
                <p className="text-xs text-muted-foreground">계정 목록 불러오는 중…</p>
              ) : accounts.length === 0 && providerIdsOrdered.length === 0 ? (
                <p className="text-xs text-muted-foreground">등록된 프로바이더 계정이 없습니다.</p>
              ) : (
                <div className="grid grid-cols-1 gap-[var(--s4u)] lg:grid-cols-[220px_minmax(0,1fr)] lg:items-start">
                  <nav
                    aria-label="프로바이더 목록"
                    data-testid="provider-accounts-index"
                    className="hidden lg:sticky lg:top-0 lg:flex lg:flex-col lg:gap-1 lg:rounded-[var(--r-lg)] lg:border lg:border-border lg:bg-[var(--s1)] lg:p-2"
                  >
                    {providerIdsOrdered.map((providerId) => {
                      const group = accountsByProvider(providerId);
                      const isActive = (focusedProviderId ?? providerIdsOrdered[0]) === providerId;
                      const readyCount = group.filter((entry) => entry.account.enabled).length;
                      return (
                        <button
                          key={providerId}
                          type="button"
                          data-testid={`provider-index-item-${providerId}`}
                          aria-current={isActive ? "true" : undefined}
                          onClick={() => {
                            setFocusedProviderId(providerId);
                            document
                              .querySelector(`[data-testid="provider-account-group-${providerId}"]`)
                              ?.scrollIntoView({ behavior: "smooth", block: "nearest" });
                          }}
                          className={cn(
                            "nara-focus-inset flex min-h-10 w-full items-center gap-2.5 rounded-[var(--r-md)] px-2.5 py-2 text-left text-xs transition-colors",
                            isActive
                              ? "bg-[var(--sel)] font-medium text-[var(--fg)]"
                              : "text-[var(--fg2)] hover:bg-[var(--hov)] hover:text-[var(--fg)]",
                          )}
                        >
                          <ProviderMark provider={providerId} className="size-5 shrink-0" />
                          <span className="min-w-0 flex-1 truncate">
                            {providerLabel(providerId)}
                          </span>
                          <span className="inline-flex shrink-0 items-center gap-1 text-[length:var(--t-2xs)] text-[var(--fg3)] tabular-nums">
                            {readyCount > 0 && (
                              <span
                                aria-hidden="true"
                                className="size-1.5 rounded-full bg-[var(--done)]"
                              />
                            )}
                            <span>{group.length}개</span>
                          </span>
                        </button>
                      );
                    })}
                  </nav>
                  <div
                    className="min-w-0 space-y-[var(--s4u)]"
                    data-testid="provider-accounts-list"
                  >
                    {providerIdsOrdered.map((providerId) => {
                      const group = accountsByProvider(providerId);
                      const descriptor = descriptorFor(providerId);
                      const registeredMeta = registeredDescriptors?.find(
                        (entry) => normalizeAccountFailoverProvider(entry.id) === providerId,
                      );
                      const contract = findProviderContract(providerContracts, providerId);
                      const authSupport = resolveProviderAuthSupport(contract, descriptor);
                      const authBadges = [
                        authSupport.allowsCliLogin ? "공식 CLI" : null,
                        authSupport.allowsApiKey ? "API 키" : null,
                        authSupport.allowsLocalNone ? "로컬" : null,
                      ].filter((item): item is string => item !== null);
                      const perAccountUsageSource =
                        registeredMeta?.capabilities?.perAccountUsageSource ??
                        descriptor?.capabilities.perAccountUsageSource;
                      const minUsageIntervalSecs = registeredMeta?.minUsageIntervalSecs;
                      const optInAutoUpdate =
                        registeredMeta?.capabilities?.optInAutoUpdate ??
                        descriptor?.capabilities.optInAutoUpdate;
                      const multiSupported =
                        descriptor === undefined
                          ? true
                          : supportsProviderMultiAccount(descriptor.capabilities);
                      const disabled = disabledProviders?.has(providerId) === true;
                      return (
                        <section
                          key={providerId}
                          data-testid={`provider-account-group-${providerId}`}
                          className="rounded-lg border border-border bg-card/40"
                        >
                          <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)] border-b border-border px-[var(--s3u)] py-[var(--s2_5u)]">
                            <div className="flex items-center gap-[var(--s2u)]">
                              <ProviderMark provider={providerId} className="size-5 shrink-0" />
                              <div>
                                <div className="flex items-center gap-[var(--s1_5u)]">
                                  <strong className="text-sm font-medium text-foreground">
                                    {providerLabel(providerId)}
                                  </strong>
                                  <span className="rounded bg-muted px-[var(--s1_5u)] py-[var(--s0_5u)] font-mono text-2xs text-muted-foreground">
                                    {group.length}
                                  </span>
                                  {disabled && (
                                    <span className="rounded bg-muted px-[var(--s1_5u)] py-[var(--s0_5u)] text-2xs text-muted-foreground">
                                      꺼짐
                                    </span>
                                  )}
                                </div>
                                <div
                                  className="mt-[var(--s0_5u)] flex flex-wrap items-center gap-[var(--s1_5u)] text-2xs text-muted-foreground"
                                  data-testid={`provider-catalog-meta-${providerId}`}
                                >
                                  {authBadges.length > 0 && (
                                    <span>인증: {authBadges.join(" · ")}</span>
                                  )}
                                  {perAccountUsageSource !== undefined && (
                                    <span
                                      data-testid={`provider-usage-source-support-${providerId}`}
                                    >
                                      {perAccountUsageSource
                                        ? "계정별 사용량"
                                        : "계정별 사용량 미지원"}
                                    </span>
                                  )}
                                  {minUsageIntervalSecs !== undefined &&
                                    minUsageIntervalSecs > 0 && (
                                      <span
                                        data-testid={`provider-check-interval-${providerId}`}
                                        className="tabular-nums"
                                      >
                                        확인 간격 최소 {minUsageIntervalSecs}초
                                      </span>
                                    )}
                                  {optInAutoUpdate === false && (
                                    <span data-testid={`provider-update-support-${providerId}`}>
                                      수동 업데이트
                                    </span>
                                  )}
                                </div>
                                {!multiSupported && (
                                  <p className="text-xs text-muted-foreground">
                                    이 호스트에서 단일 공식 로그인만 확인됨
                                  </p>
                                )}
                              </div>
                            </div>
                            <Button
                              type="button"
                              variant="outline"
                              size="sm"
                              data-testid={`add-account-provider-${providerId}`}
                              onClick={() => {
                                setAddProvider(providerId as ProviderKind);
                                setAddOpen(true);
                              }}
                            >
                              {multiSupported ? "＋ 추가" : "연결 확인"}
                            </Button>
                          </div>

                          {!isBOff && (
                            <NoUsableAccountNote
                              provider={providerId}
                              providerName={providerLabel(providerId)}
                              items={group}
                            />
                          )}
                          {!isBOff &&
                            supportsAutoRotate(data?.accountCapabilitiesByProvider, providerId) && (
                              <OwnerAutoRotateCard
                                provider={providerId}
                                providerName={providerLabel(providerId)}
                                accountCount={group.length}
                              />
                            )}

                          {group.length === 0 ? (
                            <p className="px-[var(--s3u)] py-[var(--s3u)] text-xs text-muted-foreground">
                              등록된 계정이 없습니다.
                            </p>
                          ) : (
                            <ul className="divide-y divide-[var(--line-subtle)]">
                              {group.map((item, index) => {
                                const { account, status } = item;
                                const displayName = effectiveAccountDisplayName(item, group);
                                const quota = isBOff ? null : accountQuotaSummary(item);
                                const recovery = classifyAccountRecovery(
                                  item,
                                  providerLabel(providerId),
                                  group,
                                );
                                const isDefault = isProjectDefault(item);
                                const billing = isBillingInactive(item)
                                  ? billingInactiveState(
                                      autoRotates(providerId),
                                      group,
                                      failoverPolicy(providerId).backupAccountIds,
                                    )
                                  : null;
                                const measuredTime = formatClockTime(quota?.limitingUsedPercentAt);
                                const fetchedTime = formatClockTime(status.usage?.fetchedAt);
                                const identityCheckedTime = formatClockTime(status.lastCheckedAt);
                                const resetTime = formatClockTime(quota?.limitingResetsAt);
                                const periodLabel = quota?.limitingWindowId
                                  ? quotaWindowPeriod(quota.limitingWindowId, "ko")
                                  : null;
                                return (
                                  <li
                                    key={account.id}
                                    data-testid={`provider-account-row-${account.id}`}
                                    className="flex flex-wrap items-center justify-between gap-[var(--s3u)] px-[var(--s3u)] py-[var(--s2_5u)]"
                                  >
                                    <button
                                      type="button"
                                      data-testid={`provider-account-detail-btn-${account.id}`}
                                      onClick={() => setDetailAccountId(account.id)}
                                      className="flex min-w-0 grow basis-1/2 items-center justify-between gap-[var(--s3u)] text-left"
                                    >
                                      <div className="min-w-0 space-y-[var(--s0_5u)]">
                                        <div className="flex flex-wrap items-center gap-[var(--s1_5u)]">
                                          <span className="truncate text-sm font-medium text-foreground">
                                            {displayName}
                                          </span>
                                          {isDefault && (
                                            <span className="rounded bg-[var(--action)]/15 px-[var(--s1_5u)] py-[var(--s0_5u)] text-2xs font-medium text-[var(--action)]">
                                              기본
                                            </span>
                                          )}
                                          <span className="rounded border border-border px-[var(--s1_5u)] py-[var(--s0_5u)] font-mono text-2xs text-muted-foreground">
                                            {authModeLabel(account.authMode)}
                                          </span>
                                          {billing ? (
                                            <span
                                              data-testid={`billing-inactive-badge-${account.id}`}
                                              className={cn(
                                                "rounded-[var(--r-sm)] bg-[var(--hov)] px-[var(--s2u)] py-[var(--s0_5u)] text-2xs",
                                                hasNoUsableAccount(group)
                                                  ? "text-[var(--failed)]"
                                                  : "text-[var(--fg2)]",
                                              )}
                                            >
                                              {t("settings.autoRotate.billingBadge")}
                                            </span>
                                          ) : (
                                            <span
                                              className="rounded px-[var(--s1_5u)] py-[var(--s0_5u)] font-mono text-2xs"
                                              style={{
                                                background: `color-mix(in oklch, ${verificationToneVar(item)} 14%, transparent)`,
                                                color: verificationToneVar(item),
                                              }}
                                            >
                                              {verificationStatusLabel(item)}
                                            </span>
                                          )}
                                        </div>
                                        <div className="flex flex-wrap items-center gap-[var(--s2_5u)] text-xs text-muted-foreground">
                                          {billing ? (
                                            <span>{t(BILLING_COPY[billing])}</span>
                                          ) : account.authMode === "api_key" ? (
                                            <span>API 키 방식 (구독 한도 별도)</span>
                                          ) : recovery ? (
                                            <span className="text-[var(--needs)]">
                                              {recovery.title}
                                            </span>
                                          ) : quota?.isStaleOrExpired ? (
                                            <span>
                                              사용량 정보가 오래되었습니다
                                              {measuredTime ? ` · 마지막 측정 ${measuredTime}` : ""}
                                            </span>
                                          ) : quota?.isLimited ? (
                                            <span className="text-[var(--failed)]">
                                              {quota.remainingPercent === 0
                                                ? "한도 도달 (0%)"
                                                : quota.isRestricted
                                                  ? "사용 제한 중 · 남은 사용량 미확인"
                                                  : "한도 도달 · 남은 사용량 미확인"}
                                            </span>
                                          ) : quota && quota.remainingPercent !== null ? (
                                            <span className="tabular-nums">
                                              남은 사용량 {quota.remainingPercent}%
                                            </span>
                                          ) : (
                                            <span>정보 미제공</span>
                                          )}
                                          {account.authMode !== "api_key" &&
                                            !recovery &&
                                            quota?.hasPairedLimitingSummary &&
                                            !quota.isStaleOrExpired &&
                                            (quota.remainingPercent !== null ||
                                              quota.isLimited) && (
                                              <span>
                                                {[
                                                  periodLabel ? `${periodLabel} 한도` : null,
                                                  resetTime
                                                    ? `${resetTime} 초기화`
                                                    : "초기화 시각 미제공",
                                                ]
                                                  .filter(Boolean)
                                                  .join(" · ")}
                                              </span>
                                            )}
                                          {measuredTime ? (
                                            !quota?.isStaleOrExpired && (
                                              <span>{measuredTime} 측정</span>
                                            )
                                          ) : fetchedTime ? (
                                            <span>{fetchedTime} 조회</span>
                                          ) : identityCheckedTime ? (
                                            <span>{identityCheckedTime} 신원 확인</span>
                                          ) : null}
                                        </div>
                                      </div>
                                      <ChevronRight className="size-4 shrink-0 text-muted-foreground" />
                                    </button>
                                    <div className="ml-auto flex flex-wrap items-center justify-end gap-[var(--s1_5u)]">
                                      {group.length > 1 && (
                                        <>
                                          <Button
                                            type="button"
                                            variant="ghost"
                                            size="icon"
                                            className="size-7"
                                            disabled={index === 0 || reorderMutation.isPending}
                                            aria-label={t("providers.moveAccountUp", {
                                              name: displayName,
                                            })}
                                            onClick={() => moveAccount(group, index, -1)}
                                          >
                                            <ArrowUp className="size-3.5" />
                                          </Button>
                                          <Button
                                            type="button"
                                            variant="ghost"
                                            size="icon"
                                            className="size-7"
                                            disabled={
                                              index === group.length - 1 ||
                                              reorderMutation.isPending
                                            }
                                            aria-label={t("providers.moveAccountDown", {
                                              name: displayName,
                                            })}
                                            onClick={() => moveAccount(group, index, 1)}
                                          >
                                            <ArrowDown className="size-3.5" />
                                          </Button>
                                        </>
                                      )}
                                      {multiAccountLoginAvailable &&
                                        activeProject &&
                                        isAccountVerifiedForDefault(item) &&
                                        !isProjectDefault(item) && (
                                          <Button
                                            type="button"
                                            variant="outline"
                                            size="sm"
                                            data-testid={`provider-account-set-default-btn-${account.id}`}
                                            aria-label={t("providers.setDefaultManualAria", {
                                              name: displayName,
                                              project: activeProject.name,
                                            })}
                                            onClick={() =>
                                              void handleSetProjectDefault(activeProject, item)
                                            }
                                          >
                                            {t("providers.setDefaultManualFor", {
                                              project: activeProject.name,
                                            })}
                                          </Button>
                                        )}
                                      {account.authMode === "subscription_cli" && (
                                        <Button
                                          type="button"
                                          variant="outline"
                                          size="sm"
                                          data-testid={`provider-account-login-btn-${account.id}`}
                                          onClick={() => handleLoginCommand(account.id)}
                                        >
                                          <Terminal className="mr-[var(--s1u)] size-3.5" />
                                          로그인
                                        </Button>
                                      )}
                                      {account.authMode === "api_key" && (
                                        <span
                                          className="inline-flex items-center px-[var(--s1_5u)] text-xs text-muted-foreground"
                                          title="소유자 전용(0600) 시크릿 저장소에 보관"
                                        >
                                          <KeyRound className="size-3.5" />
                                        </span>
                                      )}
                                      <Button
                                        type="button"
                                        variant="ghost"
                                        size="icon"
                                        className="size-7"
                                        disabled={probingId === account.id}
                                        aria-label={`상태 확인: ${displayName}`}
                                        onClick={() => void handleProbe(account.id)}
                                      >
                                        <RefreshCw
                                          className={`size-3.5 ${probingId === account.id ? "animate-spin" : ""}`}
                                        />
                                      </Button>
                                      <Switch
                                        checked={account.enabled}
                                        onCheckedChange={(checked) =>
                                          void handleToggle(item, checked)
                                        }
                                        aria-label={`계정 활성화: ${displayName}`}
                                      />
                                    </div>
                                  </li>
                                );
                              })}
                            </ul>
                          )}
                        </section>
                      );
                    })}
                  </div>
                </div>
              )}
              <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)] border-t border-border pt-[var(--s3u)] text-xs text-muted-foreground">
                <span>모바일 기기 연결 해제는 기기 · 업데이트에서 따로 관리합니다.</span>
                <Button asChild variant="outline" size="sm">
                  <Link to="/settings/$section" params={{ section: "updates" }} replace>
                    기기 연결 관리
                  </Link>
                </Button>
              </div>
            </div>
          </SettingsSection>
        </>
      )}

      <AddAccountDialog
        open={addOpen}
        onOpenChange={setAddOpen}
        subscriptionLoginSupported={loginSessionSupported}
        initialProvider={addProvider}
        providers={snapshotProviders}
        contracts={providerContracts}
        contractsStatus={contractsStatus}
        onRetryContracts={() => void contractsQuery.refetch()}
        existingAccounts={accounts}
        multiAccountLoginAvailable={multiAccountLoginAvailable}
        onCreated={() => refresh()}
      />

      <Dialog
        open={detailAccount !== null}
        onOpenChange={(open) => {
          if (!open) setDetailAccountId(null);
        }}
      >
        <DialogContent className="sm:max-w-lg" data-testid="account-detail-dialog">
          {detailAccount && detailProviderId && (
            <>
              <DialogHeader>
                <DialogTitle className="mr-[var(--sz-control-lg)] leading-snug [overflow-wrap:anywhere]">
                  {providerLabel(detailProviderId)} ·{" "}
                  {effectiveAccountDisplayName(detailAccount, detailSameProvider)}
                </DialogTitle>
                <DialogDescription>
                  상태: {verificationStatusLabel(detailAccount)} ·{" "}
                  {detailAccount.account.profileIsolation === "isolated_dir"
                    ? "격리 프로필"
                    : "호스트 기본 로그인"}
                </DialogDescription>
              </DialogHeader>
              <div className="space-y-[var(--s3u)] text-xs">
                {(() => {
                  const recovery = classifyAccountRecovery(
                    detailAccount,
                    providerLabel(detailProviderId),
                    detailSameProvider,
                  );
                  if (!recovery) return null;
                  return (
                    <div
                      className="rounded-md border border-border bg-[var(--s2)] p-[var(--s3u)]"
                      data-testid="account-detail-recovery"
                    >
                      <div className="flex items-center gap-[var(--s1_5u)] font-medium text-foreground">
                        <AlertTriangle className="size-4 text-[var(--needs)]" />
                        <span>{recovery.title}</span>
                      </div>
                      <p className="mt-[var(--s1u)] text-muted-foreground">{recovery.detail}</p>
                    </div>
                  );
                })()}

                {(() => {
                  const detailQuota = accountQuotaSummary(detailAccount);
                  const measured = formatClockTime(detailQuota.limitingUsedPercentAt);
                  const fetched = formatClockTime(detailAccount.status.usage?.fetchedAt);
                  const acctWindows = accountWindows(detailAccount, windows);
                  return (
                    <div className="space-y-[var(--s2u)] rounded-md border border-border p-[var(--s3u)]">
                      <div className="flex flex-wrap items-center justify-between gap-[var(--s1u)]">
                        <strong className="text-foreground">구독 사용량 및 초기화 시각</strong>
                        <div className="flex flex-wrap items-center gap-[var(--s2u)] text-muted-foreground">
                          {detailAccount.status.usage?.dataSource && (
                            <span
                              className="rounded border border-border px-[var(--s1_5u)] py-[var(--s0_5u)] text-2xs"
                              data-testid="account-usage-source"
                            >
                              출처: {usageDataSourceLabel(detailAccount.status.usage.dataSource)}
                            </span>
                          )}
                          <span>
                            {measured
                              ? `${measured} 측정`
                              : fetched
                                ? `${fetched} 조회`
                                : "측정 시각 미제공"}
                          </span>
                        </div>
                      </div>
                      {detailAccount.account.authMode === "api_key" ? (
                        <p className="text-muted-foreground">
                          API 키 과금 계정입니다. 구독 잔여 한도와 합쳐서 계산하지 않습니다.
                        </p>
                      ) : acctWindows.length === 0 ? (
                        detailQuota.isStaleOrExpired ? (
                          <p
                            className="text-muted-foreground"
                            data-testid="account-quota-unavailable"
                          >
                            사용량 정보가 오래되었습니다
                            {measured ? ` · 마지막 측정 ${measured}` : ""}
                          </p>
                        ) : (
                          <p
                            className="text-muted-foreground"
                            data-testid="account-quota-unavailable"
                          >
                            {usageUnavailableLabel(detailAccount.status.usage?.unavailableReason)}
                          </p>
                        )
                      ) : (
                        <div className="space-y-[var(--s2u)]" data-testid="account-quota-windows">
                          {acctWindows.map((w) => {
                            const left = remainingLimit(w);
                            const resetLabel = formatClockTime(w.resetsAt);
                            const isWindowStale =
                              w.stale || w.status === "stale" || w.status === "expired";
                            const isWindowRestricted =
                              w.status === "limited" || w.status === "restricted";
                            return (
                              <div key={w.windowId} className="space-y-[var(--s1u)]">
                                <div className="flex flex-wrap items-center justify-between gap-[var(--s1u)]">
                                  <span className="font-medium text-foreground">
                                    {quotaPeriod(w, "ko")} ·{" "}
                                    {isWindowStale
                                      ? "사용량 정보가 오래되었습니다"
                                      : isWindowRestricted
                                        ? left === 0
                                          ? "0% 남음"
                                          : w.status === "restricted"
                                            ? "사용 제한 중 · 남은 사용량 미확인"
                                            : "한도 도달 · 남은 사용량 미확인"
                                        : left !== null
                                          ? `${left}% 남음`
                                          : "정보 미제공"}
                                  </span>
                                  <span className="text-muted-foreground">
                                    {resetLabel ? `${resetLabel} 초기화` : "초기화 시각 미제공"}
                                  </span>
                                </div>
                                {left !== null && (!isWindowRestricted || left === 0) && (
                                  <Meter
                                    value={left}
                                    tone={left === 0 ? "failed" : left <= 20 ? "needs" : "done"}
                                  />
                                )}
                              </div>
                            );
                          })}
                        </div>
                      )}
                    </div>
                  );
                })()}

                {activeProject && isAccountVerifiedForDefault(detailAccount) && (
                  <div className="flex items-center justify-between rounded-md border border-border p-[var(--s3u)]">
                    <div>
                      <strong className="block text-foreground">{activeProject.name}</strong>
                      <span className="text-muted-foreground">
                        {isProjectDefault(detailAccount)
                          ? "이 프로젝트의 새 대화 기본 계정입니다."
                          : "이 계정을 프로젝트 기본 계정으로 지정할 수 있습니다."}
                      </span>
                    </div>
                    {!isProjectDefault(detailAccount) && (
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        data-testid="detail-set-project-default-btn"
                        onClick={() => void handleSetProjectDefault(activeProject, detailAccount)}
                      >
                        프로젝트 기본으로 설정
                      </Button>
                    )}
                  </div>
                )}

                <div className="flex flex-wrap items-center gap-[var(--s2u)]">
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    data-testid="detail-rename-alias-btn"
                    onClick={() => openRenameDialog(detailAccount)}
                  >
                    <Pencil className="mr-[var(--s1u)] size-3.5" />
                    별칭 바꾸기
                  </Button>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={probingId === detailAccount.account.id}
                    onClick={() => void handleProbe(detailAccount.account.id)}
                  >
                    <RefreshCw className="mr-[var(--s1u)] size-3.5" />
                    상태 다시 확인
                  </Button>
                  {detailAccount.account.authMode === "subscription_cli" && (
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      onClick={() => void handleLoginCommand(detailAccount.account.id)}
                    >
                      <Terminal className="mr-[var(--s1u)] size-3.5" />
                      공식 CLI 로그인 안내
                    </Button>
                  )}
                </div>

                <div className="space-y-[var(--s2u)] border-t border-border pt-[var(--s3u)]">
                  <strong className="block text-foreground">
                    로그아웃 및 연결 해제 (3가지 구분)
                  </strong>
                  <div className="flex flex-wrap items-center gap-[var(--s2u)]">
                    {detailAccount.account.authMode === "subscription_cli" && (
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        data-testid="detail-individual-logout-btn"
                        disabled={(() => {
                          const detailDesc = descriptorFor(detailProviderId);
                          return (
                            detailDesc !== undefined &&
                            !supportsProviderIndividualLogout(detailDesc.capabilities)
                          );
                        })()}
                        onClick={() => void openImpactDialog(detailAccount.account.id, "logout")}
                      >
                        <LogOut className="mr-[var(--s1u)] size-3.5" />이 계정 로그아웃 (공식 CLI)
                      </Button>
                    )}
                    {!detailAccount.account.id.startsWith("default:") && (
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        data-testid="detail-disconnect-account-btn"
                        onClick={() =>
                          void openImpactDialog(detailAccount.account.id, "disconnect")
                        }
                      >
                        <Unlink className="mr-[var(--s1u)] size-3.5" />이 앱에서 연결 해제
                      </Button>
                    )}
                  </div>
                  <p className="text-xs text-muted-foreground">
                    공식 CLI 개별 로그아웃은 해당 격리 프로필만 로그아웃합니다. 앱 연결 해제는
                    호스트 자격 증명을 지우지 않고 등록과 프로젝트 기본값만 해제합니다. 모바일 기기
                    연결 해제는 기기 · 업데이트에서 별도로 수행합니다.
                  </p>
                </div>
              </div>
              <DialogFooter>
                <Button type="button" onClick={() => setDetailAccountId(null)}>
                  닫기
                </Button>
              </DialogFooter>
            </>
          )}
        </DialogContent>
      </Dialog>

      <Dialog
        open={renameAccount !== null}
        onOpenChange={(open) => {
          if (!open) {
            setRenameTargetId(null);
            setRenameError(null);
          }
        }}
      >
        <DialogContent className="sm:max-w-md" data-testid="rename-alias-dialog">
          {renameAccount && (
            <form onSubmit={(e) => void handleSaveRename(e)} className="space-y-[var(--s3u)]">
              <DialogHeader>
                <DialogTitle>별칭 바꾸기</DialogTitle>
                <DialogDescription>
                  표시 이름만 바뀝니다. 로그인 상태, 계정 ID, 기존 대화 연결은 그대로 유지됩니다.
                </DialogDescription>
              </DialogHeader>
              <label htmlFor="rename-account-alias" className="block space-y-[var(--s1u)] text-xs">
                <span className="font-medium text-foreground">별칭 (선택)</span>
                <Input
                  id="rename-account-alias"
                  maxLength={ACCOUNT_ALIAS_MAX_LEN}
                  value={effectiveRenameInput}
                  onChange={(e) => {
                    setRenameInput(e.target.value);
                    if (renameError) setRenameError(null);
                  }}
                  placeholder={defaultAccountNumberLabel(renameAccount, renameSameProvider)}
                />
                <span className="block text-xs text-muted-foreground">
                  비워 두고 저장하면 기본 이름 ‘
                  {defaultAccountNumberLabel(renameAccount, renameSameProvider)}’으로 돌아갑니다.
                </span>
                {renameError && (
                  <span
                    role="alert"
                    data-testid="rename-alias-error"
                    className="block text-xs text-[var(--failed)]"
                  >
                    {renameError}
                  </span>
                )}
              </label>
              <DialogFooter>
                <Button
                  type="button"
                  variant="outline"
                  onClick={() => {
                    setRenameTargetId(null);
                    setRenameError(null);
                  }}
                >
                  취소
                </Button>
                <Button type="submit" disabled={renameBusy} data-testid="rename-alias-save-btn">
                  {renameBusy ? "저장 중…" : "저장"}
                </Button>
              </DialogFooter>
            </form>
          )}
        </DialogContent>
      </Dialog>

      <Dialog
        open={impactDialog !== null}
        onOpenChange={(open) => {
          if (!open && !confirmBusy) {
            impactRequestSeqRef.current += 1;
            setImpactDialog(null);
          }
        }}
      >
        <DialogContent className="sm:max-w-lg" data-testid="account-impact-dialog">
          {impactDialog && impactAccount && (
            <>
              <DialogHeader>
                <DialogTitle>
                  {impactDialog.mode === "logout"
                    ? "이 계정만 공식 로그아웃할까요?"
                    : "이 앱에서 계정 연결을 해제할까요?"}
                </DialogTitle>
                <DialogDescription>
                  {providerLabel(
                    normalizeAccountFailoverProvider(impactAccount.account.providerKind),
                  )}{" "}
                  · {effectiveAccountDisplayName(impactAccount, impactSameProvider)}
                </DialogDescription>
              </DialogHeader>
              <div className="space-y-[var(--s3u)] text-xs">
                <ImpactPreviewList
                  impact={impactData}
                  loading={impactLoading}
                  error={impactError}
                />
                {logoutUnsupported && (
                  <p role="alert" className="text-[var(--failed)]">
                    이 서비스는 공식 개별 로그아웃을 지원하지 않습니다. 전체 로그아웃으로 대체하지
                    않습니다.
                  </p>
                )}
                {impactBlocked && (
                  <p role="alert" className="text-[var(--needs)]">
                    실행 중인 작업이나 승인 대기가 끝난 뒤 다시 시도하세요.
                  </p>
                )}
                <p className="text-muted-foreground">
                  {impactDialog.mode === "logout"
                    ? "다른 계정의 연결과 기존 대화·초안·사용량 기록은 유지됩니다. 이 계정으로 다시 로그인할 때까지 전송할 수 없습니다."
                    : "호스트의 공식 CLI 자격 증명 파일은 삭제하지 않으며, 프로젝트 기본 계정 지정만 비웁니다."}
                </p>
              </div>
              <DialogFooter>
                <Button
                  type="button"
                  variant="outline"
                  disabled={confirmBusy}
                  onClick={() => setImpactDialog(null)}
                >
                  취소
                </Button>
                {!impactLoading &&
                  !impactBlocked &&
                  !logoutUnsupported &&
                  impactError === null &&
                  impactData !== null && (
                    <Button
                      type="button"
                      data-testid="confirm-impact-action-btn"
                      disabled={confirmBusy}
                      onClick={() => void handleConfirmImpactAction()}
                    >
                      {confirmBusy
                        ? "처리 중…"
                        : impactDialog.mode === "logout"
                          ? "이 계정 로그아웃"
                          : "앱 연결 해제"}
                    </Button>
                  )}
              </DialogFooter>
            </>
          )}
        </DialogContent>
      </Dialog>

      <Dialog open={projectPickerOpen} onOpenChange={setProjectPickerOpen}>
        <DialogContent className="sm:max-w-md" data-testid="project-default-picker-dialog">
          <DialogHeader>
            <DialogTitle>프로젝트 기본 계정 선택</DialogTitle>
            <DialogDescription>
              {activeProject
                ? `${activeProject.name}에서 이후 새로 시작하는 대화에 적용됩니다. 기존 대화 계정은 바뀌지 않습니다.`
                : "프로젝트를 선택하세요."}
            </DialogDescription>
          </DialogHeader>
          <div className="space-y-[var(--s2u)]">
            {accounts.filter(isAccountVerifiedForDefault).length === 0 ? (
              <p className="text-xs text-muted-foreground">
                기본 계정으로 지정할 수 있는 확인된 계정이 없습니다.
              </p>
            ) : (
              accounts.filter(isAccountVerifiedForDefault).map((item) => {
                const providerId = normalizeAccountFailoverProvider(item.account.providerKind);
                const label = `${providerLabel(providerId)} · ${effectiveAccountDisplayName(item, accountsByProvider(providerId))}`;
                return (
                  <Button
                    key={item.account.id}
                    type="button"
                    variant="outline"
                    className="w-full justify-between"
                    data-testid={`pick-project-default-${item.account.id}`}
                    onClick={() =>
                      activeProject && void handleSetProjectDefault(activeProject, item)
                    }
                  >
                    <span className="flex items-center gap-[var(--s2u)]">
                      <ProviderMark provider={providerId} className="size-4" />
                      <span>{label}</span>
                    </span>
                    {isProjectDefault(item) && (
                      <span className="text-xs text-[var(--action)]">기본</span>
                    )}
                  </Button>
                );
              })
            )}
          </div>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setProjectPickerOpen(false)}>
              닫기
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog open={helpOpen} onOpenChange={setHelpOpen}>
        <DialogContent className="sm:max-w-lg" data-testid="connection-troubleshoot-dialog">
          <DialogHeader>
            <DialogTitle>연결 문제 확인</DialogTitle>
            <DialogDescription>
              서버가 판정한 계정별 실제 상태를 보여 줍니다. 일시 장애와 실제 로그인 만료를 구분해
              불필요한 재로그인을 막습니다.
            </DialogDescription>
          </DialogHeader>
          <div className="space-y-[var(--s2_5u)] text-xs">
            {uniqueRecoveryIssues.length === 0 ? (
              <p className="rounded-md border border-border bg-muted/30 p-[var(--s3u)] text-muted-foreground">
                현재 확인된 계정 연결 문제가 없습니다. 일시 장애 시에는 화면과 초안을 유지하며, 자동
                재전송이나 다른 계정 전환을 하지 않습니다.
              </p>
            ) : (
              uniqueRecoveryIssues.map(({ item, guide }) => (
                <div
                  key={guide.dedupeKey}
                  className="space-y-[var(--s2u)] rounded-md border border-border p-[var(--s3u)]"
                  data-testid={`recovery-issue-${item.account.id}`}
                >
                  <strong className="block text-foreground">{guide.title}</strong>
                  <p className="text-muted-foreground">{guide.detail}</p>
                  <div className="flex flex-wrap items-center gap-[var(--s2u)]">
                    {guide.allowCliRelogin && (
                      <Button
                        type="button"
                        size="sm"
                        onClick={() => {
                          setHelpOpen(false);
                          void handleLoginCommand(item.account.id);
                        }}
                      >
                        {guide.actionLabel}
                      </Button>
                    )}
                    <Button
                      type="button"
                      variant="outline"
                      size="sm"
                      disabled={probingId === item.account.id}
                      onClick={() => void handleProbe(item.account.id)}
                    >
                      상태 다시 확인
                    </Button>
                  </div>
                </div>
              ))
            )}
          </div>
          <DialogFooter>
            <Button type="button" onClick={() => setHelpOpen(false)}>
              닫기
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <ProviderLoginDialog
        key={
          activeLoginAttempt
            ? `${hostScopeKey}:${activeLoginAttempt.accountId}:${activeLoginAttempt.seq}`
            : "closed"
        }
        accountId={activeLoginAttempt?.accountId ?? null}
        accountLabel={loginAccountLabel}
        expectedAuthGeneration={activeLoginAttempt?.expectedAuthGeneration ?? null}
        hostKind={hostKind}
        loginSessionSupported={loginSessionSupported}
        viewOnly={viewOnly}
        startOutcome={activeLoginAttempt?.outcome ?? null}
        startPending={
          startLoginMutation.isPending &&
          startLoginMutation.variables?.seq === activeLoginAttempt?.seq
        }
        startError={activeLoginAttempt?.error ?? null}
        recheckFirst={activeLoginAttempt?.recheckFirst ?? false}
        onStartAttempt={(id) => handleLoginCommand(id, true)}
        onEnded={(ended) => {
          if (ended.recheckRequired) recheckAccountIdsRef.current.add(ended.accountId);
          if (
            ended.state !== "cancelled" ||
            loginRequestSeqRef.current !== activeLoginAttempt?.seq
          ) {
            return;
          }
          closeLogin();
          toast(t("providers.login.cancelled"), { id: "provider-login-cancelled" });
        }}
        onCancelPending={() => {
          if (activeLoginAttempt) cancelledLoginSeqsRef.current.add(activeLoginAttempt.seq);
          closeLogin();
          toast(t("providers.login.cancelled"), { id: "provider-login-cancelled" });
        }}
        onClose={closeLogin}
        onProbe={(id) => void handleProbe(id)}
        onVerified={refresh}
        onRename={(id) => {
          const target = accounts.find((entry) => entry.account.id === id);
          if (target) {
            openRenameDialog(target);
            return;
          }
          setRenameTargetId(id);
          setRenameInput(null);
          setRenameError(null);
        }}
        formatError={formatProviderAccountMutationError}
      />
    </div>
  );
}

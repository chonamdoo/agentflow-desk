import type { AccountLoginCommandResponse, ProviderAccountWithStatus } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { ArrowDown, ArrowUp, KeyRound, Plus, RefreshCw, Terminal, Trash2 } from "lucide-react";
import { type ReactNode, useState } from "react";
import { toast } from "sonner";
import { ProviderMark } from "@/components/common/bits";
import { SubscriptionStrip } from "@/components/shell/sidebar/subscription-strip";
import { Button } from "@/components/ui/button";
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
import { Switch } from "@/components/ui/switch";
import { usageKeys } from "@/components/usage/api";
import { PROVIDER_NAMES } from "@/components/usage/format";
import { ApiRequestError, useClient } from "@/lib/api";
import {
  accountQuotaSummary,
  failoverSettingsKey,
  providerAccountsKey,
  useProviderAccountsList,
  useProviderUsageLimits,
} from "@/lib/api/provider-accounts-api";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData } from "@/lib/queries";
import { AddAccountDialog } from "./add-account-dialog";
import { SettingRow, SettingsSection } from "./settings-ui";

function shellQuoteEnvValue(val: string): string {
  if (val.length === 0) {
    return "''";
  }
  if (/[^A-Za-z0-9_./:@%+=,-]/.test(val)) {
    return `'${val.replaceAll("'", "'\\''")}'`;
  }
  return val;
}

export function formatIsolatedLoginCommand(cmd: AccountLoginCommandResponse): string {
  const trimmed = cmd.command.trim();
  const prefixes: string[] = [];
  for (const [key, value] of Object.entries(cmd.env)) {
    const cleanKey = key.trim();
    if (!cleanKey || trimmed.includes(`${cleanKey}=`)) continue;
    prefixes.push(`${cleanKey}=${shellQuoteEnvValue(value)}`);
  }
  return prefixes.length > 0 ? `${prefixes.join(" ")} ${trimmed}` : trimmed;
}

function authStateLabel(state: ProviderAccountWithStatus["status"]["authState"]): string {
  switch (state) {
    case "ready":
      return "준비됨";
    case "not_connected":
      return "연결 안 함";
    case "needs_login":
      return "로그인 필요";
    case "missing_key":
      return "API 키 없음";
    case "expiring":
      return "만료 임박";
    case "error":
      return "오류";
    default:
      return "확인 필요";
  }
}

function authStateToneVar(state: ProviderAccountWithStatus["status"]["authState"]): string {
  switch (state) {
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

function authModeLabel(mode: ProviderAccountWithStatus["account"]["authMode"]): string {
  switch (mode) {
    case "api_key":
      return "API 키";
    case "local_none":
      return "로컬";
    default:
      return "CLI 로그인";
  }
}

export function formatProviderAccountMutationError(error: unknown, fallback: string): string {
  if (
    error instanceof ApiRequestError &&
    (error.code === "direct_api_owner_only_chat_required" ||
      error.code === "subscription_owner_only_required")
  ) {
    const botSuffix = error.botId ? ` (봇: ${error.botId})` : "";
    return error.code === "direct_api_owner_only_chat_required"
      ? `직접 API 봇의 소유자 전용 대화 설정 때문에 계정을 변경할 수 없습니다${botSuffix}.`
      : `구독 로그인 또는 손상된 설정을 가진 봇의 소유자 전용 대화 설정 때문에 계정을 변경할 수 없습니다${botSuffix}.`;
  }
  return error instanceof Error ? error.message : fallback;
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

function PriorityAccount({
  items,
  disabledProviders,
}: {
  items: ProviderAccountWithStatus[];
  disabledProviders?: ReadonlySet<string>;
}) {
  const { lang } = useI18n();
  const first = items
    .filter(
      ({ account, status }) =>
        account.enabled &&
        !account.archivedAt &&
        !disabledProviders?.has(account.providerKind) &&
        account.id === status.accountId,
    )
    .sort((a, b) => a.account.priority - b.account.priority)[0];
  if (!first) return null;
  const { account } = first;
  const name = PROVIDER_NAMES[account.providerKind] ?? account.providerKind;
  const method =
    account.authMode === "subscription_cli"
      ? lang === "ko"
        ? "구독"
        : "Subscription"
      : authModeLabel(account.authMode);
  return (
    <SettingRow
      label={`${name} · ${account.label}`}
      help={
        lang === "ko"
          ? "계정 목록에서 우선순위가 가장 높습니다."
          : "Highest priority in the account list."
      }
    >
      <span className="inline-flex rounded-[var(--r-sm)] border border-line bg-[var(--s1)] px-[var(--s2u)] py-[var(--s1u)] text-[length:var(--t-ui)]">
        {method}
      </span>
    </SettingRow>
  );
}

export function ProviderAccountsSettings({
  children,
  disabledProviders,
}: {
  children?: ReactNode;
  disabledProviders?: ReadonlySet<string>;
}) {
  const client = useClient();
  const queryClient = useQueryClient();
  const { data, isLoading, isError } = useProviderAccountsList();
  const { data: usageLimits } = useProviderUsageLimits();
  const [addOpen, setAddOpen] = useState(false);
  const [probingId, setProbingId] = useState<string | null>(null);
  const [loginInfo, setLoginInfo] = useState<AccountLoginCommandResponse | null>(null);

  const accounts = data?.accounts ?? [];
  const hostKind = data?.hostKind ?? "local_other";
  const isBOff = data?.isBOff ?? false;
  const windows = usageLimits?.windows ?? [];

  const refresh = () => {
    void queryClient.invalidateQueries({ queryKey: providerAccountsKey });
    void queryClient.invalidateQueries({ queryKey: failoverSettingsKey });
    void queryClient.invalidateQueries({ queryKey: usageKeys.limits });
  };

  const handleToggle = async (item: ProviderAccountWithStatus, enabled: boolean) => {
    try {
      await client.providerAccounts.update(item.account.id, { enabled });
      refresh();
    } catch (error) {
      toast.error(formatProviderAccountMutationError(error, "계정 상태를 바꾸지 못했습니다."));
    }
  };

  const handleReorder = async (index: number, delta: -1 | 1) => {
    const target = index + delta;
    if (target < 0 || target >= accounts.length) return;
    const ids = accounts.map((a) => a.account.id);
    const [moved] = ids.splice(index, 1);
    if (!moved) return;
    ids.splice(target, 0, moved);
    try {
      await client.providerAccounts.reorder(ids);
      refresh();
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "계정 우선순위를 바꾸지 못했습니다.");
    }
  };

  const handleProbe = async (id: string) => {
    setProbingId(id);
    try {
      await client.providerAccounts.probe(id, { refresh: "manual" });
      refresh();
      toast.success("계정 상태를 확인했습니다.");
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "상태를 확인하지 못했습니다.");
    } finally {
      setProbingId(null);
    }
  };

  const handleLoginCommand = async (id: string) => {
    try {
      const info = await client.providerAccounts.loginCommand(id);
      setLoginInfo(info);
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "로그인 안내를 가져오지 못했습니다.");
    }
  };

  const handleDelete = async (id: string) => {
    try {
      await client.providerAccounts.remove(id);
      refresh();
      toast.success("계정이 보관 처리되었습니다.");
    } catch (error) {
      toast.error(formatProviderAccountMutationError(error, "계정을 삭제하지 못했습니다."));
    }
  };

  const formattedLoginCommand = loginInfo ? formatIsolatedLoginCommand(loginInfo) : "";

  return (
    <div data-testid="provider-accounts-section">
      <SettingsSection rows title="계정">
        {!isBOff && !isError && (
          <PriorityAccount items={accounts} disabledProviders={disabledProviders} />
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
                : `계정 ${accounts.length}개 · 사용량, 별칭과 자동 전환`
          }
        >
          <div
            className="flex items-center flex-wrap gap-[var(--s2u)]"
            data-testid="settings-account-actions"
          >
            <Button asChild variant="field" size="sm">
              <Link to="/reports">내 사용량</Link>
            </Button>
            <Button
              type="button"
              variant="field"
              size="sm"
              data-testid="add-provider-account-btn"
              onClick={() => setAddOpen(true)}
            >
              <Plus className="mr-[var(--s1u)] size-[var(--sz-icon-sm)]" /> 계정 추가
            </Button>
          </div>
        </SettingRow>
      </SettingsSection>
      {children}
      <SettingsSection title="계정 세부 설정">
        <div className="space-y-[var(--s3u)] p-[var(--s4u)]">
          <p className="text-xs text-muted-foreground">
            {hostKind === "cloud_vm"
              ? "원격/클라우드 호스트: API 키 기반 계정을 우선 권장합니다."
              : "격리된 프로필 폴더(0700)를 사용하여 기존 CLI 로그인과 충돌하지 않습니다."}
          </p>
          {isError ? (
            <p role="alert">계정 목록을 불러오지 못했습니다.</p>
          ) : isLoading ? (
            <p className="text-xs text-muted-foreground">계정 목록 불러오는 중…</p>
          ) : accounts.length === 0 ? (
            <p className="text-xs text-muted-foreground">등록된 프로바이더 계정이 없습니다.</p>
          ) : (
            <ul
              className="divide-y divide-[var(--line-subtle)]"
              data-testid="provider-accounts-list"
            >
              {accounts.map((item, idx) => {
                const { account, status } = item;
                const quota = isBOff
                  ? { remainingPercent: null, isLimited: false }
                  : accountQuotaSummary(item, windows);
                return (
                  <li
                    key={account.id}
                    data-testid={`provider-account-row-${account.id}`}
                    className="@container/account flex flex-wrap items-center justify-between gap-[var(--s3u)] py-[var(--s2_5u)]"
                  >
                    <div className="flex min-w-0 flex-1 basis-full items-center gap-[var(--s3u)] @xl/account:basis-0">
                      <ProviderMark provider={account.providerKind} className="size-5 shrink-0" />
                      <div className="min-w-0 space-y-0.5">
                        <div className="flex flex-wrap items-center gap-1.5">
                          <span className="truncate text-sm font-medium text-foreground">
                            {account.label}
                          </span>
                          <span className="rounded border border-border px-1.5 py-px font-mono text-[10px] text-muted-foreground">
                            {authModeLabel(account.authMode)}
                          </span>
                          <span
                            className="rounded px-1.5 py-px font-mono text-[10px]"
                            style={{
                              background: `color-mix(in oklch, ${authStateToneVar(status.authState)} 14%, transparent)`,
                              color: authStateToneVar(status.authState),
                            }}
                          >
                            {authStateLabel(status.authState)}
                          </span>
                          {account.profileIsolation === "isolated_dir" && (
                            <span className="rounded bg-muted px-1.5 py-px font-mono text-[10px] text-muted-foreground">
                              격리 프로필
                            </span>
                          )}
                        </div>
                        <div className="flex flex-wrap items-center gap-[var(--s3u)] text-xs text-muted-foreground">
                          {status.accountEmail && <span>{status.accountEmail}</span>}
                          {status.authState === "not_connected" ? (
                            <span>연결되지 않음</span>
                          ) : !isBOff && quota.isLimited ? (
                            <span className="text-[var(--failed)]">한도 도달</span>
                          ) : (
                            !isBOff &&
                            quota.remainingPercent !== null && (
                              <span className="tabular-nums">
                                잔여 한도 {quota.remainingPercent}%
                              </span>
                            )
                          )}
                          {status.cooldownUntil && (
                            <span className="text-[var(--needs)]">
                              쿨다운 (~{new Date(status.cooldownUntil).toLocaleTimeString()})
                            </span>
                          )}
                        </div>
                      </div>
                    </div>
                    <div className="grid w-full grid-cols-[1fr_1fr_auto] items-center justify-items-center gap-[var(--s1_5u)] @sm/account:flex @sm/account:w-auto @sm/account:flex-wrap">
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        className="size-7"
                        disabled={idx === 0}
                        aria-label={`우선순위 올리기: ${account.label}`}
                        onClick={() => void handleReorder(idx, -1)}
                      >
                        <ArrowUp className="size-3.5" />
                      </Button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        className="size-7"
                        disabled={idx === accounts.length - 1}
                        aria-label={`우선순위 내리기: ${account.label}`}
                        onClick={() => void handleReorder(idx, 1)}
                      >
                        <ArrowDown className="size-3.5" />
                      </Button>
                      {account.authMode === "subscription_cli" && (
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          onClick={() => void handleLoginCommand(account.id)}
                        >
                          <Terminal className="mr-[var(--s1u)] size-3.5" />
                          로그인
                        </Button>
                      )}
                      {account.authMode === "api_key" && (
                        <span
                          className="inline-flex items-center px-1.5 text-xs text-muted-foreground"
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
                        aria-label={`상태 확인: ${account.label}`}
                        onClick={() => void handleProbe(account.id)}
                      >
                        <RefreshCw
                          className={`size-3.5 ${probingId === account.id ? "animate-spin" : ""}`}
                        />
                      </Button>
                      <Switch
                        checked={account.enabled}
                        onCheckedChange={(checked) => void handleToggle(item, checked)}
                        aria-label={`계정 활성화: ${account.label}`}
                      />
                      {!account.id.startsWith("default:") && (
                        <Button
                          type="button"
                          variant="ghost"
                          size="icon"
                          className="size-7 text-muted-foreground hover:text-destructive"
                          aria-label={`계정 삭제: ${account.label}`}
                          onClick={() => void handleDelete(account.id)}
                        >
                          <Trash2 className="size-3.5" />
                        </Button>
                      )}
                    </div>
                  </li>
                );
              })}
            </ul>
          )}
        </div>
      </SettingsSection>

      <AddAccountDialog
        open={addOpen}
        onOpenChange={setAddOpen}
        hostKind={hostKind}
        onCreated={refresh}
      />

      <Dialog open={loginInfo !== null} onOpenChange={(open) => !open && setLoginInfo(null)}>
        <DialogContent className="sm:max-w-lg" data-testid="login-command-dialog">
          <DialogHeader>
            <DialogTitle>격리 프로필 로그인 명령</DialogTitle>
            <DialogDescription>
              아래 명령을 터미널에서 실행하면 이 계정의 격리된 폴더에만 로그인됩니다.
            </DialogDescription>
          </DialogHeader>
          {loginInfo && (
            <div className="space-y-[var(--s2u)] text-xs">
              <pre
                data-testid="login-command-text"
                className="overflow-x-auto rounded-md border border-border bg-muted/50 p-[var(--s3u)] font-mono text-xs text-foreground"
              >
                {formattedLoginCommand}
              </pre>
              {Object.keys(loginInfo.env).length > 0 && (
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="text-muted-foreground">격리 환경 변수:</span>
                  {Object.entries(loginInfo.env).map(([k, v]) => (
                    <code
                      key={k}
                      className="rounded border border-border bg-muted/40 px-1.5 py-0.5 font-mono text-[11px]"
                    >
                      {k}={v}
                    </code>
                  ))}
                </div>
              )}
              <p className="text-muted-foreground">프로필 경로: {loginInfo.profileDir}</p>
            </div>
          )}
          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              onClick={() => {
                if (loginInfo) {
                  void navigator.clipboard?.writeText(formattedLoginCommand);
                  toast.success("명령어가 복사되었습니다.");
                }
              }}
            >
              명령 복사
            </Button>
            <Button type="button" onClick={() => setLoginInfo(null)}>
              닫기
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}

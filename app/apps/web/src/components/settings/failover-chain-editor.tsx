import type { ModelRef, ProviderAccountWithStatus, RateLimitWindow } from "@codeden/contracts";
import { useQueryClient } from "@tanstack/react-query";
import { ArrowDown, ArrowUp, Plus, Trash2 } from "lucide-react";
import { useRef, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { useClient } from "@/lib/api";
import {
  ACCOUNT_FAILOVER_MAX_BACKUPS,
  ACCOUNT_FAILOVER_PROVIDERS,
  type AccountFailoverPatchInput,
  type AccountFailoverProvider,
  type AccountFailoverSyncState,
  accountQuotaSummary,
  beginAccountFailoverPatch,
  commitAccountFailoverPatch,
  createAccountFailoverSyncState,
  defaultAccountFailoverSettings,
  failoverSettingsKey,
  isEligibleForAccountFailover,
  normalizeAccountFailoverProvider,
  rollbackAccountFailoverPatch,
  sortBackupCandidates,
  syncAccountFailoverFromServer,
  useProviderAccountsList,
  useProviderFailoverSettings,
  useProviderUsageLimits,
} from "@/lib/api/provider-accounts-api";
import { useEnabledProviders, useSnapshot } from "@/lib/queries";
import { SettingRow, SettingsSection, useSettings } from "./settings-ui";

const ACCOUNT_FAILOVER_PROVIDER_LABELS: Record<AccountFailoverProvider, string> = {
  claude: "Claude",
  codex: "Codex",
  agy: "Antigravity (agy)",
};

function isEligibleForChain(item: ProviderAccountWithStatus): boolean {
  if (!item.account.enabled || item.account.archivedAt !== null) return false;
  if (
    item.status.authState === "not_connected" ||
    item.status.authState === "needs_login" ||
    item.status.authState === "missing_key" ||
    item.status.authState === "error"
  ) {
    return false;
  }
  if (item.status.authState === "ready") return true;
  if (item.account.authMode === "local_none") return true;
  if (item.account.authMode === "api_key" && item.account.vaultSecretRef) return true;
  return item.status.authState === "unknown" && item.account.id.startsWith("default:");
}

function formatQuotaBadge(
  item: ProviderAccountWithStatus | undefined,
  windows: readonly RateLimitWindow[],
  isBOff: boolean,
): { text: string; tone: "failed" | "needs" | "idle" } | null {
  if (isBOff) return null;
  if (!item) return { text: "잔여량 미확인", tone: "idle" };
  const summary = accountQuotaSummary(item, windows);
  if (summary.isLimited) return { text: "한도 도달", tone: "failed" };
  if (summary.remainingPercent !== null) {
    return {
      text: `잔여 ${summary.remainingPercent}%`,
      tone: summary.remainingPercent <= 20 ? "needs" : "idle",
    };
  }
  return { text: "잔여량 미확인", tone: "idle" };
}

export function FailoverChainEditor() {
  const client = useClient();
  const queryClient = useQueryClient();
  const { data: snapshotData } = useSnapshot();
  const { settings, update } = useSettings();
  const { data } = useProviderAccountsList();
  const { data: failoverSettings } = useProviderFailoverSettings();
  const { data: usageLimits } = useProviderUsageLimits();
  const providers = useEnabledProviders();
  const [selectedAccountId, setSelectedAccountId] = useState("");
  const [syncState, setSyncState] = useState<AccountFailoverSyncState>(() =>
    createAccountFailoverSyncState(
      failoverSettings?.accountFailover ?? defaultAccountFailoverSettings(),
    ),
  );
  const effectiveSyncState = failoverSettings?.accountFailover
    ? syncAccountFailoverFromServer(syncState, failoverSettings.accountFailover)
    : syncState;
  const syncStateRef = useRef(effectiveSyncState);
  syncStateRef.current = effectiveSyncState;
  const queueRef = useRef<Promise<void>>(Promise.resolve());

  const accounts = data?.accounts ?? [];
  const isBOff = data?.isBOff ?? false;
  const windows = usageLimits?.windows ?? [];
  const disabledProviders = settings.providers.disabled;
  const eligible = accounts.filter(isEligibleForChain);
  const hasSnapshot = Boolean(snapshotData);
  const chain = hasSnapshot
    ? settings.providers.failoverChain
    : (failoverSettings?.failoverChain ?? settings.providers.failoverChain);
  const scopes = hasSnapshot
    ? settings.providers.autoFailoverScopes
    : (failoverSettings?.autoFailoverScopes ?? settings.providers.autoFailoverScopes);
  const autoSwitchOnLimit = hasSnapshot
    ? settings.providers.autoSwitchOnLimit
    : (failoverSettings?.autoSwitchOnLimit ?? settings.providers.autoSwitchOnLimit);
  const returnOnReset = hasSnapshot
    ? settings.providers.returnOnReset
    : (failoverSettings?.returnOnReset ?? settings.providers.returnOnReset);
  const accountFailover = effectiveSyncState.effective;

  const patchAccountFailover = (
    provider: AccountFailoverProvider,
    patch: AccountFailoverPatchInput,
  ) => {
    const started = beginAccountFailoverPatch(syncStateRef.current, provider, patch);
    syncStateRef.current = started.state;
    setSyncState(started.state);
    const seq = started.seq;
    const run = async () => {
      try {
        const updated = await client.providerAccounts.updateAccountFailover(provider, patch);
        const committed = commitAccountFailoverPatch(
          syncStateRef.current,
          seq,
          updated.accountFailover,
        );
        syncStateRef.current = committed;
        setSyncState(committed);
        queryClient.setQueryData(failoverSettingsKey, updated);
      } catch (error) {
        const rolledBack = rollbackAccountFailoverPatch(syncStateRef.current, seq);
        syncStateRef.current = rolledBack;
        setSyncState(rolledBack);
        toast.error(
          error instanceof Error ? error.message : "계정 자동 전환 설정을 저장하지 못했습니다.",
        );
      }
    };
    queueRef.current = queueRef.current.then(run, run);
  };

  const resolveAccountLabel = (entry: ModelRef): string => {
    if (entry.accountId) {
      const hit = accounts.find((a) => a.account.id === entry.accountId);
      if (hit) return `${hit.account.label} (${hit.account.providerKind} · ${entry.model})`;
    }
    return `${entry.provider} · ${entry.model}`;
  };

  const handleAdd = () => {
    const candidate = eligible.find((item) => item.account.id === selectedAccountId) ?? eligible[0];
    if (!candidate) return;
    const providerInfo = providers.find((p) => p.id === candidate.account.providerKind);
    const defaultModel =
      candidate.account.defaultModel ??
      providerInfo?.models.find((m) => m.isDefault)?.id ??
      providerInfo?.models[0]?.id ??
      "default";
    const nextEntry: ModelRef = {
      provider: candidate.account.providerKind,
      accountId: candidate.account.id,
      model: defaultModel,
      ...(candidate.account.defaultEffort ? { effort: candidate.account.defaultEffort } : {}),
    };
    const nextChain = [...chain, nextEntry].slice(0, 8);
    update({ providers: { failoverChain: nextChain } });
    setSelectedAccountId("");
  };

  const move = (index: number, delta: -1 | 1) => {
    const target = index + delta;
    if (target < 0 || target >= chain.length) return;
    const copy = [...chain];
    const [item] = copy.splice(index, 1);
    if (!item) return;
    copy.splice(target, 0, item);
    update({ providers: { failoverChain: copy } });
  };

  const remove = (index: number) => {
    update({ providers: { failoverChain: chain.filter((_, i) => i !== index) } });
  };

  return (
    <>
      <SettingsSection
        testId="account-failover-section"
        title="프로바이더 계정 자동 전환"
        description={
          isBOff
            ? "안전 차단 모드에서 자동 백업 전환과 잔여량 정렬·배지가 비활성화되었습니다. 한도 도달 시 수동으로 전환해 주세요."
            : "기본값 꺼짐 · 한도 오류 시에만 등록된 백업 계정 순서로 전환합니다. 자동 전환은 각 프로바이더의 이용 정책과 충돌할 수 있으며, 계정 제한 위험은 사용자 본인 계정에 귀속됩니다."
        }
      >
        <div className="space-y-[var(--s3u)] p-[var(--s4u)]">
          {ACCOUNT_FAILOVER_PROVIDERS.map((providerId) => {
            const policy = accountFailover[providerId];
            const providerDisabled = disabledProviders.some(
              (id) => normalizeAccountFailoverProvider(id) === providerId,
            );
            const summary = providerDisabled
              ? "비활성화된 프로바이더"
              : isBOff
                ? `백업 ${policy.backupAccountIds.length}개`
                : policy.autoSwitchOnLimit
                  ? `자동 전환 켜짐 · 백업 ${policy.backupAccountIds.length}개`
                  : "자동 전환 꺼짐 (기본값) · 한도 도달 시 확인";

            const backupRows = policy.backupAccountIds.map((id) => {
              const found = accounts.find(
                (item) =>
                  item.account.id === id &&
                  item.account.archivedAt === null &&
                  normalizeAccountFailoverProvider(item.account.providerKind) === providerId,
              );
              return { id, item: found };
            });

            const availableCandidates = sortBackupCandidates(
              accounts.filter(
                (item) =>
                  isEligibleForAccountFailover(item, providerId, disabledProviders) &&
                  !policy.backupAccountIds.includes(item.account.id),
              ),
              windows,
              isBOff,
            );

            return (
              <div
                key={providerId}
                data-testid={`account-failover-provider-${providerId}`}
                className="space-y-2.5 rounded-lg border border-border bg-card p-3.5"
              >
                <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
                  <div className="min-w-0">
                    <div className="text-sm font-semibold text-foreground">
                      {ACCOUNT_FAILOVER_PROVIDER_LABELS[providerId]}
                    </div>
                    <div className="text-xs text-muted-foreground">{summary}</div>
                  </div>
                  {!isBOff && (
                    <div className="flex items-center gap-[var(--s2u)]">
                      <span className="text-xs text-muted-foreground">
                        {policy.autoSwitchOnLimit ? "자동 전환 켜짐" : "자동 전환 꺼짐"}
                      </span>
                      <Switch
                        checked={policy.autoSwitchOnLimit}
                        disabled={providerDisabled}
                        data-testid={`account-failover-toggle-${providerId}`}
                        aria-label={`${ACCOUNT_FAILOVER_PROVIDER_LABELS[providerId]} 자동 전환`}
                        onCheckedChange={(checked) =>
                          patchAccountFailover(providerId, { autoSwitchOnLimit: checked })
                        }
                      />
                    </div>
                  )}
                </div>

                {backupRows.length === 0 ? (
                  <p className="text-xs text-muted-foreground">설정된 백업 계정이 없습니다.</p>
                ) : (
                  <ul
                    className="space-y-1.5"
                    data-testid={`account-failover-backups-${providerId}`}
                  >
                    {backupRows.map((row, idx) => {
                      const badge = formatQuotaBadge(row.item, windows, isBOff);
                      const badgeToneVar =
                        badge?.tone === "failed"
                          ? "var(--failed)"
                          : badge?.tone === "needs"
                            ? "var(--needs)"
                            : "var(--idle)";
                      return (
                        <li
                          key={row.id}
                          data-testid={`account-failover-backup-${providerId}-${row.id}`}
                          className="flex flex-wrap items-center justify-between gap-[var(--s2u)] rounded-md border border-border bg-background px-[var(--s3u)] py-1.5 text-xs"
                        >
                          <div className="flex min-w-0 flex-1 flex-wrap items-center gap-[var(--s2u)]">
                            <span className="truncate font-medium text-foreground">
                              <span className="mr-1.5 font-mono text-muted-foreground">
                                #{idx + 1}
                              </span>
                              {row.item?.account.label ?? row.id}
                            </span>
                            {badge && (
                              <span
                                className="rounded px-1.5 py-px font-mono text-[10px]"
                                style={{
                                  background: `color-mix(in oklch, ${badgeToneVar} 14%, transparent)`,
                                  color: badgeToneVar,
                                }}
                              >
                                {badge.text}
                              </span>
                            )}
                          </div>
                          <div className="flex items-center gap-[var(--s1u)]">
                            <Button
                              type="button"
                              variant="ghost"
                              size="icon"
                              className="size-7"
                              disabled={idx === 0}
                              aria-label={`${ACCOUNT_FAILOVER_PROVIDER_LABELS[providerId]} 백업 위로 (${idx + 1})`}
                              onClick={() => {
                                const next = [...policy.backupAccountIds];
                                const prevItem = next[idx - 1];
                                const curItem = next[idx];
                                if (!prevItem || !curItem) return;
                                next[idx - 1] = curItem;
                                next[idx] = prevItem;
                                patchAccountFailover(providerId, { backupAccountIds: next });
                              }}
                            >
                              <ArrowUp className="size-3.5" />
                            </Button>
                            <Button
                              type="button"
                              variant="ghost"
                              size="icon"
                              className="size-7"
                              disabled={idx === backupRows.length - 1}
                              aria-label={`${ACCOUNT_FAILOVER_PROVIDER_LABELS[providerId]} 백업 아래로 (${idx + 1})`}
                              onClick={() => {
                                const next = [...policy.backupAccountIds];
                                const nextItem = next[idx + 1];
                                const curItem = next[idx];
                                if (!nextItem || !curItem) return;
                                next[idx + 1] = curItem;
                                next[idx] = nextItem;
                                patchAccountFailover(providerId, { backupAccountIds: next });
                              }}
                            >
                              <ArrowDown className="size-3.5" />
                            </Button>
                            <Button
                              type="button"
                              variant="ghost"
                              size="icon"
                              className="size-7 text-muted-foreground hover:text-destructive"
                              aria-label={`${ACCOUNT_FAILOVER_PROVIDER_LABELS[providerId]} 백업 제거 (${idx + 1})`}
                              onClick={() => {
                                const next = policy.backupAccountIds.filter((_, i) => i !== idx);
                                patchAccountFailover(providerId, { backupAccountIds: next });
                              }}
                            >
                              <Trash2 className="size-3.5" />
                            </Button>
                          </div>
                        </li>
                      );
                    })}
                  </ul>
                )}

                {!providerDisabled &&
                  availableCandidates.length > 0 &&
                  policy.backupAccountIds.length < ACCOUNT_FAILOVER_MAX_BACKUPS && (
                    <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                      <span className="text-xs text-muted-foreground">백업 추가:</span>
                      {availableCandidates.map((cand) => {
                        const badge = formatQuotaBadge(cand, windows, isBOff);
                        const label = badge
                          ? `${cand.account.label} (${badge.text})`
                          : cand.account.label;
                        return (
                          <Button
                            key={cand.account.id}
                            type="button"
                            variant="outline"
                            size="sm"
                            data-testid={`account-failover-add-${providerId}-${cand.account.id}`}
                            onClick={() =>
                              patchAccountFailover(providerId, {
                                backupAccountIds: [...policy.backupAccountIds, cand.account.id],
                              })
                            }
                          >
                            <Plus className="mr-[var(--s1u)] size-3" />
                            {label}
                          </Button>
                        );
                      })}
                    </div>
                  )}
              </div>
            );
          })}
        </div>
      </SettingsSection>

      <SettingsSection
        testId="failover-chain-section"
        title="사용량 한도 자동 전환 순서"
        description="사용량 한도에 도달했을 때 시도할 계정과 모델 순서를 지정합니다. 인증된 활성 계정만 체인에 추가할 수 있습니다."
      >
        <SettingRow
          label="전환 순서 체인"
          help="위에서 아래 순서로 정상 상태의 다음 계정을 선택합니다 (최대 8개)."
          stacked
        >
          <div className="space-y-2.5">
            {!autoSwitchOnLimit && (
              <p className="rounded-md border border-border bg-muted/40 px-[var(--s3u)] py-[var(--s2u)] text-xs text-muted-foreground">
                자동 전환 스위치가 꺼져 있어 현재는 한도 도달 시 바로 대기합니다.
              </p>
            )}
            {chain.length === 0 ? (
              <p className="text-xs text-muted-foreground">
                아직 지정된 전환 순서가 없습니다. 기본 순서(프로바이더 우선순위)를 사용합니다.
              </p>
            ) : (
              <ul className="space-y-1.5" data-testid="failover-chain-list">
                {chain.map((entry, idx) => (
                  <li
                    key={`${entry.accountId ?? entry.provider}:${entry.model}:${entry.effort ?? "default"}`}
                    className="flex items-center justify-between gap-[var(--s2u)] rounded-lg border border-border bg-card px-[var(--s3u)] py-[var(--s2u)] text-xs"
                  >
                    <div className="min-w-0 flex-1 truncate font-medium text-foreground">
                      <span className="mr-[var(--s2u)] font-mono text-muted-foreground">
                        #{idx + 1}
                      </span>
                      {resolveAccountLabel(entry)}
                    </div>
                    <div className="flex items-center gap-[var(--s1u)]">
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        className="size-7"
                        disabled={idx === 0}
                        aria-label={`순서 위로 (${idx + 1})`}
                        onClick={() => move(idx, -1)}
                      >
                        <ArrowUp className="size-3.5" />
                      </Button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        className="size-7"
                        disabled={idx === chain.length - 1}
                        aria-label={`순서 아래로 (${idx + 1})`}
                        onClick={() => move(idx, 1)}
                      >
                        <ArrowDown className="size-3.5" />
                      </Button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        className="size-7 text-muted-foreground hover:text-destructive"
                        aria-label={`체인에서 제거 (${idx + 1})`}
                        onClick={() => remove(idx)}
                      >
                        <Trash2 className="size-3.5" />
                      </Button>
                    </div>
                  </li>
                ))}
              </ul>
            )}
            {eligible.length > 0 && chain.length < 8 && (
              <div className="flex items-center gap-[var(--s2u)]">
                <select
                  aria-label="추가할 계정 선택"
                  value={selectedAccountId || eligible[0]?.account.id || ""}
                  onChange={(e) => setSelectedAccountId(e.target.value)}
                  className="h-8 flex-1 rounded-md border border-border bg-background px-2.5 text-xs text-foreground"
                >
                  {eligible.map((item) => (
                    <option key={item.account.id} value={item.account.id}>
                      {item.account.label} ({item.account.providerKind})
                    </option>
                  ))}
                </select>
                <Button type="button" variant="outline" size="sm" onClick={handleAdd}>
                  <Plus className="mr-[var(--s1u)] size-3.5" />
                  체인에 추가
                </Button>
              </div>
            )}
          </div>
        </SettingRow>
        <SettingRow
          label="역할 세션 자동 전환"
          help="오케스트레이터와 PM 대화에서 한도 시 자동 전환"
        >
          <Switch
            checked={scopes.roles}
            onCheckedChange={(v) => update({ providers: { autoFailoverScopes: { roles: v } } })}
          />
        </SettingRow>
        <SettingRow label="봇 자동 전환" help="자율 봇 턴 실행 전후 한도 시 다음 계정으로 전환">
          <Switch
            checked={scopes.bots}
            onCheckedChange={(v) => update({ providers: { autoFailoverScopes: { bots: v } } })}
          />
        </SettingRow>
        <SettingRow
          label="일반 작업 자동 인계"
          help="대화형 세션이 한도에 걸리면 작업 트리를 유지한 채 다음 계정으로 자동 인계"
        >
          <Switch
            checked={scopes.sessions}
            onCheckedChange={(v) => update({ providers: { autoFailoverScopes: { sessions: v } } })}
          />
        </SettingRow>
        <SettingRow
          label="백그라운드 작업 시작 시 대체 선택"
          help="주 계정이 이미 소진 상태일 때 새 작업 시작 전에 대기 중인 다른 프로바이더를 선택"
        >
          <Switch
            checked={scopes.afPreStart}
            onCheckedChange={(v) =>
              update({ providers: { autoFailoverScopes: { afPreStart: v } } })
            }
          />
        </SettingRow>
        <SettingRow
          label="한도 초기화 후 원래 계정으로 복귀"
          help="역할 세션이 기본 계정의 사용량 한도가 풀리면 다음 대화에서 원래 계정으로 돌아옵니다."
        >
          <Switch
            checked={returnOnReset}
            onCheckedChange={(v) => update({ providers: { returnOnReset: v } })}
          />
        </SettingRow>
      </SettingsSection>
    </>
  );
}

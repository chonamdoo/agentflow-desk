import type { ModelRef, ProviderAccountWithStatus } from "@codeden/contracts";
import { ArrowDown, ArrowUp, Plus, Trash2 } from "lucide-react";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { useProviderAccountsList } from "@/lib/api/provider-accounts-api";
import { useEnabledProviders } from "@/lib/queries";
import { SettingRow, SettingsSection, useSettings } from "./settings-ui";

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

export function FailoverChainEditor() {
  const { settings, update } = useSettings();
  const { data } = useProviderAccountsList();
  const providers = useEnabledProviders();
  const [selectedAccountId, setSelectedAccountId] = useState("");

  const accounts = data?.accounts ?? [];
  const eligible = accounts.filter(isEligibleForChain);
  const chain = settings.providers.failoverChain;
  const scopes = settings.providers.autoFailoverScopes;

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
          {!settings.providers.autoSwitchOnLimit && (
            <p className="rounded-md border border-border bg-muted/40 px-3 py-2 text-xs text-muted-foreground">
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
                  className="flex items-center justify-between gap-2 rounded-lg border border-border bg-card px-3 py-2 text-xs"
                >
                  <div className="min-w-0 flex-1 truncate font-medium text-foreground">
                    <span className="mr-2 font-mono text-muted-foreground">#{idx + 1}</span>
                    {resolveAccountLabel(entry)}
                  </div>
                  <div className="flex items-center gap-1">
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
            <div className="flex items-center gap-2">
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
                <Plus className="mr-1 size-3.5" />
                체인에 추가
              </Button>
            </div>
          )}
        </div>
      </SettingRow>
      <SettingRow label="역할 세션 자동 전환" help="오케스트레이터와 PM 대화에서 한도 시 자동 전환">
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
          onCheckedChange={(v) => update({ providers: { autoFailoverScopes: { afPreStart: v } } })}
        />
      </SettingRow>
      <SettingRow
        label="한도 초기화 후 원래 계정으로 복귀"
        help="역할 세션이 기본 계정의 사용량 한도가 풀리면 다음 대화에서 원래 계정으로 돌아옵니다."
      >
        <Switch
          checked={settings.providers.returnOnReset}
          onCheckedChange={(v) => update({ providers: { returnOnReset: v } })}
        />
      </SettingRow>
    </SettingsSection>
  );
}

import { Link } from "@tanstack/react-router";
import { ArrowUpCircle, ChevronRight } from "lucide-react";
import { SettingsSection } from "@/components/settings/settings-ui";
import {
  AUTO_UPDATE_CONSENT_RETRY_NOTE,
  AUTO_UPDATE_CONSENT_SUMMARY,
  deduplicateCliUpdateProviders,
} from "@/components/setup/provider-cli-update-model";
import { ProviderCliUpdateRow } from "@/components/setup/provider-cli-update-row";
import { Badge } from "@/components/ui/design-system";
import { isCapabilityAvailable, isCapabilityKeyAvailable } from "@/lib/capabilities";
import { useOptionalSnapshotData, useSetupStatus, useSnapshotData } from "@/lib/queries";

const DEFAULT_CLI_PROVIDER_ORDER = ["claude", "codex", "agy"] as const;

export function ProviderCliUpdatePanel() {
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const providers = useSnapshotData((s) => s.runner.providers, []);
  const setupChecks = useSetupStatus({ staleTime: 60_000 }).data?.checks ?? [];
  const cliUpdateAvailable = isCapabilityAvailable(capabilities, "providers.cli_update");
  const autoUpdateAvailable = isCapabilityKeyAvailable(capabilities, "providers.cli_auto_update");

  const checkById = new Map(setupChecks.map((check) => [check.id.toLowerCase(), check]));
  const rawTargets = providers.map((provider) => {
    const check = checkById.get(provider.id.toLowerCase());
    return {
      id: provider.id,
      displayName: provider.displayName,
      installed: check ? check.installed : true,
      executablePath: check?.executablePath ?? null,
    };
  });

  for (const fallbackId of DEFAULT_CLI_PROVIDER_ORDER) {
    if (rawTargets.some((item) => item.id.toLowerCase() === fallbackId)) continue;
    const check = checkById.get(fallbackId);
    if (check?.installed) {
      rawTargets.push({
        id: fallbackId,
        displayName: check.label,
        installed: true,
        executablePath: check.executablePath ?? null,
      });
    }
  }

  const dedupedTargets = deduplicateCliUpdateProviders(rawTargets.filter((item) => item.installed));

  return (
    <div data-testid="provider-cli-updates-panel" className="space-y-[var(--s4u)]">
      <SettingsSection
        title="제공자 CLI 업데이트"
        description="AgentFlow 앱 자체 업데이트와 별도로, 이 컴퓨터에 설치된 제공자 CLI 버전을 확인하고 갱신합니다. 같은 설치 경로에 계정이 여럿 있어도 설정은 하나만 적용됩니다."
        testId="provider-cli-updates-section"
      >
        <div className="space-y-[var(--s2u)] px-[var(--s4u)] py-[var(--s3u)]">
          <div className="t-2xs text-muted-foreground">
            {autoUpdateAvailable
              ? `${AUTO_UPDATE_CONSENT_SUMMARY} ${AUTO_UPDATE_CONSENT_RETRY_NOTE}`
              : "자동 업데이트 기능이 열리기 전에는 수동 업데이트만 사용할 수 있습니다. 상태 조회만으로는 설치를 실행하지 않습니다."}
          </div>
          {!cliUpdateAvailable ? (
            <div
              className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] px-[var(--s3u)] py-[var(--s2_5u)] text-[length:var(--t-2xs)] text-muted-foreground"
              data-testid="provider-cli-updates-unavailable"
            >
              현재 서버 기능 표지에서 제공자 CLI 업데이트를 사용할 수 없습니다.
            </div>
          ) : dedupedTargets.length === 0 ? (
            <div
              className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s2)] px-[var(--s3u)] py-[var(--s2_5u)] text-[length:var(--t-2xs)] text-muted-foreground"
              data-testid="provider-cli-updates-empty"
            >
              설치된 제공자 CLI를 찾지 못했습니다. 초기 설정에서 설치 상태를 먼저 확인하세요.
            </div>
          ) : (
            <div className="divide-y divide-[var(--line)]">
              {dedupedTargets.map((target) => (
                <ProviderCliUpdateRow
                  key={target.id}
                  providerId={target.id}
                  providerLabel={target.displayName}
                  installed={target.installed}
                  showHeaderTitle
                />
              ))}
            </div>
          )}
        </div>
      </SettingsSection>
    </div>
  );
}

export function CliUpdateSettingsCrossLink() {
  return (
    <div
      data-testid="updates-cli-crosslink-card"
      className="mt-[var(--s4u)] rounded-[var(--r-xl)] border border-[var(--line-2,var(--border))] bg-[var(--s1,var(--card))] p-[var(--s4u)]"
    >
      <div className="flex flex-wrap items-center justify-between gap-[var(--s3u)]">
        <div className="min-w-0 flex-1 space-y-[var(--s1u)]">
          <div className="flex flex-wrap items-center gap-[var(--s2u)]">
            <ArrowUpCircle className="size-4 shrink-0 text-[var(--tile-fg)]" aria-hidden="true" />
            <strong className="text-[length:var(--t-title)] font-semibold text-foreground">
              제공자 CLI 업데이트
            </strong>
            <Badge tone="idle">앱 업데이트와 분리</Badge>
          </div>
          <p className="text-[length:var(--t-ui)] text-muted-foreground">
            설치된 제공자 CLI 버전 확인, 수동 갱신, 선택형 자동 업데이트 설정은 설정 → 모델·계정 →
            CLI 업데이트에서 관리합니다.
          </p>
        </div>
        <Link
          to="/settings/$section"
          params={{ section: "providers" }}
          search={{ tab: "cli-updates" }}
          data-testid="updates-open-cli-updates-link"
          className="inline-flex min-h-[var(--sz-control-md)] shrink-0 items-center gap-[var(--s1_5u)] rounded-[var(--r-md)] border border-[var(--line-2,var(--border))] bg-[var(--s2)] px-[var(--s3u)] py-[var(--s1_5u)] text-[length:var(--t-ui)] font-medium text-foreground transition-colors hover:bg-[var(--s3)]"
        >
          <span>도구별 버전 보기</span>
          <ChevronRight className="size-4 shrink-0" aria-hidden="true" />
        </Link>
      </div>
    </div>
  );
}

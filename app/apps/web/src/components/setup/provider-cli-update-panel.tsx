import { SettingsSection } from "@/components/settings/settings-ui";
import {
  AUTO_UPDATE_CONSENT_RETRY_NOTE,
  AUTO_UPDATE_CONSENT_SUMMARY,
  deduplicateCliUpdateProviders,
} from "@/components/setup/provider-cli-update-model";
import {
  ProviderCliUpdateRow,
  useCliUpdateSummaryOnly,
} from "@/components/setup/provider-cli-update-row";
import { isCapabilityAvailable } from "@/lib/capabilities";
import { useOptionalSnapshotData, useSetupStatus, useSnapshotData } from "@/lib/queries";

export function ProviderCliUpdatePanel() {
  const summaryOnly = useCliUpdateSummaryOnly();
  const capabilities = useOptionalSnapshotData((s) => s.capabilities, undefined);
  const providers = useSnapshotData((s) => s.runner.providers, []);
  const registered = useOptionalSnapshotData((s) => s.providers, undefined) ?? [];
  const setupChecks = useSetupStatus({ staleTime: 60_000 }).data?.checks ?? [];
  const cliUpdateAvailable = isCapabilityAvailable(capabilities, "providers.cli_update");
  const autoUpdateAvailable = isCapabilityAvailable(capabilities, "providers.cli_auto_update");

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

  for (const { id: fallbackId } of registered) {
    if (rawTargets.some((item) => item.id.toLowerCase() === fallbackId.toLowerCase())) continue;
    const check = checkById.get(fallbackId.toLowerCase());
    if (check?.installed) {
      rawTargets.push({
        id: fallbackId,
        displayName: check.label,
        installed: true,
        executablePath: check.executablePath ?? null,
      });
    }
  }

  const dedupedTargets = deduplicateCliUpdateProviders(rawTargets);
  const installedTargets = dedupedTargets.filter((item) => item.installed);
  const nonInstalledTargets = dedupedTargets.filter((item) => !item.installed);

  return (
    <div data-testid="provider-cli-updates-panel" className="space-y-[var(--s4u)]">
      <SettingsSection
        title="제공자 CLI 업데이트"
        description={
          summaryOnly
            ? "연결한 컴퓨터에 설치된 CLI 버전과 상태를 확인하세요."
            : "Nara 앱 자체 업데이트와 별도로, 이 컴퓨터에 설치된 제공자 CLI 버전을 확인하고 갱신합니다. 같은 설치 경로에 계정이 여럿 있어도 설정은 하나만 적용됩니다."
        }
        testId="provider-cli-updates-section"
      >
        <div className="space-y-[var(--s2u)] px-[var(--s4u)] py-[var(--s3u)]">
          <div className="t-2xs text-muted-foreground">
            {summaryOnly
              ? "설치와 자동 업데이트 설정은 연결한 컴퓨터에서 관리하세요."
              : autoUpdateAvailable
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
              {installedTargets.map((target) => (
                <ProviderCliUpdateRow
                  key={target.id}
                  providerId={target.id}
                  providerLabel={target.displayName}
                  installed={target.installed}
                  showHeaderTitle
                />
              ))}
              {nonInstalledTargets.map((target) => (
                <div
                  key={target.id}
                  data-testid={`provider-cli-noninstalled-row-${target.id}`}
                  className="flex flex-wrap items-center justify-between gap-[var(--s2u)] py-[var(--s3u)]"
                >
                  <span className="min-w-0 truncate text-[length:var(--t-2xs)] font-medium text-foreground">
                    {target.displayName} CLI
                  </span>
                  <span className="text-[length:var(--t-2xs)] text-muted-foreground">미설치</span>
                </div>
              ))}
            </div>
          )}
        </div>
      </SettingsSection>
    </div>
  );
}

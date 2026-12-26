import type { SnapshotProviderDescriptor } from "@codeden/contracts";
import { useQuery } from "@tanstack/react-query";
import { ChevronDown, ChevronRight, RefreshCw, ShieldCheck } from "lucide-react";
import { type CSSProperties, useState } from "react";
import { Button } from "@/components/ui/button";
import { useClient } from "@/lib/api";
import type { ProviderContract } from "@/lib/api/diagnostics-api";
import { useI18n } from "@/lib/i18n";
import { useOptionalSnapshotData } from "@/lib/queries";
import { useComposerDraftAuthEpoch } from "@/stores/composer-draft-storage";
import { SettingRow, SettingsSection } from "./settings-ui";

const EMPTY_PROVIDERS: readonly SnapshotProviderDescriptor[] = [];

function BooleanFlag({ label, value }: { label: string; value: boolean }) {
  return (
    <div className="flex items-center justify-between gap-[var(--s2u)] text-xs">
      <span className="text-[var(--fg3)]">{label}</span>
      <span className="font-mono text-[var(--fg)]">{value ? "true" : "false"}</span>
    </div>
  );
}

function ProviderContractCard({
  contract,
  expanded,
  onToggle,
}: {
  contract: ProviderContract;
  expanded: boolean;
  onToggle: () => void;
}) {
  return (
    <div
      className="rounded-[var(--r-md)] border border-[var(--line)] bg-[var(--s1)]/60 p-[var(--s3u)]"
      data-testid={`provider-contract-${contract.id}`}
    >
      <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
        <button
          type="button"
          className="flex items-center gap-[var(--s1_5u)] text-left text-sm font-medium text-[var(--fg)]"
          aria-expanded={expanded}
          data-testid={`provider-contract-toggle-${contract.id}`}
          onClick={onToggle}
        >
          {expanded ? (
            <ChevronDown className="size-4 text-[var(--fg3)]" />
          ) : (
            <ChevronRight className="size-4 text-[var(--fg3)]" />
          )}
          <span className="font-mono">{contract.id}</span>
          <span className="chip t-3xs">{contract.class}</span>
        </button>
        <div className="flex flex-wrap items-center gap-[var(--s1_5u)]">
          <span
            className="badge"
            style={{ "--tone": contract.enabled ? "var(--done)" : "var(--needs)" } as CSSProperties}
          >
            {contract.enabled ? "enabled" : "disabled"}
          </span>
          <span className="chip t-3xs font-mono">skill:{contract.skillDelivery.transport}</span>
          {contract.readOnlySupported && <span className="chip t-3xs">read-only</span>}
        </div>
      </div>

      {expanded && (
        <div
          className="mt-[var(--s3u)] grid gap-[var(--s3u)] border-t border-[var(--line)] pt-[var(--s3u)] sm:grid-cols-2"
          data-testid={`provider-contract-detail-${contract.id}`}
        >
          <div className="space-y-1">
            <p className="text-xs font-semibold text-[var(--fg)]">Core</p>
            <BooleanFlag label="invariantsValid" value={contract.invariantsValid} />
            <BooleanFlag label="chatTurnAllowed" value={contract.chatTurnAllowed} />
            <BooleanFlag label="supportsChatTurns" value={contract.supportsChatTurns} />
            <BooleanFlag label="readOnlySupported" value={contract.readOnlySupported} />
          </div>
          <div className="space-y-1">
            <p className="text-xs font-semibold text-[var(--fg)]">Auth</p>
            <BooleanFlag label="allowsCliLogin" value={contract.auth.allowsCliLogin} />
            <BooleanFlag label="allowsApiKey" value={contract.auth.allowsApiKey} />
            <BooleanFlag
              label="allowsUnauthenticatedLocal"
              value={contract.auth.allowsUnauthenticatedLocal}
            />
            <BooleanFlag
              label="requiresTlsForRemoteCredentials"
              value={contract.auth.requiresTlsForRemoteCredentials}
            />
          </div>
          <div className="space-y-1">
            <p className="text-xs font-semibold text-[var(--fg)]">Cancel & Recovery</p>
            <BooleanFlag
              label="supportsTurnCancel"
              value={contract.cancelRecovery.supportsTurnCancel}
            />
            <BooleanFlag
              label="supportsIsolatedResume"
              value={contract.cancelRecovery.supportsIsolatedResume}
            />
            <BooleanFlag
              label="disabledProviderForbidsResume"
              value={contract.cancelRecovery.disabledProviderForbidsResume}
            />
          </div>
          <div className="space-y-1">
            <p className="text-xs font-semibold text-[var(--fg)]">Usage & Skills</p>
            <BooleanFlag
              label="unknownDistinctFromZero"
              value={contract.usage.unknownDistinctFromZero}
            />
            <BooleanFlag
              label="deduplicatesReplayedEvents"
              value={contract.usage.deduplicatesReplayedEvents}
            />
            <BooleanFlag label="skillDelivery.supported" value={contract.skillDelivery.supported} />
            <BooleanFlag
              label="hostBodyAndEventVerified"
              value={contract.skillDelivery.hostBodyAndEventVerified}
            />
          </div>
        </div>
      )}
    </div>
  );
}

export function ProviderDiagnosticsSection({
  selectedProvider,
  selectedAccountId,
  defaultExpanded = true,
}: {
  selectedProvider?: string;
  selectedAccountId?: string | null;
  defaultExpanded?: boolean;
}) {
  const client = useClient();
  const { lang, t } = useI18n();
  const authEpoch = useComposerDraftAuthEpoch();
  const snapshotProviders = useOptionalSnapshotData(
    (s) => s.providers ?? EMPTY_PROVIDERS,
    EMPTY_PROVIDERS,
  );
  const [expanded, setExpanded] = useState(defaultExpanded);
  const [provider, setProvider] = useState(selectedProvider ?? "");
  const [expandedIds, setExpandedIds] = useState<ReadonlySet<string>>(() => new Set());
  const [scopeTracker, setScopeTracker] = useState({
    selectedProvider: selectedProvider ?? "",
    selectedAccountId: selectedAccountId ?? null,
    authEpoch,
  });

  if (
    scopeTracker.selectedProvider !== (selectedProvider ?? "") ||
    scopeTracker.selectedAccountId !== (selectedAccountId ?? null) ||
    scopeTracker.authEpoch !== authEpoch
  ) {
    setScopeTracker({
      selectedProvider: selectedProvider ?? "",
      selectedAccountId: selectedAccountId ?? null,
      authEpoch,
    });
    setProvider(selectedProvider ?? "");
  }

  const effectiveAccountId =
    selectedAccountId && selectedAccountId.trim().length > 0 ? selectedAccountId.trim() : undefined;

  const contractsQuery = useQuery({
    queryKey: ["diagnostics", "provider-contracts", authEpoch] as const,
    queryFn: ({ signal }) => client.diagnostics.getProviderContracts({ signal }),
    enabled: expanded,
    staleTime: 30_000,
    retry: false,
  });

  const knownProviders = contractsQuery.data?.knownProviderIds.length
    ? contractsQuery.data.knownProviderIds
    : snapshotProviders.map((entry) => entry.id);

  const effectiveProvider = provider || knownProviders[0] || "";

  const activeEnvQuery = useQuery({
    queryKey: [
      "diagnostics",
      "active-env",
      effectiveProvider,
      effectiveAccountId ?? "",
      authEpoch,
    ] as const,
    queryFn: ({ signal }) =>
      client.diagnostics.getActiveEnvSummary(
        {
          provider: effectiveProvider,
          ...(effectiveAccountId ? { accountId: effectiveAccountId } : {}),
        },
        { signal },
      ),
    enabled: expanded && effectiveProvider.length > 0,
    staleTime: 0,
    gcTime: 0,
    retry: false,
  });

  const toggleContract = (id: string) => {
    setExpandedIds((prev) => {
      const next = new Set(prev);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  if (!expanded) {
    return (
      <div data-testid="provider-diagnostics-root">
        <SettingsSection
          testId="settings-diagnostics-collapsed"
          title={t("settings.diagnostics.contracts")}
          description={t("settings.diagnostics.activeEnvDesc")}
        >
          <div className="p-[var(--s4u)]">
            <Button
              type="button"
              size="sm"
              variant="outline"
              aria-expanded={false}
              data-testid="provider-diagnostics-expand"
              className="pointer-coarse:min-h-[var(--sz-control-lg)]"
              onClick={() => setExpanded(true)}
            >
              <ChevronRight className="mr-1.5 size-3.5" aria-hidden="true" />
              {t("settings.diagnostics.activeEnv")} · {t("settings.diagnostics.contracts")}
            </Button>
          </div>
        </SettingsSection>
      </div>
    );
  }

  return (
    <div className="space-y-[var(--s4u)]" data-testid="provider-diagnostics-root">
      <SettingsSection
        rows
        testId="settings-diagnostics-active-env"
        title={t("settings.diagnostics.activeEnv")}
        description={t("settings.diagnostics.activeEnvDesc")}
      >
        <SettingRow label={t("settings.diagnostics.activeEnv")}>
          <div className="flex flex-wrap items-center gap-[var(--s2u)]">
            <select
              aria-label={t("settings.diagnostics.activeEnv")}
              data-testid="diagnostics-active-env-provider"
              value={effectiveProvider}
              onChange={(event) => setProvider(event.target.value)}
              className="in nara-focus-inset h-8 px-2.5 text-xs outline-none"
            >
              {knownProviders.map((id) => (
                <option key={id} value={id}>
                  {id}
                </option>
              ))}
            </select>
            <Button
              type="button"
              size="sm"
              variant="outline"
              data-testid="diagnostics-active-env-refresh"
              disabled={activeEnvQuery.isFetching || effectiveProvider.length === 0}
              onClick={() => void activeEnvQuery.refetch()}
            >
              <RefreshCw className="mr-1.5 size-3.5" />
              {t("settings.diagnostics.refresh")}
            </Button>
          </div>
        </SettingRow>

        <div className="px-[var(--s4u)] py-[var(--s3u)]">
          {effectiveProvider.length === 0 ? (
            contractsQuery.isPending ? (
              <p className="text-xs text-[var(--fg3)]" data-testid="diagnostics-active-env-loading">
                {t("settings.diagnostics.loading")}
              </p>
            ) : (
              <p className="text-xs text-[var(--fg3)]" data-testid="diagnostics-active-env-empty">
                {lang === "ko"
                  ? "조회할 프로바이더가 없습니다."
                  : "No providers available to inspect."}
              </p>
            )
          ) : activeEnvQuery.isPending ? (
            <p className="text-xs text-[var(--fg3)]" data-testid="diagnostics-active-env-loading">
              {t("settings.diagnostics.loading")}
            </p>
          ) : activeEnvQuery.isError ? (
            <p className="text-xs text-[var(--needs)]" data-testid="diagnostics-active-env-error">
              {t("settings.diagnostics.error")}:{" "}
              {activeEnvQuery.error instanceof Error
                ? activeEnvQuery.error.message
                : String(activeEnvQuery.error)}
            </p>
          ) : (
            <div className="space-y-[var(--s2u)]" data-testid="diagnostics-active-env-summary">
              <div className="flex items-center gap-[var(--s1_5u)] text-xs text-[var(--fg3)]">
                <ShieldCheck className="size-3.5 text-[var(--done)]" />
                <span data-testid="diagnostics-redacted-notice">
                  {t("settings.diagnostics.redacted")}
                </span>
              </div>
              <dl className="grid grid-cols-2 gap-[var(--s2u)] text-xs sm:grid-cols-4">
                <div>
                  <dt className="text-[var(--fg3)]">{t("settings.diagnostics.accountMatched")}</dt>
                  <dd className="font-mono text-[var(--fg)]" data-testid="active-env-matched">
                    {activeEnvQuery.data.accountMatched
                      ? t("settings.diagnostics.yes")
                      : t("settings.diagnostics.no")}
                  </dd>
                </div>
                <div>
                  <dt className="text-[var(--fg3)]">{t("settings.diagnostics.isolatedHome")}</dt>
                  <dd className="font-mono text-[var(--fg)]" data-testid="active-env-home">
                    {activeEnvQuery.data.isolatedHomeConfigured
                      ? t("settings.diagnostics.yes")
                      : t("settings.diagnostics.no")}
                  </dd>
                </div>
                <div>
                  <dt className="text-[var(--fg3)]">{t("settings.diagnostics.envEntries")}</dt>
                  <dd className="font-mono text-[var(--fg)]" data-testid="active-env-count">
                    {activeEnvQuery.data.environmentEntryCount}
                  </dd>
                </div>
                <div>
                  <dt className="text-[var(--fg3)]">{t("settings.diagnostics.legacyFallback")}</dt>
                  <dd className="font-mono text-[var(--fg)]" data-testid="active-env-legacy">
                    {activeEnvQuery.data.legacyFallbackUsed
                      ? t("settings.diagnostics.yes")
                      : t("settings.diagnostics.no")}
                  </dd>
                </div>
              </dl>
            </div>
          )}
        </div>
      </SettingsSection>

      <SettingsSection
        testId="settings-diagnostics-contracts"
        title={t("settings.diagnostics.contracts")}
        description={t("settings.diagnostics.contractsDesc")}
      >
        <div className="space-y-[var(--s2_5u)] p-[var(--s4u)]">
          <div className="flex flex-wrap items-center justify-between gap-[var(--s2u)]">
            {contractsQuery.data && (
              <span
                className="text-xs text-[var(--fg3)]"
                data-testid="diagnostics-default-skill-transport"
              >
                {t("settings.diagnostics.defaultTransport")}:{" "}
                <code className="font-mono text-[var(--fg)]">
                  {contractsQuery.data.defaultSkillTransport}
                </code>
              </span>
            )}
            <Button
              type="button"
              size="sm"
              variant="outline"
              data-testid="diagnostics-contracts-refresh"
              disabled={contractsQuery.isFetching}
              onClick={() => void contractsQuery.refetch()}
            >
              <RefreshCw className="mr-1.5 size-3.5" />
              {t("settings.diagnostics.refresh")}
            </Button>
          </div>

          {contractsQuery.isPending ? (
            <p className="text-xs text-[var(--fg3)]">{t("settings.diagnostics.loading")}</p>
          ) : contractsQuery.isError ? (
            <p className="text-xs text-[var(--needs)]" data-testid="diagnostics-contracts-error">
              {t("settings.diagnostics.error")}:{" "}
              {contractsQuery.error instanceof Error
                ? contractsQuery.error.message
                : String(contractsQuery.error)}
            </p>
          ) : (
            <div className="space-y-[var(--s2u)]">
              {contractsQuery.data.contracts.map((contract) => (
                <ProviderContractCard
                  key={contract.id}
                  contract={contract}
                  expanded={expandedIds.has(contract.id)}
                  onToggle={() => toggleContract(contract.id)}
                />
              ))}
            </div>
          )}
        </div>
      </SettingsSection>
    </div>
  );
}

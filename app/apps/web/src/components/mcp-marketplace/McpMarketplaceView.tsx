import type {
  McpCatalogEntry,
  McpMarketplaceCategory,
  McpMarketplaceInstallView,
  McpVaultWarning,
} from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CloudDownload,
  PlugZap,
  Plus,
  RefreshCw,
  Search,
  Settings2,
  ShieldCheck,
  Trash2,
} from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { getCatalogCopy } from "@/components/channels/catalog-i18n";
import {
  type ExternalConnectorKind,
  type ExternalConnectorState,
  type ExternalConnectorStatus,
  MESSENGER_PROVIDER_LABELS,
} from "@/components/channels/channels-api";
import { ConnectWizardModal } from "@/components/channels/connect-wizard-modal";
import { unifiedConnectorsQuery } from "@/components/channels/unified-connectors";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useProviderChoices } from "@/lib/provider-choices";
import { McpBlockedNotice } from "./McpBlockedNotice";
import { McpCustomDialog } from "./McpCustomDialog";
import { type BotOptionItem, McpInstallDrawer } from "./McpInstallDrawer";
import { McpOAuthActions, McpOAuthBadge } from "./McpOAuthControls";
import { McpRemoteCatalogDialog } from "./McpRemoteCatalogDialog";
import { evaluateMcpInstallState, searchUsableMcpTools } from "./mcp-install-state";
import { useMcpOwnerAccess } from "./use-mcp-owner-access";

type MarketplaceFilterCategory = McpMarketplaceCategory | "all" | "social";

interface BuiltinConnectorCatalogEntry {
  readonly id: string;
  readonly kind: ExternalConnectorKind;
  readonly category: "collab_messenger" | "social";
  readonly titleKo: string;
  readonly summaryKo: string;
  readonly publisher: string;
  readonly transport: string;
  readonly tags: readonly string[];
}

const CATEGORY_OPTIONS: readonly { id: MarketplaceFilterCategory; label: string }[] = [
  { id: "all", label: "전체" },
  { id: "dev_code", label: "개발·코드" },
  { id: "docs_knowledge", label: "문서·지식" },
  { id: "collab_messenger", label: "협업·메신저" },
  { id: "social", label: "소셜" },
  { id: "data_db", label: "데이터·DB" },
  { id: "browser_qa", label: "브라우저·QA" },
  { id: "cloud_infra", label: "클라우드·인프라" },
];

const BUILTIN_CONNECTOR_ENTRIES: readonly BuiltinConnectorCatalogEntry[] = [
  {
    id: "gmail",
    kind: "gmail",
    category: "collab_messenger",
    titleKo: "Gmail",
    summaryKo: "읽기 · 검색 · 초안 · 승인 후 답장 발송을 지원합니다.",
    publisher: "Google",
    transport: "OAuth",
    tags: ["gmail", "지메일", "email", "mail", "메일", "google"],
  },
  {
    id: "telegram",
    kind: "telegram",
    category: "collab_messenger",
    titleKo: "Telegram",
    summaryKo: "Telegram 봇 메시지를 안전하게 수신하고 소유자 승인 후 답장합니다.",
    publisher: "Telegram",
    transport: "Long-polling",
    tags: ["telegram", "텔레그램", "messenger", "메신저", "chat", "bot"],
  },
  {
    id: "discord",
    kind: "discord",
    category: "collab_messenger",
    titleKo: "Discord",
    summaryKo: "Discord 서버·채널 메시지를 읽고 소유자 승인 후 답장합니다.",
    publisher: "Discord",
    transport: "Gateway WSS",
    tags: ["discord", "디스코드", "messenger", "메신저", "chat", "bot"],
  },
  {
    id: "x",
    kind: "x",
    category: "social",
    titleKo: "X (Twitter)",
    summaryKo: "X 게시물 초안을 작성하고 소유자 미리보기 승인 후 안전하게 발행합니다.",
    publisher: "X",
    transport: "OAuth",
    tags: ["x", "twitter", "트위터", "소셜", "social", "sns", "post"],
  },
  {
    id: "threads",
    kind: "threads",
    category: "social",
    titleKo: "Threads",
    summaryKo: "Threads 게시물 초안을 작성하고 소유자 승인 후 게시합니다.",
    publisher: "Meta",
    transport: "OAuth",
    tags: ["threads", "스레드", "meta", "소셜", "social", "sns"],
  },
  {
    id: "linkedin",
    kind: "linkedin",
    category: "social",
    titleKo: "LinkedIn",
    summaryKo: "LinkedIn 포스트·문서 슬라이드 초안을 작성하고 소유자 승인 후 게시합니다.",
    publisher: "LinkedIn",
    transport: "OAuth",
    tags: ["linkedin", "링크드인", "소셜", "social", "sns", "b2b"],
  },
];

const slackAliases = ["슬랙"];

function matchesSearchQuery(
  query: string,
  fields: readonly string[],
  tags: readonly string[],
): boolean {
  if (!query) return true;
  return (
    fields.some((field) => field.normalize().toLowerCase().includes(query)) ||
    tags.some((tag) => tag.normalize().toLowerCase().includes(query))
  );
}

function connectorStatusLabel(state: ExternalConnectorState | null): string {
  if (state === "connected") return "연결됨";
  if (state === "reconnecting") return "다시 연결 중";
  if (state === "paused") return "일시 멈춤";
  if (state === "error") return "연결 오류";
  return "공식 내장";
}

export interface McpMarketplaceViewProps {
  readonly bots?: readonly BotOptionItem[];
  readonly onManageChannels?: () => void;
  readonly projectId?: string | null;
}

export function McpMarketplaceView({
  bots = [],
  projectId = null,
  onManageChannels,
}: McpMarketplaceViewProps) {
  const client = useClient();
  const providerChoices = useProviderChoices({});
  const queryClient = useQueryClient();
  const [category, setCategory] = useState<MarketplaceFilterCategory>("all");
  const [search, setSearch] = useState("");
  const [toolSearch, setToolSearch] = useState("");
  const [remoteOpen, setRemoteOpen] = useState(false);
  const [customOpen, setCustomOpen] = useState(false);
  const [vaultWarnings, setVaultWarnings] = useState<readonly McpVaultWarning[]>([]);
  const owner = useMcpOwnerAccess();
  const [selectedEntry, setSelectedEntry] = useState<McpCatalogEntry | null>(null);
  const [selectedExisting, setSelectedExisting] = useState<McpMarketplaceInstallView | null>(null);
  const [wizardKind, setWizardKind] = useState<ExternalConnectorKind | null>(null);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [pendingTestIds, setPendingTestIds] = useState<ReadonlySet<string>>(() => new Set());
  const [pendingToggleIds, setPendingToggleIds] = useState<ReadonlySet<string>>(() => new Set());
  const [pendingUninstallIds, setPendingUninstallIds] = useState<ReadonlySet<string>>(
    () => new Set(),
  );
  const inFlightTestRef = useRef<Set<string>>(new Set());
  const inFlightToggleRef = useRef<Set<string>>(new Set());
  const inFlightUninstallRef = useRef<Set<string>>(new Set());

  const addPendingId = (
    setter: React.Dispatch<React.SetStateAction<ReadonlySet<string>>>,
    installId: string,
  ) => {
    setter((prev) => {
      if (prev.has(installId)) return prev;
      const next = new Set(prev);
      next.add(installId);
      return next;
    });
  };

  const removePendingId = (
    setter: React.Dispatch<React.SetStateAction<ReadonlySet<string>>>,
    installId: string,
  ) => {
    setter((prev) => {
      if (!prev.has(installId)) return prev;
      const next = new Set(prev);
      next.delete(installId);
      return next;
    });
  };

  const catalogQuery = useQuery({
    queryKey: ["mcp-marketplace", "catalog"],
    queryFn: () => client.mcpMarketplace.catalog(),
  });

  const installsQuery = useQuery({
    queryKey: ["mcp-marketplace", "installs"],
    queryFn: () => client.mcpMarketplace.installs(),
  });

  const connectorsQuery = useQuery(unifiedConnectorsQuery);

  const refreshAll = async () => {
    await Promise.all([catalogQuery.refetch(), installsQuery.refetch(), connectorsQuery.refetch()]);
  };

  const toggleMutation = useMutation({
    mutationFn: ({ installId, enabled }: { installId: string; enabled: boolean }) =>
      client.mcpMarketplace.toggleInstall(installId, { enabled }),
    onSuccess: (res) => {
      setActionError(null);
      setStatusMessage(
        `${res.install.titleKo} (${res.install.installId}) ${res.install.enabled ? "활성화됨" : "권한 철회·비활성화됨"}`,
      );
      void queryClient.invalidateQueries({ queryKey: ["mcp-marketplace", "installs"] });
    },
    onError: (err) => {
      setStatusMessage(null);
      setActionError(err instanceof Error ? err.message : String(err));
    },
    onSettled: (_data, _err, { installId }) => {
      inFlightToggleRef.current.delete(installId);
      removePendingId(setPendingToggleIds, installId);
    },
  });

  const testMutation = useMutation({
    mutationFn: (installId: string) => client.mcpMarketplace.testInstall(installId),
    onSuccess: (res) => {
      if (res.result.ok) {
        setActionError(null);
        setStatusMessage(
          res.result.toolCount > 0 || res.result.morePages
            ? `${res.install.titleKo} (${res.install.installId}) 연결 확인됨 (${res.result.toolCount}개 도구 · 사용 가능)`
            : `${res.install.titleKo} (${res.install.installId}) 연결되었으나 도구가 0개여서 사용할 수 없습니다.`,
        );
      } else {
        setStatusMessage(null);
        setActionError(
          `${res.install.titleKo} (${res.install.installId}) 연결 오류: ${res.result.error}`,
        );
      }
      void queryClient.invalidateQueries({ queryKey: ["mcp-marketplace", "installs"] });
    },
    onError: (err) => {
      setStatusMessage(null);
      setActionError(err instanceof Error ? err.message : String(err));
    },
    onSettled: (_data, _err, installId) => {
      inFlightTestRef.current.delete(installId);
      removePendingId(setPendingTestIds, installId);
    },
  });

  const uninstallMutation = useMutation({
    mutationFn: (installId: string) => client.mcpMarketplace.uninstall(installId),
    onSuccess: (res) => {
      setActionError(null);
      setStatusMessage(`MCP 서버(${res.installId})를 제거했습니다.`);
      if (selectedExisting?.installId === res.installId) {
        setSelectedEntry(null);
        setSelectedExisting(null);
      }
      void queryClient.invalidateQueries({ queryKey: ["mcp-marketplace", "installs"] });
      void queryClient.invalidateQueries({ queryKey: ["agent-config-mcp"] });
    },
    onError: (err) => {
      setStatusMessage(null);
      setActionError(err instanceof Error ? err.message : String(err));
    },
    onSettled: (_data, _err, installId) => {
      inFlightUninstallRef.current.delete(installId);
      removePendingId(setPendingUninstallIds, installId);
    },
  });

  const runTestInstall = (installId: string) => {
    if (inFlightTestRef.current.has(installId) || inFlightUninstallRef.current.has(installId)) {
      return;
    }
    inFlightTestRef.current.add(installId);
    addPendingId(setPendingTestIds, installId);
    testMutation.mutate(installId);
  };

  const runToggleInstall = (installId: string, enabled: boolean) => {
    if (inFlightToggleRef.current.has(installId) || inFlightUninstallRef.current.has(installId)) {
      return;
    }
    inFlightToggleRef.current.add(installId);
    addPendingId(setPendingToggleIds, installId);
    toggleMutation.mutate({ installId, enabled });
  };

  const runUninstall = (installId: string) => {
    if (
      inFlightUninstallRef.current.has(installId) ||
      inFlightTestRef.current.has(installId) ||
      inFlightToggleRef.current.has(installId)
    ) {
      return;
    }
    inFlightUninstallRef.current.add(installId);
    addPendingId(setPendingUninstallIds, installId);
    uninstallMutation.mutate(installId);
  };

  const entries = catalogQuery.data?.entries ?? [];
  const installs = installsQuery.data?.installs ?? [];
  const connectors = connectorsQuery.data?.connectors ?? [];
  const connectorGateBlocked = Boolean(connectorsQuery.data?.gate?.blocked);
  const usableToolMatches = useMemo(
    () => searchUsableMcpTools(installs, toolSearch),
    [installs, toolSearch],
  );

  const connectorByKind = useMemo(() => {
    const map = new Map<ExternalConnectorKind, ExternalConnectorStatus>();
    for (const connector of connectors) {
      map.set(connector.kind, connector);
    }
    return map;
  }, [connectors]);

  const { lang, t } = useI18n();
  const copy = getCatalogCopy(lang);
  const query = search.trim().normalize().toLowerCase();
  const showChannelManagement =
    Boolean(onManageChannels) &&
    query.length > 0 &&
    (category === "all" || category === "collab_messenger") &&
    matchesSearchQuery(query, [MESSENGER_PROVIDER_LABELS.slack], slackAliases);
  const filteredEntries = useMemo(() => {
    if (catalogQuery.isError) return [];
    return entries.filter((entry) => {
      if (category !== "all" && entry.category !== category) {
        return false;
      }
      return matchesSearchQuery(
        query,
        [entry.name, entry.titleKo, entry.summaryKo, entry.publisher],
        entry.id === "slack" ? [...entry.tags, ...slackAliases] : entry.tags,
      );
    });
  }, [entries, category, query, catalogQuery.isError]);

  const filteredConnectors = useMemo(() => {
    if (catalogQuery.isError) return [];
    return BUILTIN_CONNECTOR_ENTRIES.filter((entry) => {
      if (category !== "all" && entry.category !== category) {
        return false;
      }
      return matchesSearchQuery(
        query,
        [entry.id, entry.titleKo, entry.summaryKo, entry.publisher],
        entry.tags,
      );
    });
  }, [category, query, catalogQuery.isError]);

  return (
    <div className="flex flex-col gap-5" data-testid="mcp-marketplace-view">
      <div className="card flex flex-wrap items-center justify-between gap-3 p-4">
        <div>
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="text-sm font-bold text-fg">MCP · 커넥터 마켓플레이스</h2>
            <span className="badge text-3xs" data-testid="mcp-marketplace-scope-badge">
              {projectId ? `사용자 전역 설치 · 선택 프로젝트 ${projectId}` : "사용자 전역 설치"}
            </span>
          </div>
          <p className="mt-0.5 text-xs text-fg3">
            검증된 공식 MCP 도구와 메일·메신저·소셜 채널(Gmail · Telegram · Discord · X · Threads ·
            LinkedIn)을 안전하게 연결합니다.
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-[var(--s2u)]">
          <Button
            type="button"
            size="sm"
            variant="outline"
            disabled={owner.blocked}
            onClick={() => setCustomOpen(true)}
          >
            <Plus className="mr-1.5 size-3.5" />
            {t("mcp.custom.open")}
          </Button>
          <Button type="button" size="sm" variant="outline" onClick={() => setRemoteOpen(true)}>
            <CloudDownload className="mr-1.5 size-3.5" />
            {t("mcp.remote.open")}
          </Button>
          <Button
            type="button"
            size="sm"
            variant="outline"
            disabled={
              catalogQuery.isFetching || installsQuery.isFetching || connectorsQuery.isFetching
            }
            onClick={() => void refreshAll()}
          >
            <RefreshCw className="mr-1.5 size-3.5" />
            새로고침
          </Button>
        </div>
        {owner.reason ? (
          <p className="basis-full t-2xs text-needs" data-testid="mcp-owner-blocked">
            {owner.reason}
          </p>
        ) : null}
        {catalogQuery.data?.source === "remote_cached" && catalogQuery.data.remoteUpdatedAt ? (
          <p className="basis-full t-2xs text-fg3" data-testid="mcp-remote-catalog-active">
            {t("mcp.remote.active", {
              time: new Date(catalogQuery.data.remoteUpdatedAt).toLocaleString(lang),
            })}
          </p>
        ) : null}
        {catalogQuery.data?.hiddenEntries ? (
          <p className="basis-full t-2xs text-needs" data-testid="mcp-catalog-hidden">
            {t("mcp.remote.hidden", { count: catalogQuery.data.hiddenEntries })}
          </p>
        ) : null}
      </div>
      {customOpen ? (
        <McpCustomDialog
          existingIds={
            installsQuery.data
              ? new Set(installsQuery.data.installs.map((install) => install.installId))
              : null
          }
          onClose={() => setCustomOpen(false)}
          onInstalled={(install, warnings) => {
            setCustomOpen(false);
            setVaultWarnings(warnings);
            setActionError(null);
            setStatusMessage(t("mcp.custom.added", { name: install.titleKo }));
            void queryClient.invalidateQueries({ queryKey: ["mcp-marketplace", "installs"] });
            runTestInstall(install.installId);
          }}
        />
      ) : null}
      <McpRemoteCatalogDialog
        open={remoteOpen}
        onOpenChange={setRemoteOpen}
        onRefreshed={(result) => {
          setActionError(null);
          setStatusMessage(t("mcp.remote.loaded", { count: result.count }));
        }}
      />

      {actionError || catalogQuery.error || installsQuery.error ? (
        <div
          className="flex flex-col gap-[var(--s1_5u)] rounded-lg border border-[color-mix(in_oklch,var(--failed)_40%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-[var(--s3u)] py-[var(--s2u)] text-xs text-[var(--failed)]"
          data-testid="mcp-marketplace-error"
        >
          {actionError ? <div data-testid="mcp-marketplace-action-error">{actionError}</div> : null}
          {catalogQuery.error ? (
            <div data-testid="mcp-marketplace-catalog-error">
              카탈로그 조회 오류: {catalogQuery.error.message}
            </div>
          ) : null}
          {installsQuery.error ? (
            <div data-testid="mcp-marketplace-installs-error">
              설치 목록 조회 오류: {installsQuery.error.message}
            </div>
          ) : null}
        </div>
      ) : null}

      {statusMessage ? (
        <div className="well px-3 py-2 text-xs text-fg2" data-testid="mcp-marketplace-status">
          {statusMessage}
        </div>
      ) : null}

      {vaultWarnings.length > 0 ? (
        <div className="well px-3 py-2 text-xs text-needs" data-testid="mcp-vault-warnings">
          {vaultWarnings.map((warning) => (
            <p key={`${warning.code}:${warning.message}`} className="break-words">
              {t("mcp.vaultWarning", { message: warning.message })}
            </p>
          ))}
        </div>
      ) : null}

      {installs.length > 0 ? (
        <section className="card flex flex-col gap-3 p-4" data-testid="mcp-installed-section">
          <h3 className="text-xs font-bold text-fg2">설치된 MCP 서버 ({installs.length})</h3>
          <div className="flex flex-col gap-2">
            {installs.map((install) => {
              const catEntry = entries.find((e) => e.id === install.catalogId) ?? null;
              const evaluation = evaluateMcpInstallState(install);
              const testingThis = pendingTestIds.has(install.installId);
              const togglingThis = pendingToggleIds.has(install.installId);
              const uninstallingThis = pendingUninstallIds.has(install.installId);
              return (
                <div
                  key={install.installId}
                  data-testid={`mcp-installed-row-${install.installId}`}
                  className="well flex flex-col gap-[var(--s3u)] p-[var(--s3u)] sm:flex-row sm:flex-wrap sm:items-center sm:justify-between"
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="min-w-0 break-words text-xs font-semibold text-fg">
                        {install.titleKo}
                      </span>
                      <code
                        className="min-w-0 max-w-full break-all rounded border border-line bg-s2 px-1.5 py-0.5 font-mono text-3xs text-fg3"
                        data-testid={`mcp-install-id-${install.installId}`}
                      >
                        {install.installId}
                      </code>
                      <span
                        className={
                          evaluation.usability === "usable"
                            ? "badge text-2xs text-[var(--done)]"
                            : "badge text-2xs text-[var(--failed)]"
                        }
                        data-testid={`mcp-install-usability-${install.installId}`}
                      >
                        {evaluation.usabilityLabel}
                      </span>
                      <span
                        className="badge text-2xs"
                        data-testid={`mcp-install-connection-${install.installId}`}
                      >
                        {evaluation.connectionLabel}
                      </span>
                      <span
                        className="badge text-2xs"
                        data-testid={`mcp-install-permission-${install.installId}`}
                      >
                        {evaluation.permissionLabel}
                      </span>
                      <McpOAuthBadge install={install} />
                    </div>
                    <div className="mt-1 flex flex-wrap items-center gap-2 text-2xs text-fg3">
                      <span className="truncate font-mono">{install.pinnedVersion}</span>
                      <span data-testid={`mcp-install-providers-${install.installId}`}>
                        제공자:{" "}
                        {install.targetProviders.length > 0
                          ? install.targetProviders.map(providerChoices.label).join(" · ")
                          : "없음"}
                      </span>
                    </div>
                    {evaluation.unusableReason ? (
                      <div
                        className="mt-1 text-2xs text-fg3"
                        data-testid={`mcp-install-unusable-reason-${install.installId}`}
                      >
                        {evaluation.unusableReason}
                      </div>
                    ) : null}
                    <McpBlockedNotice
                      providers={(install.blockedProviders ?? []).map(
                        (blocked) => blocked.provider,
                      )}
                    />
                    {install.lastTestError ? (
                      <div
                        className="mt-1 text-2xs text-[var(--failed)]"
                        data-testid={`mcp-install-error-${install.installId}`}
                      >
                        {install.lastTestError}
                      </div>
                    ) : null}
                  </div>
                  <div className="flex flex-wrap items-center gap-[var(--s1_5u)] sm:shrink-0">
                    <Button
                      type="button"
                      size="xs"
                      variant="outline"
                      data-testid={`mcp-test-${install.installId}`}
                      disabled={testingThis || uninstallingThis}
                      onClick={() => runTestInstall(install.installId)}
                    >
                      <PlugZap className="mr-1 size-3" />
                      {testingThis ? "테스트 중…" : "연결 테스트"}
                    </Button>
                    <Button
                      type="button"
                      size="xs"
                      variant="outline"
                      data-testid={`mcp-toggle-${install.installId}`}
                      disabled={togglingThis || uninstallingThis}
                      onClick={() => runToggleInstall(install.installId, !install.enabled)}
                    >
                      {install.enabled ? "끄기" : "켜기"}
                    </Button>
                    <McpOAuthActions
                      install={install}
                      disabled={testingThis || uninstallingThis}
                      owner={owner}
                      onChanged={(message, warnings) => {
                        setVaultWarnings(warnings);
                        setActionError(null);
                        setStatusMessage(message);
                        void queryClient.invalidateQueries({
                          queryKey: ["mcp-marketplace", "installs"],
                        });
                      }}
                      onError={(message) => {
                        setStatusMessage(null);
                        setActionError(message);
                        void queryClient.invalidateQueries({
                          queryKey: ["mcp-marketplace", "installs"],
                        });
                      }}
                    />
                    {catEntry ? (
                      <Button
                        type="button"
                        size="xs"
                        variant="ghost"
                        data-testid={`mcp-configure-${install.installId}`}
                        disabled={uninstallingThis}
                        onClick={() => {
                          if (inFlightUninstallRef.current.has(install.installId)) return;
                          setSelectedEntry(catEntry);
                          setSelectedExisting(install);
                        }}
                      >
                        <Settings2 className="mr-1 size-3" />
                        설정
                      </Button>
                    ) : null}
                    <Button
                      type="button"
                      size="xs"
                      variant="ghost"
                      data-testid={`mcp-uninstall-${install.installId}`}
                      disabled={uninstallingThis || testingThis || togglingThis}
                      onClick={() => runUninstall(install.installId)}
                    >
                      <Trash2 className="mr-1 size-3 text-[var(--failed)]" />
                      제거
                    </Button>
                  </div>
                </div>
              );
            })}
          </div>
          <div className="well flex flex-col gap-2 p-3" data-testid="mcp-tool-search-section">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-xs font-semibold text-fg2">호출 가능한 MCP 도구 검색</span>
              <span className="text-2xs text-fg3" data-testid="mcp-tool-search-count">
                {usableToolMatches.length}개 도구
              </span>
            </div>
            <Input
              data-testid="mcp-tool-search-input"
              value={toolSearch}
              placeholder="도구 이름, 설명, 설치본 ID 검색"
              onChange={(e) => setToolSearch(e.target.value)}
            />
            {usableToolMatches.length === 0 ? (
              <div className="text-2xs text-fg3" data-testid="mcp-tool-search-empty">
                {toolSearch.trim()
                  ? "검색 조건에 맞는 호출 가능 도구가 없습니다."
                  : "호출 가능한 도구가 없습니다. 연결 시험을 통과하고 활성화된 설치본의 도구만 표시됩니다."}
              </div>
            ) : (
              <div className="flex flex-wrap gap-1.5" data-testid="mcp-tool-search-list">
                {usableToolMatches.map((match) => (
                  <span
                    key={`${match.installId}:${match.tool.name}`}
                    data-testid={`mcp-tool-item-${match.installId}-${match.tool.name}`}
                    title={match.tool.description ?? undefined}
                    className="badge max-w-full shrink whitespace-normal break-all font-mono text-3xs"
                  >
                    {match.tool.name} · {match.installId} · {match.permissionLabel}
                  </span>
                ))}
              </div>
            )}
          </div>
        </section>
      ) : null}

      <div className="flex flex-col gap-3">
        <div className="relative">
          <Search className="pointer-events-none absolute top-1/2 left-3 size-3.5 -translate-y-1/2 text-fg4" />
          <Input
            data-testid="mcp-marketplace-search"
            className="pl-8"
            value={search}
            placeholder="MCP·커넥터·소셜 이름·제공사 검색"
            onChange={(e) => setSearch(e.target.value)}
          />
        </div>

        <div className="flex flex-wrap gap-1.5" role="tablist" aria-label="MCP·커넥터 카테고리">
          {CATEGORY_OPTIONS.map((opt) => {
            const active = category === opt.id;
            return (
              <button
                key={opt.id}
                type="button"
                data-testid={`mcp-cat-${opt.id}`}
                onClick={() => setCategory(opt.id)}
                className={
                  active ? "chip border-fg/30 bg-s3 font-semibold text-fg" : "chip bg-s2 text-fg3"
                }
              >
                {opt.label}
              </button>
            );
          })}
        </div>

        {!showChannelManagement &&
        filteredEntries.length === 0 &&
        filteredConnectors.length === 0 ? (
          !catalogQuery.isError && (
            <div className="well p-4 text-xs text-fg3" data-testid="mcp-marketplace-empty">
              {entries.length === 0 && !search.trim()
                ? "카탈로그가 비어 있습니다. 새로고침을 눌러 주세요."
                : "검색 조건에 맞는 MCP·커넥터가 없습니다."}
            </div>
          )
        ) : (
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2" data-testid="mcp-catalog-grid">
            {showChannelManagement && (
              <div className="card flex flex-col justify-between gap-3 p-4">
                <div className="space-y-2">
                  <h3 className="t-ui font-semibold text-fg">{copy.slackChannelTitle}</h3>
                  <p className="text-xs text-fg2">{copy.channelManagementHint}</p>
                </div>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="self-end"
                  onClick={onManageChannels}
                >
                  {copy.openChannelManagement}
                </Button>
              </div>
            )}
            {filteredEntries.map((entry) => {
              const existing = installs.find((i) => i.catalogId === entry.id) ?? null;
              return (
                <div
                  key={entry.id}
                  data-testid={`mcp-card-${entry.id}`}
                  className="card flex flex-col justify-between gap-3 p-4"
                >
                  <div className="flex flex-col gap-2">
                    <div className="flex items-start justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="text-sm font-bold text-fg">{entry.titleKo}</span>
                        <code className="rounded-full border border-line bg-s2 px-2 py-0.5 font-mono text-3xs text-fg3">
                          {entry.transport === "streamable-http" ? "http" : entry.transport}
                        </code>
                      </div>
                      <span className="badge text-2xs">
                        <ShieldCheck className="size-3" />
                        {entry.trustTier === "verified_official"
                          ? "공식 검증"
                          : entry.trustTier === "verified_partner"
                            ? "파트너 검증"
                            : "버전 고정"}
                      </span>
                    </div>
                    <p className="text-xs text-fg2">{entry.summaryKo}</p>
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="badge text-2xs">
                        {entry.riskTier === "read_only"
                          ? "읽기 전용"
                          : "외부 변경 포함 · 승인 필요"}
                      </span>
                      <span className="badge text-2xs">
                        {entry.hostCompat === "both"
                          ? "공용"
                          : entry.hostCompat === "local_mac"
                            ? "로컬 맥북"
                            : "클라우드 VM"}
                      </span>
                      <span className="badge text-2xs">
                        {entry.requiredSecrets.length === 0 ? "키 불필요" : "자격 증명 필요"}
                      </span>
                    </div>
                  </div>
                  <div className="flex items-center justify-between gap-2 pt-1">
                    <span className="text-2xs text-fg3">{entry.publisher}</span>
                    <button
                      type="button"
                      data-testid={`mcp-install-open-${entry.id}`}
                      className={
                        existing
                          ? "rounded-lg border border-line2 bg-s2 px-3 py-1.5 text-xs font-semibold text-fg hover:bg-s3"
                          : "btn action px-3 py-1.5 text-xs"
                      }
                      onClick={() => {
                        setSelectedEntry(entry);
                        setSelectedExisting(existing);
                      }}
                    >
                      {existing ? "설치됨 · 설정" : "미리보기 · 설치"}
                    </button>
                  </div>
                </div>
              );
            })}
            {filteredConnectors.map((entry) => {
              const existing = connectorByKind.get(entry.kind) ?? null;
              const isConnected = existing?.state === "connected";
              return (
                <div
                  key={`connector-${entry.id}`}
                  data-testid={`mcp-connector-card-${entry.id}`}
                  className="card flex flex-col justify-between gap-3 p-4"
                >
                  <div className="flex flex-col gap-2">
                    <div className="flex items-start justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="text-sm font-bold text-fg">{entry.titleKo}</span>
                        <code className="rounded-full border border-line bg-s2 px-2 py-0.5 font-mono text-3xs text-fg3">
                          {entry.transport}
                        </code>
                      </div>
                      <span className="badge text-2xs">
                        <ShieldCheck className="size-3" />
                        {connectorStatusLabel(existing?.state ?? null)}
                      </span>
                    </div>
                    <p className="text-xs text-fg2">{entry.summaryKo}</p>
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="badge text-2xs">외부 변경 포함 · 승인 필요</span>
                      <span className="badge text-2xs">공용</span>
                      <span className="badge text-2xs">자격 증명 필요</span>
                      {existing?.accountLabel ? (
                        <span className="badge font-mono text-2xs">{existing.accountLabel}</span>
                      ) : null}
                    </div>
                  </div>
                  <div className="flex items-center justify-between gap-2 pt-1">
                    <span className="text-2xs text-fg3">{entry.publisher}</span>
                    <button
                      type="button"
                      data-testid={`mcp-connector-open-${entry.id}`}
                      className={
                        isConnected
                          ? "rounded-lg border border-line2 bg-s2 px-3 py-1.5 text-xs font-semibold text-fg hover:bg-s3"
                          : "btn action px-3 py-1.5 text-xs"
                      }
                      onClick={() => setWizardKind(entry.kind)}
                    >
                      {isConnected ? "연결됨 · 관리" : "연결하기"}
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>

      <McpInstallDrawer
        entry={selectedEntry}
        existingInstall={selectedExisting}
        projectId={projectId}
        bots={bots}
        onClose={() => {
          setSelectedEntry(null);
          setSelectedExisting(null);
        }}
        onInstalled={(installed) => {
          setActionError(null);
          setStatusMessage(
            `${installed.titleKo} (${installed.installId}) 설치가 완료되었습니다. 연결 시험 후 사용할 수 있습니다.`,
          );
          void queryClient.invalidateQueries({ queryKey: ["agent-config-mcp"] });
          void refreshAll();
        }}
      />

      {wizardKind ? (
        <ConnectWizardModal
          key={wizardKind}
          open
          initialKind={wizardKind}
          gateBlocked={connectorGateBlocked}
          oauthConfiguredProviders={connectorsQuery.data?.oauthConfiguredProviders}
          onClose={() => setWizardKind(null)}
          onConnected={async (connectedKind) => {
            const connectedEntry = BUILTIN_CONNECTOR_ENTRIES.find(
              (item) => item.kind === connectedKind,
            );
            setStatusMessage(
              connectedEntry
                ? `${connectedEntry.titleKo} 커넥터가 연결되었습니다.`
                : "커넥터가 연결되었습니다.",
            );
            await refreshAll();
          }}
        />
      ) : null}
    </div>
  );
}

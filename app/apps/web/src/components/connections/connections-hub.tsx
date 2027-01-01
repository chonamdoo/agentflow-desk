import type { McpCatalogEntry, McpMarketplaceInstallView, McpVaultWarning } from "@codeden/contracts";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ChevronDown,
  ChevronRight,
  CloudDownload,
  Lock,
  Mail,
  MessageSquare,
  Plus,
  RefreshCw,
  Search,
  Share2,
  Webhook,
  Wrench,
  X,
} from "lucide-react";
import { useCallback, useMemo, useRef, useState } from "react";
import { ActionTicketsPanel } from "@/components/channels/action-tickets-panel";
import {
  confirmChannelPairing,
  configureChannelConnector,
  deleteUnifiedConnector,
  type ExternalConnectorKind,
  type ExternalConnectorStatus,
  fetchChannelConnectors,
  fetchChannelIngressSummary,
  fetchChannelPairings,
  fetchChannelTickets,
  isMessengerAdapterStatus,
  issueChannelTicket,
  type MessengerAdapterStatus,
  type MessengerProvider,
  removeChannelConnector,
  requestChannelPairing,
  revokeChannelPairing,
  revokeChannelTicket,
  sendChannelTicketCard,
  simulateChannelInbound,
  syncConnector,
  testChannelConnector,
  testUnifiedConnector,
} from "@/components/channels/channels-api";
import { ConnectWizardModal } from "@/components/channels/connect-wizard-modal";
import { ConnectorCards } from "@/components/channels/connector-cards";
import { ConnectorCatalog } from "@/components/channels/connector-catalog";
import { DeviceAsk } from "@/components/channels/device-ask";
import { InboundInspectorPanel } from "@/components/channels/inbound-inspector-panel";
import { PairingsPanel } from "@/components/channels/pairings-panel";
import { linkImapAccount, PersonalFailure } from "@/components/channels/personal-api";
import { PersonalManager } from "@/components/channels/personal-manager";
import { TelegramReceiveSwitches } from "@/components/channels/telegram-receive-switches";
import { unifiedConnectorsQuery } from "@/components/channels/unified-connectors";
import { McpBlockedNotice } from "@/components/mcp-marketplace/McpBlockedNotice";
import { McpCustomDialog } from "@/components/mcp-marketplace/McpCustomDialog";
import { type BotOptionItem, McpInstallDrawer } from "@/components/mcp-marketplace/McpInstallDrawer";
import { McpOAuthActions, McpOAuthBadge } from "@/components/mcp-marketplace/McpOAuthControls";
import { McpRemoteCatalogDialog } from "@/components/mcp-marketplace/McpRemoteCatalogDialog";
import {
  evaluateMcpInstallState,
  searchUsableMcpTools,
} from "@/components/mcp-marketplace/mcp-install-state";
import { useMcpOwnerAccess } from "@/components/mcp-marketplace/use-mcp-owner-access";
import { LIVE_BOTS, useSidebarBots } from "@/components/shell/sidebar/sidebar-bots";
import { useClient } from "@/lib/api";
import { useClientDisconnected } from "@/lib/offline-guard";
import { cn } from "@/lib/utils";
import { useConnectionStore } from "@/stores/connection";
import {
  checkExternalBotRoomAccess,
  connectionsCapabilitiesQuery,
  externalBotRoomNamesQuery,
  externalPairedBotsQuery,
  issueExternalBotPairingCode,
  pairExternalBot,
  revokeExternalBot,
} from "./connections-api";
import {
  buildExternalBotCatalog,
  capabilityChannelIdForCatalogId,
  CHANNEL_DEFINITIONS,
  channelCapabilitiesByCatalogId,
  type ChannelCatalogId,
  channelDefinitionById,
  channelStatusMeta,
  type ConnectionsTab,
  type EffectiveChannelDefinition,
  type ExternalBotEntry,
  mapExternalPairedBotToEntry,
  mcpScopeLabel,
  mcpScopeSummary,
  resolveEffectiveChannelDef,
} from "./connections-model";
import { ExternalBotsTab, type ExternalBotsLoadState } from "./external-bots-tab";
import { NaraSwitch } from "./nara-switch";

export type AdvancedChannelTab = "connectors" | "pairings" | "tickets" | "inbound" | "catalog";

export interface ConnectionsHubProps {
  readonly initialTab?: ConnectionsTab;
  readonly activeTab?: ConnectionsTab;
  readonly initialAdvancedTab?: AdvancedChannelTab;
  readonly bots?: readonly BotOptionItem[];
  readonly pairedExternalBots?: readonly ExternalBotEntry[];
  readonly onTabChange?: (tab: ConnectionsTab) => void;
  readonly onOpenExternalBotRoom?: (roomId: string) => void;
  readonly onDisconnectExternalBot?: (botId: string) => void;
}

interface ChannelRowItem {
  readonly rowKey: string;
  readonly def: EffectiveChannelDefinition;
  readonly unified: ExternalConnectorStatus | undefined;
  readonly messenger: MessengerAdapterStatus | undefined;
  readonly state: ExternalConnectorStatus["state"] | "unconnected";
  readonly status: ReturnType<typeof channelStatusMeta>;
  readonly accountLabel: string | null;
  readonly connected: boolean;
}

interface WizardTarget {
  readonly key: string;
  readonly kind: ExternalConnectorKind;
  readonly connectorId: string | null;
  readonly label: string | null;
  readonly accountLabel: string | null;
  readonly allowlist: ExternalConnectorStatus["allowlist"] | null;
}

function isMessengerKind(kind: ChannelCatalogId): kind is MessengerProvider {
  return (
    kind === "telegram" || kind === "slack" || kind === "discord" || kind === "whatsapp"
  );
}

function channelIcon(category: EffectiveChannelDefinition["category"]) {
  if (category === "email") return Mail;
  if (category === "social") return Share2;
  if (category === "webhook") return Webhook;
  return MessageSquare;
}

function toneClass(tone: "neutral" | "muted" | "error" | "amber"): string {
  if (tone === "error") return "text-[var(--failed)]";
  if (tone === "amber") return "text-[var(--amb)]";
  if (tone === "neutral") return "text-[var(--fg2)]";
  return "text-[var(--fg3)]";
}

function searchMatches(query: string, fields: readonly string[]): boolean {
  if (!query) return true;
  return fields.some((field) => field.normalize("NFC").toLowerCase().includes(query));
}

function messengerToConnectorState(
  adapter: MessengerAdapterStatus | undefined,
): "connected" | "paused" | "error" | "unconnected" {
  if (!adapter || !adapter.configured) return "unconnected";
  if (adapter.lastError) return "error";
  return adapter.enabled ? "connected" : "paused";
}

export function ConnectionsHub({
  initialTab = "mcp",
  activeTab: controlledTab,
  initialAdvancedTab,
  bots: botsProp,
  pairedExternalBots,
  onTabChange,
  onOpenExternalBotRoom,
  onDisconnectExternalBot,
}: ConnectionsHubProps) {
  const client = useClient();
  const queryClient = useQueryClient();
  const serverDisconnected = useClientDisconnected();
  const roomAuthRequired = useConnectionStore((s) => s.auth === "unauthorized");
  const owner = useMcpOwnerAccess();
  const sidebarBots = useSidebarBots(LIVE_BOTS && botsProp === undefined);
  const bots = useMemo<readonly BotOptionItem[]>(() => {
    if (botsProp !== undefined) return botsProp;
    return (sidebarBots.data?.bots ?? []).map((bot) => ({
      botId: bot.botId,
      name: bot.displayName,
    }));
  }, [botsProp, sidebarBots.data?.bots]);
  const [localTab, setLocalTab] = useState<ConnectionsTab>(initialTab);
  const activeTab = controlledTab ?? localTab;
  const [search, setSearch] = useState("");
  const [toolSearch, setToolSearch] = useState("");
  const [toolSearchOpen, setToolSearchOpen] = useState(false);
  const [mcpCatalogOpen, setMcpCatalogOpen] = useState(false);
  const [personalOpen, setPersonalOpen] = useState(false);
  const [advancedOpen, setAdvancedOpen] = useState(Boolean(initialAdvancedTab));
  const [advancedTab, setAdvancedTab] = useState<AdvancedChannelTab>(
    initialAdvancedTab ?? "pairings",
  );
  const [connectorCardsEdit, setConnectorCardsEdit] = useState<{
    readonly provider: MessengerProvider;
    readonly seq: number;
  } | null>(null);
  const [previewCatalogEmail, setPreviewCatalogEmail] = useState(false);
  const [selectedInstallId, setSelectedInstallId] = useState<string | null | "closed">(null);
  const [selectedChannelKey, setSelectedChannelKey] = useState<string | null | "closed">(null);
  const [customScopeInstallId, setCustomScopeInstallId] = useState<string | null>(null);
  const [customScopeBotIds, setCustomScopeBotIds] = useState<string[]>([]);
  const [confirmDisconnectMcpId, setConfirmDisconnectMcpId] = useState<string | null>(null);
  const [confirmDisconnectChannelKey, setConfirmDisconnectChannelKey] = useState<string | null>(
    null,
  );
  const [drawerEntry, setDrawerEntry] = useState<McpCatalogEntry | null>(null);
  const [drawerExisting, setDrawerExisting] = useState<McpMarketplaceInstallView | null>(null);
  const [drawerInitialScopeMode, setDrawerInitialScopeMode] = useState<
    "all" | "selected" | undefined
  >(undefined);
  const [customOpen, setCustomOpen] = useState(false);
  const [remoteOpen, setRemoteOpen] = useState(false);
  const [wizardTarget, setWizardTarget] = useState<WizardTarget | null>(null);
  const [noticeState, setNoticeState] = useState<{
    readonly text: string;
    readonly tab?: ConnectionsTab;
  } | null>(null);
  const [errorText, setErrorText] = useState<string | null>(null);
  const [vaultWarnings, setVaultWarnings] = useState<readonly McpVaultWarning[]>([]);
  const [busyChannelId, setBusyChannelId] = useState<string | null>(null);
  const [revokingExternalBotId, setRevokingExternalBotId] = useState<string | null>(null);
  const hubMountedRef = useRef(true);
  const hubMountRef = useCallback((node: HTMLDivElement | null) => {
    hubMountedRef.current = node !== null;
  }, []);
  const externalRevokeSeqRef = useRef(0);
  const setNotice = (text: string | null, tab?: ConnectionsTab) => {
    setNoticeState(text === null ? null : tab ? { text, tab } : { text });
  };

  const useLiveExternalBots = pairedExternalBots === undefined;
  const catalogQuery = useQuery({
    queryKey: ["mcp-marketplace", "catalog"],
    queryFn: () => client.mcpMarketplace.catalog(),
    enabled: activeTab === "mcp",
  });
  const installsQuery = useQuery({
    queryKey: ["mcp-marketplace", "installs"],
    queryFn: () => client.mcpMarketplace.installs(),
    enabled: activeTab === "mcp",
  });
  const capabilitiesQuery = useQuery(connectionsCapabilitiesQuery);
  const externalBotsQuery = useQuery({
    ...externalPairedBotsQuery,
    enabled: activeTab === "external-bots" && useLiveExternalBots,
  });
  const externalRoomNamesQuery = useQuery({
    ...externalBotRoomNamesQuery,
    enabled: activeTab === "external-bots" && useLiveExternalBots && !serverDisconnected && !roomAuthRequired,
  });
  const unifiedQuery = useQuery(unifiedConnectorsQuery);
  const messengerQuery = useQuery({
    queryKey: ["channels", "connectors"],
    queryFn: ({ signal }) => fetchChannelConnectors(signal),
  });
  const ingressQuery = useQuery({
    queryKey: ["channels", "ingress"],
    queryFn: ({ signal }) => fetchChannelIngressSummary(signal),
    enabled: activeTab === "channels",
    retry: false,
  });
  const pairingsQuery = useQuery({
    queryKey: ["channels", "pairings"],
    queryFn: ({ signal }) => fetchChannelPairings(signal),
    enabled:
      activeTab === "channels" &&
      advancedOpen &&
      (advancedTab === "pairings" || advancedTab === "tickets"),
  });
  const ticketsQuery = useQuery({
    queryKey: ["channels", "tickets"],
    queryFn: ({ signal }) => fetchChannelTickets(signal),
    enabled: activeTab === "channels" && advancedOpen && advancedTab === "tickets",
  });

  const catalogEntries = catalogQuery.data?.entries ?? [];
  const installs = installsQuery.data?.installs ?? [];
  const unifiedConnectors = unifiedQuery.data?.connectors ?? [];
  const capabilitiesData = capabilitiesQuery.data ?? null;
  const hasServerCapabilities = capabilitiesData !== null;
  const capabilitiesFetchError = capabilitiesQuery.isError;
  const capabilityMap = useMemo(
    () => channelCapabilitiesByCatalogId(capabilitiesData),
    [capabilitiesData],
  );
  const externalBotCatalog = useMemo(
    () => buildExternalBotCatalog(capabilitiesData),
    [capabilitiesData],
  );
  const gate = unifiedQuery.data?.gate ?? null;
  const gateFetchError = unifiedQuery.isError;
  const gateBlocked =
    gateFetchError ||
    unifiedQuery.isPending ||
    gate?.blocked !== false ||
    capabilitiesFetchError ||
    capabilitiesQuery.isPending;
  const oauthConfiguredProviders = unifiedQuery.data?.oauthConfiguredProviders ?? [];
  const webhookConfigured = ingressQuery.data?.webhookIngress?.configured === true;
  const messengerAdapters = useMemo(
    () =>
      Array.isArray(messengerQuery.data?.connectors)
        ? messengerQuery.data.connectors.filter(isMessengerAdapterStatus)
        : [],
    [messengerQuery.data?.connectors],
  );
  const recentEvents = messengerQuery.data?.recentEvents ?? [];

  const refreshChannels = async (cancelPending = false) => {
    if (cancelPending) {
      await Promise.all([
        queryClient.cancelQueries({ queryKey: unifiedConnectorsQuery.queryKey }),
        queryClient.cancelQueries({ queryKey: ["channels", "connectors"] }),
      ]);
    }
    await Promise.all([
      unifiedQuery.refetch(),
      messengerQuery.refetch(),
      ...(activeTab === "channels" ? [ingressQuery.refetch()] : []),
      ...(activeTab === "channels" &&
      advancedOpen &&
      (advancedTab === "pairings" || advancedTab === "tickets")
        ? [pairingsQuery.refetch()]
        : []),
      ...(activeTab === "channels" && advancedOpen && advancedTab === "tickets"
        ? [ticketsQuery.refetch()]
        : []),
    ]);
  };

  const refreshAll = async (cancelPending = false) => {
    await Promise.all([
      capabilitiesQuery.refetch(),
      ...(activeTab === "mcp" ? [catalogQuery.refetch(), installsQuery.refetch()] : []),
      ...(activeTab === "external-bots" && useLiveExternalBots
        ? [
            externalBotsQuery.refetch(),
            ...(!serverDisconnected && !roomAuthRequired
              ? [externalRoomNamesQuery.refetch()]
              : []),
          ]
        : []),
      refreshChannels(cancelPending),
    ]);
  };

  const toggleMcpMutation = useMutation({
    mutationFn: (patch: { installId: string; enabled?: boolean; targetBotIds?: string[] }) =>
      client.mcpMarketplace.toggleInstall(patch.installId, {
        ...(patch.enabled !== undefined ? { enabled: patch.enabled } : {}),
        ...(patch.targetBotIds !== undefined ? { targetBotIds: patch.targetBotIds } : {}),
      }),
    onSuccess: (res, vars) => {
      setErrorText(null);
      if (vars.targetBotIds !== undefined) {
        setCustomScopeInstallId(null);
        setNotice(`${res.install.titleKo} 봇 적용 범위를 저장했어요.`);
      } else {
        setNotice(
          `${res.install.titleKo} 도구를 ${res.install.enabled ? "켰어요" : "껐어요"}.`,
        );
      }
      void queryClient.invalidateQueries({ queryKey: ["mcp-marketplace", "installs"] });
    },
    onError: (err) => {
      setNotice(null);
      setErrorText(err instanceof Error ? err.message : String(err));
    },
  });

  const testMcpMutation = useMutation({
    mutationFn: (installId: string) => client.mcpMarketplace.testInstall(installId),
    onSuccess: (res) => {
      if (res.result.ok) {
        setErrorText(null);
        setNotice(
          res.result.toolCount > 0 || res.result.morePages
            ? `${res.install.titleKo} 연결을 확인했어요. (${res.result.toolCount}개 도구)`
            : `${res.install.titleKo}에 연결됐지만 지금은 쓸 수 있는 도구가 없어요.`,
        );
      } else {
        setNotice(null);
        setErrorText(`${res.install.titleKo} 연결 확인에 실패했어요: ${res.result.error}`);
      }
      void queryClient.invalidateQueries({ queryKey: ["mcp-marketplace", "installs"] });
    },
    onError: (err) => {
      setNotice(null);
      setErrorText(err instanceof Error ? err.message : String(err));
    },
  });

  const uninstallMcpMutation = useMutation({
    mutationFn: (installId: string) => client.mcpMarketplace.uninstall(installId),
    onSuccess: (res) => {
      setErrorText(null);
      setConfirmDisconnectMcpId(null);
      if (selectedInstallId === res.installId) setSelectedInstallId(null);
      setNotice("도구 연결을 끊었어요.");
      void queryClient.invalidateQueries({ queryKey: ["mcp-marketplace", "installs"] });
      void queryClient.invalidateQueries({ queryKey: ["agent-config-mcp"] });
    },
    onError: (err) => {
      setNotice(null);
      setErrorText(err instanceof Error ? err.message : String(err));
    },
  });

  const messengerByProvider = useMemo(() => {
    const map = new Map<MessengerProvider, MessengerAdapterStatus>();
    for (const item of messengerAdapters) {
      map.set(item.provider, item);
    }
    return map;
  }, [messengerAdapters]);

  const channelRows = useMemo<ChannelRowItem[]>(() => {
    const rows: ChannelRowItem[] = [];
    const seenKinds = new Set<ExternalConnectorKind>();
    const seenMessengerIds = new Set<string>();
    for (const unified of unifiedConnectors) {
      seenKinds.add(unified.kind);
      const baseDef = channelDefinitionById(unified.kind);
      const def = resolveEffectiveChannelDef(
        baseDef,
        capabilityMap.get(capabilityChannelIdForCatalogId(baseDef.id)),
        unified.scopes,
        hasServerCapabilities,
      );
      const candidateMessenger = isMessengerKind(unified.kind)
        ? messengerByProvider.get(unified.kind)
        : undefined;
      const messenger =
        candidateMessenger && candidateMessenger.connectorId === unified.id
          ? candidateMessenger
          : undefined;
      if (messenger?.connectorId) {
        seenMessengerIds.add(`${messenger.provider}:${messenger.connectorId}`);
      }
      const state = unified.state;
      const hasError = Boolean(unified.lastError || messenger?.lastError);
      const status = channelStatusMeta(def, state, hasError);
      const connected =
        state === "connected" ||
        state === "paused" ||
        state === "reconnecting" ||
        state === "error";
      rows.push({
        rowKey: unified.id,
        def,
        unified,
        messenger,
        state,
        status,
        accountLabel: unified.accountLabel ?? (unified.label !== def.title ? unified.label : null),
        connected,
      });
    }
    for (const baseDef of CHANNEL_DEFINITIONS) {
      const def = resolveEffectiveChannelDef(
        baseDef,
        capabilityMap.get(capabilityChannelIdForCatalogId(baseDef.id)),
        undefined,
        hasServerCapabilities,
      );
      const messenger = isMessengerKind(def.id) ? messengerByProvider.get(def.id) : undefined;
      const messengerKey = messenger?.connectorId
        ? `${messenger.provider}:${messenger.connectorId}`
        : null;
      const hasSeparateMessengerError = Boolean(
        messenger?.lastError && (!messengerKey || !seenMessengerIds.has(messengerKey)),
      );
      const seenThisKind = def.id !== "signed_webhook" && seenKinds.has(def.id);
      if (seenThisKind && !hasSeparateMessengerError) {
        continue;
      }
      const rowKey =
        seenThisKind && messenger?.connectorId
          ? `${def.id}:adapter:${messenger.connectorId}`
          : def.id;
      const state = messenger
        ? messengerToConnectorState(messenger)
        : def.id === "signed_webhook" && webhookConfigured
          ? "connected"
          : "unconnected";
      const hasError = Boolean(messenger?.lastError);
      const status = channelStatusMeta(def, state, hasError);
      const connected = state === "connected" || state === "paused" || state === "error";
      rows.push({
        rowKey,
        def,
        unified: undefined,
        messenger,
        state,
        status,
        accountLabel: messenger && seenThisKind ? messenger.connectorId : null,
        connected,
      });
    }
    return rows;
  }, [
    unifiedConnectors,
    messengerByProvider,
    webhookConfigured,
    capabilityMap,
    hasServerCapabilities,
  ]);

  const channelActionCount = channelRows.filter((row) => row.status.needsAction).length;
  const query = search.trim().normalize("NFC").toLowerCase();

  const filteredInstalls = installs.filter((item) =>
    searchMatches(query, [item.titleKo, item.name, item.installId, item.publisher]),
  );
  const installedCatalogIds = new Set(installs.map((item) => item.catalogId));
  const filteredCatalogEntries = catalogEntries.filter(
    (entry) =>
      !installedCatalogIds.has(entry.id) &&
      searchMatches(query, [entry.titleKo, entry.name, entry.summaryKo, entry.publisher, ...entry.tags]),
  );
  const usableToolMatches = useMemo(
    () => searchUsableMcpTools(installs, toolSearch),
    [installs, toolSearch],
  );

  const selectedInstall =
    selectedInstallId === "closed"
      ? null
      : selectedInstallId
        ? (installs.find((item) => item.installId === selectedInstallId) ?? installs[0] ?? null)
        : (installs[0] ?? null);

  const filteredChannels = channelRows.filter((row) =>
    searchMatches(query, [
      row.def.title,
      row.def.shortSummary,
      row.accountLabel ?? "",
      row.unified?.label ?? "",
      row.unified?.id ?? "",
      ...row.def.keywords,
    ]),
  );
  const actionChannels = filteredChannels.filter((row) => row.status.needsAction);
  const activeChannels = filteredChannels.filter(
    (row) => row.connected && !row.status.needsAction,
  );
  const availableChannels = filteredChannels.filter((row) => !row.connected);

  const selectedChannel =
    selectedChannelKey === "closed"
      ? null
      : selectedChannelKey
        ? (channelRows.find((row) => row.rowKey === selectedChannelKey) ??
          channelRows.find((row) => row.def.id === selectedChannelKey) ??
          null)
        : (actionChannels[0] ?? activeChannels[0] ?? null);

  const selectTab = (next: ConnectionsTab) => {
    if (controlledTab === undefined) setLocalTab(next);
    setSearch("");
    setErrorText(null);
    setNotice(null);
    onTabChange?.(next);
  };

  const handleTestUnified = async (connectorId: string, label: string) => {
    setBusyChannelId(connectorId);
    setErrorText(null);
    setNotice(null);
    try {
      const res = await testUnifiedConnector(connectorId);
      if (res.ok) {
        setNotice(`${label} 연결을 확인했어요.`);
      } else {
        setErrorText(`${label} 연결 확인에 실패했어요: ${res.error ?? "오류"}`);
      }
      await refreshAll();
    } catch (err) {
      setErrorText(err instanceof Error ? err.message : "연결 확인에 실패했어요.");
    } finally {
      setBusyChannelId(null);
    }
  };

  const handleSyncEmail = async (connectorId: string, label: string) => {
    if (gateBlocked) {
      setErrorText("안전 잠금 상태에서는 동기화할 수 없어요.");
      return;
    }
    setBusyChannelId(connectorId);
    setErrorText(null);
    setNotice(null);
    try {
      const res = await syncConnector(connectorId);
      setNotice(`${label} 동기화를 마쳤어요. 새 메시지 ${res.fetchedCount}건`);
      await refreshAll();
    } catch (err) {
      setErrorText(err instanceof Error ? err.message : "동기화에 실패했어요.");
    } finally {
      setBusyChannelId(null);
    }
  };

  const handleLinkImapPersonal = async (connectorId: string) => {
    if (gateBlocked) {
      setErrorText("안전 잠금 상태에서는 개인 메일에 연결할 수 없어요.");
      return;
    }
    setBusyChannelId(connectorId);
    setErrorText(null);
    setNotice(null);
    try {
      await linkImapAccount(new AbortController().signal, connectorId);
      setNotice("개인 메일에 연결했어요.");
    } catch (err) {
      const reason = err instanceof PersonalFailure ? err.message : "unavailable";
      setErrorText(
        reason === "already_linked"
          ? "이미 개인 메일에 연결돼 있어요."
          : `개인 메일에 연결하지 못했어요: ${reason}`,
      );
    } finally {
      setBusyChannelId(null);
    }
  };

  const handleDisconnectChannel = async (row: ChannelRowItem) => {
    if (gateBlocked) {
      setConfirmDisconnectChannelKey(null);
      setErrorText("안전 잠금 상태에서는 연결을 끊을 수 없어요.");
      return;
    }
    setErrorText(null);
    setNotice(null);
    const key = row.unified?.id ?? row.def.id;
    setBusyChannelId(key);
    try {
      let disconnected = false;
      if (row.unified) {
        const res = await deleteUnifiedConnector(row.unified.id);
        if (!res.ok) {
          setErrorText("연결 상태가 이미 바뀌었어요. 새로고침해 주세요.");
        } else {
          disconnected = true;
        }
      } else if (row.messenger && isMessengerKind(row.def.id)) {
        const res = await removeChannelConnector(row.def.id, row.messenger.connectorId);
        if (!res.ok) {
          setErrorText("연결 상태가 이미 바뀌었어요. 새로고침해 주세요.");
        } else {
          disconnected = true;
        }
      }
      setConfirmDisconnectChannelKey(null);
      if (disconnected) {
        if (selectedChannelKey === row.rowKey) setSelectedChannelKey("closed");
        setNotice(`${row.def.title} 연결을 끊었어요.`);
      }
      await refreshChannels();
    } catch (err) {
      setErrorText(err instanceof Error ? err.message : "연결을 끊지 못했어요.");
    } finally {
      setBusyChannelId(null);
    }
  };

  const resolvedExternalBots = useMemo<readonly ExternalBotEntry[]>(() => {
    if (pairedExternalBots !== undefined) return pairedExternalBots;
    if (externalBotsQuery.data?.kind !== "ok") return [];
    const roomNames = externalRoomNamesQuery.data;
    return externalBotsQuery.data.bots.map((bot) => mapExternalPairedBotToEntry(bot, roomNames));
  }, [pairedExternalBots, externalBotsQuery.data, externalRoomNamesQuery.data]);

  const externalBotsLoadState: ExternalBotsLoadState = !useLiveExternalBots
    ? "ok"
    : externalBotsQuery.isError
      ? "error"
      : externalBotsQuery.isPending
        ? "loading"
        : (externalBotsQuery.data?.kind ?? "loading");

  const externalBotsLoadMessage = !useLiveExternalBots
    ? null
    : externalBotsQuery.isError
      ? "외부 봇 연결 목록을 불러오지 못했어요. 확인될 때까지 연결 변경을 멈춰요."
      : externalBotsQuery.data && externalBotsQuery.data.kind !== "ok"
        ? externalBotsQuery.data.message
        : null;

  const handleRevokeExternalBot = async (botId: string) => {
    if (onDisconnectExternalBot) {
      onDisconnectExternalBot(botId);
      return;
    }
    if (!useLiveExternalBots) return;
    if (
      capabilitiesQuery.isPending ||
      capabilitiesFetchError ||
      capabilitiesData?.externalBots.oneClickRevoke !== true
    ) {
      throw new Error("외부 봇 연결 해제 권한을 확인하지 못했어요.");
    }
    const seq = ++externalRevokeSeqRef.current;
    setRevokingExternalBotId(botId);
    setErrorText(null);
    setNotice(null);
    try {
      await revokeExternalBot(botId);
      if (hubMountedRef.current && externalRevokeSeqRef.current === seq) {
        setNotice("외부 봇 연결을 끊었어요.", "external-bots");
      }
      await externalBotsQuery.refetch();
    } finally {
      if (hubMountedRef.current && externalRevokeSeqRef.current === seq) {
        setRevokingExternalBotId(null);
      }
    }
  };

  const visibleNotice =
    noticeState && (!noticeState.tab || noticeState.tab === activeTab) ? noticeState.text : null;

  const searchPlaceholder =
    activeTab === "mcp"
      ? "도구 찾기"
      : activeTab === "channels"
        ? "메신저·이메일 찾기"
        : "외부 봇 찾기";

  return (
    <div ref={hubMountRef} className="flex flex-col gap-5" data-testid="connections-hub">
      <div
        role="tablist"
        aria-label="연결 분류"
        className="grid grid-cols-3 gap-1 rounded-[var(--r-md)] bg-[var(--s1)] p-1"
      >
        {(
          [
            { id: "mcp", label: "도구 MCP" },
            {
              id: "channels",
              label:
                channelActionCount > 0
                  ? `메신저·이메일 채널 ${channelActionCount}`
                  : "메신저·이메일 채널",
            },
            { id: "external-bots", label: "외부 봇 연결" },
          ] as const
        ).map((tab) => {
          const active = activeTab === tab.id;
          return (
            <button
              key={tab.id}
              type="button"
              role="tab"
              aria-selected={active}
              data-testid={`connections-tab-${tab.id}`}
              onClick={() => selectTab(tab.id)}
              className={cn(
                "min-h-9 truncate rounded-[var(--r-sm)] px-3 text-[length:var(--t-ui)] transition-colors outline-none focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)]",
                active
                  ? "bg-[var(--s3)] font-semibold text-[var(--fg)]"
                  : "font-medium text-[var(--fg3)] hover:text-[var(--fg)]",
              )}
            >
              {tab.label}
            </button>
          );
        })}
      </div>

      <div className="flex flex-wrap items-center gap-2">
        <label className="flex min-h-10 min-w-0 flex-1 items-center gap-2 rounded-[var(--r-md)] bg-[var(--s1)] px-3 text-[var(--fg3)] focus-within:bg-[var(--s2)]">
          <Search className="size-4 shrink-0" aria-hidden="true" />
          <input
            type="search"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
            aria-label={searchPlaceholder}
            placeholder={searchPlaceholder}
            data-testid="connections-search-input"
            className="min-w-0 flex-1 border-0 bg-transparent text-[length:var(--t-body)] text-[var(--fg)] outline-none placeholder:text-[var(--fg3)]"
          />
        </label>
        {activeTab === "mcp" ? (
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              disabled={owner.blocked}
              data-testid="connections-mcp-custom-btn"
              onClick={() => setCustomOpen(true)}
              className="inline-flex min-h-10 items-center gap-1.5 rounded-[var(--r-md)] bg-[var(--s1)] px-3 text-[length:var(--t-ui)] font-medium text-[var(--fg2)] hover:bg-[var(--s2)] hover:text-[var(--fg)] disabled:opacity-50"
            >
              <Plus className="size-3.5" aria-hidden="true" />
              <span>직접 추가</span>
            </button>
            <button
              type="button"
              data-testid="connections-mcp-remote-btn"
              onClick={() => setRemoteOpen(true)}
              className="inline-flex min-h-10 items-center gap-1.5 rounded-[var(--r-md)] bg-[var(--s1)] px-3 text-[length:var(--t-ui)] font-medium text-[var(--fg2)] hover:bg-[var(--s2)] hover:text-[var(--fg)]"
            >
              <CloudDownload className="size-3.5" aria-hidden="true" />
              <span>원격 목록</span>
            </button>
          </div>
        ) : activeTab === "channels" ? (
          <button
            type="button"
            disabled={gateBlocked}
            data-testid="channels-open-wizard-btn"
            onClick={() =>
              setWizardTarget({
                key: `new:slack:${Date.now()}`,
                kind: "slack",
                connectorId: null,
                label: null,
                accountLabel: null,
                allowlist: null,
              })
            }
            className="inline-flex min-h-10 items-center gap-1.5 rounded-[var(--r-md)] bg-[var(--s1)] px-3 text-[length:var(--t-ui)] font-medium text-[var(--fg2)] hover:bg-[var(--s2)] hover:text-[var(--fg)] disabled:opacity-50"
          >
            <Plus className="size-3.5" aria-hidden="true" />
            <span>연결 마법사</span>
          </button>
        ) : null}
        <button
          type="button"
          aria-label="새로고침"
          data-testid="connections-refresh-btn"
          onClick={() => void refreshAll(true)}
          className="grid size-10 shrink-0 place-items-center rounded-[var(--r-md)] bg-[var(--s1)] text-[var(--fg3)] hover:bg-[var(--s2)] hover:text-[var(--fg)]"
        >
          <RefreshCw
            className={cn(
              "size-4",
              (capabilitiesQuery.isFetching ||
                unifiedQuery.isFetching ||
                messengerQuery.isFetching ||
                (activeTab === "mcp" && (catalogQuery.isFetching || installsQuery.isFetching)) ||
                (activeTab === "external-bots" &&
                  (externalBotsQuery.isFetching || externalRoomNamesQuery.isFetching))) &&
                "animate-spin",
            )}
            aria-hidden="true"
          />
        </button>
      </div>

      {visibleNotice ? (
        <div
          data-testid="connections-notice"
          className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-2.5 text-[length:var(--t-ui)] text-[var(--fg2)]"
        >
          {visibleNotice}
        </div>
      ) : null}

      {errorText ? (
        <div
          data-testid="connections-error"
          className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-2.5 text-[length:var(--t-ui)] text-[var(--failed)]"
        >
          {errorText}
        </div>
      ) : null}

      {vaultWarnings.length > 0 ? (
        <div
          data-testid="connections-vault-warnings"
          className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-2.5 text-[length:var(--t-2xs)] text-[var(--amb)]"
        >
          {vaultWarnings.map((warning) => (
            <p key={`${warning.code}:${warning.message}`}>{warning.message}</p>
          ))}
        </div>
      ) : null}

      {activeTab === "mcp" ? (
        <div
          className="grid grid-cols-1 gap-6 lg:grid-cols-[minmax(0,1fr)_320px]"
          data-testid="connections-mcp-panel"
        >
          <div className="flex min-w-0 flex-col gap-6">
            {owner.reason ? (
              <p className="text-[length:var(--t-2xs)] text-[var(--amb)]">{owner.reason}</p>
            ) : null}

            <section className="flex flex-col gap-1">
              <h3 className="px-2 pb-1 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
                연결된 도구 {filteredInstalls.length}
              </h3>
              {filteredInstalls.length > 0 ? (
                <div className="flex flex-col divide-y divide-[var(--line)] overflow-hidden rounded-[var(--r-md)] bg-[var(--s1)]">
                  {filteredInstalls.map((install) => {
                    const selected = selectedInstall?.installId === install.installId;
                    const evaluation = evaluateMcpInstallState(install);
                    return (
                      <div
                        key={install.installId}
                        role="button"
                        tabIndex={0}
                        data-testid={`connections-mcp-row-${install.installId}`}
                        aria-current={selected ? "true" : undefined}
                        onClick={() => {
                          setConfirmDisconnectMcpId(null);
                          setSelectedInstallId(install.installId);
                        }}
                        onKeyDown={(event) => {
                          if (event.target !== event.currentTarget) return;
                          if (event.key === "Enter" || event.key === " ") {
                            event.preventDefault();
                            setConfirmDisconnectMcpId(null);
                            setSelectedInstallId(install.installId);
                          }
                        }}
                        className={cn(
                          "flex min-h-14 cursor-pointer items-center gap-3 px-4 py-3 transition-colors outline-none focus-visible:outline-[length:var(--border-focus)] focus-visible:outline-solid focus-visible:outline-[var(--fg3)]",
                          selected ? "bg-[var(--s2)]" : "hover:bg-[var(--hov)]",
                        )}
                      >
                        <Wrench className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
                        <div className="min-w-0 flex-1">
                          <div className="truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                            {install.titleKo}
                          </div>
                          <div className="truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                            {mcpScopeLabel(install.targetBotIds)} ·{" "}
                            {install.enabled ? evaluation.connectionLabel : "꺼져 있어요"}
                          </div>
                        </div>
                        <NaraSwitch
                          checked={install.enabled}
                          disabled={toggleMcpMutation.isPending}
                          ariaLabel={`${install.titleKo} 켜기 또는 끄기`}
                          testId={`connections-mcp-toggle-${install.installId}`}
                          onCheckedChange={(enabled) =>
                            toggleMcpMutation.mutate({ installId: install.installId, enabled })
                          }
                        />
                      </div>
                    );
                  })}
                </div>
              ) : (
                <div className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-4 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                  연결된 도구가 없어요. 아래에서 필요한 도구를 추가할 수 있어요.
                </div>
              )}
            </section>

            <section className="flex flex-col gap-1">
              <h3 className="px-2 pb-1 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
                더 연결하기
              </h3>
              {filteredCatalogEntries.length > 0 ? (
                <div className="flex flex-col divide-y divide-[var(--line)] overflow-hidden rounded-[var(--r-md)] bg-[var(--s1)]">
                  {filteredCatalogEntries.map((entry) => (
                    <div
                      key={entry.id}
                      data-testid={`connections-mcp-catalog-${entry.id}`}
                      className="flex min-h-14 items-center gap-3 px-4 py-3"
                    >
                      <Wrench className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                          {entry.titleKo}
                        </div>
                        <div className="truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                          {entry.summaryKo}
                        </div>
                      </div>
                      <button
                        type="button"
                        data-testid={`connections-mcp-add-${entry.id}`}
                        onClick={() => {
                          setDrawerEntry(entry);
                          setDrawerExisting(null);
                          setDrawerInitialScopeMode(undefined);
                        }}
                        className="min-h-8 shrink-0 rounded-[var(--r-md)] px-3 text-[length:var(--t-ui)] font-medium text-[var(--fg2)] hover:bg-[var(--s2)] hover:text-[var(--fg)]"
                      >
                        추가
                      </button>
                    </div>
                  ))}
                </div>
              ) : (
                <div className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-4 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                  추가할 수 있는 도구가 없어요.
                </div>
              )}
            </section>

            {installs.length > 0 ? (
              <section className="rounded-[var(--r-md)] bg-[var(--s1)]">
                <button
                  type="button"
                  aria-expanded={toolSearchOpen}
                  onClick={() => setToolSearchOpen((prev) => !prev)}
                  className="flex min-h-11 w-full items-center gap-2 px-4 text-left text-[length:var(--t-ui)] font-medium text-[var(--fg2)] hover:text-[var(--fg)]"
                >
                  {toolSearchOpen ? (
                    <ChevronDown className="size-4 shrink-0 text-[var(--fg3)]" />
                  ) : (
                    <ChevronRight className="size-4 shrink-0 text-[var(--fg3)]" />
                  )}
                  <span>호출 가능한 도구 검색 ({usableToolMatches.length})</span>
                </button>
                {toolSearchOpen ? (
                  <div className="flex flex-col gap-2 border-t border-[var(--line)] p-4">
                    <input
                      type="search"
                      value={toolSearch}
                      onChange={(event) => setToolSearch(event.target.value)}
                      placeholder="도구 이름 검색"
                      className="min-h-9 rounded-[var(--r-md)] bg-[var(--s2)] px-3 text-[length:var(--t-ui)] text-[var(--fg)] outline-none placeholder:text-[var(--fg3)]"
                    />
                    {usableToolMatches.length > 0 ? (
                      <div className="flex flex-wrap gap-1.5">
                        {usableToolMatches.map((match) => (
                          <span
                            key={`${match.installId}:${match.tool.name}`}
                            className="rounded-[var(--r-sm)] bg-[var(--s2)] px-2 py-1 font-mono text-[length:var(--t-2xs)] text-[var(--fg2)]"
                          >
                            {match.tool.name} · {match.titleKo}
                          </span>
                        ))}
                      </div>
                    ) : (
                      <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                        연결 확인이 끝난 도구가 아직 없어요.
                      </p>
                    )}
                  </div>
                ) : null}
              </section>
            ) : null}

            <section className="rounded-[var(--r-md)] bg-[var(--s1)]">
              <button
                type="button"
                aria-expanded={mcpCatalogOpen}
                data-testid="connections-mcp-agent-config-toggle"
                onClick={() => setMcpCatalogOpen((prev) => !prev)}
                className="flex min-h-11 w-full items-center gap-2 px-4 text-left text-[length:var(--t-ui)] font-medium text-[var(--fg2)] hover:text-[var(--fg)]"
              >
                {mcpCatalogOpen ? (
                  <ChevronDown className="size-4 shrink-0 text-[var(--fg3)]" />
                ) : (
                  <ChevronRight className="size-4 shrink-0 text-[var(--fg3)]" />
                )}
                <span>고급 · 프로바이더별 MCP 서버 · 웹훅 카탈로그</span>
              </button>
              {mcpCatalogOpen ? (
                <div className="border-t border-[var(--line)] p-4">
                  <ConnectorCatalog
                    onManageChannels={() => {
                      setMcpCatalogOpen(false);
                      selectTab("channels");
                    }}
                  />
                </div>
              ) : null}
            </section>
          </div>

          {selectedInstall ? (
            <aside
              aria-label={selectedInstall.titleKo}
              data-testid="connections-mcp-detail-panel"
              className="flex h-fit flex-col gap-5 rounded-[var(--r-lg)] bg-[var(--s1)] p-5"
            >
              {(() => {
                const evaluation = evaluateMcpInstallState(selectedInstall);
                const scopeMode = mcpScopeSummary(selectedInstall.targetBotIds);
                const catalogEntry =
                  catalogEntries.find((entry) => entry.id === selectedInstall.catalogId) ?? null;
                const customScopeActive = customScopeInstallId === selectedInstall.installId;
                return (
                  <>
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex min-w-0 items-center gap-2.5">
                        <Wrench className="size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                        <h4 className="truncate text-[length:var(--t-title)] font-semibold text-[var(--fg)]">
                          {selectedInstall.titleKo}
                        </h4>
                      </div>
                      <button
                        type="button"
                        aria-label="상세 닫기"
                        onClick={() => setSelectedInstallId("closed")}
                        className="grid size-8 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
                      >
                        <X className="size-4" aria-hidden="true" />
                      </button>
                    </div>

                    <dl className="grid grid-cols-[72px_minmax(0,1fr)] gap-x-3 gap-y-2 text-[length:var(--t-ui)]">
                      <dt className="text-[var(--fg3)]">상태</dt>
                      <dd
                        className={cn(
                          "flex flex-wrap items-center gap-1.5 font-medium",
                          evaluation.usability === "usable"
                            ? "text-[var(--diff-add)]"
                            : "text-[var(--fg2)]",
                        )}
                      >
                        <span>
                          {selectedInstall.enabled ? evaluation.connectionLabel : "꺼짐"}
                        </span>
                        <McpOAuthBadge install={selectedInstall} />
                      </dd>
                      <dt className="text-[var(--fg3)]">권한</dt>
                      <dd className="text-[var(--fg)]">{evaluation.permissionLabel}</dd>
                      <dt className="text-[var(--fg3)]">버전</dt>
                      <dd className="truncate font-mono text-[length:var(--t-2xs)] text-[var(--fg2)]">
                        {selectedInstall.pinnedVersion}
                      </dd>
                    </dl>

                    {selectedInstall.transport !== "stdio" ? (
                      <div className="flex flex-wrap items-center gap-1.5">
                        <McpOAuthActions
                          install={selectedInstall}
                          disabled={
                            testMcpMutation.isPending || uninstallMcpMutation.isPending
                          }
                          owner={owner}
                          onChanged={(message, warnings) => {
                            setVaultWarnings(warnings);
                            setErrorText(null);
                            setNotice(message);
                            void queryClient.invalidateQueries({
                              queryKey: ["mcp-marketplace", "installs"],
                            });
                          }}
                          onError={(message) => {
                            setNotice(null);
                            setErrorText(message);
                            void queryClient.invalidateQueries({
                              queryKey: ["mcp-marketplace", "installs"],
                            });
                          }}
                        />
                      </div>
                    ) : null}

                    {evaluation.unusableReason ? (
                      <p className="rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2.5 text-[length:var(--t-2xs)] text-[var(--fg2)]">
                        {evaluation.unusableReason}
                      </p>
                    ) : null}
                    <McpBlockedNotice
                      providers={(selectedInstall.blockedProviders ?? []).map(
                        (blocked) => blocked.provider,
                      )}
                    />

                    <div className="flex flex-col gap-2">
                      <h5 className="text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
                        쓸 수 있는 봇
                      </h5>
                      <div
                        role="radiogroup"
                        aria-label="쓸 수 있는 봇 범위"
                        className="flex flex-col gap-1.5"
                      >
                        <button
                          type="button"
                          role="radio"
                          aria-checked={!customScopeActive && scopeMode === "all"}
                          data-testid="connections-mcp-scope-all"
                          onClick={() => {
                            if (catalogEntry) {
                              setDrawerEntry(catalogEntry);
                              setDrawerExisting(selectedInstall);
                              setDrawerInitialScopeMode("all");
                            } else {
                              setCustomScopeInstallId(null);
                              toggleMcpMutation.mutate({
                                installId: selectedInstall.installId,
                                targetBotIds: [],
                              });
                            }
                          }}
                          className="flex items-start gap-2.5 rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2.5 text-left"
                        >
                          <span
                            className={cn(
                              "mt-0.5 grid size-4 shrink-0 place-items-center rounded-[var(--r-pill)] border",
                              !customScopeActive && scopeMode === "all"
                                ? "border-[var(--action)] bg-[var(--action)]"
                                : "border-[var(--fg3)]",
                            )}
                          >
                            {!customScopeActive && scopeMode === "all" ? (
                              <span className="size-1.5 rounded-[var(--r-pill)] bg-[var(--action-ink)]" />
                            ) : null}
                          </span>
                          <span className="min-w-0">
                            <span className="block text-[length:var(--t-ui)] font-medium text-[var(--fg)]">
                              모든 허용된 봇
                            </span>
                            <span className="block text-[length:var(--t-2xs)] text-[var(--fg3)]">
                              권한이 있는 봇이라면 바로 쓸 수 있어요
                            </span>
                          </span>
                        </button>
                        <button
                          type="button"
                          role="radio"
                          aria-checked={customScopeActive || scopeMode === "selected"}
                          data-testid="connections-mcp-scope-selected"
                          onClick={() => {
                            if (catalogEntry) {
                              setDrawerEntry(catalogEntry);
                              setDrawerExisting(selectedInstall);
                              setDrawerInitialScopeMode("selected");
                            } else {
                              setCustomScopeInstallId(selectedInstall.installId);
                              setCustomScopeBotIds([...selectedInstall.targetBotIds]);
                            }
                          }}
                          className="flex items-start gap-2.5 rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2.5 text-left"
                        >
                          <span
                            className={cn(
                              "mt-0.5 grid size-4 shrink-0 place-items-center rounded-[var(--r-pill)] border",
                              customScopeActive || scopeMode === "selected"
                                ? "border-[var(--action)] bg-[var(--action)]"
                                : "border-[var(--fg3)]",
                            )}
                          >
                            {customScopeActive || scopeMode === "selected" ? (
                              <span className="size-1.5 rounded-[var(--r-pill)] bg-[var(--action-ink)]" />
                            ) : null}
                          </span>
                          <span className="min-w-0">
                            <span className="block text-[length:var(--t-ui)] font-medium text-[var(--fg)]">
                              선택한 봇만
                            </span>
                            <span className="block text-[length:var(--t-2xs)] text-[var(--fg3)]">
                              지정한 봇에게만 이 도구를 열어요
                            </span>
                          </span>
                        </button>
                      </div>
                      {customScopeActive && !catalogEntry ? (
                        <div className="flex flex-col gap-2 rounded-[var(--r-md)] bg-[var(--s2)] p-3">
                          {bots.length > 0 ? (
                            <div className="flex flex-wrap gap-1.5">
                              {bots.map((bot) => {
                                const active = customScopeBotIds.includes(bot.botId);
                                return (
                                  <button
                                    key={bot.botId}
                                    type="button"
                                    onClick={() =>
                                      setCustomScopeBotIds((prev) =>
                                        prev.includes(bot.botId)
                                          ? prev.filter((id) => id !== bot.botId)
                                          : [...prev, bot.botId],
                                      )
                                    }
                                    className={cn(
                                      "rounded-[var(--r-sm)] px-2.5 py-1 text-[length:var(--t-2xs)] font-medium",
                                      active
                                        ? "bg-[var(--action)] text-[var(--action-ink)]"
                                        : "bg-[var(--s3)] text-[var(--fg2)]",
                                    )}
                                  >
                                    {bot.name}
                                  </button>
                                );
                              })}
                            </div>
                          ) : (
                            <p className="text-[length:var(--t-2xs)] text-[var(--fg3)]">
                              아직 만들었거나 고를 수 있는 봇이 없어요.
                            </p>
                          )}
                          {customScopeBotIds.length === 0 ? (
                            <p className="text-[length:var(--t-2xs)] text-[var(--amb)]">
                              봇을 1개 이상 선택해야 저장할 수 있어요.
                            </p>
                          ) : null}
                          <div className="flex items-center justify-end gap-2">
                            <button
                              type="button"
                              onClick={() => setCustomScopeInstallId(null)}
                              className="min-h-8 rounded-[var(--r-md)] px-2.5 text-[length:var(--t-2xs)] text-[var(--fg3)] hover:text-[var(--fg)]"
                            >
                              취소
                            </button>
                            <button
                              type="button"
                              data-testid="connections-mcp-scope-save-btn"
                              disabled={
                                customScopeBotIds.length === 0 || toggleMcpMutation.isPending
                              }
                              onClick={() =>
                                toggleMcpMutation.mutate({
                                  installId: selectedInstall.installId,
                                  targetBotIds: customScopeBotIds,
                                })
                              }
                              className="min-h-8 rounded-[var(--r-md)] bg-[var(--action)] px-3 text-[length:var(--t-2xs)] font-semibold text-[var(--action-ink)] disabled:opacity-50"
                            >
                              범위 저장
                            </button>
                          </div>
                        </div>
                      ) : null}
                    </div>

                    {confirmDisconnectMcpId === selectedInstall.installId ? (
                      <div className="flex flex-col gap-2 rounded-[var(--r-md)] bg-[var(--s2)] p-3">
                        <p className="text-[length:var(--t-2xs)] text-[var(--fg2)]">
                          이 도구의 연결을 끊을까요?
                        </p>
                        <div className="flex items-center justify-end gap-2">
                          <button
                            type="button"
                            onClick={() => setConfirmDisconnectMcpId(null)}
                            className="min-h-8 rounded-[var(--r-md)] px-3 text-[length:var(--t-2xs)] text-[var(--fg3)] hover:text-[var(--fg)]"
                          >
                            취소
                          </button>
                          <button
                            type="button"
                            data-testid="connections-mcp-disconnect-confirm"
                            onClick={() => uninstallMcpMutation.mutate(selectedInstall.installId)}
                            className="min-h-8 rounded-[var(--r-md)] bg-[var(--action)] px-3 text-[length:var(--t-2xs)] font-semibold text-[var(--action-ink)]"
                          >
                            연결 끊기
                          </button>
                        </div>
                      </div>
                    ) : (
                      <div className="flex items-center gap-2 border-t border-[var(--line)] pt-4">
                        <button
                          type="button"
                          data-testid="connections-mcp-test-btn"
                          disabled={testMcpMutation.isPending}
                          onClick={() => testMcpMutation.mutate(selectedInstall.installId)}
                          className="min-h-9 flex-1 rounded-[var(--r-md)] bg-[var(--action)] px-4 text-[length:var(--t-ui)] font-semibold text-[var(--action-ink)] disabled:opacity-50"
                        >
                          {testMcpMutation.isPending ? "확인 중…" : "지금 확인"}
                        </button>
                        <button
                          type="button"
                          data-testid="connections-mcp-disconnect-btn"
                          onClick={() => setConfirmDisconnectMcpId(selectedInstall.installId)}
                          className="min-h-9 rounded-[var(--r-md)] px-3 text-[length:var(--t-ui)] font-medium text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
                        >
                          연결 끊기
                        </button>
                      </div>
                    )}
                  </>
                );
              })()}
            </aside>
          ) : null}
        </div>
      ) : null}

      {activeTab === "channels" ? (
        <div
          className="grid grid-cols-1 gap-6 lg:grid-cols-[minmax(0,1fr)_320px]"
          data-testid="connections-channels-panel"
        >
          <div className="flex min-w-0 flex-col gap-6">
            {capabilitiesFetchError ? (
              <div
                data-testid="connections-capabilities-error"
                className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-3 text-[length:var(--t-ui)] text-[var(--failed)]"
              >
                연결 가능 기능 상태를 확인하지 못했어요. 확인될 때까지 연결 변경과 외부 전송을 멈춰요.
              </div>
            ) : null}

            {gateFetchError ? (
              <div
                data-testid="connections-gate-error"
                className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-3 text-[length:var(--t-ui)] text-[var(--failed)]"
              >
                안전 잠금 상태를 확인하지 못했어요. 확인될 때까지 외부 전송과 설정 변경을 멈춰요.
              </div>
            ) : gate?.blocked ? (
              <div
                data-testid="connections-gate-blocked"
                className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-3 text-[length:var(--t-ui)] text-[var(--amb)]"
              >
                지금은 안전 잠금 상태라서 외부 전송과 설정 변경이 잠시 멈춰 있어요.
              </div>
            ) : null}

            <TelegramReceiveSwitches
              connectors={unifiedConnectors}
              gate={gate}
              blocked={gateBlocked}
              onReload={refreshChannels}
            />

            {actionChannels.length > 0 ? (
              <section className="flex flex-col gap-1" data-testid="channels-action-needed-section">
                <h3 className="px-2 pb-1 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
                  조치 필요 {actionChannels.length}
                </h3>
                <div className="flex flex-col divide-y divide-[var(--line)] overflow-hidden rounded-[var(--r-md)] bg-[var(--s1)]">
                  {actionChannels.map((row) => {
                    const Icon = channelIcon(row.def.category);
                    const selected = selectedChannel?.rowKey === row.rowKey;
                    return (
                      <button
                        key={row.rowKey}
                        type="button"
                        data-testid={`connections-channel-row-${row.rowKey}`}
                        aria-current={selected ? "true" : undefined}
                        onClick={() => {
                          setConfirmDisconnectChannelKey(null);
                          setSelectedChannelKey(row.rowKey);
                        }}
                        className={cn(
                          "flex min-h-14 w-full items-center gap-3 px-4 py-3 text-left transition-colors",
                          selected ? "bg-[var(--s2)]" : "hover:bg-[var(--hov)]",
                        )}
                      >
                        <Icon className="size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                        <span className="min-w-0 flex-1">
                          <span className="block truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                            {row.def.title}
                          </span>
                          <span className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                            {row.accountLabel ?? row.def.shortSummary}
                          </span>
                        </span>
                        <span
                          className={cn(
                            "shrink-0 text-[length:var(--t-2xs)] font-medium",
                            toneClass(row.status.tone),
                          )}
                        >
                          {row.status.label}
                        </span>
                      </button>
                    );
                  })}
                </div>
              </section>
            ) : null}

            <section className="flex flex-col gap-1" data-testid="channels-active-section">
              <h3 className="px-2 pb-1 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
                사용 중 {activeChannels.length}
              </h3>
              {activeChannels.length > 0 ? (
                <div className="flex flex-col divide-y divide-[var(--line)] overflow-hidden rounded-[var(--r-md)] bg-[var(--s1)]">
                  {activeChannels.map((row) => {
                    const Icon = channelIcon(row.def.category);
                    const selected = selectedChannel?.rowKey === row.rowKey;
                    return (
                      <button
                        key={row.rowKey}
                        type="button"
                        data-testid={`connections-channel-row-${row.rowKey}`}
                        aria-current={selected ? "true" : undefined}
                        onClick={() => {
                          setConfirmDisconnectChannelKey(null);
                          setSelectedChannelKey(row.rowKey);
                        }}
                        className={cn(
                          "flex min-h-14 w-full items-center gap-3 px-4 py-3 text-left transition-colors",
                          selected ? "bg-[var(--s2)]" : "hover:bg-[var(--hov)]",
                        )}
                      >
                        <Icon className="size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                        <span className="min-w-0 flex-1">
                          <span className="block truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                            {row.def.title}
                          </span>
                          <span className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                            {row.def.shortSummary}
                            {row.accountLabel ? ` · ${row.accountLabel}` : ""}
                          </span>
                        </span>
                        <span
                          className={cn(
                            "shrink-0 text-[length:var(--t-2xs)] font-medium",
                            toneClass(row.status.tone),
                          )}
                        >
                          {row.status.label}
                        </span>
                      </button>
                    );
                  })}
                </div>
              ) : (
                <div className="rounded-[var(--r-md)] bg-[var(--s1)] px-4 py-4 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                  아직 연결한 메신저나 이메일 채널이 없어요.
                </div>
              )}
            </section>

            <section className="rounded-[var(--r-md)] bg-[var(--s1)]" data-testid="channels-personal-section">
              <button
                type="button"
                aria-expanded={personalOpen}
                data-testid="channels-personal-toggle"
                onClick={() => setPersonalOpen((prev) => !prev)}
                className="flex min-h-12 w-full items-center gap-2.5 px-4 text-left text-[length:var(--t-ui)] font-medium text-[var(--fg)] hover:bg-[var(--hov)]"
              >
                {personalOpen ? (
                  <ChevronDown className="size-4 shrink-0 text-[var(--fg3)]" />
                ) : (
                  <ChevronRight className="size-4 shrink-0 text-[var(--fg3)]" />
                )}
                <span className="flex-1">내 계정과 일정</span>
                <span className="text-[length:var(--t-2xs)] text-[var(--fg3)]">메일 · 캘린더 · 연락처</span>
              </button>
              {personalOpen ? (
                <div className="flex flex-col gap-4 border-t border-[var(--line)] p-4">
                  <PersonalManager blocked={gateBlocked} />
                  <DeviceAsk />
                </div>
              ) : null}
            </section>

            <section className="flex flex-col gap-1" data-testid="channels-more-section">
              <h3 className="px-2 pb-1 text-[length:var(--t-2xs)] font-medium text-[var(--fg3)]">
                더 연결하기
              </h3>
              <div className="flex flex-col divide-y divide-[var(--line)] overflow-hidden rounded-[var(--r-md)] bg-[var(--s1)]">
                {availableChannels.map((row) => {
                  const Icon = channelIcon(row.def.category);
                  const selected = selectedChannel?.rowKey === row.rowKey;
                  return (
                    <button
                      key={row.rowKey}
                      type="button"
                      data-testid={`connections-channel-row-${row.rowKey}`}
                      aria-current={selected ? "true" : undefined}
                      onClick={() => {
                        setConfirmDisconnectChannelKey(null);
                        setSelectedChannelKey(row.rowKey);
                      }}
                      className={cn(
                        "flex min-h-14 w-full items-center gap-3 px-4 py-3 text-left transition-colors",
                        selected ? "bg-[var(--s2)]" : "hover:bg-[var(--hov)]",
                      )}
                    >
                      <Icon className="size-4 shrink-0 text-[var(--fg3)]" aria-hidden="true" />
                      <span className="min-w-0 flex-1">
                        <span className="block truncate text-[length:var(--t-body)] font-medium text-[var(--fg)]">
                          {row.def.title}
                        </span>
                        <span className="block truncate text-[length:var(--t-2xs)] text-[var(--fg3)]">
                          {row.def.shortSummary}
                        </span>
                      </span>
                      <span className="shrink-0 text-[length:var(--t-ui)] font-medium text-[var(--fg2)]">
                        추가
                      </span>
                    </button>
                  );
                })}
              </div>
            </section>

            <section className="rounded-[var(--r-md)] bg-[var(--s1)]">
              <button
                type="button"
                aria-expanded={advancedOpen}
                data-testid="channels-advanced-toggle"
                onClick={() => {
                  if (advancedOpen) setConnectorCardsEdit(null);
                  setAdvancedOpen((prev) => !prev);
                }}
                className="flex min-h-11 w-full items-center gap-2 px-4 text-left text-[length:var(--t-ui)] font-medium text-[var(--fg2)] hover:text-[var(--fg)]"
              >
                {advancedOpen ? (
                  <ChevronDown className="size-4 shrink-0 text-[var(--fg3)]" />
                ) : (
                  <ChevronRight className="size-4 shrink-0 text-[var(--fg3)]" />
                )}
                <span>고급 설정 · 채널 카드 · 페어링 · 승인 티켓 · 수신 검사 · 카탈로그</span>
              </button>
              {advancedOpen ? (
                <div className="flex flex-col gap-4 border-t border-[var(--line)] p-4">
                  <div
                    role="tablist"
                    aria-label="고급 채널 관리"
                    className="flex flex-wrap gap-1 rounded-[var(--r-md)] bg-[var(--s2)] p-1"
                  >
                    {(
                      [
                        { id: "connectors", label: "채널 카드" },
                        { id: "pairings", label: "페어링" },
                        { id: "tickets", label: "승인 티켓" },
                        { id: "inbound", label: "수신 검사" },
                        { id: "catalog", label: "카탈로그 · 웹훅 · 메일" },
                      ] as const
                    ).map((sub) => (
                      <button
                        key={sub.id}
                        type="button"
                        role="tab"
                        aria-selected={advancedTab === sub.id}
                        data-testid={`channels-tab-${sub.id}`}
                        onClick={() => {
                          if (sub.id !== "catalog") setPreviewCatalogEmail(false);
                          if (sub.id !== "connectors") setConnectorCardsEdit(null);
                          setAdvancedTab(sub.id);
                        }}
                        className={cn(
                          "min-h-8 rounded-[var(--r-sm)] px-2.5 text-[length:var(--t-2xs)] font-medium transition-colors",
                          advancedTab === sub.id
                            ? "bg-[var(--s3)] text-[var(--fg)]"
                            : "text-[var(--fg3)] hover:text-[var(--fg)]",
                        )}
                      >
                        {sub.label}
                      </button>
                    ))}
                  </div>

                  {advancedTab === "connectors" ? (
                    <ConnectorCards
                      key={
                        connectorCardsEdit
                          ? `edit-${connectorCardsEdit.provider}-${connectorCardsEdit.seq}`
                          : "default"
                      }
                      initialEditingProvider={connectorCardsEdit?.provider ?? null}
                      disconnectLocked={gateBlocked}
                      gateBlocked={gateBlocked}
                      connectors={messengerAdapters}
                      onConfigure={async (provider, config, connectorId) => {
                        if (gateBlocked) {
                          throw new Error("안전 잠금 상태에서는 채널 설정을 저장할 수 없어요.");
                        }
                        await configureChannelConnector(provider, config, connectorId);
                        await refreshChannels();
                      }}
                      onDisconnect={async (provider, connectorId) => {
                        if (gateBlocked) {
                          throw new Error("안전 잠금 상태에서는 연결을 끊을 수 없어요.");
                        }
                        const result = await removeChannelConnector(provider, connectorId);
                        await refreshChannels();
                        if (!result.ok) {
                          throw new Error("연결 상태가 이미 바뀌었어요. 새로고침해 주세요.");
                        }
                      }}
                      onTestDelivery={async (provider, input) => {
                        if (gateBlocked) {
                          throw new Error("안전 잠금 상태에서는 전송 테스트를 할 수 없어요.");
                        }
                        const res = await testChannelConnector(provider, input);
                        await refreshChannels();
                        return res;
                      }}
                    />
                  ) : null}

                  {advancedTab === "pairings" ? (
                    <PairingsPanel
                      gateBlocked={gateBlocked}
                      pairings={pairingsQuery.data?.pairings ?? []}
                      pending={pairingsQuery.data?.pending ?? []}
                      onRequestPairing={async (input) => {
                        if (gateBlocked) {
                          throw new Error("안전 잠금 상태에서는 페어링을 요청할 수 없어요.");
                        }
                        const created = await requestChannelPairing(input);
                        await refreshChannels();
                        return created;
                      }}
                      onConfirmPairing={async (input) => {
                        if (gateBlocked) {
                          throw new Error("안전 잠금 상태에서는 페어링을 승인할 수 없어요.");
                        }
                        const confirmed = await confirmChannelPairing(input);
                        await refreshChannels();
                        return confirmed;
                      }}
                      onRevokePairing={async (id) => {
                        if (gateBlocked) {
                          throw new Error("안전 잠금 상태에서는 페어링을 해제할 수 없어요.");
                        }
                        await revokeChannelPairing(id);
                        await refreshChannels();
                      }}
                    />
                  ) : null}

                  {advancedTab === "tickets" ? (
                    <ActionTicketsPanel
                      gateBlocked={gateBlocked}
                      tickets={ticketsQuery.data?.tickets ?? []}
                      pairings={pairingsQuery.data?.pairings ?? []}
                      connectors={messengerAdapters}
                      onIssueTicket={async (input) => {
                        if (gateBlocked) {
                          throw new Error("안전 잠금 상태에서는 승인 티켓을 발급할 수 없어요.");
                        }
                        await issueChannelTicket(input);
                        await refreshChannels();
                      }}
                      onRevokeTicket={async (actionId) => {
                        if (gateBlocked) {
                          throw new Error("안전 잠금 상태에서는 승인 티켓을 회수할 수 없어요.");
                        }
                        await revokeChannelTicket(actionId);
                        await refreshChannels();
                      }}
                      onDeliverTicketCard={async (provider, ticketId, channelId) => {
                        if (gateBlocked) {
                          throw new Error("안전 잠금 상태에서는 카드를 보낼 수 없어요.");
                        }
                        await sendChannelTicketCard(provider, { ticketId, channelId });
                        await refreshChannels();
                      }}
                    />
                  ) : null}

                  {advancedTab === "inbound" ? (
                    <InboundInspectorPanel
                      connectors={messengerAdapters}
                      recentEvents={recentEvents}
                      onFindConnections={() => setAdvancedOpen(false)}
                      onEmailPreview={() => {
                        setPreviewCatalogEmail(true);
                        setAdvancedTab("catalog");
                      }}
                      onSimulateInbound={(input) => simulateChannelInbound(input)}
                    />
                  ) : null}

                  {advancedTab === "catalog" ? (
                    <ConnectorCatalog
                      previewEmail={previewCatalogEmail}
                      onManageChannels={() => {
                        setPreviewCatalogEmail(false);
                        setAdvancedTab("connectors");
                      }}
                    />
                  ) : null}
                </div>
              ) : null}
            </section>
          </div>

          {selectedChannel ? (
            <aside
              aria-label={selectedChannel.def.title}
              data-testid="connections-channel-detail-panel"
              className="flex h-fit flex-col gap-5 rounded-[var(--r-lg)] bg-[var(--s1)] p-5"
            >
              {(() => {
                const { rowKey, def, unified, messenger, status, accountLabel, connected } =
                  selectedChannel;
                const Icon = channelIcon(def.category);
                const isBusy = Boolean(
                  busyChannelId && (busyChannelId === unified?.id || busyChannelId === def.id),
                );
                const isImap = def.id === "imap_smtp";
                const isGmail = def.id === "gmail";
                const openWhatsAppSetup = () => {
                  setConnectorCardsEdit((prev) => ({
                    provider: "whatsapp",
                    seq: (prev?.seq ?? 0) + 1,
                  }));
                  setAdvancedTab("connectors");
                  setAdvancedOpen(true);
                };
                const openWizardForRow = () => {
                  if (def.id === "whatsapp") {
                    openWhatsAppSetup();
                    return;
                  }
                  setWizardTarget({
                    key: `${def.id}:${unified?.id ?? "new"}`,
                    kind: def.id as ExternalConnectorKind,
                    connectorId: unified?.id ?? null,
                    label: unified?.label ?? null,
                    accountLabel: unified?.accountLabel ?? null,
                    allowlist: unified?.allowlist ?? null,
                  });
                };
                return (
                  <>
                    <div className="flex items-center justify-between gap-2">
                      <div className="flex min-w-0 items-center gap-2.5">
                        <Icon className="size-4 shrink-0 text-[var(--fg2)]" aria-hidden="true" />
                        <h4 className="truncate text-[length:var(--t-title)] font-semibold text-[var(--fg)]">
                          {def.title}
                        </h4>
                      </div>
                      <button
                        type="button"
                        aria-label="상세 닫기"
                        onClick={() => setSelectedChannelKey("closed")}
                        className="grid size-8 shrink-0 place-items-center rounded-[var(--r-md)] text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)]"
                      >
                        <X className="size-4" aria-hidden="true" />
                      </button>
                    </div>

                    <dl className="grid grid-cols-[72px_minmax(0,1fr)] gap-x-3 gap-y-2 text-[length:var(--t-ui)]">
                      <dt className="text-[var(--fg3)]">상태</dt>
                      <dd className={cn("font-medium", toneClass(status.tone))}>{status.label}</dd>
                      {accountLabel ? (
                        <>
                          <dt className="text-[var(--fg3)]">계정</dt>
                          <dd className="truncate text-[var(--fg)]">{accountLabel}</dd>
                        </>
                      ) : null}
                      <dt className="text-[var(--fg3)]">지원 범위</dt>
                      <dd className="text-[var(--fg)]">{def.detailScope}</dd>
                      <dt className="text-[var(--fg3)]">연결 방식</dt>
                      <dd className="text-[var(--fg2)]">{def.transportLabel}</dd>
                    </dl>

                    {status.needsAction ? (
                      <div
                        data-testid="channel-reconnect-notice"
                        className="rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--failed)]"
                      >
                        다시 로그인이 필요해요. 기존 봇·방 연결은 그대로 유지돼요.
                      </div>
                    ) : null}

                    {isGmail && !def.accountSendDenied && def.canSendAfterApproval ? (
                      <div className="flex items-center justify-between gap-3 rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2.5">
                        <div className="min-w-0">
                          <div className="flex items-center gap-1.5 text-[length:var(--t-ui)] font-medium text-[var(--fg)]">
                            <Lock className="size-3.5 text-[var(--fg2)]" aria-hidden="true" />
                            <span>보내기 전 승인 묻기</span>
                          </div>
                          <p className="mt-0.5 text-[length:var(--t-2xs)] text-[var(--fg3)]">
                            항상 켜져 있어요 · 보내기 전 꼭 물어봐요
                          </p>
                        </div>
                        <NaraSwitch
                          checked
                          disabled
                          ariaLabel="보내기 전 승인 묻기 항상 켜짐"
                          testId="gmail-approval-locked-switch"
                        />
                      </div>
                    ) : isGmail ? (
                      <div
                        data-testid="gmail-readonly-notice"
                        className="rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg2)]"
                      >
                        읽기 전용 · 이 계정은 메일 보내기 권한이 없어 답장을 보낼 수 없어요.
                      </div>
                    ) : null}

                    {def.id === "threads" && (def.accountSendDenied || def.readOnlyMode) ? (
                      <div
                        data-testid="threads-readonly-notice"
                        className="rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg2)]"
                      >
                        읽기 전용 · 이 계정은 게시 권한이 없어요.
                      </div>
                    ) : null}

                    {(def.id === "x" || def.id === "linkedin") && def.accountSendDenied ? (
                      <div
                        data-testid="channel-receive-unsupported-notice"
                        className="rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg2)]"
                      >
                        {def.canReceive
                          ? "읽기 전용 · 이 계정은 게시 권한이 없어요."
                          : "게시 권한 없음 · 메시지 수신 미지원"}
                      </div>
                    ) : (def.id === "x" || def.id === "linkedin") && !def.canReceive ? (
                      <div
                        data-testid="channel-receive-unsupported-notice"
                        className="rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg2)]"
                      >
                        {!def.canSendAfterApproval
                          ? def.canDraft
                            ? "메시지 수신 미지원 · 초안 작성만 가능해요."
                            : "메시지 수신 미지원 · 게시 기능을 쓸 수 없어요."
                          : def.canDraft
                            ? "메시지 수신 미지원 · 초안 작성과 승인 후 게시만 가능해요."
                            : "메시지 수신 미지원 · 승인 후 게시만 가능해요."}
                      </div>
                    ) : null}

                    {isImap && (!def.supportsSmtp || def.readOnlyMode) ? (
                      <div
                        data-testid="imap-readonly-notice"
                        className="rounded-[var(--r-md)] bg-[var(--s2)] px-3 py-2.5 text-[length:var(--t-2xs)] leading-relaxed text-[var(--fg2)]"
                      >
                        SMTP 발송 미지원 · 메일 읽기와 검색만 할 수 있어요.
                      </div>
                    ) : null}

                    {connected && unified && def.supportsSync ? (
                      <div className="flex flex-wrap gap-2">
                        <button
                          type="button"
                          disabled={isBusy || gateBlocked}
                          onClick={() => void handleSyncEmail(unified.id, def.title)}
                          className="min-h-8 rounded-[var(--r-md)] bg-[var(--s2)] px-3 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)] hover:bg-[var(--s3)] hover:text-[var(--fg)] disabled:opacity-50"
                        >
                          동기화
                        </button>
                        {isImap && unified.state === "connected" ? (
                          <button
                            type="button"
                            disabled={isBusy || gateBlocked}
                            onClick={() => void handleLinkImapPersonal(unified.id)}
                            className="min-h-8 rounded-[var(--r-md)] bg-[var(--s2)] px-3 text-[length:var(--t-2xs)] font-medium text-[var(--fg2)] hover:bg-[var(--s3)] hover:text-[var(--fg)] disabled:opacity-50"
                          >
                            개인 메일에 연결
                          </button>
                        ) : null}
                      </div>
                    ) : null}

                    {confirmDisconnectChannelKey === rowKey ? (
                      <div className="flex flex-col gap-2 rounded-[var(--r-md)] bg-[var(--s2)] p-3">
                        <p className="text-[length:var(--t-2xs)] text-[var(--fg2)]">
                          {def.title} 연결을 끊을까요?
                        </p>
                        <div className="flex items-center justify-end gap-2">
                          <button
                            type="button"
                            onClick={() => setConfirmDisconnectChannelKey(null)}
                            className="min-h-8 rounded-[var(--r-md)] px-3 text-[length:var(--t-2xs)] text-[var(--fg3)] hover:text-[var(--fg)]"
                          >
                            취소
                          </button>
                          <button
                            type="button"
                            data-testid="connections-channel-disconnect-confirm"
                            disabled={isBusy || gateBlocked}
                            onClick={() => void handleDisconnectChannel(selectedChannel)}
                            className="min-h-8 rounded-[var(--r-md)] bg-[var(--action)] px-3 text-[length:var(--t-2xs)] font-semibold text-[var(--action-ink)] disabled:opacity-50"
                          >
                            연결 끊기
                          </button>
                        </div>
                      </div>
                    ) : (
                      <div className="flex items-center gap-2 border-t border-[var(--line)] pt-4">
                        {def.id === "signed_webhook" ? (
                          <button
                            type="button"
                            onClick={() => {
                              setAdvancedTab("inbound");
                              setAdvancedOpen(true);
                            }}
                            className="min-h-9 flex-1 rounded-[var(--r-md)] bg-[var(--action)] px-4 text-[length:var(--t-ui)] font-semibold text-[var(--action-ink)]"
                          >
                            수신 검사 열기
                          </button>
                        ) : status.needsAction && unified ? (
                          <button
                            type="button"
                            data-testid="connections-channel-reconnect-btn"
                            disabled={gateBlocked}
                            onClick={openWizardForRow}
                            className="min-h-9 flex-1 rounded-[var(--r-md)] bg-[var(--action)] px-4 text-[length:var(--t-ui)] font-semibold text-[var(--action-ink)] disabled:opacity-50"
                          >
                            다시 연결
                          </button>
                        ) : status.needsAction && messenger ? (
                          <button
                            type="button"
                            data-testid="connections-channel-manage-btn"
                            onClick={() => {
                              if (def.id === "whatsapp") {
                                openWhatsAppSetup();
                                return;
                              }
                              setAdvancedTab("connectors");
                              setAdvancedOpen(true);
                            }}
                            className="min-h-9 flex-1 rounded-[var(--r-md)] bg-[var(--action)] px-4 text-[length:var(--t-ui)] font-semibold text-[var(--action-ink)]"
                          >
                            채널 설정 열기
                          </button>
                        ) : connected && unified ? (
                          <button
                            type="button"
                            data-testid="connections-channel-check-btn"
                            disabled={isBusy}
                            onClick={() => void handleTestUnified(unified.id, def.title)}
                            className="min-h-9 flex-1 rounded-[var(--r-md)] bg-[var(--action)] px-4 text-[length:var(--t-ui)] font-semibold text-[var(--action-ink)] disabled:opacity-50"
                          >
                            연결 확인
                          </button>
                        ) : connected && messenger ? (
                          <button
                            type="button"
                            data-testid="connections-channel-manage-btn"
                            onClick={() => {
                              if (def.id === "whatsapp") {
                                openWhatsAppSetup();
                                return;
                              }
                              setAdvancedTab("connectors");
                              setAdvancedOpen(true);
                            }}
                            className="min-h-9 flex-1 rounded-[var(--r-md)] bg-[var(--action)] px-4 text-[length:var(--t-ui)] font-semibold text-[var(--action-ink)]"
                          >
                            채널 설정 열기
                          </button>
                        ) : (
                          <button
                            type="button"
                            data-testid="connections-channel-connect-btn"
                            disabled={gateBlocked}
                            onClick={openWizardForRow}
                            className="min-h-9 flex-1 rounded-[var(--r-md)] bg-[var(--action)] px-4 text-[length:var(--t-ui)] font-semibold text-[var(--action-ink)] disabled:opacity-50"
                          >
                            연결하기
                          </button>
                        )}
                        {connected && def.id !== "signed_webhook" ? (
                          <button
                            type="button"
                            data-testid="connections-channel-disconnect-btn"
                            disabled={isBusy || gateBlocked}
                            onClick={() => setConfirmDisconnectChannelKey(rowKey)}
                            className="min-h-9 rounded-[var(--r-md)] px-3 text-[length:var(--t-ui)] font-medium text-[var(--fg3)] hover:bg-[var(--hov)] hover:text-[var(--fg)] disabled:opacity-50"
                          >
                            연결 끊기
                          </button>
                        ) : null}
                      </div>
                    )}
                  </>
                );
              })()}
            </aside>
          ) : null}
        </div>
      ) : null}

      {activeTab === "external-bots" ? (
        <ExternalBotsTab
          search={search}
          pairedBots={resolvedExternalBots}
          catalog={externalBotCatalog}
          loadState={externalBotsLoadState}
          loadMessage={externalBotsLoadMessage}
          capabilities={capabilitiesData?.externalBots ?? null}
          capabilitiesPending={capabilitiesQuery.isPending}
          capabilitiesError={capabilitiesFetchError}
          revokingBotId={revokingExternalBotId}
          onRetryLoad={() => {
            void Promise.all([
              capabilitiesQuery.refetch(),
              ...(useLiveExternalBots
                ? [externalBotsQuery.refetch(), externalRoomNamesQuery.refetch()]
                : []),
            ]);
          }}
          onIssuePairingCode={useLiveExternalBots ? issueExternalBotPairingCode : undefined}
          onPairBot={
            useLiveExternalBots
              ? async (input) => {
                  const paired = await pairExternalBot(input);
                  await Promise.all([
                    externalBotsQuery.refetch(),
                    ...(!serverDisconnected && !roomAuthRequired
                      ? [externalRoomNamesQuery.refetch()]
                      : []),
                  ]);
                  return paired;
                }
              : undefined
          }
          onDisconnectBot={
            onDisconnectExternalBot || useLiveExternalBots
              ? (botId) => handleRevokeExternalBot(botId)
              : undefined
          }
          serverDisconnected={serverDisconnected}
          roomAuthRequired={roomAuthRequired}
          onCheckRoomAccess={useLiveExternalBots ? checkExternalBotRoomAccess : undefined}
          onOpenRoom={onOpenExternalBotRoom}
        />
      ) : null}

      <McpInstallDrawer
        entry={drawerEntry}
        existingInstall={drawerExisting}
        bots={bots}
        initialBotScopeMode={drawerInitialScopeMode}
        onClose={() => {
          setDrawerEntry(null);
          setDrawerExisting(null);
          setDrawerInitialScopeMode(undefined);
        }}
        onInstalled={(installed) => {
          setErrorText(null);
          setSelectedInstallId(installed.installId);
          setNotice(`${installed.titleKo} 도구를 저장했어요. 지금 확인으로 연결을 점검해 주세요.`);
          void queryClient.invalidateQueries({ queryKey: ["agent-config-mcp"] });
          void refreshAll();
        }}
      />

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
            setErrorText(null);
            setSelectedInstallId(install.installId);
            setNotice(`${install.titleKo} 도구를 추가했어요.`);
            void queryClient.invalidateQueries({ queryKey: ["mcp-marketplace", "installs"] });
          }}
        />
      ) : null}

      <McpRemoteCatalogDialog
        open={remoteOpen}
        onOpenChange={setRemoteOpen}
        onRefreshed={(result) => {
          setErrorText(null);
          setNotice(`원격 도구 목록 ${result.count}개를 불러왔어요.`);
        }}
      />

      {wizardTarget ? (
        <ConnectWizardModal
          key={wizardTarget.key}
          open
          initialKind={wizardTarget.kind}
          connectorId={wizardTarget.connectorId}
          initialLabel={wizardTarget.label}
          initialAccountLabel={wizardTarget.accountLabel}
          existingAllowlist={wizardTarget.allowlist}
          gateBlocked={gateBlocked}
          oauthConfiguredProviders={oauthConfiguredProviders}
          onClose={() => setWizardTarget(null)}
          onConnected={async (connectedKind) => {
            const def = channelDefinitionById(connectedKind);
            setNotice(`${def.title} 연결을 마쳤어요.`);
            await refreshAll();
          }}
        />
      ) : null}
    </div>
  );
}

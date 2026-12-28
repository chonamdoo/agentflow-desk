import { MessageSquare, Plus, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { ActionTicketsPanel } from "@/components/channels/action-tickets-panel";
import { getCatalogCopy } from "@/components/channels/catalog-i18n";
import {
  type ChannelActionTicket,
  type ChannelConnectorEvent,
  type ConnectorGateState,
  configureChannelConnector,
  confirmChannelPairing,
  type ExternalConnectorKind,
  type ExternalConnectorStatus,
  fetchChannelConnectors,
  fetchChannelPairings,
  fetchChannelTickets,
  fetchUnifiedConnectors,
  isMessengerAdapterStatus,
  issueChannelTicket,
  type McpConnectorSummary,
  type MessengerAdapterStatus,
  type PairedChannelRecord,
  type PendingPairingRequest,
  removeChannelConnector,
  requestChannelPairing,
  revokeChannelPairing,
  revokeChannelTicket,
  sendChannelTicketCard,
  simulateChannelInbound,
  testChannelConnector,
} from "@/components/channels/channels-api";
import { ConnectWizardModal } from "@/components/channels/connect-wizard-modal";
import { ConnectorCards } from "@/components/channels/connector-cards";
import { ConnectorCatalog } from "@/components/channels/connector-catalog";
import { DeviceAsk } from "@/components/channels/device-ask";
import { EmailSocialCards } from "@/components/channels/email-social-cards";
import { InboundInspectorPanel } from "@/components/channels/inbound-inspector-panel";
import { PairingsPanel } from "@/components/channels/pairings-panel";
import { PersonalManager } from "@/components/channels/personal-manager";
import { TelegramReceiveSwitches } from "@/components/channels/telegram-receive-switches";
import { Button } from "@/components/ui/button";
import { type MessageKey, t as translateGlobal, useI18n } from "@/lib/i18n";
import { onChannelEvent } from "@/lib/realtime";
import { cn } from "@/lib/utils";
import { useViewport } from "@/lib/viewport";
import { PageHeader } from "@/routes/page-header";
import { useConnectionStore } from "@/stores/connection";

export type ChannelsTab = "connectors" | "pairings" | "tickets" | "inbound" | "catalog";

type ChannelTabSpec =
  | { readonly id: Exclude<ChannelsTab, "catalog">; readonly labelKey: MessageKey }
  | { readonly id: "catalog" };

const CHANNEL_TABS: readonly ChannelTabSpec[] = [
  { id: "connectors", labelKey: "channels.tab.connectors" },
  { id: "pairings", labelKey: "channels.tab.pairings" },
  { id: "tickets", labelKey: "channels.tab.tickets" },
  { id: "inbound", labelKey: "channels.tab.inbound" },
  { id: "catalog" },
];

export interface ChannelsPageProps {
  readonly initialTab?: ChannelsTab;
}

export function ChannelsPage({ initialTab = "connectors" }: ChannelsPageProps = {}) {
  const { lang, t } = useI18n();
  const catalogCopy = getCatalogCopy(lang);
  const manageTab = useRef<HTMLButtonElement>(null);
  const [activeTab, setActiveTab] = useState<ChannelsTab>(initialTab);
  const [previewEmail, setPreviewEmail] = useState(false);
  const [connectors, setConnectors] = useState<MessengerAdapterStatus[]>([]);
  const [unifiedConnectors, setUnifiedConnectors] = useState<ExternalConnectorStatus[]>([]);
  const [mcpConnectors, setMcpConnectors] = useState<McpConnectorSummary[]>([]);
  const [oauthConfiguredProviders, setOauthConfiguredProviders] = useState<string[]>([]);
  const [gateState, setGateState] = useState<ConnectorGateState | null>(null);
  const [wizardOpen, setWizardOpen] = useState(false);
  const [wizardInitialKind, setWizardInitialKind] = useState<ExternalConnectorKind>("slack");
  const [recentEvents, setRecentEvents] = useState<ChannelConnectorEvent[]>([]);
  const [pairings, setPairings] = useState<PairedChannelRecord[]>([]);
  const [pending, setPending] = useState<PendingPairingRequest[]>([]);
  const [tickets, setTickets] = useState<ChannelActionTicket[]>([]);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const mountedRef = useRef(true);
  const reloadGenRef = useRef(0);
  const reloadAbortRef = useRef<AbortController | null>(null);
  const refreshQueuedRef = useRef(false);

  const reloadAll = useCallback(async (externalSignal?: AbortSignal) => {
    const gen = ++reloadGenRef.current;
    reloadAbortRef.current?.abort();
    const controller = new AbortController();
    reloadAbortRef.current = controller;
    const forwardAbort = () => controller.abort();
    if (externalSignal) {
      if (externalSignal.aborted) {
        controller.abort();
      } else {
        externalSignal.addEventListener("abort", forwardAbort, { once: true });
      }
    }
    const current = () =>
      mountedRef.current && !controller.signal.aborted && reloadGenRef.current === gen;
    setLoading(true);
    setLoadError(null);
    try {
      const [connectorData, pairingData, ticketData, unifiedData] = await Promise.all([
        fetchChannelConnectors(controller.signal),
        fetchChannelPairings(controller.signal),
        fetchChannelTickets(controller.signal),
        fetchUnifiedConnectors(controller.signal).catch(() => null),
      ]);
      if (!current()) return;
      setConnectors(
        Array.isArray(connectorData.connectors)
          ? connectorData.connectors.filter(isMessengerAdapterStatus)
          : [],
      );
      setRecentEvents(Array.isArray(connectorData.recentEvents) ? connectorData.recentEvents : []);
      if (unifiedData) {
        setUnifiedConnectors(Array.isArray(unifiedData.connectors) ? unifiedData.connectors : []);
        setMcpConnectors(Array.isArray(unifiedData.mcpConnectors) ? unifiedData.mcpConnectors : []);
        setOauthConfiguredProviders(
          Array.isArray(unifiedData.oauthConfiguredProviders)
            ? [...unifiedData.oauthConfiguredProviders]
            : [],
        );
        setGateState(unifiedData.gate ?? null);
      } else {
        setUnifiedConnectors([]);
        setMcpConnectors([]);
        setGateState(null);
        setOauthConfiguredProviders([]);
        setLoadError(translateGlobal("channels.loadError"));
      }
      setPairings(Array.isArray(pairingData.pairings) ? pairingData.pairings : []);
      setPending(Array.isArray(pairingData.pending) ? pairingData.pending : []);
      setTickets(Array.isArray(ticketData.tickets) ? ticketData.tickets : []);
    } catch (error) {
      if (!current()) return;
      setLoadError(error instanceof Error ? error.message : translateGlobal("channels.loadError"));
    } finally {
      externalSignal?.removeEventListener("abort", forwardAbort);
      if (reloadAbortRef.current === controller) {
        reloadAbortRef.current = null;
      }
      if (current()) {
        setLoading(false);
      }
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    const controller = new AbortController();
    const scheduleReload = () => {
      if (refreshQueuedRef.current) return;
      refreshQueuedRef.current = true;
      queueMicrotask(() => {
        refreshQueuedRef.current = false;
        if (!mountedRef.current) return;
        void reloadAll();
      });
    };
    void reloadAll(controller.signal);
    const stopChannelEvents = onChannelEvent(() => {
      scheduleReload();
    });
    let lastConnectionPeriod = useConnectionStore.getState().connectionPeriod;
    const stopConnection = useConnectionStore.subscribe((next, prev) => {
      const socketRecovered =
        next.socket === "open" &&
        prev.socket !== "open" &&
        next.connectionPeriod > lastConnectionPeriod;
      const healthRecovered = prev.disconnected && !next.disconnected;
      if (socketRecovered || healthRecovered) {
        lastConnectionPeriod = next.connectionPeriod;
        scheduleReload();
      }
    });
    return () => {
      mountedRef.current = false;
      reloadGenRef.current += 1;
      reloadAbortRef.current?.abort();
      reloadAbortRef.current = null;
      controller.abort();
      stopChannelEvents();
      stopConnection();
    };
  }, [reloadAll]);

  const disconnectLocked = loading || loadError !== null || gateState?.blocked !== false;
  const configuredCount = connectors.filter((item) => item.configured).length;
  const activePairingCount = pairings.filter((item) => item.revokedAt === null).length;
  const pendingTicketCount = tickets.filter((item) => item.consumedAt === null).length;

  const viewport = useViewport();
  const inlineActions = activeTab === "inbound" && !viewport.sheetPanels;
  const actions = (
    <div className="flex shrink-0 flex-nowrap items-center gap-1.5 sm:gap-2">
      <Button
        type="button"
        size="sm"
        data-testid="channels-open-wizard-btn"
        onClick={() => {
          setWizardInitialKind("slack");
          setWizardOpen(true);
        }}
        className="shrink-0 whitespace-nowrap border-0 bg-[var(--action,var(--foreground))] text-[var(--action-ink,var(--background))]"
      >
        <Plus className="size-3.5" aria-hidden="true" />
        연결 추가
      </Button>
      <Button
        type="button"
        size="sm"
        variant="outline"
        aria-label={t("channels.refresh")}
        data-testid="channels-refresh-btn"
        className="shrink-0 whitespace-nowrap max-sm:size-11 max-sm:px-0"
        onClick={() => void reloadAll()}
        disabled={loading}
      >
        <RefreshCw className={cn("size-3.5", loading && "animate-spin")} aria-hidden="true" />
        <span className="max-sm:sr-only">{t("channels.refresh")}</span>
      </Button>
    </div>
  );
  return (
    <div className="flex h-full flex-col overflow-hidden" data-testid="channels-page">
      {!inlineActions && (
        <PageHeader
          icon={<MessageSquare />}
          title={t("channels.title")}
          meta={t("channels.meta", {
            connected: configuredCount,
            paired: activePairingCount,
            tickets: pendingTicketCount,
          })}
          actions={actions}
        />
      )}

      <div
        className={cn(
          "flex shrink-0 flex-wrap items-center gap-0.5 border-b border-line px-4 sm:px-6",
          inlineActions && "pt-[calc(var(--s4u)-var(--border-hairline))]",
        )}
      >
        {CHANNEL_TABS.map((tab) => {
          const active = activeTab === tab.id;
          return (
            <button
              key={tab.id}
              type="button"
              ref={tab.id === "connectors" ? manageTab : undefined}
              data-testid={`channels-tab-${tab.id}`}
              aria-current={active ? "page" : undefined}
              onClick={() => {
                setPreviewEmail(false);
                setActiveTab(tab.id);
              }}
              style={
                active
                  ? { boxShadow: "inset 0 calc(-1 * var(--border-thick)) 0 var(--action)" }
                  : undefined
              }
              className={cn(
                "px-3.5 py-2.5 text-[length:var(--t-ui)] whitespace-nowrap transition-colors hover:text-fg",
                active ? "font-semibold text-action" : "font-normal text-fg3",
              )}
            >
              {tab.id === "catalog" ? catalogCopy.tabLabel : t(tab.labelKey)}
            </button>
          );
        })}
        {inlineActions && <div className="ml-auto">{actions}</div>}
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-4 pt-4 pb-14 scroll-pb-14 scroll-thin sm:px-6 sm:pt-6 sm:pb-14">
        {loadError ? (
          <div
            className="mb-4 rounded-lg border border-[color-mix(in_oklch,var(--failed)_38%,transparent)] bg-[color-mix(in_oklch,var(--failed)_10%,transparent)] px-3.5 py-2.5 text-xs text-[var(--failed)]"
            data-testid="channels-load-error"
          >
            {loadError}
          </div>
        ) : null}

        {activeTab === "connectors" ? (
          <div className="flex flex-col gap-6">
            <PersonalManager blocked={gateState?.blocked !== false} />
            <DeviceAsk />
            <ConnectorCards
              disconnectLocked={disconnectLocked}
              connectors={connectors}
              onConfigure={async (provider, config, connectorId) => {
                await configureChannelConnector(provider, config, connectorId);
                await reloadAll();
              }}
              onDisconnect={async (provider, connectorId) => {
                const result = await removeChannelConnector(provider, connectorId);
                await reloadAll();
                if (!result.ok) throw new Error(t("channels.disconnect.changed"));
              }}
              onTestDelivery={async (provider, input) => {
                const res = await testChannelConnector(provider, input);
                await reloadAll();
                return res;
              }}
            />
            <TelegramReceiveSwitches
              connectors={unifiedConnectors}
              gate={gateState}
              onReload={reloadAll}
            />
            <EmailSocialCards
              disconnectLocked={disconnectLocked}
              connectors={unifiedConnectors}
              mcpConnectors={mcpConnectors}
              gate={gateState}
              onOpenWizard={(kind) => {
                setWizardInitialKind(kind);
                setWizardOpen(true);
              }}
              onReload={async () => {
                await reloadAll();
              }}
            />
          </div>
        ) : null}

        {activeTab === "pairings" ? (
          <PairingsPanel
            pairings={pairings}
            pending={pending}
            onRequestPairing={async (input) => {
              const created = await requestChannelPairing(input);
              await reloadAll();
              return created;
            }}
            onConfirmPairing={async (input) => {
              const confirmed = await confirmChannelPairing(input);
              await reloadAll();
              return confirmed;
            }}
            onRevokePairing={async (id) => {
              await revokeChannelPairing(id);
              await reloadAll();
            }}
          />
        ) : null}

        {activeTab === "tickets" ? (
          <ActionTicketsPanel
            tickets={tickets}
            pairings={pairings}
            connectors={connectors}
            onIssueTicket={async (input) => {
              await issueChannelTicket(input);
              await reloadAll();
            }}
            onRevokeTicket={async (actionId) => {
              await revokeChannelTicket(actionId);
              await reloadAll();
            }}
            onDeliverTicketCard={async (provider, ticketId, channelId) => {
              await sendChannelTicketCard(provider, { ticketId, channelId });
              await reloadAll();
            }}
          />
        ) : null}

        {activeTab === "inbound" ? (
          <InboundInspectorPanel
            connectors={connectors}
            recentEvents={recentEvents}
            onFindConnections={() => setActiveTab("connectors")}
            onEmailPreview={() => {
              setPreviewEmail(true);
              setActiveTab("catalog");
            }}
            onSimulateInbound={(input) => simulateChannelInbound(input)}
          />
        ) : null}

        {activeTab === "catalog" ? (
          <ConnectorCatalog
            previewEmail={previewEmail}
            onManageChannels={() => {
              setPreviewEmail(false);
              setActiveTab("connectors");
              manageTab.current?.focus();
            }}
          />
        ) : null}
      </div>
      <ConnectWizardModal
        open={wizardOpen}
        initialKind={wizardInitialKind}
        gateBlocked={Boolean(gateState?.blocked)}
        oauthConfiguredProviders={oauthConfiguredProviders}
        onClose={() => setWizardOpen(false)}
        onConnected={async () => {
          await reloadAll();
        }}
      />
    </div>
  );
}

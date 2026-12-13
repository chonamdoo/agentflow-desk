import { serverOrigin } from "@/lib/api";

export type MessengerProvider = "telegram" | "slack" | "discord" | "whatsapp";
export type ChannelProvider = MessengerProvider | "matrix" | "webhook";
export type ChannelScope = "board:read" | "request:start" | "action:approve" | "run:abort";

export const CHANNEL_SCOPES: readonly ChannelScope[] = [
  "board:read",
  "request:start",
  "action:approve",
  "run:abort",
];

export const MESSENGER_PROVIDERS: readonly MessengerProvider[] = [
  "telegram",
  "slack",
  "discord",
  "whatsapp",
];

export const MESSENGER_PROVIDER_LABELS: Readonly<Record<MessengerProvider, string>> = {
  telegram: "Telegram",
  slack: "Slack",
  discord: "Discord",
  whatsapp: "WhatsApp",
};

export function isMessengerProvider(value: unknown): value is MessengerProvider {
  return typeof value === "string" && (MESSENGER_PROVIDERS as readonly string[]).includes(value);
}

export function isMessengerAdapterStatus(value: unknown): value is MessengerAdapterStatus {
  if (!value || typeof value !== "object") return false;
  const rec = value as Record<string, unknown>;
  return (
    isMessengerProvider(rec.provider) &&
    typeof rec.configured === "boolean" &&
    typeof rec.enabled === "boolean" &&
    (rec.mode === "webhook" || rec.mode === "polling" || rec.mode === "socket") &&
    typeof rec.webhookPath === "string" &&
    typeof rec.signatureAlgorithm === "string" &&
    typeof rec.signatureHeader === "string"
  );
}

export interface MessengerAdapterStatus {
  readonly provider: MessengerProvider;
  readonly configured: boolean;
  readonly enabled: boolean;
  readonly mode: "webhook" | "polling" | "socket";
  readonly webhookPath: string;
  readonly signatureAlgorithm: string;
  readonly signatureHeader: string;
  readonly signatureVerified: boolean;
  readonly hasCredentials: boolean;
  readonly credentialFingerprint: string | null;
  readonly lastInboundAt: string | null;
  readonly lastOutboundAt: string | null;
  readonly lastError: string | null;
  readonly pollingActive: boolean;
}

export interface ChannelConnectorEvent {
  readonly id: string;
  readonly provider: MessengerProvider;
  readonly direction: "inbound" | "outbound" | "config";
  readonly outcome: "ok" | "rejected" | "ignored" | "challenge";
  readonly detail: string;
  readonly at: string;
}

export interface PairedChannelRecord {
  readonly id: string;
  readonly provider: ChannelProvider;
  readonly senderId: string;
  readonly displayName: string;
  readonly provenance: `channel:${ChannelProvider}`;
  readonly scopes: readonly ChannelScope[];
  readonly allowedProjects?: readonly string[];
  readonly isOwner?: boolean;
  readonly createdAt: string;
  readonly expiresAt: string;
  readonly revokedAt: string | null;
}

export interface PendingPairingRequest {
  readonly pairingId: string;
  readonly provider: ChannelProvider;
  readonly senderId: string;
  readonly displayName: string;
  readonly requestedScopes: readonly ChannelScope[];
  readonly allowedProjects?: readonly string[];
  readonly createdAt: string;
  readonly expiresAt: string;
}

export interface ChannelActionTicket {
  readonly actionId: string;
  readonly recordId: string;
  readonly provider: ChannelProvider;
  readonly channelId: string;
  readonly project: string;
  readonly run: string;
  readonly actionKey: string;
  readonly op: "approve" | "decide";
  readonly choiceIndex?: number;
  readonly choiceKey?: string;
  readonly createdAt: string;
  readonly expiresAt: string;
  readonly consumedAt: string | null;
}

export interface OutboundDeliveryResult {
  readonly ok: boolean;
  readonly provider: MessengerProvider;
  readonly channelId: string;
  readonly externalMessageId: string | null;
  readonly status: number;
  readonly deliveredAt: string;
  readonly errorCode?: string;
  readonly errorMessage?: string;
}

export interface ConnectorTestResponse {
  readonly ok: boolean;
  readonly dryRun: boolean;
  readonly provider: MessengerProvider;
  readonly formattedPayload: Record<string, unknown>;
  readonly delivery?: OutboundDeliveryResult;
}

export interface InboundSimulationResponse {
  readonly taggedMessage: {
    readonly source: string;
    readonly provider: ChannelProvider;
    readonly senderId: string;
    readonly channelId: string;
    readonly messageId: string;
    readonly untrusted: true;
    readonly canAuthorizeOwnerTrustWords: false;
    readonly canUnlockLocalFiles: false;
    readonly canUnlockComputerUse: false;
    readonly rawText: string;
    readonly receivedAt: string;
  };
  readonly parsedCommand:
    | {
        readonly kind: "board_status";
        readonly requiredScope: ChannelScope;
        readonly projectId?: string;
      }
    | {
        readonly kind: "request_start";
        readonly requiredScope: ChannelScope;
        readonly projectId: string;
        readonly task: string;
      }
    | {
        readonly kind: "action_approve";
        readonly requiredScope: ChannelScope;
        readonly actionId: string;
      }
    | {
        readonly kind: "run_abort";
        readonly requiredScope: ChannelScope;
        readonly runId: string;
        readonly projectId?: string;
      }
    | { readonly kind: "untrusted_text"; readonly text: string }
    | { readonly kind: "rejected"; readonly code: string; readonly reason: string };
  readonly senderPaired: boolean;
  readonly pairedRecord: PairedChannelRecord | null;
  readonly wouldAllow: boolean;
}

async function requestJson<T>(path: string, init: RequestInit = {}): Promise<T> {
  const res = await fetch(`${serverOrigin}/api/channels${path}`, {
    credentials: "include",
    ...init,
    headers: {
      ...(init.body !== undefined ? { "content-type": "application/json" } : {}),
      ...(init.headers ?? {}),
    },
  });
  const data = (await res.json().catch(() => null)) as
    | (T & { error?: { code?: string; message?: string } })
    | null;
  if (!res.ok) {
    const message = data?.error?.message ?? `Request failed (${res.status})`;
    throw new Error(message);
  }
  return data as T;
}

export function fetchChannelConnectors(signal?: AbortSignal) {
  return requestJson<{
    connectors: MessengerAdapterStatus[];
    recentEvents: ChannelConnectorEvent[];
  }>("/connectors", { ...(signal ? { signal } : {}) });
}

export function configureChannelConnector(
  provider: MessengerProvider,
  config: Record<string, unknown>,
) {
  return requestJson<{ connector: MessengerAdapterStatus }>(`/connectors/${provider}`, {
    method: "PUT",
    body: JSON.stringify(config),
  });
}

export function removeChannelConnector(provider: MessengerProvider) {
  return requestJson<{ ok: true; connector: MessengerAdapterStatus }>(`/connectors/${provider}`, {
    method: "DELETE",
  });
}

export function testChannelConnector(
  provider: MessengerProvider,
  input: { channelId: string; text?: string; dryRun?: boolean },
) {
  return requestJson<ConnectorTestResponse>(`/connectors/${provider}/test`, {
    method: "POST",
    body: JSON.stringify(input),
  });
}

export function sendChannelTicketCard(
  provider: MessengerProvider,
  input: { ticketId: string; channelId?: string; title?: string; summary?: string },
) {
  return requestJson<{ delivery: OutboundDeliveryResult }>(`/connectors/${provider}/send`, {
    method: "POST",
    body: JSON.stringify(input),
  });
}

export function fetchChannelPairings(signal?: AbortSignal) {
  return requestJson<{
    pairings: PairedChannelRecord[];
    pending: PendingPairingRequest[];
  }>("/pairings", { ...(signal ? { signal } : {}) });
}

export function requestChannelPairing(input: {
  provider: ChannelProvider;
  senderId: string;
  displayName: string;
  requestedScopes: ChannelScope[];
  allowedProjects?: string[];
}) {
  return requestJson<{ pending: PendingPairingRequest }>("/pairings/request", {
    method: "POST",
    body: JSON.stringify(input),
  });
}

export function confirmChannelPairing(input: {
  pairingId: string;
  confirmationCode: string;
  confirmedHuman: true;
  grantedScopes?: ChannelScope[];
  grantedProjects?: string[];
  isOwner?: boolean;
}) {
  return requestJson<{ token: string; record: PairedChannelRecord }>("/pairings/confirm", {
    method: "POST",
    body: JSON.stringify(input),
  });
}

export function revokeChannelPairing(id: string) {
  return requestJson<{ ok: true }>(`/pairings/${encodeURIComponent(id)}`, {
    method: "DELETE",
  });
}

export function fetchChannelTickets(signal?: AbortSignal) {
  return requestJson<{ tickets: ChannelActionTicket[] }>("/tickets", {
    ...(signal ? { signal } : {}),
  });
}

export function issueChannelTicket(input: {
  recordId: string;
  provider: ChannelProvider;
  channelId: string;
  project: string;
  run: string;
  actionKey: string;
  op: "approve" | "decide";
  choiceIndex?: number;
  choiceKey?: string;
}) {
  return requestJson<{ ticket: ChannelActionTicket }>("/tickets", {
    method: "POST",
    body: JSON.stringify(input),
  });
}

export function revokeChannelTicket(actionId: string) {
  return requestJson<{ ok: true }>(`/tickets/${encodeURIComponent(actionId)}`, {
    method: "DELETE",
  });
}

export interface WebhookIngressSummary {
  readonly configured: boolean;
  readonly endpointBasePath: string;
  readonly supportedProviders: readonly string[];
  readonly configuredProviders: readonly string[];
  readonly signatureHeader: string;
  readonly signatureAlgorithm: string;
  readonly maxBodyBytes: number;
  readonly maxReplaySkewSeconds: number;
  readonly allowedActions: readonly string[];
}

export interface InboundEmailTriggerSummary {
  readonly mode: "read_only_trigger";
  readonly previewPath: string;
  readonly taint: 1;
  readonly authorityCeiling: 1;
  readonly maxAutonomyMode: "read_and_draft";
  readonly approvalAllowed: false;
  readonly outboundSendAllowed: false;
  readonly maxBodyBytes: number;
  readonly allowedActions: readonly string[];
  readonly rejectedCommandClasses: readonly string[];
}

export interface ChannelIngressSummaryResponse {
  readonly webhookIngress: WebhookIngressSummary;
  readonly inboundEmail: InboundEmailTriggerSummary;
}

export interface InboundEmailPreviewRequest {
  readonly messageId: string;
  readonly from: string;
  readonly to: string;
  readonly subject: string;
  readonly bodyText: string;
}

export interface NormalizedInboundEmailTriggerView {
  readonly source: "inbound_email";
  readonly messageId: string;
  readonly from: string;
  readonly to: string;
  readonly subject: string;
  readonly receivedAt: string;
  readonly payloadSha256: string;
  readonly untrusted: true;
  readonly taint: 1;
  readonly authorityCeiling: 1;
  readonly maxAutonomyMode: "read_and_draft";
  readonly canApprove: false;
  readonly canConsumeTickets: false;
  readonly canResumeRuns: false;
  readonly canSignOff: false;
  readonly canSendOutbound: false;
  readonly canMutateAfLedger: false;
}

export function fetchChannelIngressSummary(signal?: AbortSignal) {
  return requestJson<ChannelIngressSummaryResponse>("/ingress", {
    ...(signal ? { signal } : {}),
  });
}

export function previewInboundEmailTrigger(input: InboundEmailPreviewRequest) {
  return requestJson<{ trigger: NormalizedInboundEmailTriggerView }>("/inbound/email/preview", {
    method: "POST",
    body: JSON.stringify(input),
  });
}

export function simulateChannelInbound(input: {
  provider: ChannelProvider;
  senderId: string;
  channelId: string;
  text: string;
}) {
  return requestJson<InboundSimulationResponse>("/inbound/test", {
    method: "POST",
    body: JSON.stringify(input),
  });
}

export type ExternalConnectorKind =
  | "slack"
  | "telegram"
  | "discord"
  | "whatsapp"
  | "gmail"
  | "imap_smtp"
  | "x"
  | "threads"
  | "linkedin";

export type ConnectorTransportMode =
  | "socket"
  | "polling"
  | "webhook"
  | "oauth_polling"
  | "imap_smtp"
  | "oauth_rest";

export type ExternalConnectorState =
  | "connected"
  | "reconnecting"
  | "paused"
  | "disconnected"
  | "error";

export type BotChannelBindingMode =
  | "read_only"
  | "draft_only"
  | "owner_chat"
  | "send_with_approval";

export interface ChannelAllowlistRule {
  readonly allowlistedSenders: readonly string[];
  readonly allowlistedChannels: readonly string[];
  readonly ownerOnlyChat: boolean;
}

export interface ExternalConnectorStatus {
  readonly id: string;
  readonly kind: ExternalConnectorKind;
  readonly label: string;
  readonly transportMode: ConnectorTransportMode;
  readonly state: ExternalConnectorState;
  readonly hasCredentials: boolean;
  readonly credentialFingerprint: string | null;
  readonly accountLabel: string | null;
  readonly scopes: readonly string[];
  readonly allowlist: ChannelAllowlistRule;
  readonly boundBotCount: number;
  readonly lastInboundAt: string | null;
  readonly lastOutboundAt: string | null;
  readonly lastError: string | null;
  readonly updatedAt: string;
}

export interface ConnectorGateState {
  readonly blocked: boolean;
  readonly code: "host_boot_hold" | "estop_active" | null;
  readonly hostMode: string;
  readonly estop: boolean;
}

export interface McpConnectorSummary {
  readonly botId: string;
  readonly connectorId: string;
  readonly verifiedReadOnly: boolean;
  readonly hasVaultRef: boolean;
}

export interface BotChannelBinding {
  readonly botId: string;
  readonly connectorId: string;
  readonly kind?: ExternalConnectorKind;
  readonly label?: string;
  readonly mode: BotChannelBindingMode;
  readonly ownerOnlyChat: boolean;
  readonly allowlist: ChannelAllowlistRule;
  readonly createdAt: string;
  readonly updatedAt: string;
}

export class ConnectorApiError extends Error {
  readonly status: number;
  readonly code?: string;

  constructor(status: number, message: string, code?: string) {
    super(message);
    this.name = "ConnectorApiError";
    this.status = status;
    this.code = code;
  }
}

async function requestConnectorJson<T>(path: string, init: RequestInit = {}): Promise<T> {
  const res = await fetch(`${serverOrigin}/api/connectors${path}`, {
    credentials: "include",
    ...init,
    headers: {
      ...(init.body !== undefined ? { "content-type": "application/json" } : {}),
      ...(init.headers ?? {}),
    },
  });
  const data = (await res.json().catch(() => null)) as
    | (T & { error?: { code?: string; message?: string } })
    | null;
  if (!res.ok) {
    const message = data?.error?.message ?? `Request failed (${res.status})`;
    throw new ConnectorApiError(res.status, message, data?.error?.code);
  }
  return data as T;
}

export function fetchUnifiedConnectors(signal?: AbortSignal) {
  return requestConnectorJson<{
    connectors: ExternalConnectorStatus[];
    gate: ConnectorGateState;
    mcpConnectors: McpConnectorSummary[];
    oauthConfiguredProviders?: string[];
  }>("", { ...(signal ? { signal } : {}) });
}

export function upsertUnifiedConnector(input: {
  id: string;
  kind: ExternalConnectorKind;
  label: string;
  transportMode: ConnectorTransportMode;
  accountLabel?: string;
  scopes?: string[];
  apiBaseUrl?: string;
  allowlist?: ChannelAllowlistRule;
  secrets?: Record<string, unknown>;
}) {
  return requestConnectorJson<{ connector: ExternalConnectorStatus }>("", {
    method: "POST",
    body: JSON.stringify(input),
  });
}

export function deleteUnifiedConnector(id: string) {
  return requestConnectorJson<{ ok: true }>(`/${encodeURIComponent(id)}`, {
    method: "DELETE",
  });
}

export function testUnifiedConnector(id: string) {
  return requestConnectorJson<{ ok: boolean; accountLabel: string | null; error: string | null }>(
    `/${encodeURIComponent(id)}/test`,
    { method: "POST" },
  );
}

export function startConnectorOAuth(
  id: string,
  input: {
    kind: "gmail" | "x" | "threads" | "linkedin";
    label?: string;
    clientId?: string;
    clientSecret?: string;
    mode: "loopback" | "paste_code";
    includeSendScope?: boolean;
  },
) {
  return requestConnectorJson<{
    state: string;
    authorizeUrl: string;
    redirectUri: string;
    expiresAt: string;
    mode: "loopback" | "paste_code";
    scopes: string[];
  }>(`/${encodeURIComponent(id)}/oauth/start`, {
    method: "POST",
    body: JSON.stringify(input),
  });
}

export function completeConnectorOAuth(
  id: string,
  input: { state: string; code?: string; redirectUrl?: string; accountLabel?: string },
) {
  return requestConnectorJson<{ connector: ExternalConnectorStatus }>(
    `/${encodeURIComponent(id)}/oauth/complete`,
    {
      method: "POST",
      body: JSON.stringify(input),
    },
  );
}

export function syncConnector(id: string) {
  return requestConnectorJson<{ ok: true; fetchedCount: number; rejectedCount: number }>(
    `/${encodeURIComponent(id)}/sync`,
    { method: "POST" },
  );
}

export function fetchBotChannelBindings(botId: string, signal?: AbortSignal) {
  return requestConnectorJson<{ bindings: BotChannelBinding[] }>(
    `/bots/${encodeURIComponent(botId)}/bindings`,
    { ...(signal ? { signal } : {}) },
  );
}

export function upsertBotChannelBinding(
  botId: string,
  connectorId: string,
  input: {
    mode: BotChannelBindingMode;
    ownerOnlyChat?: boolean;
    allowlist?: ChannelAllowlistRule;
  },
) {
  return requestConnectorJson<{ binding: BotChannelBinding }>(
    `/bots/${encodeURIComponent(botId)}/bindings/${encodeURIComponent(connectorId)}`,
    {
      method: "PUT",
      body: JSON.stringify(input),
    },
  );
}

export function deleteBotChannelBinding(botId: string, connectorId: string) {
  return requestConnectorJson<{ ok: true }>(
    `/bots/${encodeURIComponent(botId)}/bindings/${encodeURIComponent(connectorId)}`,
    { method: "DELETE" },
  );
}

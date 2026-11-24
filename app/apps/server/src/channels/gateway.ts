import { randomBytes } from "node:crypto";
import { type AfdeskFlagOverrides, type AfdeskFlags, resolveAfdeskFlags } from "../afdesk-flags";
import {
  assertChannelProvenanceBoundary,
  evaluateCommandGate,
  parseChannelCommand,
  type RawInboundChannelPayload,
  type RestrictedHostCapability,
  type TaggedChannelMessage,
  tagInboundChannelMessage,
} from "./command-gate";
import {
  ChannelGatewayError,
  type ChannelPairingStore,
  type ChannelProvider,
  ChannelProviderSchema,
  isExpiredTimestamp,
  type PairedChannelRecord,
  type PublicPairedChannelRecord,
  resolveBoundedTtlMs,
  toPublicPairedRecord,
} from "./pairing-store";

export type ChannelActionOp = "approve" | "decide";

export interface ChannelActionTicket {
  readonly actionId: string;
  readonly recordId: string;
  readonly provider: ChannelProvider;
  readonly channelId: string;
  readonly project: string;
  readonly run: string;
  readonly actionKey: string;
  readonly op: ChannelActionOp;
  readonly choiceIndex?: number;
  readonly choiceKey?: string;
  readonly createdAt: string;
  readonly expiresAt: string;
  readonly consumedAt: string | null;
}

export interface IssueChannelActionTicketInput {
  readonly recordId: string;
  readonly provider: ChannelProvider;
  readonly channelId: string;
  readonly project: string;
  readonly run: string;
  readonly actionKey: string;
  readonly op: string;
  readonly choiceIndex?: number;
  readonly choiceKey?: string;
  readonly ttlMs?: number;
}

export interface ActionTicketConsumerIdentity {
  readonly recordId: string;
  readonly provider: ChannelProvider;
  readonly channelId: string;
  readonly allowedProjects?: readonly string[];
}

export interface ChannelBoardCardView {
  readonly projectId: string;
  readonly cardKey: string;
  readonly runId: string | null;
  readonly cardState: string;
  readonly runDone: boolean;
}

export interface ChannelBoardStatus {
  readonly cards: readonly ChannelBoardCardView[];
}

export interface ChannelControlBridge {
  readBoardStatus(projectId?: string): Promise<ChannelBoardStatus>;
  startRequest(req: {
    readonly projectId: string;
    readonly task: string;
    readonly provenance: TaggedChannelMessage;
  }): Promise<{ readonly requestId: string; readonly origin: string; readonly accepted: boolean }>;
  approveAction(req: {
    readonly project: string;
    readonly run: string;
    readonly actionKey: string;
    readonly op: ChannelActionOp;
    readonly choiceIndex?: number;
    readonly choiceKey?: string;
    readonly provenance: TaggedChannelMessage;
  }): Promise<{ readonly ok: boolean; readonly code: number }>;
  abortRun(req: {
    readonly projectId?: string;
    readonly runId: string;
    readonly provenance: TaggedChannelMessage;
  }): Promise<{ readonly ok: boolean; readonly code: number }>;
}

export interface ChannelGatewayOptions {
  readonly pairingStore: ChannelPairingStore;
  readonly bridge: ChannelControlBridge;
  readonly flags?: AfdeskFlagOverrides;
  readonly expectedPort?: number;
  readonly allowedOrigins?: readonly string[];
  readonly requireHttpHeaders?: boolean;
  readonly now?: () => number;
}

export interface InboundGatewayRequest {
  readonly token: string | undefined;
  readonly payload: RawInboundChannelPayload;
  readonly headers?: Readonly<Record<string, string | undefined>>;
}

export interface HttpInboundGatewayRequest extends InboundGatewayRequest {
  readonly headers: Readonly<Record<string, string | undefined>>;
}

export type ChannelGatewayResponse =
  | {
      readonly handled: false;
      readonly kind: "untrusted_text";
      readonly taggedMessage: TaggedChannelMessage;
    }
  | {
      readonly handled: true;
      readonly kind: "board_status";
      readonly taggedMessage: TaggedChannelMessage;
      readonly record: PublicPairedChannelRecord;
      readonly status: ChannelBoardStatus;
    }
  | {
      readonly handled: true;
      readonly kind: "request_start";
      readonly taggedMessage: TaggedChannelMessage;
      readonly record: PublicPairedChannelRecord;
      readonly result: {
        readonly requestId: string;
        readonly origin: string;
        readonly accepted: boolean;
      };
    }
  | {
      readonly handled: true;
      readonly kind: "action_approve";
      readonly taggedMessage: TaggedChannelMessage;
      readonly record: PublicPairedChannelRecord;
      readonly ticket: ChannelActionTicket;
      readonly result: { readonly ok: boolean; readonly code: number };
    }
  | {
      readonly handled: true;
      readonly kind: "run_abort";
      readonly taggedMessage: TaggedChannelMessage;
      readonly record: PublicPairedChannelRecord;
      readonly result: { readonly ok: boolean; readonly code: number };
    };

const LOOPBACK_BIND_HOSTS: ReadonlySet<string> = new Set(["127.0.0.1", "::1", "localhost"]);
const ALLOWED_FETCH_SITES: ReadonlySet<string> = new Set(["none", "same-origin"]);
const ALLOWED_CHANNEL_ACTION_OPS: ReadonlySet<string> = new Set(["approve", "decide"]);
const DEFAULT_TICKET_TTL_MS = 10 * 60_000;
const MAX_TICKET_TTL_MS = 60 * 60_000;
const MAX_ACTIVE_ACTION_TICKETS = 256;
const MESSAGE_DEDUP_TTL_MS = 15 * 60_000;
const MAX_SEEN_MESSAGE_IDS = 2_048;

const COMPLETED_BOARD_CARD_STATES: ReadonlySet<string> = new Set([
  "DONE",
  "READY_TO_MERGE",
  "PR_OPEN",
  "MERGED",
]);

function normalizeOrigin(raw: string): string | null {
  try {
    const parsed = new URL(raw);
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") return null;
    if (parsed.origin === "null") return null;
    return parsed.origin.toLowerCase();
  } catch {
    return null;
  }
}

function parseHostHeader(
  rawHost: string,
): { readonly host: string; readonly port: number | null } | null {
  const trimmed = rawHost.trim().toLowerCase();
  if (trimmed.length === 0 || /[\s/\\@]/.test(trimmed)) return null;
  if (trimmed.startsWith("[")) {
    const closeIdx = trimmed.indexOf("]");
    if (closeIdx === -1) return null;
    const ipv6Host = trimmed.slice(1, closeIdx);
    const tail = trimmed.slice(closeIdx + 1);
    if (tail.length === 0) return { host: ipv6Host, port: null };
    if (!tail.startsWith(":")) return null;
    const portStr = tail.slice(1);
    if (!/^\d{1,5}$/.test(portStr)) return null;
    const port = Number(portStr);
    if (!Number.isInteger(port) || port < 1 || port > 65_535) return null;
    return { host: ipv6Host, port };
  }
  const colonIdx = trimmed.indexOf(":");
  if (colonIdx === -1) return { host: trimmed, port: null };
  if (trimmed.indexOf(":", colonIdx + 1) !== -1) return null;
  const host = trimmed.slice(0, colonIdx);
  const portStr = trimmed.slice(colonIdx + 1);
  if (!host || !/^\d{1,5}$/.test(portStr)) return null;
  const port = Number(portStr);
  if (!Number.isInteger(port) || port < 1 || port > 65_535) return null;
  return { host, port };
}

function assertProjectAccess(
  record: PairedChannelRecord,
  projectId: string | undefined,
  requireExplicitProject: boolean,
): void {
  if (!record.allowedProjects) return;
  if (!projectId) {
    if (requireExplicitProject) {
      throw new ChannelGatewayError(
        403,
        "channel_project_denied",
        "Project-scoped channel token must specify an allowed projectId",
      );
    }
    return;
  }
  if (!record.allowedProjects.includes(projectId)) {
    throw new ChannelGatewayError(
      403,
      "channel_project_denied",
      `Channel token is not permitted to access project ${projectId}`,
    );
  }
}

export function isRunCompletedFromBoard(card: ChannelBoardCardView): boolean {
  return card.runDone === true && COMPLETED_BOARD_CARD_STATES.has(card.cardState);
}

export class ChannelActionTicketStore {
  private readonly now: () => number;
  private readonly tickets = new Map<string, ChannelActionTicket>();

  constructor(now: () => number = Date.now) {
    this.now = now;
  }

  issue(input: IssueChannelActionTicketInput): ChannelActionTicket {
    if (!ALLOWED_CHANNEL_ACTION_OPS.has(input.op)) {
      throw new ChannelGatewayError(
        403,
        "channel_action_op_forbidden",
        `Action op ${input.op} cannot be delegated to channel gateway`,
      );
    }
    const provider = ChannelProviderSchema.parse(input.provider);
    if (
      !input.recordId.trim() ||
      !input.channelId.trim() ||
      !input.project.trim() ||
      !input.run.trim() ||
      !input.actionKey.trim()
    ) {
      throw new ChannelGatewayError(
        400,
        "invalid_action_ticket",
        "Action ticket requires recordId, channelId, project, run, and actionKey",
      );
    }
    if (
      input.op === "decide" &&
      input.choiceIndex === undefined &&
      !(input.choiceKey && input.choiceKey.trim().length > 0)
    ) {
      throw new ChannelGatewayError(
        400,
        "invalid_decide_ticket",
        "Decision action ticket requires explicit choiceIndex or choiceKey",
      );
    }
    const ttlMs = resolveBoundedTtlMs(input.ttlMs, DEFAULT_TICKET_TTL_MS, 5_000, MAX_TICKET_TTL_MS);
    const nowMs = this.now();
    this.pruneExpiredAndConsumed(nowMs);
    if (this.tickets.size >= MAX_ACTIVE_ACTION_TICKETS) {
      throw new ChannelGatewayError(
        429,
        "action_ticket_queue_full",
        "Too many active channel action tickets",
      );
    }
    const ticket: ChannelActionTicket = Object.freeze({
      actionId: `act_${randomBytes(18).toString("base64url")}`,
      recordId: input.recordId.trim(),
      provider,
      channelId: input.channelId.trim(),
      project: input.project.trim(),
      run: input.run.trim(),
      actionKey: input.actionKey.trim(),
      op: input.op as ChannelActionOp,
      ...(input.choiceIndex !== undefined ? { choiceIndex: input.choiceIndex } : {}),
      ...(input.choiceKey !== undefined ? { choiceKey: input.choiceKey } : {}),
      createdAt: new Date(nowMs).toISOString(),
      expiresAt: new Date(nowMs + ttlMs).toISOString(),
      consumedAt: null,
    });
    this.tickets.set(ticket.actionId, ticket);
    return ticket;
  }

  consume(actionId: string, consumer: ActionTicketConsumerIdentity): ChannelActionTicket {
    const nowMs = this.now();
    const existing = this.tickets.get(actionId);
    if (!existing) {
      throw new ChannelGatewayError(
        404,
        "action_ticket_not_found",
        "Opaque action_id was not found",
      );
    }
    if (existing.consumedAt !== null) {
      throw new ChannelGatewayError(
        409,
        "action_ticket_already_used",
        "Opaque action_id has already been consumed",
      );
    }
    if (isExpiredTimestamp(existing.expiresAt, nowMs)) {
      this.tickets.delete(actionId);
      throw new ChannelGatewayError(409, "action_ticket_expired", "Opaque action_id has expired");
    }
    if (
      existing.recordId !== consumer.recordId ||
      existing.provider !== consumer.provider ||
      existing.channelId !== consumer.channelId
    ) {
      throw new ChannelGatewayError(
        403,
        "action_ticket_sender_mismatch",
        "Opaque action_id is bound to a different paired channel sender",
      );
    }
    if (consumer.allowedProjects && !consumer.allowedProjects.includes(existing.project)) {
      throw new ChannelGatewayError(
        403,
        "channel_project_denied",
        `Channel token is not permitted to approve actions for project ${existing.project}`,
      );
    }
    const consumed: ChannelActionTicket = Object.freeze({
      ...existing,
      consumedAt: new Date(nowMs).toISOString(),
    });
    this.tickets.set(actionId, consumed);
    return consumed;
  }

  private pruneExpiredAndConsumed(nowMs: number): void {
    for (const [id, ticket] of this.tickets.entries()) {
      if (isExpiredTimestamp(ticket.expiresAt, nowMs)) {
        this.tickets.delete(id);
      }
    }
    if (this.tickets.size >= MAX_ACTIVE_ACTION_TICKETS) {
      for (const [id, ticket] of this.tickets.entries()) {
        if (ticket.consumedAt !== null) {
          this.tickets.delete(id);
        }
      }
    }
  }
}

export class ChannelGateway {
  readonly flags: Readonly<AfdeskFlags>;
  readonly actionTickets: ChannelActionTicketStore;
  private readonly pairingStore: ChannelPairingStore;
  private readonly bridge: ChannelControlBridge;
  private readonly expectedPort: number | undefined;
  private readonly allowedOrigins: ReadonlySet<string>;
  private readonly requireHttpHeaders: boolean;
  private readonly seenMessages = new Map<string, number>();
  private readonly now: () => number;

  constructor(opts: ChannelGatewayOptions) {
    this.pairingStore = opts.pairingStore;
    this.bridge = opts.bridge;
    this.flags = resolveAfdeskFlags(opts.flags);
    this.expectedPort = opts.expectedPort;
    this.requireHttpHeaders = opts.requireHttpHeaders ?? false;
    this.now = opts.now ?? Date.now;
    const normalizedOrigins = new Set<string>();
    for (const rawOrigin of opts.allowedOrigins ?? []) {
      const normalized = normalizeOrigin(rawOrigin);
      if (normalized) normalizedOrigins.add(normalized);
    }
    this.allowedOrigins = normalizedOrigins;
    this.actionTickets = new ChannelActionTicketStore(this.now);
  }

  desiredBindHost(): "127.0.0.1" | "0.0.0.0" {
    return this.flags.remoteAccess ? "0.0.0.0" : "127.0.0.1";
  }

  assertBindHostAllowed(bindHost: string): void {
    const normalized = bindHost.trim().toLowerCase();
    if (!this.flags.remoteAccess && !LOOPBACK_BIND_HOSTS.has(normalized)) {
      throw new ChannelGatewayError(
        403,
        "remote_access_disabled",
        `Refusing non-loopback channel gateway bind (${bindHost}) while remoteAccess is false`,
      );
    }
  }

  assertRequestHeadersAllowed(
    headers?: Readonly<Record<string, string | undefined>>,
    requirePresent = this.requireHttpHeaders,
  ): void {
    if (!headers) {
      if (requirePresent) {
        throw new ChannelGatewayError(
          403,
          "missing_http_headers",
          "HTTP channel gateway requests must include validated Host and browser-origin headers",
        );
      }
      return;
    }

    const lowered = new Map<string, string>();
    for (const [key, value] of Object.entries(headers)) {
      if (typeof value === "string") {
        lowered.set(key.toLowerCase(), value.trim());
      }
    }

    const secFetchSite = lowered.get("sec-fetch-site");
    if (secFetchSite !== undefined && !ALLOWED_FETCH_SITES.has(secFetchSite.toLowerCase())) {
      throw new ChannelGatewayError(
        403,
        "cross_site_forbidden",
        `Browser Sec-Fetch-Site (${secFetchSite}) is rejected by channel gateway`,
      );
    }

    const rawOrigin = lowered.get("origin");
    if (rawOrigin !== undefined) {
      const normalizedOrigin = normalizeOrigin(rawOrigin);
      if (!normalizedOrigin || !this.allowedOrigins.has(normalizedOrigin)) {
        throw new ChannelGatewayError(
          403,
          "origin_not_allowed",
          `Origin header (${rawOrigin}) is not on the channel gateway allowlist`,
        );
      }
    }

    const rawHost = lowered.get("host");
    if (!rawHost) {
      throw new ChannelGatewayError(
        403,
        "invalid_host_header",
        "Channel gateway HTTP requests require a valid Host header",
      );
    }
    const parsedHost = parseHostHeader(rawHost);
    if (!parsedHost) {
      throw new ChannelGatewayError(
        403,
        "invalid_host_header",
        `Malformed Host header: ${rawHost}`,
      );
    }
    if (!this.flags.remoteAccess && !LOOPBACK_BIND_HOSTS.has(parsedHost.host)) {
      throw new ChannelGatewayError(
        403,
        "invalid_host_header",
        `Refusing non-loopback Host header (${rawHost}) while remoteAccess is false`,
      );
    }
    if (this.expectedPort !== undefined && parsedHost.port !== this.expectedPort) {
      throw new ChannelGatewayError(
        403,
        "invalid_host_header",
        `Host header port (${parsedHost.port ?? "none"}) does not match expected port ${this.expectedPort}`,
      );
    }
  }

  assertCapabilityAllowed(
    message: TaggedChannelMessage,
    capability: RestrictedHostCapability,
  ): never {
    return assertChannelProvenanceBoundary(message, capability);
  }

  async handleHttpInbound(request: HttpInboundGatewayRequest): Promise<ChannelGatewayResponse> {
    this.assertRequestHeadersAllowed(request.headers, true);
    return this.processInbound(request);
  }

  async handleInbound(request: InboundGatewayRequest): Promise<ChannelGatewayResponse> {
    this.assertRequestHeadersAllowed(request.headers, this.requireHttpHeaders);
    return this.processInbound(request);
  }

  private async processInbound(request: InboundGatewayRequest): Promise<ChannelGatewayResponse> {
    const nowMs = this.now();
    const taggedMessage = tagInboundChannelMessage(request.payload, new Date(nowMs).toISOString());

    const caller = this.pairingStore.verifyToken(request.token, nowMs);
    if (!caller) {
      throw new ChannelGatewayError(
        401,
        "channel_unauthorized",
        "Missing, expired, or revoked channel token",
      );
    }
    if (caller.provider !== taggedMessage.provider || caller.senderId !== taggedMessage.senderId) {
      throw new ChannelGatewayError(
        403,
        "channel_sender_mismatch",
        "Channel token does not match inbound sender identity",
      );
    }

    this.recordAndAssertUniqueMessage(taggedMessage, nowMs);

    const parsed = parseChannelCommand(taggedMessage.rawText);

    if (parsed.kind === "untrusted_text") {
      return { handled: false, kind: "untrusted_text", taggedMessage };
    }
    if (parsed.kind === "rejected") {
      throw new ChannelGatewayError(
        parsed.code === "command_not_allowed" ? 403 : 400,
        parsed.code,
        parsed.reason,
      );
    }

    const decision = evaluateCommandGate({
      pairingStore: this.pairingStore,
      token: request.token,
      message: taggedMessage,
      command: parsed,
      nowMs,
    });
    const publicRecord = toPublicPairedRecord(decision.record);

    if (decision.command.kind === "board_status") {
      assertProjectAccess(decision.record, decision.command.projectId, false);
      const rawStatus = await this.bridge.readBoardStatus(decision.command.projectId);
      const allowedProjects = decision.record.allowedProjects;
      const status: ChannelBoardStatus = allowedProjects
        ? {
            cards: rawStatus.cards.filter((card) => allowedProjects.includes(card.projectId)),
          }
        : rawStatus;
      return {
        handled: true,
        kind: "board_status",
        taggedMessage,
        record: publicRecord,
        status,
      };
    }

    if (decision.command.kind === "request_start") {
      assertProjectAccess(decision.record, decision.command.projectId, true);
      const result = await this.bridge.startRequest({
        projectId: decision.command.projectId,
        task: decision.command.task,
        provenance: taggedMessage,
      });
      return {
        handled: true,
        kind: "request_start",
        taggedMessage,
        record: publicRecord,
        result,
      };
    }

    if (decision.command.kind === "action_approve") {
      const ticket = this.actionTickets.consume(decision.command.actionId, {
        recordId: decision.record.id,
        provider: taggedMessage.provider,
        channelId: taggedMessage.channelId,
        ...(decision.record.allowedProjects
          ? { allowedProjects: decision.record.allowedProjects }
          : {}),
      });
      const result = await this.bridge.approveAction({
        project: ticket.project,
        run: ticket.run,
        actionKey: ticket.actionKey,
        op: ticket.op,
        ...(ticket.choiceIndex !== undefined ? { choiceIndex: ticket.choiceIndex } : {}),
        ...(ticket.choiceKey !== undefined ? { choiceKey: ticket.choiceKey } : {}),
        provenance: taggedMessage,
      });
      return {
        handled: true,
        kind: "action_approve",
        taggedMessage,
        record: publicRecord,
        ticket,
        result,
      };
    }

    assertProjectAccess(decision.record, decision.command.projectId, true);
    const result = await this.bridge.abortRun({
      ...(decision.command.projectId ? { projectId: decision.command.projectId } : {}),
      runId: decision.command.runId,
      provenance: taggedMessage,
    });
    return {
      handled: true,
      kind: "run_abort",
      taggedMessage,
      record: publicRecord,
      result,
    };
  }

  private recordAndAssertUniqueMessage(message: TaggedChannelMessage, nowMs: number): void {
    for (const [key, expiresAtMs] of this.seenMessages.entries()) {
      if (nowMs >= expiresAtMs) {
        this.seenMessages.delete(key);
      }
    }
    const dedupKey = `${message.provider}:${message.channelId}:${message.messageId}`;
    const existingExpiry = this.seenMessages.get(dedupKey);
    if (existingExpiry !== undefined && nowMs < existingExpiry) {
      throw new ChannelGatewayError(
        409,
        "duplicate_channel_message",
        "Inbound channel message has already been processed",
      );
    }
    if (this.seenMessages.size >= MAX_SEEN_MESSAGE_IDS) {
      const oldestKey = this.seenMessages.keys().next().value;
      if (oldestKey !== undefined) {
        this.seenMessages.delete(oldestKey);
      }
    }
    this.seenMessages.set(dedupKey, nowMs + MESSAGE_DEDUP_TTL_MS);
  }
}

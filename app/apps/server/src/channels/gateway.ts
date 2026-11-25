import { type AfdeskFlagOverrides, type AfdeskFlags, resolveAfdeskFlags } from "../afdesk-flags";
import { assertNoPlaintextSecrets } from "../security/secret-ingress-guard";
import {
  type ActionTicketConsumerIdentity,
  type ChannelActionOp,
  type ChannelActionTicket,
  ChannelActionTicketStore,
  type ChannelBoardCardView,
  type ChannelBoardStatus,
  type IssueChannelActionTicketInput,
  isRunCompletedFromBoard,
} from "./action-tickets";
import {
  assertChannelProvenanceBoundary,
  evaluateCommandGate,
  parseChannelCommand,
  type RawInboundChannelPayload,
  type RestrictedHostCapability,
  type TaggedChannelMessage,
  tagInboundChannelMessage,
} from "./command-gate";
import { assertGatewayRequestHeaders, LOOPBACK_BIND_HOSTS, normalizeOrigin } from "./http-headers";
import {
  ChannelGatewayError,
  type ChannelPairingStore,
  type PairedChannelRecord,
  type PublicPairedChannelRecord,
  toPublicPairedRecord,
} from "./pairing-store";

export {
  type ActionTicketConsumerIdentity,
  type ChannelActionOp,
  type ChannelActionTicket,
  ChannelActionTicketStore,
  type ChannelBoardCardView,
  type ChannelBoardStatus,
  type IssueChannelActionTicketInput,
  isRunCompletedFromBoard,
};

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

const MESSAGE_DEDUP_TTL_MS = 15 * 60_000;
const MAX_SEEN_MESSAGE_IDS = 2_048;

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
    this.requireHttpHeaders = opts.requireHttpHeaders ?? true;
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
    assertGatewayRequestHeaders({
      headers,
      requirePresent,
      remoteAccess: this.flags.remoteAccess,
      expectedPort: this.expectedPort,
      allowedOrigins: this.allowedOrigins,
    });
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

    this.recordAndAssertUniqueMessage(taggedMessage, caller.id, nowMs);
    assertNoPlaintextSecrets({ text: taggedMessage.rawText });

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
    if (decision.command.projectId) {
      await this.assertRunBelongsToProject(decision.command.projectId, decision.command.runId);
    }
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

  private async assertRunBelongsToProject(projectId: string, runId: string): Promise<void> {
    const board = await this.bridge.readBoardStatus(projectId);
    const ownsRun = board.cards.some(
      (card) => card.projectId === projectId && card.runId === runId,
    );
    if (!ownsRun) {
      throw new ChannelGatewayError(
        403,
        "channel_run_project_mismatch",
        `Run ${runId} does not belong to project ${projectId}`,
      );
    }
  }

  private recordAndAssertUniqueMessage(
    message: TaggedChannelMessage,
    callerId: string,
    nowMs: number,
  ): void {
    for (const [key, expiresAtMs] of this.seenMessages.entries()) {
      if (nowMs >= expiresAtMs) {
        this.seenMessages.delete(key);
      }
    }
    const dedupKey = `${message.provider}:${message.channelId}:${callerId}:${message.messageId}`;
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

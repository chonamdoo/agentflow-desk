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
  isExpiredTimestamp,
  type PairedChannelRecord,
  resolveBoundedTtlMs,
} from "./pairing-store";

export type ChannelActionOp = "approve" | "decide";

export interface ChannelActionTicket {
  readonly actionId: string;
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
  readonly project: string;
  readonly run: string;
  readonly actionKey: string;
  readonly op: string;
  readonly choiceIndex?: number;
  readonly choiceKey?: string;
  readonly ttlMs?: number;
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
  readonly now?: () => number;
}

export interface InboundGatewayRequest {
  readonly token: string | undefined;
  readonly payload: RawInboundChannelPayload;
  readonly headers?: Readonly<Record<string, string | undefined>>;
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
      readonly record: PairedChannelRecord;
      readonly status: ChannelBoardStatus;
    }
  | {
      readonly handled: true;
      readonly kind: "request_start";
      readonly taggedMessage: TaggedChannelMessage;
      readonly record: PairedChannelRecord;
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
      readonly record: PairedChannelRecord;
      readonly ticket: ChannelActionTicket;
      readonly result: { readonly ok: boolean; readonly code: number };
    }
  | {
      readonly handled: true;
      readonly kind: "run_abort";
      readonly taggedMessage: TaggedChannelMessage;
      readonly record: PairedChannelRecord;
      readonly result: { readonly ok: boolean; readonly code: number };
    };

const LOOPBACK_BIND_HOSTS: ReadonlySet<string> = new Set(["127.0.0.1", "::1", "localhost"]);
const ALLOWED_CHANNEL_ACTION_OPS: ReadonlySet<string> = new Set(["approve", "decide"]);
const DEFAULT_TICKET_TTL_MS = 10 * 60_000;
const MAX_TICKET_TTL_MS = 60 * 60_000;
const MAX_ACTIVE_ACTION_TICKETS = 256;

const COMPLETED_BOARD_CARD_STATES: ReadonlySet<string> = new Set([
  "DONE",
  "READY_TO_MERGE",
  "PR_OPEN",
  "MERGED",
]);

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
    if (!input.project.trim() || !input.run.trim() || !input.actionKey.trim()) {
      throw new ChannelGatewayError(
        400,
        "invalid_action_ticket",
        "Action ticket requires project, run, and actionKey",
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
      project: input.project,
      run: input.run,
      actionKey: input.actionKey,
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

  consume(actionId: string): ChannelActionTicket {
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
  private readonly now: () => number;

  constructor(opts: ChannelGatewayOptions) {
    this.pairingStore = opts.pairingStore;
    this.bridge = opts.bridge;
    this.flags = resolveAfdeskFlags(opts.flags);
    this.now = opts.now ?? Date.now;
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

  assertRequestHeadersAllowed(headers?: Readonly<Record<string, string | undefined>>): void {
    if (!headers) return;
    for (const [key, value] of Object.entries(headers)) {
      if (key.toLowerCase() === "sec-fetch-site" && value?.trim().toLowerCase() === "cross-site") {
        throw new ChannelGatewayError(
          403,
          "cross_site_forbidden",
          "Cross-site browser requests are rejected by channel gateway",
        );
      }
    }
  }

  assertCapabilityAllowed(
    message: TaggedChannelMessage,
    capability: RestrictedHostCapability,
  ): never {
    return assertChannelProvenanceBoundary(message, capability);
  }

  async handleInbound(request: InboundGatewayRequest): Promise<ChannelGatewayResponse> {
    this.assertRequestHeadersAllowed(request.headers);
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

    if (decision.command.kind === "board_status") {
      const status = await this.bridge.readBoardStatus(decision.command.projectId);
      return {
        handled: true,
        kind: "board_status",
        taggedMessage,
        record: decision.record,
        status,
      };
    }

    if (decision.command.kind === "request_start") {
      const result = await this.bridge.startRequest({
        projectId: decision.command.projectId,
        task: decision.command.task,
        provenance: taggedMessage,
      });
      return {
        handled: true,
        kind: "request_start",
        taggedMessage,
        record: decision.record,
        result,
      };
    }

    if (decision.command.kind === "action_approve") {
      const ticket = this.actionTickets.consume(decision.command.actionId);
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
        record: decision.record,
        ticket,
        result,
      };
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
      record: decision.record,
      result,
    };
  }
}

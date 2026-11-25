import { randomBytes } from "node:crypto";
import {
  ChannelGatewayError,
  type ChannelProvider,
  ChannelProviderSchema,
  isExpiredTimestamp,
  resolveBoundedTtlMs,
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
      input.choiceIndex !== undefined &&
      (typeof input.choiceIndex !== "number" ||
        !Number.isInteger(input.choiceIndex) ||
        input.choiceIndex < 0)
    ) {
      throw new ChannelGatewayError(
        400,
        "invalid_decide_ticket",
        "Decision action ticket choiceIndex must be a non-negative integer",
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

  get(actionId: string): ChannelActionTicket | undefined {
    const existing = this.tickets.get(actionId);
    if (!existing) return undefined;
    if (existing.consumedAt === null && isExpiredTimestamp(existing.expiresAt, this.now())) {
      this.tickets.delete(actionId);
      return undefined;
    }
    return existing;
  }

  list(): readonly ChannelActionTicket[] {
    const nowMs = this.now();
    for (const [id, ticket] of this.tickets.entries()) {
      if (ticket.consumedAt === null && isExpiredTimestamp(ticket.expiresAt, nowMs)) {
        this.tickets.delete(id);
      }
    }
    return Object.freeze([...this.tickets.values()]);
  }

  revoke(actionId: string): boolean {
    const existing = this.tickets.get(actionId);
    if (!existing || existing.consumedAt !== null) return false;
    return this.tickets.delete(actionId);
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

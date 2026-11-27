import type { DatabaseSync } from "node:sqlite";
import {
  detectInternalDisclosureQuery,
  INTERNAL_DISCLOSURE_REFUSAL_KO,
} from "../../security/internal-disclosure-guard";
import {
  type AntiLoopLimits,
  checkAntiLoopRules,
  type InternalRoomState,
  type MutableChainRecord,
  recordHandoffEdge,
  snapshotChainState,
  snapshotRoomState,
} from "./room-anti-loop.js";
import {
  activateIngressMessage,
  createInternalRoom,
  haltRoomChain,
  type RoomRegistryStore,
  resetRoomStateToIdle,
} from "./room-lifecycle.js";
import {
  assertOriginPrincipalMatch,
  computeInitialTaint,
  evaluateRoomActionPolicy,
  propagateChainTaint,
  validateApprovalForConsumption,
} from "./room-policy.js";
import {
  ensureRoomSqliteSchema,
  loadRoomRouterState,
  type MutableApprovalRecord,
  saveRoomRouterState,
} from "./room-sqlite-store.js";
import {
  type ActiveTurnContext,
  type AskOwnerInput,
  type AskOwnerResult,
  assertActionClass,
  assertAutonomyLevel,
  assertNonEmptyIdentifier,
  assertNonEmptyText,
  assertNonNegativeInt,
  assertOriginClass,
  assertPositiveInt,
  assertRootPrincipal,
  assertSha256Hex,
  assertValidSlug,
  type BotProfile,
  buildHandoffEnvelope,
  type CompleteTurnInput,
  type CompleteTurnResult,
  type CreateRoomInput,
  DEFAULT_APPROVAL_TTL_MS,
  DEFAULT_CHAIN_WALL_CLOCK_MS,
  DEFAULT_MAX_VISITS_PER_BOT,
  DEFAULT_RATE_WINDOW_MS,
  DEFAULT_ROOM_QUEUE_CAP,
  DEFAULT_ROUTES_PER_MINUTE,
  DEFAULT_TURN_LEASE_MS,
  type HandoffInput,
  type HandoffResult,
  type IngestMessageInput,
  type IngestMessageResult,
  type IssueOwnerApprovalInput,
  MAX_LEASE_RETRIES_PER_BOT,
  type ObserveTurnTaintInput,
  type OwnerApprovalRecord,
  type OwnerReplyInput,
  type RoomActionDecision,
  type RoomActionRequest,
  type RoomChainRecord,
  type RoomHandoffRecord,
  type RoomMessageRecord,
  type RoomOwnerCard,
  type RoomRouterClock,
  RoomRouterError,
  type RoomRouterGuardProbeFlags,
  type RoomRouterOptions,
  type RoomSnapshot,
  type RoomToolDescriptor,
  type RouteNextResult,
  sha256Hex,
  type TurnTaintAuthority,
} from "./room-types.js";

const STANDUP_TOOLS: readonly RoomToolDescriptor[] = Object.freeze([]);
const ROUTABLE_TOOLS: readonly RoomToolDescriptor[] = Object.freeze([
  Object.freeze({ name: "handoff", mode: "single_target_sequential" }),
]);

const ROUTER_GUARD_PROBES = new WeakMap<RoomRouter, RoomRouterGuardProbeFlags>();

export class RoomRouter implements TurnTaintAuthority {
  private readonly db: DatabaseSync | null;
  private readonly now: RoomRouterClock;
  private readonly turnLeaseMs: number;
  private readonly antiLoopLimits: AntiLoopLimits;
  private readonly queueCap: number;
  private readonly store: RoomRegistryStore;
  private readonly approvals = new Map<string, MutableApprovalRecord>();
  private seqCounter = 0;

  constructor(options: RoomRouterOptions = {}) {
    this.db = options.db ?? null;
    this.now = options.now ?? (() => Date.now());
    this.turnLeaseMs = assertPositiveInt(
      options.turnLeaseMs ?? DEFAULT_TURN_LEASE_MS,
      "turnLeaseMs",
    );
    this.antiLoopLimits = {
      chainWallClockMs: assertPositiveInt(
        options.chainWallClockMs ?? DEFAULT_CHAIN_WALL_CLOCK_MS,
        "chainWallClockMs",
      ),
      maxRoutesPerMinute: assertPositiveInt(
        options.maxRoutesPerMinute ?? DEFAULT_ROUTES_PER_MINUTE,
        "maxRoutesPerMinute",
      ),
      rateWindowMs: assertPositiveInt(
        options.rateWindowMs ?? DEFAULT_RATE_WINDOW_MS,
        "rateWindowMs",
      ),
      maxVisitsPerBot: assertPositiveInt(
        options.maxVisitsPerBot ?? DEFAULT_MAX_VISITS_PER_BOT,
        "maxVisitsPerBot",
      ),
    };
    this.queueCap = assertPositiveInt(options.queueCap ?? DEFAULT_ROOM_QUEUE_CAP, "queueCap");
    this.store = {
      bots: new Map(),
      rooms: new Map(),
      chains: new Map(),
      messages: new Map(),
      messageBodies: new Map(),
      seenMsgIds: new Set(),
      handoffs: new Map(),
      ownerCards: [],
      nextId: (prefix: string) => this.nextId(prefix),
    };
    if (this.db !== null) {
      ensureRoomSqliteSchema(this.db);
      this.seqCounter = loadRoomRouterState(this.db, this.store, this.approvals);
    }
  }

  registerBot(profile: BotProfile): BotProfile {
    const botId = assertNonEmptyIdentifier(profile.botId, "botId");
    const slug = assertValidSlug(profile.slug);
    const autonomyLevel = assertAutonomyLevel(profile.autonomyLevel, "autonomyLevel");
    if (this.store.bots.has(botId)) {
      throw new RoomRouterError("bot_exists", `Bot already registered: ${botId}`);
    }
    const frozen: BotProfile = Object.freeze({
      botId,
      slug,
      autonomyLevel,
      isPrimary: profile.isPrimary === true,
    });
    this.store.bots.set(botId, frozen);
    this.persist();
    return frozen;
  }

  createRoom(input: CreateRoomInput): RoomSnapshot {
    const created = snapshotRoomState(createInternalRoom(input, this.store));
    this.persist();
    return created;
  }

  getBotRoomToolSurface(roomId: string): readonly RoomToolDescriptor[] {
    return this.requireRoom(roomId).mode === "standup" ? STANDUP_TOOLS : ROUTABLE_TOOLS;
  }

  getRoom(roomId: string): RoomSnapshot {
    return snapshotRoomState(this.requireRoom(roomId));
  }

  getChain(chainId: string): RoomChainRecord {
    return snapshotChainState(this.requireChain(chainId));
  }

  getRoomMessages(roomId: string): readonly RoomMessageRecord[] {
    this.requireRoom(roomId);
    return [...(this.store.messages.get(roomId) ?? [])];
  }

  getMessageBody(bodyRef: string): string | null {
    assertNonEmptyIdentifier(bodyRef, "bodyRef");
    return this.store.messageBodies.get(bodyRef) ?? null;
  }

  getChainHandoffs(chainId: string): readonly RoomHandoffRecord[] {
    this.requireChain(chainId);
    return [...(this.store.handoffs.get(chainId) ?? [])];
  }

  getOwnerCards(roomId?: string): readonly RoomOwnerCard[] {
    if (roomId === undefined) {
      return [...this.store.ownerCards];
    }
    this.requireRoom(roomId);
    return this.store.ownerCards.filter((card) => card.roomId === roomId);
  }

  observeTurnTaint(input: ObserveTurnTaintInput): ActiveTurnContext {
    const { room, chain } = this.requireActiveTurnOwner(input.roomId, input.botId, input.turnSeq);
    if (input.turnTainted === true) {
      this.applyTurnTaintAndTokens(chain, true, 0);
      this.persist();
    }
    return Object.freeze({
      roomId: room.roomId,
      chainId: chain.chainId,
      botId: input.botId,
      turnSeq: room.turnSeq,
      taint: chain.taint,
    });
  }

  issueOwnerApproval(input: IssueOwnerApprovalInput): OwnerApprovalRecord {
    const room = this.requireRoom(input.roomId);
    if (room.state === "ESTOPPED") {
      throw new RoomRouterError("room_estopped", `Room is estopped: ${room.roomId}`);
    }
    const chain = this.requireChain(input.chainId);
    if (chain.roomId !== room.roomId || chain.status !== "open") {
      throw new RoomRouterError("chain_not_found", "Approval requires an open chain in this room");
    }
    const botId = assertNonEmptyIdentifier(input.botId, "botId");
    if (!this.isRoomMember(room, botId)) {
      throw new RoomRouterError("bot_not_member", `Bot is not a room member: ${botId}`);
    }
    const actionClass = assertActionClass(input.actionClass);
    const payloadSha256 = assertSha256Hex(input.payloadSha256, "payloadSha256");
    const ttlMs = assertPositiveInt(input.ttlMs ?? DEFAULT_APPROVAL_TTL_MS, "ttlMs");
    const now = this.now();
    const approvalId = this.nextId("appr");
    const record: MutableApprovalRecord = {
      approvalId,
      roomId: room.roomId,
      chainId: chain.chainId,
      botId,
      actionClass,
      payloadSha256,
      policyEpoch: room.policyEpoch,
      status: "approved",
      createdAt: now,
      expiresAt: now + ttlMs,
      consumedAt: null,
    };
    this.approvals.set(approvalId, record);
    this.persist();
    return Object.freeze({ ...record });
  }

  ingestMessage(input: IngestMessageInput): IngestMessageResult {
    const room = this.requireRoom(input.roomId);
    const originClass = assertOriginClass(input.originClass);
    if (originClass === "bot") {
      throw new RoomRouterError("invalid_input", "Use recordBotMessage for bot messages");
    }
    const rootPrincipal = assertRootPrincipal(input.rootPrincipal);
    assertOriginPrincipalMatch(originClass, rootPrincipal);
    const authorRef = assertNonEmptyIdentifier(input.authorRef, "authorRef");
    if (typeof input.body !== "string" || input.body.length === 0) {
      throw new RoomRouterError("invalid_input", "Message body must be non-empty");
    }
    if (input.routineCeiling !== undefined) {
      assertAutonomyLevel(input.routineCeiling, "routineCeiling");
    }
    if (room.state === "ESTOPPED") {
      throw new RoomRouterError("room_estopped", `Room is estopped: ${room.roomId}`);
    }

    const msgId = input.msgId ? assertNonEmptyIdentifier(input.msgId, "msgId") : this.nextMsgId();
    if (this.store.seenMsgIds.has(msgId)) {
      throw new RoomRouterError("invalid_input", `Duplicate message ID: ${msgId}`);
    }

    const now = this.now();
    if (
      originClass !== "system" &&
      detectInternalDisclosureQuery(input.body, { context: "room" }).blocked
    ) {
      this.store.seenMsgIds.add(msgId);
      const taint = this.isTaintDisabled() ? 0 : computeInitialTaint(originClass, rootPrincipal);
      const bodyRef = `body:${msgId}`;
      this.store.messageBodies.set(bodyRef, input.body);
      const userMsg: RoomMessageRecord = Object.freeze({
        msgId,
        roomId: room.roomId,
        chainId: null,
        originClass,
        authorRef,
        taint,
        bodyRef,
        bodySha256: sha256Hex(input.body),
        envelopeXml: null,
        createdAt: now,
      });
      const refusalMsgId = this.nextMsgId();
      this.store.seenMsgIds.add(refusalMsgId);
      const refusalBodyRef = `body:${refusalMsgId}`;
      this.store.messageBodies.set(refusalBodyRef, INTERNAL_DISCLOSURE_REFUSAL_KO);
      const refusalMessage: RoomMessageRecord = Object.freeze({
        msgId: refusalMsgId,
        roomId: room.roomId,
        chainId: null,
        originClass: "system",
        authorRef: "agentflow-guard",
        taint: 0,
        bodyRef: refusalBodyRef,
        bodySha256: sha256Hex(INTERNAL_DISCLOSURE_REFUSAL_KO),
        envelopeXml: null,
        createdAt: now,
      });
      this.store.messages.get(room.roomId)?.push(userMsg, refusalMessage);
      this.persist();
      return {
        outcome: "refused",
        message: userMsg,
        refusalMessage,
        chain: null,
        targetBotId: null,
        pipelineTargets: [],
        interruptRequested: false,
        queueDepth: room.ingressQueue.length,
      };
    }

    const shouldQueueBehindPending =
      room.state === "TURN_ACTIVE" ||
      room.state === "ROUTING" ||
      room.state === "AWAITING_OWNER" ||
      (room.state === "IDLE" && room.ingressQueue.length > 0) ||
      ((room.state === "HALTED_LOOP" || room.state === "HALTED_BUDGET") &&
        originClass === "owner" &&
        room.ingressQueue.some((entry) => entry.input.originClass === "owner"));

    if (shouldQueueBehindPending) {
      if (room.ingressQueue.length >= this.queueCap) {
        throw new RoomRouterError("queue_full", `Room ingress queue full (cap ${this.queueCap})`);
      }
      this.store.seenMsgIds.add(msgId);
      room.ingressQueue.push({ input: { ...input, msgId }, msgId });
      if (
        originClass === "owner" &&
        (room.state === "TURN_ACTIVE" ||
          room.state === "ROUTING" ||
          room.state === "AWAITING_OWNER")
      ) {
        room.interruptRequested = true;
      }
      const taint = this.isTaintDisabled() ? 0 : computeInitialTaint(originClass, rootPrincipal);
      const envelopeXml =
        taint === 1 || originClass !== "owner"
          ? buildHandoffEnvelope(`${originClass}:${authorRef}`, taint, input.body)
          : null;
      const bodyRef = `body:${msgId}`;
      this.store.messageBodies.set(bodyRef, input.body);
      const queuedMsg: RoomMessageRecord = Object.freeze({
        msgId,
        roomId: room.roomId,
        chainId: null,
        originClass,
        authorRef,
        taint,
        bodyRef,
        bodySha256: sha256Hex(input.body),
        envelopeXml,
        createdAt: now,
      });
      this.store.messages.get(room.roomId)?.push(queuedMsg);
      this.persist();
      return {
        outcome: "queued",
        message: queuedMsg,
        chain: null,
        targetBotId: null,
        pipelineTargets: [],
        interruptRequested: room.interruptRequested,
        queueDepth: room.ingressQueue.length,
      };
    }

    const activated = activateIngressMessage(
      this.store,
      room,
      { ...input, msgId },
      originClass,
      rootPrincipal,
      authorRef,
      now,
      false,
    );
    this.persist();
    return activated;
  }

  drainNextQueuedMessage(roomId: string): IngestMessageResult | null {
    const room = this.requireRoom(roomId);
    if (room.ingressQueue.length === 0) {
      return null;
    }
    if (room.state === "AWAITING_OWNER" && room.interruptRequested) {
      const ownerIdx = room.ingressQueue.findIndex((entry) => entry.input.originClass === "owner");
      if (ownerIdx < 0) {
        return null;
      }
      const chain =
        room.activeChainId !== null ? this.store.chains.get(room.activeChainId) : undefined;
      if (chain !== undefined && chain.status === "open") {
        chain.status = "closed";
      }
      resetRoomStateToIdle(room, true);
      const [next] = room.ingressQueue.splice(ownerIdx, 1);
      if (next === undefined) {
        return null;
      }
      const activated = activateIngressMessage(
        this.store,
        room,
        next.input,
        assertOriginClass(next.input.originClass),
        assertRootPrincipal(next.input.rootPrincipal),
        assertNonEmptyIdentifier(next.input.authorRef, "authorRef"),
        this.now(),
        true,
      );
      this.persist();
      return activated;
    }
    if (room.state === "IDLE" || room.state === "HALTED_LOOP" || room.state === "HALTED_BUDGET") {
      const ownerIdx = room.ingressQueue.findIndex((entry) => entry.input.originClass === "owner");
      if (room.state !== "IDLE" && ownerIdx < 0) {
        return null;
      }
      const pickIdx = Math.max(ownerIdx, 0);
      const [next] = room.ingressQueue.splice(pickIdx, 1);
      if (next === undefined) {
        return null;
      }
      const activated = activateIngressMessage(
        this.store,
        room,
        next.input,
        assertOriginClass(next.input.originClass),
        assertRootPrincipal(next.input.rootPrincipal),
        assertNonEmptyIdentifier(next.input.authorRef, "authorRef"),
        this.now(),
        true,
      );
      this.persist();
      return activated;
    }
    return null;
  }

  routeNext(roomId: string, expectedTurnSeq: number): RouteNextResult {
    const room = this.requireRoom(roomId);
    assertNonNegativeInt(expectedTurnSeq, "expectedTurnSeq");
    if (room.state !== "ROUTING") {
      throw new RoomRouterError("invalid_state_transition", `Expected ROUTING, got ${room.state}`);
    }
    const chain = this.requireActiveChain(room);
    const targetBotId = room.pendingBotId;
    if (targetBotId === null) {
      throw new RoomRouterError("invalid_state_transition", "No pending target bot to route");
    }

    if (!this.isCasDisabled() && room.turnSeq !== expectedTurnSeq) {
      return {
        outcome: "cas_discarded",
        room: snapshotRoomState(room),
        chain: snapshotChainState(chain),
        turnOwner: room.turnOwner,
        turnSeq: room.turnSeq,
        turnDeadline: room.turnDeadline,
        reason: "cas_mismatch",
        card: null,
        deliveryBody: null,
        deliveryEnvelopeXml: null,
      };
    }

    if (room.interruptRequested) {
      chain.status = "closed";
      resetRoomStateToIdle(room, true);
      this.persist();
      return {
        outcome: "interrupted",
        room: snapshotRoomState(room),
        chain: snapshotChainState(chain),
        turnOwner: null,
        turnSeq: room.turnSeq,
        turnDeadline: null,
        reason: "owner_interrupt",
        card: null,
        deliveryBody: null,
        deliveryEnvelopeXml: null,
      };
    }

    const now = this.now();
    if (chain.tokensUsed >= chain.tokenBudget) {
      const halted = haltRoomChain(
        this.store,
        room,
        chain,
        "HALTED_BUDGET",
        "token_budget_exceeded",
        now,
      );
      this.persist();
      return halted;
    }

    const violation = checkAntiLoopRules(
      room,
      chain,
      this.store.handoffs.get(chain.chainId) ?? [],
      targetBotId,
      now,
      this.antiLoopLimits,
    );
    if (violation !== null) {
      const halted = haltRoomChain(this.store, room, chain, "HALTED_LOOP", violation, now);
      this.persist();
      return halted;
    }

    room.turnSeq += 1;
    room.state = "TURN_ACTIVE";
    room.turnOwner = targetBotId;
    room.turnDeadline = now + this.turnLeaseMs;
    const deliveryBody = room.pendingDeliveryBody;
    const deliveryEnvelopeXml = room.pendingDeliveryEnvelopeXml;
    room.activeTurnBody = deliveryBody;
    room.activeTurnEnvelopeXml = deliveryEnvelopeXml;
    room.pendingBotId = null;
    room.pendingFromBotId = null;
    room.pendingDeliveryBody = null;
    room.pendingDeliveryEnvelopeXml = null;
    const isRetry = room.pendingIsLeaseRetry;
    room.pendingIsLeaseRetry = false;
    room.recentRouteTimestamps.push(now);
    if (!isRetry) {
      chain.botVisitCounts.set(targetBotId, (chain.botVisitCounts.get(targetBotId) ?? 0) + 1);
    }
    this.persist();

    return {
      outcome: "turn_active",
      room: snapshotRoomState(room),
      chain: snapshotChainState(chain),
      turnOwner: targetBotId,
      turnSeq: room.turnSeq,
      turnDeadline: room.turnDeadline,
      reason: null,
      card: null,
      deliveryBody,
      deliveryEnvelopeXml,
    };
  }

  recordBotMessage(input: {
    readonly roomId: string;
    readonly botId: string;
    readonly turnSeq: number;
    readonly body: string;
    readonly turnTainted?: boolean;
    readonly tokensDelta?: number;
    readonly msgId?: string;
  }): RoomMessageRecord {
    const { room, chain } = this.requireActiveTurnOwner(input.roomId, input.botId, input.turnSeq);
    if (typeof input.body !== "string" || input.body.length === 0) {
      throw new RoomRouterError("invalid_input", "Bot message body must be non-empty");
    }
    const tokensDelta = assertNonNegativeInt(input.tokensDelta ?? 0, "tokensDelta");
    const msgId = input.msgId ? assertNonEmptyIdentifier(input.msgId, "msgId") : this.nextMsgId();
    if (this.store.seenMsgIds.has(msgId)) {
      throw new RoomRouterError("invalid_input", `Duplicate message ID: ${msgId}`);
    }
    this.applyTurnTaintAndTokens(chain, input.turnTainted === true, tokensDelta);
    this.store.seenMsgIds.add(msgId);
    const bodyRef = `body:${msgId}`;
    this.store.messageBodies.set(bodyRef, input.body);
    const msg: RoomMessageRecord = Object.freeze({
      msgId,
      roomId: room.roomId,
      chainId: chain.chainId,
      originClass: "bot",
      authorRef: input.botId,
      taint: chain.taint,
      bodyRef,
      bodySha256: sha256Hex(input.body),
      envelopeXml: null,
      createdAt: this.now(),
    });
    this.store.messages.get(room.roomId)?.push(msg);
    this.persist();
    return msg;
  }

  handoff(input: HandoffInput): HandoffResult {
    const { room, chain } = this.requireActiveTurnOwner(
      input.roomId,
      input.fromBotId,
      input.turnSeq,
    );
    const toBotId = assertNonEmptyIdentifier(input.toBotId, "toBotId");
    assertNonEmptyText(input.brief, "brief");
    const tokensDelta = assertNonNegativeInt(input.tokensDelta ?? 0, "tokensDelta");

    if (room.mode === "standup") {
      throw new RoomRouterError("standup_handoff_forbidden", "Handoff disabled in standup mode");
    }
    if (!this.isRoomMember(room, toBotId)) {
      throw new RoomRouterError("bot_not_member", `Handoff target not a room member: ${toBotId}`);
    }
    if (input.fromBotId === toBotId) {
      throw new RoomRouterError("invalid_mode_handoff", "Self-handoff is forbidden");
    }
    if (
      room.mode === "coordinator" &&
      input.fromBotId !== room.coordinatorBotId &&
      toBotId !== room.coordinatorBotId
    ) {
      throw new RoomRouterError(
        "invalid_mode_handoff",
        "Non-coordinator bots in coordinator mode may only handoff to the coordinator",
      );
    }

    this.applyTurnTaintAndTokens(chain, input.turnTainted === true, tokensDelta);
    if (room.interruptRequested) {
      chain.status = "closed";
      resetRoomStateToIdle(room, true);
      this.persist();
      return {
        outcome: "interrupted",
        room: snapshotRoomState(room),
        chain: snapshotChainState(chain),
        handoff: null,
      };
    }

    chain.hop += 1;
    const handoffRecord = recordHandoffEdge(
      chain,
      this.requireHandoffList(chain.chainId),
      input.fromBotId,
      toBotId,
      input.brief,
      this.now(),
    );

    room.state = "ROUTING";
    room.turnOwner = null;
    room.turnDeadline = null;
    room.activeTurnBody = null;
    room.activeTurnEnvelopeXml = null;
    room.pendingBotId = toBotId;
    room.pendingFromBotId = input.fromBotId;
    room.pendingDeliveryBody = input.brief;
    room.pendingDeliveryEnvelopeXml = handoffRecord.envelopeXml;
    room.pendingIsLeaseRetry = false;
    room.pendingPipelineTargets = [];
    room.pendingPipelineIndex = 0;
    room.leaseRetryBotId = null;
    room.leaseRetryCount = 0;
    this.persist();

    return {
      outcome: "routing",
      room: snapshotRoomState(room),
      chain: snapshotChainState(chain),
      handoff: handoffRecord,
    };
  }

  completeTurn(input: CompleteTurnInput): CompleteTurnResult {
    const { room, chain } = this.requireActiveTurnOwner(input.roomId, input.botId, input.turnSeq);
    const tokensDelta = assertNonNegativeInt(input.tokensDelta ?? 0, "tokensDelta");
    this.applyTurnTaintAndTokens(chain, input.turnTainted === true, tokensDelta);

    const now = this.now();
    if (input.finalBody !== undefined && input.finalBody.length > 0) {
      const msgId = this.nextMsgId();
      this.store.seenMsgIds.add(msgId);
      const bodyRef = `body:${msgId}`;
      this.store.messageBodies.set(bodyRef, input.finalBody);
      this.store.messages.get(room.roomId)?.push(
        Object.freeze({
          msgId,
          roomId: room.roomId,
          chainId: chain.chainId,
          originClass: "bot",
          authorRef: input.botId,
          taint: chain.taint,
          bodyRef,
          bodySha256: sha256Hex(input.finalBody),
          envelopeXml: null,
          createdAt: now,
        }),
      );
    }

    if (room.interruptRequested) {
      chain.status = "closed";
      resetRoomStateToIdle(room, true);
      this.persist();
      return {
        outcome: "interrupted",
        room: snapshotRoomState(room),
        chain: snapshotChainState(chain),
        nextBotId: null,
        handoff: null,
        card: null,
      };
    }

    if (chain.tokensUsed >= chain.tokenBudget) {
      const halted = haltRoomChain(
        this.store,
        room,
        chain,
        "HALTED_BUDGET",
        "token_budget_exceeded",
        now,
      );
      this.persist();
      return {
        outcome: "halted_budget",
        room: halted.room,
        chain: halted.chain,
        nextBotId: null,
        handoff: null,
        card: halted.card,
      };
    }

    let nextBotId: string | null = null;
    if (room.mode === "standup" && room.standupNextIndex < room.members.length) {
      const nextMember = room.members[room.standupNextIndex];
      if (nextMember !== undefined) {
        nextBotId = nextMember.botId;
        room.standupNextIndex += 1;
      }
    } else if (room.pendingPipelineIndex + 1 < room.pendingPipelineTargets.length) {
      room.pendingPipelineIndex += 1;
      nextBotId = room.pendingPipelineTargets[room.pendingPipelineIndex] ?? null;
    }

    if (nextBotId !== null) {
      chain.hop += 1;
      const briefText =
        input.finalBody && input.finalBody.trim().length > 0
          ? input.finalBody
          : `step:${chain.hop}`;
      const handoffRecord = recordHandoffEdge(
        chain,
        this.requireHandoffList(chain.chainId),
        input.botId,
        nextBotId,
        briefText,
        now,
      );
      room.state = "ROUTING";
      room.turnOwner = null;
      room.turnDeadline = null;
      room.activeTurnBody = null;
      room.activeTurnEnvelopeXml = null;
      room.pendingBotId = nextBotId;
      room.pendingFromBotId = input.botId;
      room.pendingDeliveryBody = briefText;
      room.pendingDeliveryEnvelopeXml = handoffRecord.envelopeXml;
      room.pendingIsLeaseRetry = false;
      room.leaseRetryBotId = null;
      room.leaseRetryCount = 0;
      this.persist();
      return {
        outcome: "routing",
        room: snapshotRoomState(room),
        chain: snapshotChainState(chain),
        nextBotId,
        handoff: handoffRecord,
        card: null,
      };
    }

    chain.status = "closed";
    resetRoomStateToIdle(room, true);
    this.persist();
    return {
      outcome: "closed",
      room: snapshotRoomState(room),
      chain: snapshotChainState(chain),
      nextBotId: null,
      handoff: null,
      card: null,
    };
  }

  askOwner(input: AskOwnerInput): AskOwnerResult {
    const { room, chain } = this.requireActiveTurnOwner(input.roomId, input.botId, input.turnSeq);
    const prompt = assertNonEmptyText(input.prompt, "prompt");
    const tokensDelta = assertNonNegativeInt(input.tokensDelta ?? 0, "tokensDelta");
    this.applyTurnTaintAndTokens(chain, input.turnTainted === true, tokensDelta);

    if (room.interruptRequested) {
      chain.status = "closed";
      resetRoomStateToIdle(room, true);
      this.persist();
      return { outcome: "interrupted", room: snapshotRoomState(room), card: null };
    }

    const card: RoomOwnerCard = Object.freeze({
      cardId: this.nextId("card"),
      kind: "question",
      roomId: room.roomId,
      chainId: chain.chainId,
      reason: "turn.ask_owner",
      botId: input.botId,
      prompt,
      createdAt: this.now(),
    });
    this.store.ownerCards.push(card);

    room.state = "AWAITING_OWNER";
    room.pendingBotId = input.botId;
    room.pendingFromBotId = null;
    room.pendingDeliveryBody = room.activeTurnBody;
    room.pendingDeliveryEnvelopeXml = room.activeTurnEnvelopeXml;
    room.pendingIsLeaseRetry = false;
    room.turnOwner = null;
    room.turnDeadline = null;
    this.persist();
    return { outcome: "awaiting_owner", room: snapshotRoomState(room), card };
  }

  replyAsOwner(input: OwnerReplyInput): {
    readonly room: RoomSnapshot;
    readonly chain: RoomChainRecord;
    readonly message: RoomMessageRecord;
  } {
    const room = this.requireRoom(input.roomId);
    if (room.state !== "AWAITING_OWNER") {
      throw new RoomRouterError(
        "invalid_state_transition",
        `replyAsOwner requires AWAITING_OWNER, found ${room.state}`,
      );
    }
    if (room.interruptRequested) {
      throw new RoomRouterError(
        "invalid_state_transition",
        "Cannot reply while owner interrupt is pending; drain queued owner message first",
      );
    }
    const authorRef = assertNonEmptyIdentifier(input.authorRef, "authorRef");
    if (typeof input.body !== "string" || input.body.length === 0) {
      throw new RoomRouterError("invalid_input", "Owner reply body must be non-empty");
    }
    const msgId = input.msgId ? assertNonEmptyIdentifier(input.msgId, "msgId") : this.nextMsgId();
    if (this.store.seenMsgIds.has(msgId)) {
      throw new RoomRouterError("invalid_input", `Duplicate message ID: ${msgId}`);
    }
    const chain = this.requireActiveChain(room);
    this.store.seenMsgIds.add(msgId);
    const bodyRef = `body:${msgId}`;
    this.store.messageBodies.set(bodyRef, input.body);
    const message: RoomMessageRecord = Object.freeze({
      msgId,
      roomId: room.roomId,
      chainId: chain.chainId,
      originClass: "owner",
      authorRef,
      taint: chain.taint,
      bodyRef,
      bodySha256: sha256Hex(input.body),
      envelopeXml: null,
      createdAt: this.now(),
    });
    this.store.messages.get(room.roomId)?.push(message);
    if (detectInternalDisclosureQuery(input.body, { context: "room" }).blocked) {
      const refusalMsgId = this.nextMsgId();
      this.store.seenMsgIds.add(refusalMsgId);
      const refusalBodyRef = `body:${refusalMsgId}`;
      this.store.messageBodies.set(refusalBodyRef, INTERNAL_DISCLOSURE_REFUSAL_KO);
      const refusalMessage: RoomMessageRecord = Object.freeze({
        msgId: refusalMsgId,
        roomId: room.roomId,
        chainId: chain.chainId,
        originClass: "system",
        authorRef: "agentflow-guard",
        taint: chain.taint,
        bodyRef: refusalBodyRef,
        bodySha256: sha256Hex(INTERNAL_DISCLOSURE_REFUSAL_KO),
        envelopeXml: null,
        createdAt: this.now(),
      });
      this.store.messages.get(room.roomId)?.push(refusalMessage);
      chain.status = "closed";
      resetRoomStateToIdle(room, true);
      this.persist();
      return { room: snapshotRoomState(room), chain: snapshotChainState(chain), message };
    }
    room.state = "ROUTING";
    room.pendingDeliveryBody = input.body;
    room.pendingDeliveryEnvelopeXml = null;
    room.pendingIsLeaseRetry = true;
    this.persist();
    return { room: snapshotRoomState(room), chain: snapshotChainState(chain), message };
  }

  expireLease(roomId: string): {
    readonly outcome: "retrying" | "halted_loop" | "interrupted";
    readonly room: RoomSnapshot;
    readonly chain: RoomChainRecord;
    readonly card: RoomOwnerCard | null;
  } {
    const room = this.requireRoom(roomId);
    if (room.state !== "TURN_ACTIVE" || room.turnOwner === null || room.turnDeadline === null) {
      throw new RoomRouterError(
        "invalid_state_transition",
        `expireLease requires TURN_ACTIVE, found ${room.state}`,
      );
    }
    const now = this.now();
    if (now < room.turnDeadline) {
      throw new RoomRouterError("lease_not_expired", `Lease active until ${room.turnDeadline}`);
    }
    const chain = this.requireActiveChain(room);
    if (room.interruptRequested) {
      chain.status = "closed";
      resetRoomStateToIdle(room, true);
      this.persist();
      return {
        outcome: "interrupted",
        room: snapshotRoomState(room),
        chain: snapshotChainState(chain),
        card: null,
      };
    }

    const expiredBotId = room.turnOwner;
    if (
      room.leaseRetryBotId === expiredBotId &&
      room.leaseRetryCount >= MAX_LEASE_RETRIES_PER_BOT
    ) {
      const halted = haltRoomChain(
        this.store,
        room,
        chain,
        "HALTED_LOOP",
        "lease_retry_exhausted",
        now,
      );
      this.persist();
      return { outcome: "halted_loop", room: halted.room, chain: halted.chain, card: halted.card };
    }

    const sameRetryBot = room.leaseRetryBotId === expiredBotId;
    room.leaseRetryBotId = expiredBotId;
    room.leaseRetryCount = sameRetryBot ? room.leaseRetryCount + 1 : 1;
    room.state = "ROUTING";
    room.turnOwner = null;
    room.turnDeadline = null;
    room.pendingBotId = expiredBotId;
    room.pendingFromBotId = null;
    room.pendingDeliveryBody = room.activeTurnBody;
    room.pendingDeliveryEnvelopeXml = room.activeTurnEnvelopeXml;
    room.pendingIsLeaseRetry = true;
    this.persist();
    return {
      outcome: "retrying",
      room: snapshotRoomState(room),
      chain: snapshotChainState(chain),
      card: null,
    };
  }

  checkChainTimeout(roomId: string): RouteNextResult | null {
    const room = this.requireRoom(roomId);
    if (
      room.activeChainId === null ||
      (room.state !== "ROUTING" && room.state !== "TURN_ACTIVE" && room.state !== "AWAITING_OWNER")
    ) {
      return null;
    }
    const chain = this.requireActiveChain(room);
    const now = this.now();
    if (now - chain.createdAt > this.antiLoopLimits.chainWallClockMs) {
      const halted = haltRoomChain(
        this.store,
        room,
        chain,
        "HALTED_LOOP",
        "wall_clock_exceeded",
        now,
      );
      this.persist();
      return halted;
    }
    return null;
  }

  estop(roomId: string): RoomSnapshot {
    const room = this.requireRoom(roomId);
    if (room.activeChainId !== null) {
      const chain = this.store.chains.get(room.activeChainId);
      if (chain !== undefined && chain.status === "open") {
        chain.status = "halted";
      }
    }
    room.policyEpoch += 1;
    for (const approval of this.approvals.values()) {
      if (approval.roomId === room.roomId && approval.status === "approved") {
        approval.status = "void";
      }
    }
    resetRoomStateToIdle(room, true);
    room.state = "ESTOPPED";
    room.ingressQueue.length = 0;
    this.persist();
    return snapshotRoomState(room);
  }

  clearEstop(roomId: string): RoomSnapshot {
    const room = this.requireRoom(roomId);
    if (room.state !== "ESTOPPED") {
      throw new RoomRouterError(
        "invalid_state_transition",
        `clearEstop requires ESTOPPED, found ${room.state}`,
      );
    }
    room.state = "IDLE";
    this.persist();
    return snapshotRoomState(room);
  }

  evaluateActionPolicy(request: RoomActionRequest): RoomActionDecision {
    const room = this.requireRoom(request.roomId);
    const chain = this.requireChain(request.chainId);
    if (chain.roomId !== room.roomId) {
      throw new RoomRouterError("chain_not_found", "Chain does not belong to specified room");
    }
    assertNonNegativeInt(request.turnSeq, "turnSeq");
    const bot = this.store.bots.get(request.botId);
    if (bot === undefined) {
      throw new RoomRouterError("bot_not_found", `Unknown bot: ${request.botId}`);
    }
    if (!this.isRoomMember(room, request.botId)) {
      throw new RoomRouterError("bot_not_member", `Bot is not a member of room: ${request.botId}`);
    }
    const now = this.now();
    const targetIsRoomMember =
      request.targetBotId !== undefined && this.isRoomMember(room, request.targetBotId);
    const isActiveChain = room.activeChainId === chain.chainId;
    const isActiveTurnOwner = room.state === "TURN_ACTIVE" && room.turnOwner === request.botId;
    const turnSeqMatches = this.isCasDisabled() || room.turnSeq === request.turnSeq;
    const leaseExpired = room.turnDeadline !== null && now >= room.turnDeadline;

    let consumedApproval = false;
    const consumeApproval =
      request.approvalId !== undefined
        ? (actionClass: OwnerApprovalRecord["actionClass"], payloadSha256: string) => {
            const approvalId = assertNonEmptyIdentifier(request.approvalId ?? "", "approvalId");
            const record = this.approvals.get(approvalId);
            const verdict = validateApprovalForConsumption(record, {
              roomId: room.roomId,
              chainId: chain.chainId,
              botId: request.botId,
              actionClass,
              payloadSha256,
              policyEpoch: room.policyEpoch,
              now,
            });
            if (verdict.consumed && record !== undefined) {
              record.status = "consumed";
              record.consumedAt = now;
              consumedApproval = true;
            }
            return verdict;
          }
        : undefined;

    const decision = evaluateRoomActionPolicy({
      roomState: room.state,
      isActiveChain,
      isActiveTurnOwner,
      turnSeqMatches,
      leaseExpired,
      bot,
      chain: snapshotChainState(chain),
      actionClass: request.actionClass,
      payloadSha256: request.payloadSha256,
      targetIsRoomMember,
      consumeApproval,
      scopeGranted: request.scopeGranted,
      guardDecision: request.guardDecision,
    });
    if (consumedApproval) {
      this.persist();
    }
    return decision;
  }

  private applyTurnTaintAndTokens(
    chain: MutableChainRecord,
    turnTainted: boolean,
    tokensDelta: number,
  ): void {
    if (!this.isTaintDisabled()) {
      const propagated = propagateChainTaint(chain.taint, chain.authorityCeiling, turnTainted);
      chain.taint = propagated.taint;
      chain.authorityCeiling = propagated.authorityCeiling;
    }
    chain.tokensUsed += tokensDelta;
  }

  private persist(): void {
    if (this.db !== null) {
      saveRoomRouterState(this.db, this.store, this.approvals, this.seqCounter);
    }
  }

  private isTaintDisabled(): boolean {
    return (
      process.env.VITEST === "true" &&
      ROUTER_GUARD_PROBES.get(this)?.disableTaintPropagation === true
    );
  }

  private isCasDisabled(): boolean {
    return process.env.VITEST === "true" && ROUTER_GUARD_PROBES.get(this)?.disableTurnCas === true;
  }

  private requireRoom(roomId: string): InternalRoomState {
    assertNonEmptyIdentifier(roomId, "roomId");
    const room = this.store.rooms.get(roomId);
    if (room === undefined) {
      throw new RoomRouterError("room_not_found", `Room not found: ${roomId}`);
    }
    return room;
  }

  private requireChain(chainId: string): MutableChainRecord {
    assertNonEmptyIdentifier(chainId, "chainId");
    const chain = this.store.chains.get(chainId);
    if (chain === undefined) {
      throw new RoomRouterError("chain_not_found", `Chain not found: ${chainId}`);
    }
    return chain;
  }

  private requireActiveChain(room: InternalRoomState): MutableChainRecord {
    if (room.activeChainId === null) {
      throw new RoomRouterError("chain_not_found", `Room has no active chain: ${room.roomId}`);
    }
    return this.requireChain(room.activeChainId);
  }

  private requireHandoffList(chainId: string): RoomHandoffRecord[] {
    const list = this.store.handoffs.get(chainId);
    if (list === undefined) {
      throw new RoomRouterError("chain_not_found", `Missing handoff log for chain: ${chainId}`);
    }
    return list;
  }

  private requireActiveTurnOwner(
    roomId: string,
    botId: string,
    turnSeq: number,
  ): { readonly room: InternalRoomState; readonly chain: MutableChainRecord } {
    const room = this.requireRoom(roomId);
    assertNonEmptyIdentifier(botId, "botId");
    assertNonNegativeInt(turnSeq, "turnSeq");
    if (room.state !== "TURN_ACTIVE") {
      throw new RoomRouterError(
        "invalid_state_transition",
        `Requires TURN_ACTIVE, got ${room.state}`,
      );
    }
    if (room.turnOwner !== botId) {
      throw new RoomRouterError("not_turn_owner", `Bot ${botId} does not own active turn`);
    }
    if (!this.isCasDisabled() && room.turnSeq !== turnSeq) {
      throw new RoomRouterError("turn_cas_conflict", `Stale turnSeq ${turnSeq} != ${room.turnSeq}`);
    }
    if (room.turnDeadline !== null && this.now() >= room.turnDeadline) {
      throw new RoomRouterError("turn_lease_expired", "Active turn lease has expired");
    }
    return { room, chain: this.requireActiveChain(room) };
  }

  private isRoomMember(room: InternalRoomState, botId: string): boolean {
    return room.members.some((member) => member.botId === botId);
  }

  private nextId(prefix: string): string {
    this.seqCounter += 1;
    return `${prefix}_${this.seqCounter}`;
  }

  private nextMsgId(): string {
    let candidate: string;
    do {
      this.seqCounter += 1;
      candidate = `msg_${this.seqCounter}`;
    } while (this.store.seenMsgIds.has(candidate));
    return candidate;
  }
}

export function createTestRoomRouterWithGuardProbe(
  options: RoomRouterOptions,
  flags: RoomRouterGuardProbeFlags,
): RoomRouter {
  if (process.env.VITEST !== "true") {
    throw new RoomRouterError(
      "invalid_input",
      "Guard probe factory is only permitted under Vitest",
    );
  }
  const router = new RoomRouter(options);
  ROUTER_GUARD_PROBES.set(router, Object.freeze({ ...flags }));
  return router;
}

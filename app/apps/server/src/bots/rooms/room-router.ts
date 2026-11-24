import {
  type AntiLoopLimits,
  checkAntiLoopRules,
  type InternalRoomState,
  type MutableChainRecord,
  recordHandoffEdge,
  resolveInitialTarget,
  snapshotChainState,
  snapshotRoomState,
} from "./room-anti-loop.js";
import {
  assertOriginPrincipalMatch,
  computeInitialCeiling,
  computeInitialTaint,
  evaluateRoomActionPolicy,
  propagateChainTaint,
  validateApprovalForConsumption,
} from "./room-policy.js";
import {
  type ActiveTurnContext,
  type AntiLoopReason,
  type AskOwnerInput,
  assertActionClass,
  assertAutonomyLevel,
  assertNonEmptyIdentifier,
  assertNonEmptyText,
  assertNonNegativeInt,
  assertOriginClass,
  assertPositiveInt,
  assertRoomMode,
  assertRootPrincipal,
  assertSha256Hex,
  assertValidSlug,
  type BotProfile,
  buildHandoffEnvelope,
  type CompleteTurnInput,
  type CompleteTurnResult,
  type CreateRoomInput,
  DEFAULT_APPROVAL_TTL_MS,
  DEFAULT_CHAIN_TOKEN_BUDGET,
  DEFAULT_CHAIN_WALL_CLOCK_MS,
  DEFAULT_MAX_HOPS,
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
  type OriginClass,
  type OwnerApprovalRecord,
  type OwnerReplyInput,
  type RoomActionDecision,
  type RoomActionRequest,
  type RoomChainRecord,
  type RoomHandoffRecord,
  type RoomMember,
  type RoomMessageRecord,
  type RoomOwnerCard,
  type RoomRouterClock,
  RoomRouterError,
  type RoomRouterGuardProbeFlags,
  type RoomRouterOptions,
  type RoomSnapshot,
  type RoomToolDescriptor,
  type RootPrincipal,
  type RouteNextResult,
  sha256Hex,
} from "./room-types.js";

const STANDUP_TOOLS: readonly RoomToolDescriptor[] = Object.freeze([]);
const ROUTABLE_TOOLS: readonly RoomToolDescriptor[] = Object.freeze([
  Object.freeze({ name: "handoff", mode: "single_target_sequential" }),
]);

interface MutableApprovalRecord {
  readonly approvalId: string;
  readonly roomId: string;
  readonly chainId: string;
  readonly botId: string;
  readonly actionClass: OwnerApprovalRecord["actionClass"];
  readonly payloadSha256: string;
  readonly policyEpoch: number;
  status: "approved" | "consumed" | "void";
  readonly createdAt: number;
  readonly expiresAt: number;
  consumedAt: number | null;
}

const GUARD_PROBE_SYMBOL = Symbol("roomRouterGuardProbe");

export class RoomRouter {
  private readonly now: RoomRouterClock;
  private readonly turnLeaseMs: number;
  private readonly antiLoopLimits: AntiLoopLimits;
  private readonly queueCap: number;
  private disableTaintPropagation = false;
  private disableTurnCas = false;

  private readonly bots = new Map<string, BotProfile>();
  private readonly rooms = new Map<string, InternalRoomState>();
  private readonly chains = new Map<string, MutableChainRecord>();
  private readonly messages = new Map<string, RoomMessageRecord[]>();
  private readonly seenMsgIds = new Set<string>();
  private readonly handoffs = new Map<string, RoomHandoffRecord[]>();
  private readonly approvals = new Map<string, MutableApprovalRecord>();
  private readonly ownerCards: RoomOwnerCard[] = [];
  private seqCounter = 0;

  constructor(options: RoomRouterOptions = {}) {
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
  }

  [GUARD_PROBE_SYMBOL](flags: RoomRouterGuardProbeFlags): void {
    this.disableTaintPropagation = flags.disableTaintPropagation === true;
    this.disableTurnCas = flags.disableTurnCas === true;
  }

  registerBot(profile: BotProfile): BotProfile {
    const botId = assertNonEmptyIdentifier(profile.botId, "botId");
    const slug = assertValidSlug(profile.slug);
    const autonomyLevel = assertAutonomyLevel(profile.autonomyLevel, "autonomyLevel");
    if (this.bots.has(botId)) {
      throw new RoomRouterError("bot_exists", `Bot already registered: ${botId}`);
    }
    const frozen: BotProfile = Object.freeze({
      botId,
      slug,
      autonomyLevel,
      isPrimary: profile.isPrimary === true,
    });
    this.bots.set(botId, frozen);
    return frozen;
  }

  createRoom(input: CreateRoomInput): RoomSnapshot {
    const roomId = assertNonEmptyIdentifier(input.roomId, "roomId");
    const name = assertNonEmptyIdentifier(input.name, "name");
    const mode = assertRoomMode(input.mode);
    if (this.rooms.has(roomId)) {
      throw new RoomRouterError("room_exists", `Room already exists: ${roomId}`);
    }
    if (!Array.isArray(input.members) || input.members.length === 0) {
      throw new RoomRouterError("invalid_input", "Room must have at least one member");
    }

    const seenBots = new Set<string>();
    const seenOrdinals = new Set<number>();
    const seenSlugs = new Set<string>();
    const normalizedMembers: RoomMember[] = [];
    for (const member of input.members) {
      const botId = assertNonEmptyIdentifier(member.botId, "member.botId");
      const ordinal = assertNonNegativeInt(member.ordinal, "member.ordinal");
      const bot = this.bots.get(botId);
      if (bot === undefined) {
        throw new RoomRouterError("bot_not_found", `Unknown bot: ${botId}`);
      }
      if (
        seenBots.has(botId) ||
        seenOrdinals.has(ordinal) ||
        seenSlugs.has(bot.slug.toLowerCase())
      ) {
        throw new RoomRouterError("invalid_input", `Duplicate member, ordinal, or slug: ${botId}`);
      }
      seenBots.add(botId);
      seenOrdinals.add(ordinal);
      seenSlugs.add(bot.slug.toLowerCase());
      normalizedMembers.push(Object.freeze({ roomId, botId, ordinal }));
    }
    normalizedMembers.sort((a, b) => a.ordinal - b.ordinal);

    const coordinatorBotId =
      input.coordinatorBotId === undefined || input.coordinatorBotId === null
        ? null
        : assertNonEmptyIdentifier(input.coordinatorBotId, "coordinatorBotId");
    if (mode === "coordinator" && coordinatorBotId === null) {
      throw new RoomRouterError("invalid_input", "Coordinator mode requires coordinatorBotId");
    }
    if (coordinatorBotId !== null && !seenBots.has(coordinatorBotId)) {
      throw new RoomRouterError("bot_not_member", `Coordinator not in room: ${coordinatorBotId}`);
    }

    const maxHops =
      input.maxHops !== undefined
        ? assertPositiveInt(input.maxHops, "maxHops")
        : mode === "pipeline" || mode === "standup"
          ? normalizedMembers.length
          : DEFAULT_MAX_HOPS;
    const chainTokenBudget = assertPositiveInt(
      input.chainTokenBudget ?? DEFAULT_CHAIN_TOKEN_BUDGET,
      "chainTokenBudget",
    );

    const room: InternalRoomState = {
      roomId,
      name,
      mode,
      coordinatorBotId,
      state: "IDLE",
      turnOwner: null,
      turnSeq: 0,
      turnDeadline: null,
      policyEpoch: 1,
      maxHops,
      chainTokenBudget,
      members: normalizedMembers,
      activeChainId: null,
      activeTurnEnvelopeXml: null,
      pendingBotId: null,
      pendingFromBotId: null,
      pendingDeliveryEnvelopeXml: null,
      pendingIsLeaseRetry: false,
      pendingPipelineTargets: [],
      pendingPipelineIndex: 0,
      standupNextIndex: 0,
      leaseRetryBotId: null,
      leaseRetryCount: 0,
      interruptRequested: false,
      ingressQueue: [],
      recentRouteTimestamps: [],
    };
    this.rooms.set(roomId, room);
    this.messages.set(roomId, []);
    return snapshotRoomState(room);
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
    return [...(this.messages.get(roomId) ?? [])];
  }

  getChainHandoffs(chainId: string): readonly RoomHandoffRecord[] {
    this.requireChain(chainId);
    return [...(this.handoffs.get(chainId) ?? [])];
  }

  getOwnerCards(roomId?: string): readonly RoomOwnerCard[] {
    if (roomId === undefined) {
      return [...this.ownerCards];
    }
    this.requireRoom(roomId);
    return this.ownerCards.filter((card) => card.roomId === roomId);
  }

  getActiveTurnContext(roomId: string, botId: string, turnSeq: number): ActiveTurnContext {
    const { room, chain } = this.requireActiveTurnOwner(roomId, botId, turnSeq);
    return Object.freeze({
      roomId: room.roomId,
      chainId: chain.chainId,
      botId,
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
    if (this.seenMsgIds.has(msgId)) {
      throw new RoomRouterError("invalid_input", `Duplicate message ID: ${msgId}`);
    }

    const now = this.now();
    if (
      room.state === "TURN_ACTIVE" ||
      room.state === "ROUTING" ||
      room.state === "AWAITING_OWNER"
    ) {
      if (room.ingressQueue.length >= this.queueCap) {
        throw new RoomRouterError("queue_full", `Room ingress queue full (cap ${this.queueCap})`);
      }
      this.seenMsgIds.add(msgId);
      room.ingressQueue.push({ input: { ...input, msgId }, msgId });
      if (originClass === "owner" && (room.state === "TURN_ACTIVE" || room.state === "ROUTING")) {
        room.interruptRequested = true;
      }
      const taint = computeInitialTaint(originClass, rootPrincipal, this.disableTaintPropagation);
      const envelopeXml =
        taint === 1 || originClass !== "owner"
          ? buildHandoffEnvelope(`${originClass}:${authorRef}`, taint, input.body)
          : null;
      const queuedMsg: RoomMessageRecord = Object.freeze({
        msgId,
        roomId: room.roomId,
        chainId: null,
        originClass,
        authorRef,
        taint,
        bodyRef: `body:${msgId}`,
        bodySha256: sha256Hex(input.body),
        envelopeXml,
        createdAt: now,
      });
      this.appendMessage(room.roomId, queuedMsg);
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

    return this.activateMessageOnRoom(
      room,
      { ...input, msgId },
      originClass,
      rootPrincipal,
      authorRef,
      now,
      false,
    );
  }

  drainNextQueuedMessage(roomId: string): IngestMessageResult | null {
    const room = this.requireRoom(roomId);
    if (room.ingressQueue.length === 0) {
      return null;
    }
    if (room.state === "IDLE") {
      const ownerIdx = room.ingressQueue.findIndex((entry) => entry.input.originClass === "owner");
      const pickIdx = Math.max(ownerIdx, 0);
      const [next] = room.ingressQueue.splice(pickIdx, 1);
      if (next === undefined) {
        return null;
      }
      return this.activateMessageOnRoom(
        room,
        next.input,
        assertOriginClass(next.input.originClass),
        assertRootPrincipal(next.input.rootPrincipal),
        assertNonEmptyIdentifier(next.input.authorRef, "authorRef"),
        this.now(),
        true,
      );
    }
    if (room.state === "HALTED_LOOP" || room.state === "HALTED_BUDGET") {
      const ownerIdx = room.ingressQueue.findIndex((entry) => entry.input.originClass === "owner");
      if (ownerIdx < 0) {
        return null;
      }
      const [next] = room.ingressQueue.splice(ownerIdx, 1);
      if (next === undefined) {
        return null;
      }
      return this.activateMessageOnRoom(
        room,
        next.input,
        assertOriginClass(next.input.originClass),
        assertRootPrincipal(next.input.rootPrincipal),
        assertNonEmptyIdentifier(next.input.authorRef, "authorRef"),
        this.now(),
        true,
      );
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

    if (!this.disableTurnCas && room.turnSeq !== expectedTurnSeq) {
      return {
        outcome: "cas_discarded",
        room: snapshotRoomState(room),
        chain: snapshotChainState(chain),
        turnOwner: room.turnOwner,
        turnSeq: room.turnSeq,
        turnDeadline: room.turnDeadline,
        reason: "cas_mismatch",
        card: null,
        deliveryEnvelopeXml: null,
      };
    }

    const now = this.now();
    if (chain.tokensUsed >= chain.tokenBudget) {
      return this.haltChain(room, chain, "HALTED_BUDGET", "token_budget_exceeded", now);
    }

    const violation = checkAntiLoopRules(
      room,
      chain,
      this.handoffs.get(chain.chainId) ?? [],
      targetBotId,
      now,
      this.antiLoopLimits,
    );
    if (violation !== null) {
      return this.haltChain(room, chain, "HALTED_LOOP", violation, now);
    }

    room.turnSeq += 1;
    room.state = "TURN_ACTIVE";
    room.turnOwner = targetBotId;
    room.turnDeadline = now + this.turnLeaseMs;
    const deliveryEnvelopeXml = room.pendingDeliveryEnvelopeXml;
    room.activeTurnEnvelopeXml = deliveryEnvelopeXml;
    room.pendingBotId = null;
    room.pendingFromBotId = null;
    room.pendingDeliveryEnvelopeXml = null;
    const isRetry = room.pendingIsLeaseRetry;
    room.pendingIsLeaseRetry = false;
    room.recentRouteTimestamps.push(now);
    if (!isRetry) {
      chain.botVisitCounts.set(targetBotId, (chain.botVisitCounts.get(targetBotId) ?? 0) + 1);
    }

    return {
      outcome: "turn_active",
      room: snapshotRoomState(room),
      chain: snapshotChainState(chain),
      turnOwner: targetBotId,
      turnSeq: room.turnSeq,
      turnDeadline: room.turnDeadline,
      reason: null,
      card: null,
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
    if (this.seenMsgIds.has(msgId)) {
      throw new RoomRouterError("invalid_input", `Duplicate message ID: ${msgId}`);
    }
    this.applyTurnTaintAndTokens(chain, input.turnTainted === true, tokensDelta);
    this.seenMsgIds.add(msgId);
    const msg: RoomMessageRecord = Object.freeze({
      msgId,
      roomId: room.roomId,
      chainId: chain.chainId,
      originClass: "bot",
      authorRef: input.botId,
      taint: chain.taint,
      bodyRef: `body:${msgId}`,
      bodySha256: sha256Hex(input.body),
      envelopeXml: null,
      createdAt: this.now(),
    });
    this.appendMessage(room.roomId, msg);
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
      this.resetRoomToIdle(room, true);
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
    room.activeTurnEnvelopeXml = null;
    room.pendingBotId = toBotId;
    room.pendingFromBotId = input.fromBotId;
    room.pendingDeliveryEnvelopeXml = handoffRecord.envelopeXml;
    room.pendingIsLeaseRetry = false;
    room.pendingPipelineTargets = [];
    room.pendingPipelineIndex = 0;
    room.leaseRetryBotId = null;
    room.leaseRetryCount = 0;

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
      this.seenMsgIds.add(msgId);
      this.appendMessage(
        room.roomId,
        Object.freeze({
          msgId,
          roomId: room.roomId,
          chainId: chain.chainId,
          originClass: "bot",
          authorRef: input.botId,
          taint: chain.taint,
          bodyRef: `body:${msgId}`,
          bodySha256: sha256Hex(input.finalBody),
          envelopeXml: null,
          createdAt: now,
        }),
      );
    }

    if (room.interruptRequested) {
      chain.status = "closed";
      this.resetRoomToIdle(room, true);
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
      const halted = this.haltChain(room, chain, "HALTED_BUDGET", "token_budget_exceeded", now);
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
      room.activeTurnEnvelopeXml = null;
      room.pendingBotId = nextBotId;
      room.pendingFromBotId = input.botId;
      room.pendingDeliveryEnvelopeXml = handoffRecord.envelopeXml;
      room.pendingIsLeaseRetry = false;
      room.leaseRetryBotId = null;
      room.leaseRetryCount = 0;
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
    this.resetRoomToIdle(room, true);
    return {
      outcome: "closed",
      room: snapshotRoomState(room),
      chain: snapshotChainState(chain),
      nextBotId: null,
      handoff: null,
      card: null,
    };
  }

  askOwner(input: AskOwnerInput): { readonly room: RoomSnapshot; readonly card: RoomOwnerCard } {
    const { room, chain } = this.requireActiveTurnOwner(input.roomId, input.botId, input.turnSeq);
    const prompt = assertNonEmptyText(input.prompt, "prompt");
    const tokensDelta = assertNonNegativeInt(input.tokensDelta ?? 0, "tokensDelta");
    this.applyTurnTaintAndTokens(chain, input.turnTainted === true, tokensDelta);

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
    this.ownerCards.push(card);

    room.state = "AWAITING_OWNER";
    room.pendingBotId = input.botId;
    room.pendingFromBotId = null;
    room.pendingDeliveryEnvelopeXml = room.activeTurnEnvelopeXml;
    room.pendingIsLeaseRetry = false;
    room.turnOwner = null;
    room.turnDeadline = null;
    return { room: snapshotRoomState(room), card };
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
    const authorRef = assertNonEmptyIdentifier(input.authorRef, "authorRef");
    if (typeof input.body !== "string" || input.body.length === 0) {
      throw new RoomRouterError("invalid_input", "Owner reply body must be non-empty");
    }
    const msgId = input.msgId ? assertNonEmptyIdentifier(input.msgId, "msgId") : this.nextMsgId();
    if (this.seenMsgIds.has(msgId)) {
      throw new RoomRouterError("invalid_input", `Duplicate message ID: ${msgId}`);
    }
    const chain = this.requireActiveChain(room);
    this.seenMsgIds.add(msgId);
    const message: RoomMessageRecord = Object.freeze({
      msgId,
      roomId: room.roomId,
      chainId: chain.chainId,
      originClass: "owner",
      authorRef,
      taint: chain.taint,
      bodyRef: `body:${msgId}`,
      bodySha256: sha256Hex(input.body),
      envelopeXml: null,
      createdAt: this.now(),
    });
    this.appendMessage(room.roomId, message);
    room.state = "ROUTING";
    room.pendingIsLeaseRetry = true;
    return { room: snapshotRoomState(room), chain: snapshotChainState(chain), message };
  }

  expireLease(roomId: string): {
    readonly outcome: "retrying" | "halted_loop";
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
    const expiredBotId = room.turnOwner;

    if (
      room.leaseRetryBotId === expiredBotId &&
      room.leaseRetryCount >= MAX_LEASE_RETRIES_PER_BOT
    ) {
      const halted = this.haltChain(room, chain, "HALTED_LOOP", "lease_retry_exhausted", now);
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
    room.pendingDeliveryEnvelopeXml = room.activeTurnEnvelopeXml;
    room.pendingIsLeaseRetry = true;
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
      return this.haltChain(room, chain, "HALTED_LOOP", "wall_clock_exceeded", now);
    }
    return null;
  }

  estop(roomId: string): RoomSnapshot {
    const room = this.requireRoom(roomId);
    if (room.activeChainId !== null) {
      const chain = this.chains.get(room.activeChainId);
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
    this.resetRoomToIdle(room, true);
    room.state = "ESTOPPED";
    room.ingressQueue.length = 0;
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
    return snapshotRoomState(room);
  }

  evaluateActionPolicy(request: RoomActionRequest): RoomActionDecision {
    const room = this.requireRoom(request.roomId);
    const chain = this.requireChain(request.chainId);
    if (chain.roomId !== room.roomId) {
      throw new RoomRouterError("chain_not_found", "Chain does not belong to specified room");
    }
    const bot = this.bots.get(request.botId);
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
    const leaseExpired = room.turnDeadline !== null && now >= room.turnDeadline;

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
            }
            return verdict;
          }
        : undefined;

    return evaluateRoomActionPolicy({
      roomState: room.state,
      isActiveChain,
      isActiveTurnOwner,
      leaseExpired,
      bot,
      chain: snapshotChainState(chain),
      actionClass: request.actionClass,
      payloadSha256: request.payloadSha256,
      targetIsRoomMember,
      consumeApproval,
      scopeGranted: request.scopeGranted,
      guardDecision: request.guardDecision,
      disableTaintPropagation: this.disableTaintPropagation,
    });
  }

  private activateMessageOnRoom(
    room: InternalRoomState,
    input: IngestMessageInput & { readonly msgId: string },
    originClass: OriginClass,
    rootPrincipal: RootPrincipal,
    authorRef: string,
    now: number,
    alreadyRecorded: boolean,
  ): IngestMessageResult {
    if (room.state === "HALTED_LOOP" || room.state === "HALTED_BUDGET") {
      if (originClass !== "owner") {
        throw new RoomRouterError(
          "invalid_state_transition",
          `Only owner messages can start a new chain from ${room.state}`,
        );
      }
    } else if (room.state !== "IDLE") {
      throw new RoomRouterError(
        "invalid_state_transition",
        `Cannot accept message while room state is ${room.state}`,
      );
    }

    const taint = computeInitialTaint(originClass, rootPrincipal, this.disableTaintPropagation);
    const authorityCeiling = computeInitialCeiling(rootPrincipal, taint, input.routineCeiling);
    const chainId = this.nextId("chain");
    const chain: MutableChainRecord = {
      chainId,
      roomId: room.roomId,
      rootPrincipal,
      taint,
      authorityCeiling,
      hop: 0,
      tokensUsed: 0,
      status: "open",
      createdAt: now,
      maxHops: room.maxHops,
      tokenBudget: room.chainTokenBudget,
      botVisitCounts: new Map(),
      seenEdges: new Map(),
      seenBriefs: new Map(),
    };
    this.chains.set(chainId, chain);
    this.handoffs.set(chainId, []);

    const { targetBotId, pipelineTargets } = resolveInitialTarget(
      room,
      this.bots,
      originClass,
      input.body,
    );
    const envelopeXml =
      taint === 1 || originClass !== "owner"
        ? buildHandoffEnvelope(`${originClass}:${authorRef}`, taint, input.body)
        : null;

    const message: RoomMessageRecord = Object.freeze({
      msgId: input.msgId,
      roomId: room.roomId,
      chainId,
      originClass,
      authorRef,
      taint,
      bodyRef: `body:${input.msgId}`,
      bodySha256: sha256Hex(input.body),
      envelopeXml,
      createdAt: now,
    });
    if (alreadyRecorded) {
      this.replaceMessage(room.roomId, message);
    } else {
      this.seenMsgIds.add(input.msgId);
      this.appendMessage(room.roomId, message);
    }

    const isUntrustedStandup =
      room.mode === "standup" && (originClass === "guest" || originClass === "external");
    room.state = "ROUTING";
    room.activeChainId = chainId;
    room.activeTurnEnvelopeXml = null;
    room.pendingBotId = targetBotId;
    room.pendingFromBotId = null;
    room.pendingDeliveryEnvelopeXml = envelopeXml;
    room.pendingIsLeaseRetry = false;
    room.pendingPipelineTargets = [...pipelineTargets];
    room.pendingPipelineIndex = 0;
    room.standupNextIndex =
      room.mode === "standup" ? (isUntrustedStandup ? room.members.length : 1) : 0;
    room.leaseRetryBotId = null;
    room.leaseRetryCount = 0;
    room.interruptRequested = false;

    return {
      outcome: "routing",
      message,
      chain: snapshotChainState(chain),
      targetBotId,
      pipelineTargets: [...pipelineTargets],
      interruptRequested: false,
      queueDepth: room.ingressQueue.length,
    };
  }

  private applyTurnTaintAndTokens(
    chain: MutableChainRecord,
    turnTainted: boolean,
    tokensDelta: number,
  ): void {
    const propagated = propagateChainTaint(
      chain.taint,
      chain.authorityCeiling,
      turnTainted,
      this.disableTaintPropagation,
    );
    chain.taint = propagated.taint;
    chain.authorityCeiling = propagated.authorityCeiling;
    chain.tokensUsed += tokensDelta;
  }

  private haltChain(
    room: InternalRoomState,
    chain: MutableChainRecord,
    targetState: "HALTED_LOOP" | "HALTED_BUDGET",
    reason: AntiLoopReason | "token_budget_exceeded",
    now: number,
  ): RouteNextResult {
    chain.status = "halted";
    room.state = targetState;
    room.turnSeq += 1;
    room.turnOwner = null;
    room.turnDeadline = null;
    room.activeTurnEnvelopeXml = null;
    room.pendingBotId = null;
    room.pendingFromBotId = null;
    room.pendingDeliveryEnvelopeXml = null;
    room.pendingIsLeaseRetry = false;
    room.pendingPipelineTargets = [];
    room.pendingPipelineIndex = 0;
    room.standupNextIndex = 0;
    room.leaseRetryBotId = null;
    room.leaseRetryCount = 0;
    room.interruptRequested = false;

    const card: RoomOwnerCard = Object.freeze({
      cardId: this.nextId("card"),
      kind: targetState === "HALTED_BUDGET" ? "halted_budget" : "halted_loop",
      roomId: room.roomId,
      chainId: chain.chainId,
      reason,
      botId: null,
      prompt: null,
      createdAt: now,
    });
    this.ownerCards.push(card);

    return {
      outcome: targetState === "HALTED_BUDGET" ? "halted_budget" : "halted_loop",
      room: snapshotRoomState(room),
      chain: snapshotChainState(chain),
      turnOwner: null,
      turnSeq: room.turnSeq,
      turnDeadline: null,
      reason,
      card,
      deliveryEnvelopeXml: null,
    };
  }

  private resetRoomToIdle(room: InternalRoomState, bumpTurnSeq: boolean): void {
    room.state = "IDLE";
    if (bumpTurnSeq) {
      room.turnSeq += 1;
    }
    room.turnOwner = null;
    room.turnDeadline = null;
    room.activeChainId = null;
    room.activeTurnEnvelopeXml = null;
    room.pendingBotId = null;
    room.pendingFromBotId = null;
    room.pendingDeliveryEnvelopeXml = null;
    room.pendingIsLeaseRetry = false;
    room.pendingPipelineTargets = [];
    room.pendingPipelineIndex = 0;
    room.standupNextIndex = 0;
    room.leaseRetryBotId = null;
    room.leaseRetryCount = 0;
    room.interruptRequested = false;
  }

  private requireRoom(roomId: string): InternalRoomState {
    assertNonEmptyIdentifier(roomId, "roomId");
    const room = this.rooms.get(roomId);
    if (room === undefined) {
      throw new RoomRouterError("room_not_found", `Room not found: ${roomId}`);
    }
    return room;
  }

  private requireChain(chainId: string): MutableChainRecord {
    assertNonEmptyIdentifier(chainId, "chainId");
    const chain = this.chains.get(chainId);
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
    const list = this.handoffs.get(chainId);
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
    if (!this.disableTurnCas && room.turnSeq !== turnSeq) {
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

  private appendMessage(roomId: string, message: RoomMessageRecord): void {
    this.messages.get(roomId)?.push(message);
  }

  private replaceMessage(roomId: string, message: RoomMessageRecord): void {
    const list = this.messages.get(roomId);
    if (list === undefined) {
      return;
    }
    const idx = list.findIndex((entry) => entry.msgId === message.msgId);
    if (idx >= 0) {
      list[idx] = message;
    } else {
      list.push(message);
    }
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
    } while (this.seenMsgIds.has(candidate));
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
  router[GUARD_PROBE_SYMBOL](flags);
  return router;
}

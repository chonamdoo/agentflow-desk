import {
  type InternalRoomState,
  type MutableChainRecord,
  resolveInitialTarget,
  snapshotChainState,
  snapshotRoomState,
} from "./room-anti-loop.js";
import { computeInitialCeiling, computeInitialTaint } from "./room-policy.js";
import {
  assertNonEmptyIdentifier,
  assertNonNegativeInt,
  assertPositiveInt,
  assertRoomMode,
  type BotProfile,
  buildHandoffEnvelope,
  type CreateRoomInput,
  DEFAULT_CHAIN_TOKEN_BUDGET,
  DEFAULT_MAX_HOPS,
  type IngestMessageInput,
  type IngestMessageResult,
  type OriginClass,
  type RoomHandoffRecord,
  type RoomMember,
  type RoomMessageRecord,
  type RoomOwnerCard,
  RoomRouterError,
  type RootPrincipal,
  type RouteNextResult,
  sha256Hex,
} from "./room-types.js";

export interface RoomRegistryStore {
  readonly bots: Map<string, BotProfile>;
  readonly rooms: Map<string, InternalRoomState>;
  readonly chains: Map<string, MutableChainRecord>;
  readonly messages: Map<string, RoomMessageRecord[]>;
  readonly messageBodies: Map<string, string>;
  readonly seenMsgIds: Set<string>;
  readonly handoffs: Map<string, RoomHandoffRecord[]>;
  readonly ownerCards: RoomOwnerCard[];
  nextId(prefix: string): string;
}

export function createInternalRoom(
  input: CreateRoomInput,
  store: RoomRegistryStore,
): InternalRoomState {
  const roomId = assertNonEmptyIdentifier(input.roomId, "roomId");
  const name = assertNonEmptyIdentifier(input.name, "name");
  const mode = assertRoomMode(input.mode);
  if (store.rooms.has(roomId)) {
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
    const bot = store.bots.get(botId);
    if (bot === undefined) {
      throw new RoomRouterError("bot_not_found", `Unknown bot: ${botId}`);
    }
    if (seenBots.has(botId) || seenOrdinals.has(ordinal) || seenSlugs.has(bot.slug.toLowerCase())) {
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
    activeTurnBody: null,
    activeTurnEnvelopeXml: null,
    pendingBotId: null,
    pendingFromBotId: null,
    pendingDeliveryBody: null,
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
  store.rooms.set(roomId, room);
  store.messages.set(roomId, []);
  return room;
}

export function resetRoomStateToIdle(room: InternalRoomState, bumpTurnSeq: boolean): void {
  room.state = "IDLE";
  if (bumpTurnSeq) {
    room.turnSeq += 1;
  }
  room.turnOwner = null;
  room.turnDeadline = null;
  room.activeChainId = null;
  room.activeTurnBody = null;
  room.activeTurnEnvelopeXml = null;
  room.pendingBotId = null;
  room.pendingFromBotId = null;
  room.pendingDeliveryBody = null;
  room.pendingDeliveryEnvelopeXml = null;
  room.pendingIsLeaseRetry = false;
  room.pendingPipelineTargets = [];
  room.pendingPipelineIndex = 0;
  room.standupNextIndex = 0;
  room.leaseRetryBotId = null;
  room.leaseRetryCount = 0;
  room.interruptRequested = false;
}

export function haltRoomChain(
  store: RoomRegistryStore,
  room: InternalRoomState,
  chain: MutableChainRecord,
  targetState: "HALTED_LOOP" | "HALTED_BUDGET",
  reason: Exclude<RouteNextResult["reason"], "cas_mismatch" | "owner_interrupt" | null>,
  now: number,
): RouteNextResult {
  chain.status = "halted";
  room.state = targetState;
  room.turnSeq += 1;
  room.turnOwner = null;
  room.turnDeadline = null;
  room.activeTurnBody = null;
  room.activeTurnEnvelopeXml = null;
  room.pendingBotId = null;
  room.pendingFromBotId = null;
  room.pendingDeliveryBody = null;
  room.pendingDeliveryEnvelopeXml = null;
  room.pendingIsLeaseRetry = false;
  room.pendingPipelineTargets = [];
  room.pendingPipelineIndex = 0;
  room.standupNextIndex = 0;
  room.leaseRetryBotId = null;
  room.leaseRetryCount = 0;
  room.interruptRequested = false;

  const card: RoomOwnerCard = Object.freeze({
    cardId: store.nextId("card"),
    kind: targetState === "HALTED_BUDGET" ? "halted_budget" : "halted_loop",
    roomId: room.roomId,
    chainId: chain.chainId,
    reason,
    botId: null,
    prompt: null,
    createdAt: now,
  });
  store.ownerCards.push(card);

  return {
    outcome: targetState === "HALTED_BUDGET" ? "halted_budget" : "halted_loop",
    room: snapshotRoomState(room),
    chain: snapshotChainState(chain),
    turnOwner: null,
    turnSeq: room.turnSeq,
    turnDeadline: null,
    reason,
    card,
    deliveryBody: null,
    deliveryEnvelopeXml: null,
  };
}

export function activateIngressMessage(
  store: RoomRegistryStore,
  room: InternalRoomState,
  input: IngestMessageInput & { readonly msgId: string },
  originClass: OriginClass,
  rootPrincipal: RootPrincipal,
  authorRef: string,
  now: number,
  alreadyRecorded: boolean,
  disableTaintPropagation: boolean,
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

  const taint = computeInitialTaint(originClass, rootPrincipal, disableTaintPropagation);
  const authorityCeiling = computeInitialCeiling(rootPrincipal, taint, input.routineCeiling);
  const chainId = store.nextId("chain");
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
  store.chains.set(chainId, chain);
  store.handoffs.set(chainId, []);

  const { targetBotId, pipelineTargets } = resolveInitialTarget(
    room,
    store.bots,
    originClass,
    input.body,
  );
  const envelopeXml =
    taint === 1 || originClass !== "owner"
      ? buildHandoffEnvelope(`${originClass}:${authorRef}`, taint, input.body)
      : null;

  const bodyRef = `body:${input.msgId}`;
  store.messageBodies.set(bodyRef, input.body);
  const message: RoomMessageRecord = Object.freeze({
    msgId: input.msgId,
    roomId: room.roomId,
    chainId,
    originClass,
    authorRef,
    taint,
    bodyRef,
    bodySha256: sha256Hex(input.body),
    envelopeXml,
    createdAt: now,
  });

  const list = store.messages.get(room.roomId);
  if (alreadyRecorded && list !== undefined) {
    const idx = list.findIndex((entry) => entry.msgId === message.msgId);
    if (idx >= 0) {
      list[idx] = message;
    } else {
      list.push(message);
    }
  } else {
    store.seenMsgIds.add(input.msgId);
    list?.push(message);
  }

  const isUntrustedStandup =
    room.mode === "standup" && (originClass === "guest" || originClass === "external");
  room.state = "ROUTING";
  room.activeChainId = chainId;
  room.activeTurnBody = null;
  room.activeTurnEnvelopeXml = null;
  room.pendingBotId = targetBotId;
  room.pendingFromBotId = null;
  room.pendingDeliveryBody = input.body;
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

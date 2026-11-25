import {
  type AntiLoopReason,
  type AutonomyLevel,
  type BotProfile,
  buildHandoffEnvelope,
  type IngestMessageInput,
  normalizeBriefForHash,
  type OriginClass,
  parseOwnerMentions,
  type RoomChainRecord,
  type RoomHandoffRecord,
  type RoomMember,
  type RoomMode,
  RoomRouterError,
  type RoomSnapshot,
  type RoomState,
  type RootPrincipal,
  sha256Hex,
  type TaintFlag,
} from "./room-types.js";

export interface QueuedIngressEntry {
  readonly input: IngestMessageInput & { readonly msgId: string };
  readonly msgId: string;
}

export interface InternalRoomState {
  readonly roomId: string;
  readonly name: string;
  readonly mode: RoomMode;
  readonly coordinatorBotId: string | null;
  state: RoomState;
  turnOwner: string | null;
  turnSeq: number;
  turnDeadline: number | null;
  policyEpoch: number;
  readonly maxHops: number;
  readonly chainTokenBudget: number;
  readonly members: RoomMember[];
  activeChainId: string | null;
  activeTurnBody: string | null;
  activeTurnEnvelopeXml: string | null;
  pendingBotId: string | null;
  pendingFromBotId: string | null;
  pendingDeliveryBody: string | null;
  pendingDeliveryEnvelopeXml: string | null;
  pendingIsLeaseRetry: boolean;
  pendingPipelineTargets: string[];
  pendingPipelineIndex: number;
  standupNextIndex: number;
  leaseRetryBotId: string | null;
  leaseRetryCount: number;
  interruptRequested: boolean;
  readonly ingressQueue: QueuedIngressEntry[];
  readonly recentRouteTimestamps: number[];
}

export interface MutableChainRecord {
  readonly chainId: string;
  readonly roomId: string;
  readonly rootPrincipal: RootPrincipal;
  taint: TaintFlag;
  authorityCeiling: AutonomyLevel;
  hop: number;
  tokensUsed: number;
  status: "open" | "closed" | "halted";
  readonly createdAt: number;
  readonly maxHops: number;
  readonly tokenBudget: number;
  readonly botVisitCounts: Map<string, number>;
  readonly seenEdges: Map<string, number>;
  readonly seenBriefs: Map<string, number>;
}

export interface AntiLoopLimits {
  readonly chainWallClockMs: number;
  readonly maxRoutesPerMinute: number;
  readonly rateWindowMs: number;
  readonly maxVisitsPerBot: number;
}

export function resolveCoordinatorOrPrimary(
  room: InternalRoomState,
  bots: ReadonlyMap<string, BotProfile>,
): string {
  if (room.coordinatorBotId !== null) {
    return room.coordinatorBotId;
  }
  for (const member of room.members) {
    const bot = bots.get(member.botId);
    if (bot?.isPrimary === true) {
      return bot.botId;
    }
  }
  const first = room.members[0];
  if (first === undefined) {
    throw new RoomRouterError("invalid_input", "Room has no members");
  }
  return first.botId;
}

export function resolveInitialTarget(
  room: InternalRoomState,
  bots: ReadonlyMap<string, BotProfile>,
  originClass: OriginClass,
  body: string,
): { readonly targetBotId: string; readonly pipelineTargets: readonly string[] } {
  if (originClass === "guest" || originClass === "external") {
    const target = resolveCoordinatorOrPrimary(room, bots);
    return { targetBotId: target, pipelineTargets: [target] };
  }

  if (room.mode === "standup") {
    const first = room.members[0];
    if (first === undefined) {
      throw new RoomRouterError("invalid_input", "Room has no members");
    }
    return { targetBotId: first.botId, pipelineTargets: [first.botId] };
  }

  if (originClass === "owner") {
    const mentionedSlugs = parseOwnerMentions(body);
    const slugToBotId = new Map<string, string>();
    for (const member of room.members) {
      const bot = bots.get(member.botId);
      if (bot !== undefined) {
        slugToBotId.set(bot.slug.toLowerCase(), bot.botId);
      }
    }
    const matchedBots: string[] = [];
    for (const slug of mentionedSlugs) {
      const botId = slugToBotId.get(slug.toLowerCase());
      if (botId !== undefined && matchedBots[matchedBots.length - 1] !== botId) {
        matchedBots.push(botId);
      }
    }
    if (matchedBots.length > 0 && matchedBots[0] !== undefined) {
      return { targetBotId: matchedBots[0], pipelineTargets: matchedBots };
    }
  }

  if (room.mode === "pipeline") {
    const first = room.members[0];
    if (first === undefined) {
      throw new RoomRouterError("invalid_input", "Room has no members");
    }
    return { targetBotId: first.botId, pipelineTargets: [first.botId] };
  }

  const coordinator = resolveCoordinatorOrPrimary(room, bots);
  return { targetBotId: coordinator, pipelineTargets: [coordinator] };
}

export function checkAntiLoopRules(
  room: InternalRoomState,
  chain: MutableChainRecord,
  chainHandoffs: readonly RoomHandoffRecord[],
  targetBotId: string,
  now: number,
  limits: AntiLoopLimits,
): AntiLoopReason | null {
  if (chain.hop >= chain.maxHops) {
    return "max_hops";
  }

  if (now - chain.createdAt > limits.chainWallClockMs) {
    return "wall_clock_exceeded";
  }

  const cutoff = now - limits.rateWindowMs;
  while (room.recentRouteTimestamps.length > 0 && (room.recentRouteTimestamps[0] ?? 0) <= cutoff) {
    room.recentRouteTimestamps.shift();
  }
  if (room.recentRouteTimestamps.length >= limits.maxRoutesPerMinute) {
    return "rate_limit_exceeded";
  }

  if (!room.pendingIsLeaseRetry) {
    const currentVisits = chain.botVisitCounts.get(targetBotId) ?? 0;
    if (currentVisits >= limits.maxVisitsPerBot) {
      return "bot_visit_cap";
    }

    if (room.pendingFromBotId !== null) {
      const edgeKey = JSON.stringify([room.pendingFromBotId, targetBotId]);
      if ((chain.seenEdges.get(edgeKey) ?? 0) > 1) {
        return "duplicate_edge";
      }
      const latest = chainHandoffs[chainHandoffs.length - 1];
      if (latest !== undefined) {
        const briefKey = JSON.stringify([latest.toBot, latest.normalizedBriefSha256]);
        if ((chain.seenBriefs.get(briefKey) ?? 0) > 1) {
          return "no_progress";
        }
      }
    }
  }

  return null;
}

export function recordHandoffEdge(
  chain: MutableChainRecord,
  chainHandoffs: RoomHandoffRecord[],
  fromBot: string,
  toBot: string,
  brief: string,
  createdAt: number,
): RoomHandoffRecord {
  const briefSha256 = sha256Hex(brief);
  const normalizedBriefSha256 = normalizeBriefForHash(brief);
  const envelopeXml = buildHandoffEnvelope(fromBot, chain.taint, brief);
  const record: RoomHandoffRecord = Object.freeze({
    chainId: chain.chainId,
    hop: chain.hop,
    fromBot,
    toBot,
    briefSha256,
    normalizedBriefSha256,
    envelopeXml,
    createdAt,
  });
  chainHandoffs.push(record);
  const edgeKey = JSON.stringify([fromBot, toBot]);
  chain.seenEdges.set(edgeKey, (chain.seenEdges.get(edgeKey) ?? 0) + 1);
  const briefKey = JSON.stringify([toBot, normalizedBriefSha256]);
  chain.seenBriefs.set(briefKey, (chain.seenBriefs.get(briefKey) ?? 0) + 1);
  return record;
}

export function snapshotRoomState(room: InternalRoomState): RoomSnapshot {
  return Object.freeze({
    roomId: room.roomId,
    name: room.name,
    mode: room.mode,
    coordinatorBotId: room.coordinatorBotId,
    state: room.state,
    turnOwner: room.turnOwner,
    turnSeq: room.turnSeq,
    turnDeadline: room.turnDeadline,
    policyEpoch: room.policyEpoch,
    maxHops: room.maxHops,
    chainTokenBudget: room.chainTokenBudget,
    activeChainId: room.activeChainId,
    pendingBotId: room.pendingBotId,
    interruptRequested: room.interruptRequested,
    queueDepth: room.ingressQueue.length,
  });
}

export function snapshotChainState(chain: MutableChainRecord): RoomChainRecord {
  return Object.freeze({
    chainId: chain.chainId,
    roomId: chain.roomId,
    rootPrincipal: chain.rootPrincipal,
    taint: chain.taint,
    authorityCeiling: chain.authorityCeiling,
    hop: chain.hop,
    tokensUsed: chain.tokensUsed,
    status: chain.status,
    createdAt: chain.createdAt,
    maxHops: chain.maxHops,
    tokenBudget: chain.tokenBudget,
  });
}

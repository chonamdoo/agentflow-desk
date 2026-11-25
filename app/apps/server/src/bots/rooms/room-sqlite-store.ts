import type { DatabaseSync } from "node:sqlite";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";
import { runInSavepointTx } from "../runtime/run-fsm";
import type {
  InternalRoomState,
  MutableChainRecord,
  QueuedIngressEntry,
} from "./room-anti-loop.js";
import type { RoomRegistryStore } from "./room-lifecycle.js";
import type {
  ActionClass,
  AutonomyLevel,
  BotProfile,
  OriginClass,
  OwnerApprovalRecord,
  RoomHandoffRecord,
  RoomMember,
  RoomMessageRecord,
  RoomMode,
  RoomOwnerCard,
  RoomState,
  RootPrincipal,
  TaintFlag,
} from "./room-types.js";

export interface MutableApprovalRecord {
  readonly approvalId: string;
  readonly roomId: string;
  readonly chainId: string;
  readonly botId: string;
  readonly actionClass: ActionClass;
  readonly payloadSha256: string;
  readonly policyEpoch: number;
  status: "approved" | "consumed" | "void";
  readonly createdAt: number;
  readonly expiresAt: number;
  consumedAt: number | null;
}

function runInSavepoint(db: DatabaseSync, fn: () => void): void {
  runInSavepointTx(db, fn);
}

const ROOM_SQLITE_TABLES = [
  "p4_room_bots",
  "p4_rooms",
  "p4_room_members",
  "p4_room_chains",
  "p4_room_messages",
  "p4_room_handoffs",
  "p4_room_approvals",
  "p4_room_owner_cards",
  "p4_room_meta",
] as const;

export function ensureRoomSqliteSchema(db: DatabaseSync): void {
  bootstrapBotSchemaIfMissing(db, ROOM_SQLITE_TABLES, (database) => {
    database.exec(`
    CREATE TABLE IF NOT EXISTS p4_room_bots (
      bot_id TEXT PRIMARY KEY,
      slug TEXT NOT NULL,
      autonomy_level INTEGER NOT NULL CHECK (autonomy_level BETWEEN 0 AND 3),
      is_primary INTEGER NOT NULL CHECK (is_primary IN (0, 1))
    );
    CREATE TABLE IF NOT EXISTS p4_rooms (
      room_id TEXT PRIMARY KEY,
      name TEXT NOT NULL,
      mode TEXT NOT NULL CHECK (mode IN ('pipeline', 'coordinator', 'standup')),
      coordinator_bot_id TEXT,
      state TEXT NOT NULL CHECK (state IN ('IDLE', 'ROUTING', 'TURN_ACTIVE', 'AWAITING_OWNER', 'HALTED_LOOP', 'HALTED_BUDGET', 'ESTOPPED')),
      turn_owner TEXT,
      turn_seq INTEGER NOT NULL CHECK (turn_seq >= 0),
      turn_deadline INTEGER,
      policy_epoch INTEGER NOT NULL CHECK (policy_epoch >= 1),
      max_hops INTEGER NOT NULL CHECK (max_hops > 0),
      chain_token_budget INTEGER NOT NULL CHECK (chain_token_budget > 0),
      active_chain_id TEXT,
      active_turn_body TEXT,
      active_turn_envelope_xml TEXT,
      pending_bot_id TEXT,
      pending_from_bot_id TEXT,
      pending_delivery_body TEXT,
      pending_delivery_envelope_xml TEXT,
      pending_is_lease_retry INTEGER NOT NULL CHECK (pending_is_lease_retry IN (0, 1)),
      pending_pipeline_targets_json TEXT NOT NULL CHECK (json_valid(pending_pipeline_targets_json)),
      pending_pipeline_index INTEGER NOT NULL CHECK (pending_pipeline_index >= 0),
      standup_next_index INTEGER NOT NULL CHECK (standup_next_index >= 0),
      lease_retry_bot_id TEXT,
      lease_retry_count INTEGER NOT NULL CHECK (lease_retry_count >= 0),
      interrupt_requested INTEGER NOT NULL CHECK (interrupt_requested IN (0, 1)),
      ingress_queue_json TEXT NOT NULL CHECK (json_valid(ingress_queue_json)),
      recent_route_timestamps_json TEXT NOT NULL CHECK (json_valid(recent_route_timestamps_json))
    );
    CREATE TABLE IF NOT EXISTS p4_room_members (
      room_id TEXT NOT NULL,
      bot_id TEXT NOT NULL,
      ordinal INTEGER NOT NULL CHECK (ordinal >= 0),
      PRIMARY KEY (room_id, bot_id),
      UNIQUE (room_id, ordinal)
    );
    CREATE TABLE IF NOT EXISTS p4_room_chains (
      chain_id TEXT PRIMARY KEY,
      room_id TEXT NOT NULL,
      root_principal TEXT NOT NULL CHECK (root_principal IN ('owner', 'schedule', 'webhook', 'email', 'channel_guest')),
      taint INTEGER NOT NULL CHECK (taint IN (0, 1)),
      authority_ceiling INTEGER NOT NULL CHECK (authority_ceiling BETWEEN 0 AND 3),
      hop INTEGER NOT NULL CHECK (hop >= 0),
      tokens_used INTEGER NOT NULL CHECK (tokens_used >= 0),
      status TEXT NOT NULL CHECK (status IN ('open', 'closed', 'halted')),
      created_at INTEGER NOT NULL CHECK (created_at >= 0),
      max_hops INTEGER NOT NULL CHECK (max_hops > 0),
      token_budget INTEGER NOT NULL CHECK (token_budget > 0),
      bot_visit_counts_json TEXT NOT NULL CHECK (json_valid(bot_visit_counts_json)),
      seen_edges_json TEXT NOT NULL CHECK (json_valid(seen_edges_json)),
      seen_briefs_json TEXT NOT NULL CHECK (json_valid(seen_briefs_json)),
      CHECK (taint = 0 OR authority_ceiling <= 1)
    );
    CREATE TABLE IF NOT EXISTS p4_room_messages (
      msg_id TEXT PRIMARY KEY,
      room_id TEXT NOT NULL,
      chain_id TEXT,
      origin_class TEXT NOT NULL CHECK (origin_class IN ('owner', 'bot', 'guest', 'external', 'system')),
      author_ref TEXT NOT NULL,
      taint INTEGER NOT NULL CHECK (taint IN (0, 1)),
      body_ref TEXT NOT NULL,
      body_text TEXT NOT NULL,
      body_sha256 TEXT NOT NULL,
      envelope_xml TEXT,
      created_at INTEGER NOT NULL CHECK (created_at >= 0),
      seq_order INTEGER NOT NULL CHECK (seq_order >= 0)
    );
    CREATE TABLE IF NOT EXISTS p4_room_handoffs (
      chain_id TEXT NOT NULL,
      hop INTEGER NOT NULL CHECK (hop >= 0),
      from_bot TEXT NOT NULL,
      to_bot TEXT NOT NULL,
      brief_sha256 TEXT NOT NULL,
      normalized_brief_sha256 TEXT NOT NULL,
      envelope_xml TEXT NOT NULL,
      created_at INTEGER NOT NULL CHECK (created_at >= 0),
      PRIMARY KEY (chain_id, hop)
    );
    CREATE TABLE IF NOT EXISTS p4_room_approvals (
      approval_id TEXT PRIMARY KEY,
      room_id TEXT NOT NULL,
      chain_id TEXT NOT NULL,
      bot_id TEXT NOT NULL,
      action_class TEXT NOT NULL,
      payload_sha256 TEXT NOT NULL,
      policy_epoch INTEGER NOT NULL CHECK (policy_epoch >= 1),
      status TEXT NOT NULL CHECK (status IN ('approved', 'consumed', 'void')),
      created_at INTEGER NOT NULL CHECK (created_at >= 0),
      expires_at INTEGER NOT NULL CHECK (expires_at >= 0),
      consumed_at INTEGER
    );
    CREATE TABLE IF NOT EXISTS p4_room_owner_cards (
      card_id TEXT PRIMARY KEY,
      kind TEXT NOT NULL CHECK (kind IN ('halted_loop', 'halted_budget', 'question')),
      room_id TEXT NOT NULL,
      chain_id TEXT NOT NULL,
      reason TEXT NOT NULL,
      bot_id TEXT,
      prompt TEXT,
      created_at INTEGER NOT NULL CHECK (created_at >= 0),
      seq_order INTEGER NOT NULL CHECK (seq_order >= 0)
    );
    CREATE TABLE IF NOT EXISTS p4_room_meta (
      key TEXT PRIMARY KEY,
      value TEXT NOT NULL
    );
  `);
  });
}

function serializeNumberMap(map: ReadonlyMap<string, number>): string {
  return JSON.stringify([...map.entries()]);
}

function deserializeNumberMap(raw: string): Map<string, number> {
  const parsed = JSON.parse(raw) as [string, number][];
  return new Map(parsed);
}

export function saveRoomRouterState(
  db: DatabaseSync,
  store: RoomRegistryStore,
  approvals: ReadonlyMap<string, MutableApprovalRecord>,
  seqCounter: number,
): void {
  runInSavepoint(db, () => {
    db.exec(`
      DELETE FROM p4_room_owner_cards;
      DELETE FROM p4_room_approvals;
      DELETE FROM p4_room_handoffs;
      DELETE FROM p4_room_messages;
      DELETE FROM p4_room_chains;
      DELETE FROM p4_room_members;
      DELETE FROM p4_rooms;
      DELETE FROM p4_room_bots;
      DELETE FROM p4_room_meta;
    `);

    const insBot = db.prepare(
      "INSERT INTO p4_room_bots (bot_id, slug, autonomy_level, is_primary) VALUES (?, ?, ?, ?)",
    );
    for (const bot of store.bots.values()) {
      insBot.run(bot.botId, bot.slug, bot.autonomyLevel, bot.isPrimary ? 1 : 0);
    }

    const insRoom = db.prepare(`
      INSERT INTO p4_rooms (
        room_id, name, mode, coordinator_bot_id, state, turn_owner, turn_seq, turn_deadline,
        policy_epoch, max_hops, chain_token_budget, active_chain_id, active_turn_body,
        active_turn_envelope_xml, pending_bot_id, pending_from_bot_id, pending_delivery_body,
        pending_delivery_envelope_xml, pending_is_lease_retry, pending_pipeline_targets_json,
        pending_pipeline_index, standup_next_index, lease_retry_bot_id, lease_retry_count,
        interrupt_requested, ingress_queue_json, recent_route_timestamps_json
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
    `);
    const insMember = db.prepare(
      "INSERT INTO p4_room_members (room_id, bot_id, ordinal) VALUES (?, ?, ?)",
    );
    for (const room of store.rooms.values()) {
      insRoom.run(
        room.roomId,
        room.name,
        room.mode,
        room.coordinatorBotId,
        room.state,
        room.turnOwner,
        room.turnSeq,
        room.turnDeadline,
        room.policyEpoch,
        room.maxHops,
        room.chainTokenBudget,
        room.activeChainId,
        room.activeTurnBody,
        room.activeTurnEnvelopeXml,
        room.pendingBotId,
        room.pendingFromBotId,
        room.pendingDeliveryBody,
        room.pendingDeliveryEnvelopeXml,
        room.pendingIsLeaseRetry ? 1 : 0,
        JSON.stringify(room.pendingPipelineTargets),
        room.pendingPipelineIndex,
        room.standupNextIndex,
        room.leaseRetryBotId,
        room.leaseRetryCount,
        room.interruptRequested ? 1 : 0,
        JSON.stringify(room.ingressQueue),
        JSON.stringify(room.recentRouteTimestamps),
      );
      for (const member of room.members) {
        insMember.run(member.roomId, member.botId, member.ordinal);
      }
    }

    const insChain = db.prepare(`
      INSERT INTO p4_room_chains (
        chain_id, room_id, root_principal, taint, authority_ceiling, hop, tokens_used, status,
        created_at, max_hops, token_budget, bot_visit_counts_json, seen_edges_json, seen_briefs_json
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
    `);
    for (const chain of store.chains.values()) {
      insChain.run(
        chain.chainId,
        chain.roomId,
        chain.rootPrincipal,
        chain.taint,
        chain.authorityCeiling,
        chain.hop,
        chain.tokensUsed,
        chain.status,
        chain.createdAt,
        chain.maxHops,
        chain.tokenBudget,
        serializeNumberMap(chain.botVisitCounts),
        serializeNumberMap(chain.seenEdges),
        serializeNumberMap(chain.seenBriefs),
      );
    }

    const insMsg = db.prepare(`
      INSERT INTO p4_room_messages (
        msg_id, room_id, chain_id, origin_class, author_ref, taint, body_ref, body_text,
        body_sha256, envelope_xml, created_at, seq_order
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
    `);
    let msgOrder = 0;
    for (const list of store.messages.values()) {
      for (const msg of list) {
        insMsg.run(
          msg.msgId,
          msg.roomId,
          msg.chainId,
          msg.originClass,
          msg.authorRef,
          msg.taint,
          msg.bodyRef,
          store.messageBodies.get(msg.bodyRef) ?? "",
          msg.bodySha256,
          msg.envelopeXml,
          msg.createdAt,
          msgOrder,
        );
        msgOrder += 1;
      }
    }

    const insHandoff = db.prepare(`
      INSERT INTO p4_room_handoffs (
        chain_id, hop, from_bot, to_bot, brief_sha256, normalized_brief_sha256,
        envelope_xml, created_at
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
    `);
    for (const list of store.handoffs.values()) {
      for (const h of list) {
        insHandoff.run(
          h.chainId,
          h.hop,
          h.fromBot,
          h.toBot,
          h.briefSha256,
          h.normalizedBriefSha256,
          h.envelopeXml,
          h.createdAt,
        );
      }
    }

    const insAppr = db.prepare(`
      INSERT INTO p4_room_approvals (
        approval_id, room_id, chain_id, bot_id, action_class, payload_sha256,
        policy_epoch, status, created_at, expires_at, consumed_at
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
    `);
    for (const appr of approvals.values()) {
      insAppr.run(
        appr.approvalId,
        appr.roomId,
        appr.chainId,
        appr.botId,
        appr.actionClass,
        appr.payloadSha256,
        appr.policyEpoch,
        appr.status,
        appr.createdAt,
        appr.expiresAt,
        appr.consumedAt,
      );
    }

    const insCard = db.prepare(`
      INSERT INTO p4_room_owner_cards (
        card_id, kind, room_id, chain_id, reason, bot_id, prompt, created_at, seq_order
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
    `);
    store.ownerCards.forEach((card, idx) => {
      insCard.run(
        card.cardId,
        card.kind,
        card.roomId,
        card.chainId,
        card.reason,
        card.botId,
        card.prompt,
        card.createdAt,
        idx,
      );
    });

    db.prepare("INSERT INTO p4_room_meta (key, value) VALUES (?, ?)").run(
      "seqCounter",
      String(seqCounter),
    );
  });
}

export function loadRoomRouterState(
  db: DatabaseSync,
  store: RoomRegistryStore,
  approvals: Map<string, MutableApprovalRecord>,
): number {
  const botRows = db
    .prepare("SELECT bot_id, slug, autonomy_level, is_primary FROM p4_room_bots")
    .all() as { bot_id: string; slug: string; autonomy_level: number; is_primary: number }[];
  for (const row of botRows) {
    const profile: BotProfile = Object.freeze({
      botId: row.bot_id,
      slug: row.slug,
      autonomyLevel: row.autonomy_level as AutonomyLevel,
      isPrimary: row.is_primary === 1,
    });
    store.bots.set(profile.botId, profile);
  }

  const membersByRoom = new Map<string, RoomMember[]>();
  const memberRows = db
    .prepare("SELECT room_id, bot_id, ordinal FROM p4_room_members ORDER BY ordinal ASC")
    .all() as { room_id: string; bot_id: string; ordinal: number }[];
  for (const row of memberRows) {
    const list = membersByRoom.get(row.room_id) ?? [];
    list.push(Object.freeze({ roomId: row.room_id, botId: row.bot_id, ordinal: row.ordinal }));
    membersByRoom.set(row.room_id, list);
  }

  const roomRows = db.prepare("SELECT * FROM p4_rooms").all() as Record<string, unknown>[];
  for (const row of roomRows) {
    const roomId = String(row.room_id);
    const room: InternalRoomState = {
      roomId,
      name: String(row.name),
      mode: String(row.mode) as RoomMode,
      coordinatorBotId: row.coordinator_bot_id === null ? null : String(row.coordinator_bot_id),
      state: String(row.state) as RoomState,
      turnOwner: row.turn_owner === null ? null : String(row.turn_owner),
      turnSeq: Number(row.turn_seq),
      turnDeadline: row.turn_deadline === null ? null : Number(row.turn_deadline),
      policyEpoch: Number(row.policy_epoch),
      maxHops: Number(row.max_hops),
      chainTokenBudget: Number(row.chain_token_budget),
      members: membersByRoom.get(roomId) ?? [],
      activeChainId: row.active_chain_id === null ? null : String(row.active_chain_id),
      activeTurnBody: row.active_turn_body === null ? null : String(row.active_turn_body),
      activeTurnEnvelopeXml:
        row.active_turn_envelope_xml === null ? null : String(row.active_turn_envelope_xml),
      pendingBotId: row.pending_bot_id === null ? null : String(row.pending_bot_id),
      pendingFromBotId: row.pending_from_bot_id === null ? null : String(row.pending_from_bot_id),
      pendingDeliveryBody:
        row.pending_delivery_body === null ? null : String(row.pending_delivery_body),
      pendingDeliveryEnvelopeXml:
        row.pending_delivery_envelope_xml === null
          ? null
          : String(row.pending_delivery_envelope_xml),
      pendingIsLeaseRetry: Number(row.pending_is_lease_retry) === 1,
      pendingPipelineTargets: JSON.parse(String(row.pending_pipeline_targets_json)) as string[],
      pendingPipelineIndex: Number(row.pending_pipeline_index),
      standupNextIndex: Number(row.standup_next_index),
      leaseRetryBotId: row.lease_retry_bot_id === null ? null : String(row.lease_retry_bot_id),
      leaseRetryCount: Number(row.lease_retry_count),
      interruptRequested: Number(row.interrupt_requested) === 1,
      ingressQueue: JSON.parse(String(row.ingress_queue_json)) as QueuedIngressEntry[],
      recentRouteTimestamps: JSON.parse(String(row.recent_route_timestamps_json)) as number[],
    };
    store.rooms.set(roomId, room);
    store.messages.set(roomId, []);
  }

  const chainRows = db.prepare("SELECT * FROM p4_room_chains").all() as Record<string, unknown>[];
  for (const row of chainRows) {
    const taint = Number(row.taint) as TaintFlag;
    const rawCeiling = Number(row.authority_ceiling) as AutonomyLevel;
    const authorityCeiling: AutonomyLevel =
      taint === 1 ? (Math.min(rawCeiling, 1) as AutonomyLevel) : rawCeiling;
    const chainId = String(row.chain_id);
    const chain: MutableChainRecord = {
      chainId,
      roomId: String(row.room_id),
      rootPrincipal: String(row.root_principal) as RootPrincipal,
      taint,
      authorityCeiling,
      hop: Number(row.hop),
      tokensUsed: Number(row.tokens_used),
      status: String(row.status) as "open" | "closed" | "halted",
      createdAt: Number(row.created_at),
      maxHops: Number(row.max_hops),
      tokenBudget: Number(row.token_budget),
      botVisitCounts: deserializeNumberMap(String(row.bot_visit_counts_json)),
      seenEdges: deserializeNumberMap(String(row.seen_edges_json)),
      seenBriefs: deserializeNumberMap(String(row.seen_briefs_json)),
    };
    store.chains.set(chainId, chain);
    store.handoffs.set(chainId, []);
  }

  const msgRows = db
    .prepare("SELECT * FROM p4_room_messages ORDER BY seq_order ASC")
    .all() as Record<string, unknown>[];
  for (const row of msgRows) {
    const msgId = String(row.msg_id);
    const roomId = String(row.room_id);
    const bodyRef = String(row.body_ref);
    const record: RoomMessageRecord = Object.freeze({
      msgId,
      roomId,
      chainId: row.chain_id === null ? null : String(row.chain_id),
      originClass: String(row.origin_class) as OriginClass,
      authorRef: String(row.author_ref),
      taint: Number(row.taint) as TaintFlag,
      bodyRef,
      bodySha256: String(row.body_sha256),
      envelopeXml: row.envelope_xml === null ? null : String(row.envelope_xml),
      createdAt: Number(row.created_at),
    });
    store.seenMsgIds.add(msgId);
    store.messageBodies.set(bodyRef, String(row.body_text));
    const list = store.messages.get(roomId);
    if (list !== undefined) {
      list.push(record);
    } else {
      store.messages.set(roomId, [record]);
    }
  }

  const handoffRows = db
    .prepare("SELECT * FROM p4_room_handoffs ORDER BY chain_id ASC, hop ASC")
    .all() as Record<string, unknown>[];
  for (const row of handoffRows) {
    const chainId = String(row.chain_id);
    const record: RoomHandoffRecord = Object.freeze({
      chainId,
      hop: Number(row.hop),
      fromBot: String(row.from_bot),
      toBot: String(row.to_bot),
      briefSha256: String(row.brief_sha256),
      normalizedBriefSha256: String(row.normalized_brief_sha256),
      envelopeXml: String(row.envelope_xml),
      createdAt: Number(row.created_at),
    });
    const list = store.handoffs.get(chainId);
    if (list !== undefined) {
      list.push(record);
    } else {
      store.handoffs.set(chainId, [record]);
    }
  }

  const apprRows = db.prepare("SELECT * FROM p4_room_approvals").all() as Record<string, unknown>[];
  for (const row of apprRows) {
    const approvalId = String(row.approval_id);
    approvals.set(approvalId, {
      approvalId,
      roomId: String(row.room_id),
      chainId: String(row.chain_id),
      botId: String(row.bot_id),
      actionClass: String(row.action_class) as OwnerApprovalRecord["actionClass"],
      payloadSha256: String(row.payload_sha256),
      policyEpoch: Number(row.policy_epoch),
      status: String(row.status) as "approved" | "consumed" | "void",
      createdAt: Number(row.created_at),
      expiresAt: Number(row.expires_at),
      consumedAt: row.consumed_at === null ? null : Number(row.consumed_at),
    });
  }

  const cardRows = db
    .prepare("SELECT * FROM p4_room_owner_cards ORDER BY seq_order ASC")
    .all() as Record<string, unknown>[];
  for (const row of cardRows) {
    store.ownerCards.push(
      Object.freeze({
        cardId: String(row.card_id),
        kind: String(row.kind) as RoomOwnerCard["kind"],
        roomId: String(row.room_id),
        chainId: String(row.chain_id),
        reason: String(row.reason),
        botId: row.bot_id === null ? null : String(row.bot_id),
        prompt: row.prompt === null ? null : String(row.prompt),
        createdAt: Number(row.created_at),
      }),
    );
  }

  const metaRow = db.prepare("SELECT value FROM p4_room_meta WHERE key = ?").get("seqCounter") as
    | { value: string }
    | undefined;
  return metaRow !== undefined ? Number(metaRow.value) : 0;
}

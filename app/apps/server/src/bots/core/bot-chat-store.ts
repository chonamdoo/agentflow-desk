import { randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import type { BotChatToolEventPayload } from "@codeden/contracts";

export type BotChatMessageRole = "user" | "assistant" | "system" | "tool";

export interface BotConversationRecord {
  readonly conversationId: string;
  readonly botId: string;
  readonly title: string | null;
  readonly createdAt: number;
  readonly updatedAt: number;
}

export interface BotChatMessageRecord {
  readonly messageId: string;
  readonly conversationId: string;
  readonly botId: string;
  readonly seq: number;
  readonly role: BotChatMessageRole;
  readonly content: string;
  readonly clientMessageId: string | null;
  readonly linkedRunId: string | null;
  readonly linkedApprovalId: string | null;
  readonly linkedProjectId: string | null;
  readonly statusCode: string | null;
  readonly reasonCode: string | null;
  readonly toolEvents: readonly BotChatToolEventPayload[];
  readonly createdAt: number;
}

export type PendingActionStatus =
  | "waiting"
  | "executed"
  | "denied"
  | "expired"
  | "failed"
  | "uncertain";

export interface BotPendingActionRecord {
  readonly actionId: string;
  readonly approvalId: string;
  readonly botId: string;
  readonly runId: string;
  readonly conversationId: string | null;
  readonly toolName: string;
  readonly actionClass: string;
  readonly targetKind: string;
  readonly targetValue: string;
  readonly argsJson: string;
  readonly payloadSha256: string;
  readonly policyEpoch: number;
  readonly status: PendingActionStatus;
  readonly resultJson: string | null;
  readonly createdAt: number;
  readonly updatedAt: number;
}

const DEFAULT_CONVERSATION_PREFIX = "conv_";
let nextChatSavepointSeq = 0;

function runInChatTx<T>(db: DatabaseSync, fn: () => T): T {
  if (!db.isTransaction) {
    db.exec("BEGIN IMMEDIATE;");
    try {
      const result = fn();
      db.exec("COMMIT;");
      return result;
    } catch (err) {
      if (db.isTransaction) {
        try {
          db.exec("ROLLBACK;");
        } catch (rbErr) {
          console.error("Failed to rollback bot chat SQLite transaction", rbErr);
        }
      }
      throw err;
    }
  }
  nextChatSavepointSeq += 1;
  const sp = `sp_bot_chat_${nextChatSavepointSeq}`;
  db.exec(`SAVEPOINT ${sp};`);
  try {
    const result = fn();
    db.exec(`RELEASE SAVEPOINT ${sp};`);
    return result;
  } catch (err) {
    try {
      db.exec(`ROLLBACK TO SAVEPOINT ${sp};`);
      db.exec(`RELEASE SAVEPOINT ${sp};`);
    } catch (rbErr) {
      console.error("Failed to rollback bot chat SQLite savepoint", rbErr);
    }
    throw err;
  }
}

function hasTable(db: DatabaseSync, name: string): boolean {
  return Boolean(
    db.prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?").get(name),
  );
}

function ensureBotChatSchema(db: DatabaseSync): void {
  if (
    hasTable(db, "bot_conversations") &&
    hasTable(db, "bot_chat_messages") &&
    hasTable(db, "bot_pending_actions")
  ) {
    return;
  }
  db.exec(`
    CREATE TABLE IF NOT EXISTS bot_conversations (
      conversation_id TEXT PRIMARY KEY CHECK (length(trim(conversation_id)) > 0),
      bot_id TEXT NOT NULL REFERENCES bots(bot_id),
      title TEXT,
      created_at INTEGER NOT NULL,
      updated_at INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_bot_conversations_bot ON bot_conversations (bot_id, updated_at);
    CREATE TABLE IF NOT EXISTS bot_chat_messages (
      message_id TEXT PRIMARY KEY,
      conversation_id TEXT NOT NULL REFERENCES bot_conversations(conversation_id),
      bot_id TEXT NOT NULL REFERENCES bots(bot_id),
      seq INTEGER NOT NULL CHECK (seq >= 1),
      role TEXT NOT NULL CHECK (role IN ('user','assistant','system','tool')),
      content TEXT NOT NULL,
      client_message_id TEXT,
      linked_run_id TEXT,
      linked_approval_id TEXT,
      linked_project_id TEXT,
      status_code TEXT,
      reason_code TEXT,
      tool_events_json TEXT CHECK (tool_events_json IS NULL OR json_valid(tool_events_json)),
      created_at INTEGER NOT NULL,
      UNIQUE (conversation_id, seq)
    );
    CREATE UNIQUE INDEX IF NOT EXISTS bot_chat_messages_client_id_uniq
      ON bot_chat_messages (conversation_id, client_message_id)
      WHERE client_message_id IS NOT NULL;
    CREATE INDEX IF NOT EXISTS idx_bot_chat_messages_bot_created
      ON bot_chat_messages (bot_id, created_at);
    CREATE TABLE IF NOT EXISTS bot_pending_actions (
      action_id TEXT PRIMARY KEY,
      approval_id TEXT NOT NULL UNIQUE,
      bot_id TEXT NOT NULL REFERENCES bots(bot_id),
      run_id TEXT NOT NULL REFERENCES bot_runs(run_id),
      conversation_id TEXT,
      tool_name TEXT NOT NULL,
      action_class TEXT NOT NULL,
      target_kind TEXT NOT NULL,
      target_value TEXT NOT NULL,
      args_json TEXT NOT NULL CHECK (json_valid(args_json)),
      payload_sha256 TEXT NOT NULL CHECK (length(payload_sha256) = 64 AND payload_sha256 NOT GLOB '*[^0-9a-f]*'),
      policy_epoch INTEGER NOT NULL,
      status TEXT NOT NULL CHECK (status IN ('waiting','executed','denied','expired','failed','uncertain')),
      result_json TEXT CHECK (result_json IS NULL OR json_valid(result_json)),
      created_at INTEGER NOT NULL,
      updated_at INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_bot_pending_actions_bot_status
      ON bot_pending_actions (bot_id, status);
    CREATE INDEX IF NOT EXISTS idx_bot_pending_actions_run
      ON bot_pending_actions (run_id);
  `);
}

function parseToolEvents(raw: string | null): readonly BotChatToolEventPayload[] {
  if (!raw) return [];
  try {
    const parsed = JSON.parse(raw) as unknown;
    return Array.isArray(parsed) ? (parsed as BotChatToolEventPayload[]) : [];
  } catch (err) {
    console.error("bot-chat-store: failed to parse tool_events_json", err);
    return [];
  }
}

function mapMessageRow(row: Record<string, unknown>): BotChatMessageRecord {
  return {
    messageId: String(row.message_id),
    conversationId: String(row.conversation_id),
    botId: String(row.bot_id),
    seq: Number(row.seq),
    role: String(row.role) as BotChatMessageRole,
    content: String(row.content),
    clientMessageId: row.client_message_id === null ? null : String(row.client_message_id),
    linkedRunId: row.linked_run_id === null ? null : String(row.linked_run_id),
    linkedApprovalId: row.linked_approval_id === null ? null : String(row.linked_approval_id),
    linkedProjectId: row.linked_project_id === null ? null : String(row.linked_project_id),
    statusCode: row.status_code === null ? null : String(row.status_code),
    reasonCode: row.reason_code === null ? null : String(row.reason_code),
    toolEvents: parseToolEvents(
      row.tool_events_json === null ? null : String(row.tool_events_json),
    ),
    createdAt: Number(row.created_at),
  };
}

function mapPendingActionRow(row: Record<string, unknown>): BotPendingActionRecord {
  return {
    actionId: String(row.action_id),
    approvalId: String(row.approval_id),
    botId: String(row.bot_id),
    runId: String(row.run_id),
    conversationId: row.conversation_id === null ? null : String(row.conversation_id),
    toolName: String(row.tool_name),
    actionClass: String(row.action_class),
    targetKind: String(row.target_kind),
    targetValue: String(row.target_value),
    argsJson: String(row.args_json),
    payloadSha256: String(row.payload_sha256),
    policyEpoch: Number(row.policy_epoch),
    status: String(row.status) as PendingActionStatus,
    resultJson: row.result_json === null ? null : String(row.result_json),
    createdAt: Number(row.created_at),
    updatedAt: Number(row.updated_at),
  };
}

function defaultConversationIdForBot(botId: string): string {
  return `${DEFAULT_CONVERSATION_PREFIX}${botId}`;
}

export function ensureBotConversation(
  db: DatabaseSync,
  input: {
    readonly botId: string;
    readonly conversationId?: string;
    readonly title?: string | null;
    readonly nowMs?: number;
  },
): BotConversationRecord {
  ensureBotChatSchema(db);
  const nowMs = input.nowMs ?? Date.now();
  const conversationId = input.conversationId?.trim() || defaultConversationIdForBot(input.botId);
  const existing = db
    .prepare(
      `SELECT conversation_id, bot_id, title, created_at, updated_at
         FROM bot_conversations
        WHERE conversation_id = ?`,
    )
    .get(conversationId) as Record<string, unknown> | undefined;
  if (existing) {
    if (String(existing.bot_id) !== input.botId) {
      throw new Error(`Conversation '${conversationId}' belongs to another bot`);
    }
    return {
      conversationId: String(existing.conversation_id),
      botId: String(existing.bot_id),
      title: existing.title === null ? null : String(existing.title),
      createdAt: Number(existing.created_at),
      updatedAt: Number(existing.updated_at),
    };
  }
  db.prepare(
    `INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
     VALUES (?, ?, ?, ?, ?)`,
  ).run(conversationId, input.botId, input.title ?? null, nowMs, nowMs);
  return {
    conversationId,
    botId: input.botId,
    title: input.title ?? null,
    createdAt: nowMs,
    updatedAt: nowMs,
  };
}

export function appendUserChatMessage(
  db: DatabaseSync,
  input: {
    readonly conversationId: string;
    readonly botId: string;
    readonly content: string;
    readonly clientMessageId?: string | null;
    readonly linkedProjectId?: string | null;
    readonly nowMs?: number;
  },
): {
  readonly duplicate: boolean;
  readonly userMessage: BotChatMessageRecord;
  readonly existingAssistantReply: BotChatMessageRecord | null;
} {
  ensureBotChatSchema(db);
  const nowMs = input.nowMs ?? Date.now();
  const normalizedClientId = input.clientMessageId?.trim() || null;

  return runInChatTx(db, () => {
    if (normalizedClientId) {
      const dupRow = db
        .prepare(
          `SELECT * FROM bot_chat_messages
            WHERE conversation_id = ? AND client_message_id = ?
            LIMIT 1`,
        )
        .get(input.conversationId, normalizedClientId) as Record<string, unknown> | undefined;
      if (dupRow) {
        const userMessage = mapMessageRow(dupRow);
        const replyRow = db
          .prepare(
            `SELECT * FROM bot_chat_messages
              WHERE conversation_id = ? AND seq > ? AND role = 'assistant'
              ORDER BY seq ASC
              LIMIT 1`,
          )
          .get(input.conversationId, userMessage.seq) as Record<string, unknown> | undefined;
        return {
          duplicate: true,
          userMessage,
          existingAssistantReply: replyRow ? mapMessageRow(replyRow) : null,
        };
      }
    }

    const nextSeqRow = db
      .prepare(
        `SELECT COALESCE(MAX(seq), 0) + 1 AS next_seq
           FROM bot_chat_messages
          WHERE conversation_id = ?`,
      )
      .get(input.conversationId) as { readonly next_seq: number };
    const seq = Number(nextSeqRow.next_seq);
    const messageId = `msg_${randomUUID().replaceAll("-", "")}`;
    db.prepare(
      `INSERT INTO bot_chat_messages (
         message_id, conversation_id, bot_id, seq, role, content, client_message_id,
         linked_run_id, linked_approval_id, linked_project_id, status_code, reason_code,
         tool_events_json, created_at
       ) VALUES (?, ?, ?, ?, 'user', ?, ?, NULL, NULL, ?, 'accepted', NULL, NULL, ?)`,
    ).run(
      messageId,
      input.conversationId,
      input.botId,
      seq,
      input.content,
      normalizedClientId,
      input.linkedProjectId ?? null,
      nowMs,
    );
    db.prepare("UPDATE bot_conversations SET updated_at = ? WHERE conversation_id = ?").run(
      nowMs,
      input.conversationId,
    );
    const inserted = db
      .prepare("SELECT * FROM bot_chat_messages WHERE message_id = ?")
      .get(messageId) as Record<string, unknown>;
    return {
      duplicate: false,
      userMessage: mapMessageRow(inserted),
      existingAssistantReply: null,
    };
  });
}

export function appendAssistantChatMessage(
  db: DatabaseSync,
  input: {
    readonly messageId?: string;
    readonly conversationId: string;
    readonly botId: string;
    readonly content: string;
    readonly role?: "assistant" | "system";
    readonly linkedRunId?: string | null;
    readonly linkedApprovalId?: string | null;
    readonly linkedProjectId?: string | null;
    readonly statusCode?: string | null;
    readonly reasonCode?: string | null;
    readonly toolEvents?: readonly BotChatToolEventPayload[];
    readonly nowMs?: number;
  },
): BotChatMessageRecord {
  ensureBotChatSchema(db);
  const nowMs = input.nowMs ?? Date.now();
  return runInChatTx(db, () => {
    const nextSeqRow = db
      .prepare(
        `SELECT COALESCE(MAX(seq), 0) + 1 AS next_seq
           FROM bot_chat_messages
          WHERE conversation_id = ?`,
      )
      .get(input.conversationId) as { readonly next_seq: number };
    const seq = Number(nextSeqRow.next_seq);
    const messageId = input.messageId ?? `msg_${randomUUID().replaceAll("-", "")}`;
    const toolEventsJson =
      input.toolEvents && input.toolEvents.length > 0 ? JSON.stringify(input.toolEvents) : null;
    db.prepare(
      `INSERT INTO bot_chat_messages (
         message_id, conversation_id, bot_id, seq, role, content, client_message_id,
         linked_run_id, linked_approval_id, linked_project_id, status_code, reason_code,
         tool_events_json, created_at
       ) VALUES (?, ?, ?, ?, ?, ?, NULL, ?, ?, ?, ?, ?, ?, ?)`,
    ).run(
      messageId,
      input.conversationId,
      input.botId,
      seq,
      input.role ?? "assistant",
      input.content,
      input.linkedRunId ?? null,
      input.linkedApprovalId ?? null,
      input.linkedProjectId ?? null,
      input.statusCode ?? "completed",
      input.reasonCode ?? null,
      toolEventsJson,
      nowMs,
    );
    db.prepare("UPDATE bot_conversations SET updated_at = ? WHERE conversation_id = ?").run(
      nowMs,
      input.conversationId,
    );
    const inserted = db
      .prepare("SELECT * FROM bot_chat_messages WHERE message_id = ?")
      .get(messageId) as Record<string, unknown>;
    return mapMessageRow(inserted);
  });
}

export function listBotChatMessages(
  db: DatabaseSync,
  conversationId: string,
  opts?: { readonly afterSeq?: number; readonly limit?: number },
): readonly BotChatMessageRecord[] {
  ensureBotChatSchema(db);
  const afterSeq = opts?.afterSeq ?? 0;
  const limit = Math.max(1, Math.min(500, opts?.limit ?? 200));
  const rows = db
    .prepare(
      `SELECT * FROM bot_chat_messages
        WHERE conversation_id = ? AND seq > ?
        ORDER BY seq ASC
        LIMIT ?`,
    )
    .all(conversationId, afterSeq, limit) as Record<string, unknown>[];
  return rows.map(mapMessageRow);
}

export function insertBotPendingAction(
  db: DatabaseSync,
  input: {
    readonly actionId: string;
    readonly approvalId: string;
    readonly botId: string;
    readonly runId: string;
    readonly conversationId?: string | null;
    readonly toolName: string;
    readonly actionClass: string;
    readonly targetKind: string;
    readonly targetValue: string;
    readonly argsJson: string;
    readonly payloadSha256: string;
    readonly policyEpoch: number;
    readonly nowMs?: number;
  },
): BotPendingActionRecord {
  ensureBotChatSchema(db);
  const nowMs = input.nowMs ?? Date.now();
  db.prepare(
    `INSERT INTO bot_pending_actions (
       action_id, approval_id, bot_id, run_id, conversation_id, tool_name, action_class,
       target_kind, target_value, args_json, payload_sha256, policy_epoch, status,
       result_json, created_at, updated_at
     ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'waiting', NULL, ?, ?)`,
  ).run(
    input.actionId,
    input.approvalId,
    input.botId,
    input.runId,
    input.conversationId ?? null,
    input.toolName,
    input.actionClass,
    input.targetKind,
    input.targetValue,
    input.argsJson,
    input.payloadSha256,
    input.policyEpoch,
    nowMs,
    nowMs,
  );
  const row = db
    .prepare("SELECT * FROM bot_pending_actions WHERE action_id = ?")
    .get(input.actionId) as Record<string, unknown>;
  return mapPendingActionRow(row);
}

export function getBotPendingActionByApprovalId(
  db: DatabaseSync,
  approvalId: string,
): BotPendingActionRecord | null {
  ensureBotChatSchema(db);
  const row = db
    .prepare("SELECT * FROM bot_pending_actions WHERE approval_id = ?")
    .get(approvalId) as Record<string, unknown> | undefined;
  return row ? mapPendingActionRow(row) : null;
}

export function updateBotPendingActionStatus(
  db: DatabaseSync,
  actionId: string,
  status: PendingActionStatus,
  resultJson: string | null,
  nowMs = Date.now(),
): void {
  ensureBotChatSchema(db);
  db.prepare(
    `UPDATE bot_pending_actions
        SET status = ?, result_json = ?, updated_at = ?
      WHERE action_id = ?`,
  ).run(status, resultJson, nowMs, actionId);
}

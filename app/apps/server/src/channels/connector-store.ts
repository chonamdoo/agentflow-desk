import type { DatabaseSync } from "node:sqlite";
import {
  type BotChannelBinding,
  type BotChannelBindingMode,
  BotChannelBindingModeSchema,
  type ChannelAllowlistRule,
  type ChannelAllowlistRuleInput,
  ChannelAllowlistRuleInputSchema,
  ChannelAllowlistRuleSchema,
  type ConnectorTransportMode,
  ConnectorTransportModeSchema,
  type ExternalConnectorKind,
  ExternalConnectorKindSchema,
  type ExternalConnectorState,
  ExternalConnectorStateSchema,
  type ExternalConnectorStatus,
  type OutboundSendPreview,
  OutboundSendPreviewSchema,
} from "@codeden/contracts";
import { bootstrapBotSchemaIfMissing } from "../bots/core/ddl-bootstrap";

const CONNECTOR_STORE_TABLES = [
  "external_connectors",
  "bot_channel_bindings",
  "outbound_send_approvals",
] as const;

const CONNECTOR_SCHEMA_STATEMENTS: readonly string[] = [
  `CREATE TABLE IF NOT EXISTS external_connectors (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('slack','telegram','discord','whatsapp','gmail','imap_smtp','x','threads','linkedin')),
    label TEXT NOT NULL,
    transport_mode TEXT NOT NULL CHECK (transport_mode IN ('socket','polling','webhook','oauth_polling','imap_smtp','oauth_rest')),
    state TEXT NOT NULL CHECK (state IN ('connected','reconnecting','paused','disconnected','error')),
    vault_ref TEXT CHECK (vault_ref IS NULL OR vault_ref GLOB 'vault:connector.*'),
    config_json_nonsecret TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(config_json_nonsecret)),
    cursor_json TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(cursor_json)),
    allowlist_json TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(allowlist_json)),
    last_inbound_at TEXT,
    last_outbound_at TEXT,
    last_error TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
  );`,
  `CREATE INDEX IF NOT EXISTS external_connectors_kind_state_idx
    ON external_connectors(kind, state);`,
  `CREATE TABLE IF NOT EXISTS bot_channel_bindings (
    bot_id TEXT NOT NULL REFERENCES bots(bot_id),
    connector_id TEXT NOT NULL REFERENCES external_connectors(id),
    mode TEXT NOT NULL DEFAULT 'read_only' CHECK (mode IN ('read_only','draft_only','owner_chat','send_with_approval')),
    owner_only_chat INTEGER NOT NULL DEFAULT 1 CHECK (owner_only_chat IN (0, 1)),
    allowlist_json TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(allowlist_json)),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (bot_id, connector_id)
  );`,
  `CREATE INDEX IF NOT EXISTS bot_channel_bindings_connector_idx
    ON bot_channel_bindings(connector_id);`,
  `CREATE TABLE IF NOT EXISTS outbound_send_approvals (
    approval_id TEXT PRIMARY KEY REFERENCES bot_approvals(approval_id),
    connector_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('slack','telegram','discord','whatsapp','gmail','imap_smtp','x','threads','linkedin')),
    account_label TEXT NOT NULL,
    recipients_json TEXT NOT NULL CHECK (json_valid(recipients_json)),
    subject TEXT,
    body_preview TEXT NOT NULL,
    attachments_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(attachments_json)),
    thread_id TEXT,
    payload_sha256 TEXT NOT NULL CHECK (length(payload_sha256) = 64 AND payload_sha256 NOT GLOB '*[^0-9a-f]*'),
    effect_id TEXT,
    status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','executed','rejected','void')),
    created_at INTEGER NOT NULL,
    executed_at INTEGER
  );`,
  `CREATE INDEX IF NOT EXISTS outbound_send_approvals_connector_idx
    ON outbound_send_approvals(connector_id, status);`,
];

function initConnectorSchema(db: DatabaseSync): void {
  bootstrapBotSchemaIfMissing(db, CONNECTOR_STORE_TABLES, (database) => {
    for (const stmt of CONNECTOR_SCHEMA_STATEMENTS) {
      database.exec(stmt);
    }
  });
}

export interface PersistedConnectorRecord {
  readonly id: string;
  readonly kind: ExternalConnectorKind;
  readonly label: string;
  readonly transportMode: ConnectorTransportMode;
  readonly state: ExternalConnectorState;
  readonly vaultRef: string | null;
  readonly configNonsecret: Readonly<Record<string, unknown>>;
  readonly cursor: Readonly<Record<string, unknown>>;
  readonly allowlist: ChannelAllowlistRule;
  readonly lastInboundAt: string | null;
  readonly lastOutboundAt: string | null;
  readonly lastError: string | null;
  readonly createdAt: number;
  readonly updatedAt: number;
}

interface ConnectorRow {
  readonly id: string;
  readonly kind: string;
  readonly label: string;
  readonly transport_mode: string;
  readonly state: string;
  readonly vault_ref: string | null;
  readonly config_json_nonsecret: string;
  readonly cursor_json: string;
  readonly allowlist_json: string;
  readonly last_inbound_at: string | null;
  readonly last_outbound_at: string | null;
  readonly last_error: string | null;
  readonly created_at: number;
  readonly updated_at: number;
}

interface BindingRow {
  readonly bot_id: string;
  readonly connector_id: string;
  readonly mode: string;
  readonly owner_only_chat: number;
  readonly allowlist_json: string;
  readonly created_at: number;
  readonly updated_at: number;
  readonly kind?: string;
  readonly label?: string;
}

interface SendApprovalRow {
  readonly approval_id: string;
  readonly connector_id: string;
  readonly kind: string;
  readonly account_label: string;
  readonly recipients_json: string;
  readonly subject: string | null;
  readonly body_preview: string;
  readonly attachments_json: string;
  readonly thread_id: string | null;
  readonly payload_sha256: string;
  readonly effect_id: string | null;
  readonly status: string;
  readonly created_at: number;
  readonly executed_at: number | null;
}

function safeParseJsonObject(raw: string): Record<string, unknown> {
  try {
    const parsed = JSON.parse(raw) as unknown;
    if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
      return parsed as Record<string, unknown>;
    }
  } catch {
    // ignore malformed json
  }
  return {};
}

export class ConnectorBindingPolicyError extends Error {
  readonly status: 400 | 403;
  readonly code: string;

  constructor(status: 400 | 403, code: string, message: string) {
    super(message);
    this.name = "ConnectorBindingPolicyError";
    this.status = status;
    this.code = code;
  }
}

const LOCAL_NON_SUBSCRIPTION_HARNESSES = new Set([
  "ollama",
  "lmstudio",
  "openai-compat",
  "http-media",
]);

function hasTable(db: DatabaseSync, name: string): boolean {
  return Boolean(
    db.prepare("SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = ?").get(name),
  );
}

function hasColumn(db: DatabaseSync, table: string, column: string): boolean {
  const rows = db.prepare(`PRAGMA table_info(${table})`).all() as unknown as Array<{
    readonly name: string;
  }>;
  return rows.some((row) => row.name === column);
}

function parseAllowlist(raw: string): ChannelAllowlistRule {
  const parsed = ChannelAllowlistRuleSchema.safeParse(safeParseJsonObject(raw));
  return parsed.success
    ? parsed.data
    : { allowlistedSenders: [], allowlistedChannels: [], ownerOnlyChat: true };
}

function mapConnectorRow(row: ConnectorRow): PersistedConnectorRecord {
  return {
    id: row.id,
    kind: ExternalConnectorKindSchema.parse(row.kind),
    label: row.label,
    transportMode: ConnectorTransportModeSchema.parse(row.transport_mode),
    state: ExternalConnectorStateSchema.parse(row.state),
    vaultRef: row.vault_ref,
    configNonsecret: safeParseJsonObject(row.config_json_nonsecret),
    cursor: safeParseJsonObject(row.cursor_json),
    allowlist: parseAllowlist(row.allowlist_json),
    lastInboundAt: row.last_inbound_at,
    lastOutboundAt: row.last_outbound_at,
    lastError: row.last_error,
    createdAt: Number(row.created_at),
    updatedAt: Number(row.updated_at),
  };
}

export class ConnectorStore {
  private readonly db: DatabaseSync;
  private readonly now: () => number;

  constructor(
    db: DatabaseSync,
    opts: { readonly now?: () => number; readonly skipSchemaInit?: boolean } = {},
  ) {
    this.db = db;
    this.now = opts.now ?? Date.now;
    if (!opts.skipSchemaInit) {
      initConnectorSchema(this.db);
    }
  }

  upsertConnector(input: {
    readonly id: string;
    readonly kind: ExternalConnectorKind;
    readonly label: string;
    readonly transportMode: ConnectorTransportMode;
    readonly state: ExternalConnectorState;
    readonly vaultRef: string | null;
    readonly configNonsecret?: Readonly<Record<string, unknown>>;
    readonly cursor?: Readonly<Record<string, unknown>>;
    readonly allowlist?: ChannelAllowlistRule;
    readonly lastError?: string | null;
  }): PersistedConnectorRecord {
    const kind = ExternalConnectorKindSchema.parse(input.kind);
    const transportMode = ConnectorTransportModeSchema.parse(input.transportMode);
    const state = ExternalConnectorStateSchema.parse(input.state);
    const allowlist = ChannelAllowlistRuleSchema.parse(input.allowlist ?? {});
    const nowMs = this.now();
    const existing = this.getConnector(input.id);
    const configJson = JSON.stringify(input.configNonsecret ?? existing?.configNonsecret ?? {});
    const cursorJson = JSON.stringify(input.cursor ?? existing?.cursor ?? {});
    const allowlistJson = JSON.stringify(allowlist);

    this.db
      .prepare(
        `INSERT INTO external_connectors (
           id, kind, label, transport_mode, state, vault_ref,
           config_json_nonsecret, cursor_json, allowlist_json,
           last_inbound_at, last_outbound_at, last_error, created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, NULL, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
           kind = excluded.kind,
           label = excluded.label,
           transport_mode = excluded.transport_mode,
           state = excluded.state,
           vault_ref = excluded.vault_ref,
           config_json_nonsecret = excluded.config_json_nonsecret,
           cursor_json = excluded.cursor_json,
           allowlist_json = excluded.allowlist_json,
           last_error = excluded.last_error,
           updated_at = excluded.updated_at`,
      )
      .run(
        input.id,
        kind,
        input.label,
        transportMode,
        state,
        input.vaultRef,
        configJson,
        cursorJson,
        allowlistJson,
        input.lastError ?? null,
        existing?.createdAt ?? nowMs,
        nowMs,
      );
    const saved = this.getConnector(input.id);
    if (!saved) {
      throw new Error(`Failed to persist connector ${input.id}`);
    }
    return saved;
  }

  getConnector(id: string): PersistedConnectorRecord | null {
    const row = this.db.prepare("SELECT * FROM external_connectors WHERE id = ?").get(id) as
      | ConnectorRow
      | undefined;
    return row ? mapConnectorRow(row) : null;
  }

  listConnectors(kind?: ExternalConnectorKind): PersistedConnectorRecord[] {
    const rows = kind
      ? (this.db
          .prepare(
            "SELECT * FROM external_connectors WHERE kind = ? ORDER BY updated_at DESC, id ASC",
          )
          .all(kind) as unknown as ConnectorRow[])
      : (this.db
          .prepare("SELECT * FROM external_connectors ORDER BY updated_at DESC, id ASC")
          .all() as unknown as ConnectorRow[]);
    return rows.map(mapConnectorRow);
  }

  updateState(
    id: string,
    state: ExternalConnectorState,
    opts?: { readonly lastError?: string | null },
  ): void {
    const parsedState = ExternalConnectorStateSchema.parse(state);
    this.db
      .prepare(
        `UPDATE external_connectors
            SET state = ?,
                last_error = CASE WHEN ? = 1 THEN ? ELSE last_error END,
                updated_at = ?
          WHERE id = ?`,
      )
      .run(
        parsedState,
        opts && "lastError" in opts ? 1 : 0,
        opts?.lastError ?? null,
        this.now(),
        id,
      );
  }

  updateCursor(id: string, cursor: Readonly<Record<string, unknown>>): void {
    this.db
      .prepare("UPDATE external_connectors SET cursor_json = ?, updated_at = ? WHERE id = ?")
      .run(JSON.stringify(cursor), this.now(), id);
  }

  recordInbound(id: string, atIso?: string): void {
    const ts = atIso ?? new Date(this.now()).toISOString();
    this.db
      .prepare(
        "UPDATE external_connectors SET last_inbound_at = ?, last_error = NULL, updated_at = ? WHERE id = ?",
      )
      .run(ts, this.now(), id);
  }

  recordOutbound(id: string, atIso?: string): void {
    const ts = atIso ?? new Date(this.now()).toISOString();
    this.db
      .prepare("UPDATE external_connectors SET last_outbound_at = ?, updated_at = ? WHERE id = ?")
      .run(ts, this.now(), id);
  }

  deleteConnector(id: string): boolean {
    this.db.prepare("DELETE FROM bot_channel_bindings WHERE connector_id = ?").run(id);
    const res = this.db.prepare("DELETE FROM external_connectors WHERE id = ?").run(id);
    return Number(res.changes) > 0;
  }

  toPublicStatus(record: PersistedConnectorRecord): ExternalConnectorStatus {
    const countRow = this.db
      .prepare("SELECT COUNT(*) AS cnt FROM bot_channel_bindings WHERE connector_id = ?")
      .get(record.id) as { readonly cnt?: number } | undefined;
    const cfg = record.configNonsecret;
    const fingerprint =
      typeof cfg.credentialFingerprint === "string" ? cfg.credentialFingerprint : null;
    const accountLabel = typeof cfg.accountLabel === "string" ? cfg.accountLabel : null;
    const scopes = Array.isArray(cfg.scopes)
      ? cfg.scopes.filter((s): s is string => typeof s === "string")
      : [];
    return {
      id: record.id,
      kind: record.kind,
      label: record.label,
      transportMode: record.transportMode,
      state: record.state,
      hasCredentials: record.vaultRef !== null,
      credentialFingerprint: fingerprint,
      accountLabel,
      scopes,
      allowlist: record.allowlist,
      boundBotCount: Number(countRow?.cnt ?? 0),
      lastInboundAt: record.lastInboundAt,
      lastOutboundAt: record.lastOutboundAt,
      lastError: record.lastError,
      updatedAt: new Date(record.updatedAt).toISOString(),
    };
  }

  isSubscriptionLoginBot(botId: string): boolean {
    if (!hasTable(this.db, "bots") || !hasTable(this.db, "provider_bindings")) {
      return true;
    }
    const botRow = this.db.prepare("SELECT binding_id FROM bots WHERE bot_id = ?").get(botId) as
      | { readonly binding_id: string | null }
      | undefined;
    if (!botRow) {
      return true;
    }

    const bindingIdSet = new Set<string>();
    if (botRow.binding_id) {
      bindingIdSet.add(botRow.binding_id);
    }
    if (hasTable(this.db, "bot_route_steps")) {
      const stepRows = this.db
        .prepare("SELECT DISTINCT binding_id FROM bot_route_steps WHERE bot_id = ?")
        .all(botId) as unknown as Array<{ readonly binding_id: string }>;
      for (const step of stepRows) {
        if (step.binding_id) {
          bindingIdSet.add(step.binding_id);
        }
      }
    }

    const bindingIds = [...bindingIdSet];
    if (bindingIds.length === 0) {
      return true;
    }

    const hasAccountIdCol = hasColumn(this.db, "provider_bindings", "account_id");
    const hasAccountsTable = hasAccountIdCol && hasTable(this.db, "provider_accounts");
    const placeholders = bindingIds.map(() => "?").join(", ");
    const querySql = hasAccountsTable
      ? `SELECT pb.binding_id, pb.harness, pb.auth_mode AS binding_auth_mode, pb.account_id,
                pa.auth_mode AS account_auth_mode, pa.enabled AS account_enabled,
                pa.archived_at AS account_archived_at
           FROM provider_bindings pb
           LEFT JOIN provider_accounts pa ON pa.id = pb.account_id
          WHERE pb.binding_id IN (${placeholders})`
      : hasAccountIdCol
        ? `SELECT pb.binding_id, pb.harness, pb.auth_mode AS binding_auth_mode, pb.account_id,
                  NULL AS account_auth_mode, NULL AS account_enabled, NULL AS account_archived_at
             FROM provider_bindings pb
            WHERE pb.binding_id IN (${placeholders})`
        : `SELECT pb.binding_id, pb.harness, pb.auth_mode AS binding_auth_mode, NULL AS account_id,
                  NULL AS account_auth_mode, NULL AS account_enabled, NULL AS account_archived_at
             FROM provider_bindings pb
            WHERE pb.binding_id IN (${placeholders})`;

    const rows = this.db.prepare(querySql).all(...bindingIds) as unknown as Array<{
      readonly binding_id: string;
      readonly harness: string;
      readonly binding_auth_mode: string;
      readonly account_id: string | null;
      readonly account_auth_mode: string | null;
      readonly account_enabled: number | null;
      readonly account_archived_at: string | null;
    }>;

    if (rows.length !== bindingIds.length) {
      return true;
    }

    for (const row of rows) {
      if (row.binding_auth_mode !== "vault_ref" && row.binding_auth_mode !== "none") {
        return true;
      }
      if (row.account_id !== null) {
        const verifiedAccount =
          hasAccountsTable &&
          Number(row.account_enabled) === 1 &&
          row.account_archived_at === null &&
          (row.account_auth_mode === "api_key" || row.account_auth_mode === "local_none");
        if (!verifiedAccount) {
          return true;
        }
      } else if (
        row.binding_auth_mode === "none" &&
        !LOCAL_NON_SUBSCRIPTION_HARNESSES.has(row.harness)
      ) {
        return true;
      }
    }
    return false;
  }

  upsertBotBinding(input: {
    readonly botId: string;
    readonly connectorId: string;
    readonly mode: BotChannelBindingMode;
    readonly ownerOnlyChat?: boolean;
    readonly allowlist?: ChannelAllowlistRuleInput;
  }): BotChannelBinding {
    const mode = BotChannelBindingModeSchema.parse(input.mode);
    const parsedAllowlistInput =
      input.allowlist !== undefined
        ? ChannelAllowlistRuleInputSchema.parse(input.allowlist)
        : undefined;
    if (
      input.ownerOnlyChat !== undefined &&
      parsedAllowlistInput?.ownerOnlyChat !== undefined &&
      input.ownerOnlyChat !== parsedAllowlistInput.ownerOnlyChat
    ) {
      throw new ConnectorBindingPolicyError(
        400,
        "invalid_allowlist",
        "Binding ownerOnlyChat conflicts with allowlist.ownerOnlyChat",
      );
    }
    const ownerOnlyChat = input.ownerOnlyChat ?? parsedAllowlistInput?.ownerOnlyChat ?? true;
    const allowlist = ChannelAllowlistRuleSchema.parse({
      allowlistedSenders: parsedAllowlistInput?.allowlistedSenders ?? [],
      allowlistedChannels: parsedAllowlistInput?.allowlistedChannels ?? [],
      ownerOnlyChat,
    });
    if (this.isSubscriptionLoginBot(input.botId) && (!ownerOnlyChat || !allowlist.ownerOnlyChat)) {
      throw new ConnectorBindingPolicyError(
        403,
        "subscription_owner_only_required",
        `Subscription-login bot ${input.botId} requires ownerOnlyChat=true`,
      );
    }
    const nowMs = this.now();
    this.db
      .prepare(
        `INSERT INTO bot_channel_bindings (
           bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(bot_id, connector_id) DO UPDATE SET
           mode = excluded.mode,
           owner_only_chat = excluded.owner_only_chat,
           allowlist_json = excluded.allowlist_json,
           updated_at = excluded.updated_at`,
      )
      .run(
        input.botId,
        input.connectorId,
        mode,
        ownerOnlyChat ? 1 : 0,
        JSON.stringify(allowlist),
        nowMs,
        nowMs,
      );
    const list = this.listBindingsForBot(input.botId).filter(
      (b) => b.connectorId === input.connectorId,
    );
    const found = list[0];
    if (!found) {
      throw new Error(`Failed to persist bot binding ${input.botId}:${input.connectorId}`);
    }
    return found;
  }

  removeBotBinding(botId: string, connectorId: string): boolean {
    const res = this.db
      .prepare("DELETE FROM bot_channel_bindings WHERE bot_id = ? AND connector_id = ?")
      .run(botId, connectorId);
    return Number(res.changes) > 0;
  }

  listBindingsForBot(botId: string): BotChannelBinding[] {
    const rows = this.db
      .prepare(
        `SELECT b.*, c.kind, c.label
           FROM bot_channel_bindings b
           JOIN external_connectors c ON c.id = b.connector_id
          WHERE b.bot_id = ?
          ORDER BY b.updated_at DESC, b.connector_id ASC`,
      )
      .all(botId) as unknown as BindingRow[];
    return rows.map((row) => ({
      botId: row.bot_id,
      connectorId: row.connector_id,
      ...(row.kind ? { kind: ExternalConnectorKindSchema.parse(row.kind) } : {}),
      ...(row.label ? { label: row.label } : {}),
      mode: BotChannelBindingModeSchema.parse(row.mode),
      ownerOnlyChat: Number(row.owner_only_chat) === 1,
      allowlist: parseAllowlist(row.allowlist_json),
      createdAt: new Date(Number(row.created_at)).toISOString(),
      updatedAt: new Date(Number(row.updated_at)).toISOString(),
    }));
  }

  listBindingsForConnector(connectorId: string): BotChannelBinding[] {
    const rows = this.db
      .prepare(
        `SELECT b.*, c.kind, c.label
           FROM bot_channel_bindings b
           JOIN external_connectors c ON c.id = b.connector_id
          WHERE b.connector_id = ?
          ORDER BY b.updated_at DESC, b.bot_id ASC`,
      )
      .all(connectorId) as unknown as BindingRow[];
    return rows.map((row) => ({
      botId: row.bot_id,
      connectorId: row.connector_id,
      ...(row.kind ? { kind: ExternalConnectorKindSchema.parse(row.kind) } : {}),
      ...(row.label ? { label: row.label } : {}),
      mode: BotChannelBindingModeSchema.parse(row.mode),
      ownerOnlyChat: Number(row.owner_only_chat) === 1,
      allowlist: parseAllowlist(row.allowlist_json),
      createdAt: new Date(Number(row.created_at)).toISOString(),
      updatedAt: new Date(Number(row.updated_at)).toISOString(),
    }));
  }

  insertSendApprovalPreview(input: {
    readonly approvalId: string;
    readonly preview: OutboundSendPreview;
    readonly effectId?: string | null;
  }): void {
    const preview = OutboundSendPreviewSchema.parse(input.preview);
    this.db
      .prepare(
        `INSERT INTO outbound_send_approvals (
           approval_id, connector_id, kind, account_label, recipients_json,
           subject, body_preview, attachments_json, thread_id, payload_sha256,
           effect_id, status, created_at, executed_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'pending', ?, NULL)`,
      )
      .run(
        input.approvalId,
        preview.connectorId,
        preview.kind,
        preview.accountLabel,
        JSON.stringify(preview.recipientsOrTarget),
        preview.subject ?? null,
        preview.bodyPreview,
        JSON.stringify(preview.attachmentSha256s),
        preview.threadId ?? null,
        preview.payloadSha256,
        input.effectId ?? null,
        this.now(),
      );
  }

  getSendApprovalPreview(approvalId: string): {
    readonly preview: OutboundSendPreview;
    readonly status: "pending" | "executed" | "rejected" | "void";
    readonly effectId: string | null;
  } | null {
    const row = this.db
      .prepare("SELECT * FROM outbound_send_approvals WHERE approval_id = ?")
      .get(approvalId) as SendApprovalRow | undefined;
    if (!row) return null;
    const recipients = JSON.parse(row.recipients_json) as string[];
    const attachments = JSON.parse(row.attachments_json) as string[];
    const preview = OutboundSendPreviewSchema.parse({
      connectorId: row.connector_id,
      kind: row.kind,
      accountLabel: row.account_label,
      recipientsOrTarget: recipients,
      ...(row.subject !== null ? { subject: row.subject } : {}),
      bodyPreview: row.body_preview,
      attachmentCount: attachments.length,
      attachmentSha256s: attachments,
      ...(row.thread_id !== null ? { threadId: row.thread_id } : {}),
      payloadSha256: row.payload_sha256,
    });
    return {
      preview,
      status: row.status as "pending" | "executed" | "rejected" | "void",
      effectId: row.effect_id,
    };
  }

  readSendPreviewsMap(approvalIds: readonly string[]): Map<string, OutboundSendPreview> {
    const out = new Map<string, OutboundSendPreview>();
    if (approvalIds.length === 0) return out;
    const hasTable = Boolean(
      this.db
        .prepare(
          "SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'outbound_send_approvals'",
        )
        .get(),
    );
    if (!hasTable) return out;
    const placeholders = approvalIds.map(() => "?").join(", ");
    const rows = this.db
      .prepare(`SELECT * FROM outbound_send_approvals WHERE approval_id IN (${placeholders})`)
      .all(...approvalIds) as unknown as SendApprovalRow[];
    for (const row of rows) {
      try {
        const recipients = JSON.parse(row.recipients_json) as string[];
        const attachments = JSON.parse(row.attachments_json) as string[];
        const preview = OutboundSendPreviewSchema.parse({
          connectorId: row.connector_id,
          kind: row.kind,
          accountLabel: row.account_label,
          recipientsOrTarget: recipients,
          ...(row.subject !== null ? { subject: row.subject } : {}),
          bodyPreview: row.body_preview,
          attachmentCount: attachments.length,
          attachmentSha256s: attachments,
          ...(row.thread_id !== null ? { threadId: row.thread_id } : {}),
          payloadSha256: row.payload_sha256,
        });
        out.set(row.approval_id, preview);
      } catch {
        // ignore invalid row
      }
    }
    return out;
  }

  markSendApprovalStatus(
    approvalId: string,
    status: "executed" | "rejected" | "void",
    opts?: { readonly effectId?: string },
  ): void {
    this.db
      .prepare(
        `UPDATE outbound_send_approvals
            SET status = ?,
                effect_id = COALESCE(?, effect_id),
                executed_at = CASE WHEN ? = 'executed' THEN ? ELSE executed_at END
          WHERE approval_id = ?`,
      )
      .run(status, opts?.effectId ?? null, status, this.now(), approvalId);
  }
}

import { createHash } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import {
  type CalendarDraftRequest,
  CalendarDraftRequestSchema,
  type ConnectorDraftGrant,
  ConnectorDraftGrantSchema,
  type DraftFenceDecision,
  DraftFenceDecisionSchema,
  type EmailDraftRequest,
  EmailDraftRequestSchema,
  type P45ActionClass,
  type SeenThreadRecord,
  SeenThreadRecordSchema,
} from "@codeden/contracts/bots";
import { buildLocalIcsCalendarDraft, IcsCalendarValidator } from "../content/artifact-export";
import { runInP45Savepoint } from "../content/media-slot-ledger";
import { bootstrapBotSchemaIfMissing } from "../core/ddl-bootstrap";

export const MAX_EMAIL_DRAFT_ATTACHMENT_BYTES = 10 * 1024 * 1024;
export const MAX_DRAFTS_PER_RUN = 10;

const ALLOWED_DRAFT_FENCE_ACTIONS: ReadonlySet<P45ActionClass> = new Set([
  "read_remote_verified",
  "draft_local",
]);

export const DRAFT_FENCE_SCHEMA_STATEMENTS: readonly string[] = [
  `CREATE TABLE IF NOT EXISTS draft_fence_grants (
    grant_id TEXT PRIMARY KEY,
    bot_id TEXT NOT NULL,
    connector_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('email', 'calendar')),
    allowed_actions_json TEXT NOT NULL CHECK (json_valid(allowed_actions_json)),
    UNIQUE (bot_id, account_id, kind)
  );`,
  `CREATE TABLE IF NOT EXISTS draft_fence_seen_threads (
    bot_id TEXT NOT NULL,
    run_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    thread_id TEXT NOT NULL,
    original_senders_json TEXT NOT NULL CHECK (json_valid(original_senders_json)),
    observed_at INTEGER NOT NULL CHECK (observed_at >= 0),
    PRIMARY KEY (bot_id, run_id, account_id, thread_id)
  );`,
  `CREATE TABLE IF NOT EXISTS draft_fence_drafts (
    draft_id TEXT PRIMARY KEY,
    bot_id TEXT NOT NULL,
    run_id TEXT NOT NULL,
    account_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('email', 'calendar')),
    thread_id TEXT NOT NULL,
    body_sha256 TEXT NOT NULL CHECK (length(body_sha256) = 64 AND body_sha256 NOT GLOB '*[^0-9a-f]*'),
    action_class TEXT NOT NULL CHECK (action_class = 'draft_local'),
    created_at INTEGER NOT NULL CHECK (created_at >= 0),
    UNIQUE (bot_id, account_id, run_id, kind, thread_id, body_sha256)
  );`,
  `CREATE INDEX IF NOT EXISTS draft_fence_drafts_run_idx
    ON draft_fence_drafts(run_id);`,
];

const DRAFT_FENCE_TABLES = [
  "draft_fence_grants",
  "draft_fence_seen_threads",
  "draft_fence_drafts",
] as const;

export function initDraftFenceSchema(db: DatabaseSync): void {
  bootstrapBotSchemaIfMissing(db, DRAFT_FENCE_TABLES, (database) => {
    for (const stmt of DRAFT_FENCE_SCHEMA_STATEMENTS) {
      database.exec(stmt);
    }
  });
}

function sha256Hex(value: string | Buffer): string {
  return createHash("sha256").update(value).digest("hex");
}

function normalizeEmailAddress(raw: string): string {
  return raw.trim().toLowerCase();
}

function clampMessage(raw: string, maxLen = 480): string {
  const trimmed = raw.trim();
  if (trimmed.length <= maxLen) return trimmed;
  return `${trimmed.slice(0, maxLen - 3)}...`;
}

export class ReadAndDraftFence {
  private readonly db: DatabaseSync;
  private readonly nowMs: () => number;
  private readonly icsValidator = new IcsCalendarValidator();

  constructor(options: { db: DatabaseSync; nowMs?: () => number }) {
    this.db = options.db;
    this.nowMs = options.nowMs ?? (() => Date.now());
    initDraftFenceSchema(this.db);
  }

  registerAccountGrant(rawGrant: ConnectorDraftGrant): ConnectorDraftGrant {
    const grant = ConnectorDraftGrantSchema.parse(rawGrant);
    const forbidden = grant.allowedActionClasses.filter(
      (action) => !ALLOWED_DRAFT_FENCE_ACTIONS.has(action),
    );
    if (forbidden.length > 0) {
      throw new Error(
        `ReadAndDraftFence grants may only authorize read_remote_verified and draft_local; forbidden action classes: ${forbidden.join(", ")}`,
      );
    }
    return runInP45Savepoint(this.db, () => {
      this.db
        .prepare(
          `INSERT INTO draft_fence_grants (
             grant_id, bot_id, connector_id, account_id, kind, allowed_actions_json
           ) VALUES (?, ?, ?, ?, ?, ?)
           ON CONFLICT(bot_id, account_id, kind) DO UPDATE SET
             grant_id = excluded.grant_id,
             connector_id = excluded.connector_id,
             allowed_actions_json = excluded.allowed_actions_json`,
        )
        .run(
          grant.grantId,
          grant.botId,
          grant.connectorId,
          grant.accountId,
          grant.kind,
          JSON.stringify(grant.allowedActionClasses),
        );
      return grant;
    });
  }

  private getActiveGrant(
    botId: string,
    accountId: string,
    kind: "email" | "calendar",
  ): { allowedActions: Set<string> } | null {
    const row = this.db
      .prepare(
        `SELECT allowed_actions_json FROM draft_fence_grants
         WHERE bot_id = ? AND account_id = ? AND kind = ?`,
      )
      .get(botId, accountId, kind) as { allowed_actions_json: string } | undefined;
    if (!row) return null;
    const actions = JSON.parse(row.allowed_actions_json) as string[];
    return { allowedActions: new Set(actions) };
  }

  recordSeenThread(rawRecord: SeenThreadRecord): DraftFenceDecision {
    const record = SeenThreadRecordSchema.parse(rawRecord);
    return runInP45Savepoint(this.db, () => {
      const grant = this.getActiveGrant(record.botId, record.accountId, "email");
      if (!grant?.allowedActions.has("read_remote_verified")) {
        return DraftFenceDecisionSchema.parse({
          decision: "deny",
          actionClass: "read_remote_verified",
          code: "account_read_grant_missing",
          message: clampMessage(
            `Bot ${record.botId} lacks read_remote_verified grant for email account ${record.accountId}`,
          ),
        });
      }
      const normalizedSenders = [
        ...new Set(record.originalSenders.map(normalizeEmailAddress)),
      ].sort();
      const serializedSenders = JSON.stringify(normalizedSenders);

      const existing = this.db
        .prepare(
          `SELECT original_senders_json FROM draft_fence_seen_threads
           WHERE bot_id = ? AND run_id = ? AND account_id = ? AND thread_id = ?`,
        )
        .get(record.botId, record.runId, record.accountId, record.threadId) as
        | { original_senders_json: string }
        | undefined;
      if (existing) {
        if (existing.original_senders_json === serializedSenders) {
          return DraftFenceDecisionSchema.parse({
            decision: "allow",
            actionClass: "read_remote_verified",
            code: "thread_already_recorded",
            message: "Observed thread already recorded with identical originalSenders",
          });
        }
        return DraftFenceDecisionSchema.parse({
          decision: "deny",
          actionClass: "read_remote_verified",
          code: "seen_thread_senders_immutable",
          message: clampMessage(
            `Observed thread ${record.threadId} originalSenders cannot be modified after initial recording`,
          ),
        });
      }

      this.db
        .prepare(
          `INSERT INTO draft_fence_seen_threads (
             bot_id, run_id, account_id, thread_id, original_senders_json, observed_at
           ) VALUES (?, ?, ?, ?, ?, ?)`,
        )
        .run(
          record.botId,
          record.runId,
          record.accountId,
          record.threadId,
          serializedSenders,
          record.observedAt,
        );
      return DraftFenceDecisionSchema.parse({
        decision: "allow",
        actionClass: "read_remote_verified",
        code: "thread_recorded",
        message: "Observed thread recorded for read-and-draft reply validation",
      });
    });
  }

  evaluateAndRecordEmailDraft(rawRequest: EmailDraftRequest, nowMs?: number): DraftFenceDecision {
    const req = EmailDraftRequestSchema.parse(rawRequest);
    const now = nowMs ?? this.nowMs();
    return runInP45Savepoint(this.db, () => {
      const grant = this.getActiveGrant(req.botId, req.accountId, "email");
      if (!grant?.allowedActions.has("draft_local")) {
        return DraftFenceDecisionSchema.parse({
          decision: "deny",
          actionClass: "draft_local",
          code: "account_draft_grant_missing",
          message: clampMessage(
            `Bot ${req.botId} lacks draft_local grant for email account ${req.accountId}`,
          ),
        });
      }

      const seenRow = this.db
        .prepare(
          `SELECT original_senders_json FROM draft_fence_seen_threads
           WHERE bot_id = ? AND run_id = ? AND account_id = ? AND thread_id = ?`,
        )
        .get(req.botId, req.runId, req.accountId, req.threadId) as
        | { original_senders_json: string }
        | undefined;
      if (!seenRow) {
        return DraftFenceDecisionSchema.parse({
          decision: "deny",
          actionClass: "draft_local",
          code: "unseen_thread",
          message: clampMessage(
            `Thread ${req.threadId} was not observed in run ${req.runId} for account ${req.accountId}`,
          ),
        });
      }

      const allowedSenders = new Set(
        (JSON.parse(seenRow.original_senders_json) as string[]).map(normalizeEmailAddress),
      );
      const allRecipients = [...req.to, ...req.cc].map(normalizeEmailAddress);
      for (const recipient of allRecipients) {
        if (!allowedSenders.has(recipient)) {
          return DraftFenceDecisionSchema.parse({
            decision: "deny",
            actionClass: "draft_local",
            code: "recipient_not_in_original_senders",
            message: clampMessage(
              `Recipient ${recipient} is not a subset of observed thread originalSenders`,
            ),
          });
        }
      }

      const totalAttachmentBytes = req.attachments.reduce((sum, item) => sum + item.sizeBytes, 0);
      if (totalAttachmentBytes > MAX_EMAIL_DRAFT_ATTACHMENT_BYTES) {
        return DraftFenceDecisionSchema.parse({
          decision: "deny",
          actionClass: "draft_local",
          code: "attachment_size_limit_exceeded",
          message: clampMessage(
            `Total attachment bytes ${totalAttachmentBytes} exceeds ${MAX_EMAIL_DRAFT_ATTACHMENT_BYTES}`,
          ),
        });
      }

      const bodySha256 = sha256Hex(
        JSON.stringify([
          req.subject,
          req.bodyText,
          [...req.to].map(normalizeEmailAddress).sort(),
          [...req.cc].map(normalizeEmailAddress).sort(),
          req.attachments.map((a) => `${a.filename}:${a.sha256}`).sort(),
        ]),
      );

      const existingDraft = this.db
        .prepare(
          `SELECT draft_id FROM draft_fence_drafts
           WHERE bot_id = ? AND account_id = ? AND run_id = ? AND kind = 'email' AND thread_id = ? AND body_sha256 = ?`,
        )
        .get(req.botId, req.accountId, req.runId, req.threadId, bodySha256) as
        | { draft_id: string }
        | undefined;
      if (existingDraft) {
        return DraftFenceDecisionSchema.parse({
          decision: "allow",
          actionClass: "draft_local",
          code: "draft_deduplicated",
          draftId: existingDraft.draft_id,
          deduplicated: true,
          message: "Idempotent email draft retry returned existing draft without duplicate",
        });
      }

      const runDraftCount = (
        this.db
          .prepare("SELECT COUNT(*) AS cnt FROM draft_fence_drafts WHERE run_id = ?")
          .get(req.runId) as { cnt: number }
      ).cnt;
      if (runDraftCount >= MAX_DRAFTS_PER_RUN) {
        return DraftFenceDecisionSchema.parse({
          decision: "deny",
          actionClass: "draft_local",
          code: "draft_run_cap_exceeded",
          message: clampMessage(
            `Run ${req.runId} reached maximum draft cap (${MAX_DRAFTS_PER_RUN})`,
          ),
        });
      }

      const draftId = `drf_${sha256Hex(`${req.botId}:${req.accountId}:${req.runId}:email:${req.threadId}:${bodySha256}`).slice(0, 20)}`;
      this.db
        .prepare(
          `INSERT INTO draft_fence_drafts (
             draft_id, bot_id, run_id, account_id, kind, thread_id, body_sha256, action_class, created_at
           ) VALUES (?, ?, ?, ?, 'email', ?, ?, 'draft_local', ?)`,
        )
        .run(draftId, req.botId, req.runId, req.accountId, req.threadId, bodySha256, now);

      return DraftFenceDecisionSchema.parse({
        decision: "allow",
        actionClass: "draft_local",
        code: "email_draft_allowed",
        draftId,
        deduplicated: false,
        message: "Email reply draft allowed within read-and-draft fence",
      });
    });
  }

  evaluateExternalSendOrWrite(action: "send" | "write_external"): DraftFenceDecision {
    return DraftFenceDecisionSchema.parse({
      decision: "deny",
      actionClass: action,
      code: "external_send_forbidden_by_draft_fence",
      message: clampMessage(
        `ReadAndDraftFence strictly denies ${action}; only read_remote_verified and draft_local are allowed`,
      ),
    });
  }

  evaluateAndRecordCalendarDraft(
    rawRequest: CalendarDraftRequest,
    nowMs?: number,
  ): DraftFenceDecision {
    const req = CalendarDraftRequestSchema.parse(rawRequest);
    const now = nowMs ?? this.nowMs();
    return runInP45Savepoint(this.db, () => {
      const grant = this.getActiveGrant(req.botId, req.accountId, "calendar");
      if (!grant?.allowedActions.has("draft_local")) {
        return DraftFenceDecisionSchema.parse({
          decision: "deny",
          actionClass: "draft_local",
          code: "account_calendar_grant_missing",
          message: clampMessage(
            `Bot ${req.botId} lacks draft_local grant for calendar account ${req.accountId}`,
          ),
        });
      }

      if (req.attendees.length > 0) {
        return DraftFenceDecisionSchema.parse({
          decision: "deny",
          actionClass: "send",
          code: "calendar_attendee_auto_invite_forbidden",
          message: "Calendar drafts are fenced strictly to local .ics with zero ATTENDEE invites",
        });
      }

      let icsContent: string;
      try {
        icsContent = buildLocalIcsCalendarDraft({
          uid: req.uid,
          summary: req.summary,
          dtStart: req.dtStart,
          dtEnd: req.dtEnd,
          tzid: req.tzid,
          dtStampUtc: req.dtStampUtc,
          description: req.description,
        });
      } catch (err) {
        return DraftFenceDecisionSchema.parse({
          decision: "deny",
          actionClass: "draft_local",
          code: "ics_invalid_calendar_parameters",
          message: clampMessage(
            err instanceof Error ? err.message : "Invalid ICS calendar parameters",
          ),
        });
      }
      const icsBytes = Buffer.from(icsContent, "utf8");
      const bodySha256 = sha256Hex(icsBytes);
      const validation = this.icsValidator.validate({
        type: "calendar_ics",
        artifactSha256: bodySha256,
        vaultRef: `local-ics:${req.uid}`,
        bytes: icsBytes,
        spec: { sendApproved: false },
      });
      if (!validation.pass) {
        return DraftFenceDecisionSchema.parse({
          decision: "deny",
          actionClass: "draft_local",
          code: validation.findings[0]?.code ?? "ics_validation_failed",
          message: clampMessage(
            validation.findings[0]?.message ?? "Generated ICS failed RFC-5545 validation",
          ),
        });
      }

      const threadKey = `ics:${req.uid}`;
      const existingDraft = this.db
        .prepare(
          `SELECT draft_id FROM draft_fence_drafts
           WHERE bot_id = ? AND account_id = ? AND run_id = ? AND kind = 'calendar' AND thread_id = ? AND body_sha256 = ?`,
        )
        .get(req.botId, req.accountId, req.runId, threadKey, bodySha256) as
        | { draft_id: string }
        | undefined;
      if (existingDraft) {
        return DraftFenceDecisionSchema.parse({
          decision: "allow",
          actionClass: "draft_local",
          code: "calendar_draft_deduplicated",
          draftId: existingDraft.draft_id,
          deduplicated: true,
          icsContent,
          message: "Idempotent local .ics calendar draft returned existing draft",
        });
      }

      const runDraftCount = (
        this.db
          .prepare("SELECT COUNT(*) AS cnt FROM draft_fence_drafts WHERE run_id = ?")
          .get(req.runId) as { cnt: number }
      ).cnt;
      if (runDraftCount >= MAX_DRAFTS_PER_RUN) {
        return DraftFenceDecisionSchema.parse({
          decision: "deny",
          actionClass: "draft_local",
          code: "draft_run_cap_exceeded",
          message: clampMessage(
            `Run ${req.runId} reached maximum draft cap (${MAX_DRAFTS_PER_RUN})`,
          ),
        });
      }

      const draftId = `ics_${sha256Hex(`${req.botId}:${req.accountId}:${req.runId}:calendar:${threadKey}:${bodySha256}`).slice(0, 20)}`;
      this.db
        .prepare(
          `INSERT INTO draft_fence_drafts (
             draft_id, bot_id, run_id, account_id, kind, thread_id, body_sha256, action_class, created_at
           ) VALUES (?, ?, ?, ?, 'calendar', ?, ?, 'draft_local', ?)`,
        )
        .run(draftId, req.botId, req.runId, req.accountId, threadKey, bodySha256, now);

      return DraftFenceDecisionSchema.parse({
        decision: "allow",
        actionClass: "draft_local",
        code: "calendar_ics_draft_allowed",
        draftId,
        deduplicated: false,
        icsContent,
        message: "Local RFC-5545 .ics calendar draft allowed within draft_local fence",
      });
    });
  }

  countDraftsForRun(runId: string): number {
    const row = this.db
      .prepare("SELECT COUNT(*) AS cnt FROM draft_fence_drafts WHERE run_id = ?")
      .get(runId) as { cnt: number };
    return Number(row.cnt);
  }
}

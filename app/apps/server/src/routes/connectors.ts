import type { DatabaseSync } from "node:sqlite";
import {
  BotChannelBindingModeSchema,
  ChannelAllowlistRuleInputSchema,
  ChannelAllowlistRuleSchema,
  ConnectorTransportModeSchema,
  ExternalConnectorKindSchema,
  OutboundSendPreviewInputSchema,
} from "@codeden/contracts";
import { type Context, Hono } from "hono";
import { z } from "zod";
import { ReadAndDraftFence } from "../bots/draft-fence/read-and-draft-fence";
import { ConnectorBindingPolicyError, ConnectorStore } from "../channels/connector-store";
import type { ConnectorSupervisor } from "../channels/connector-supervisor";
import {
  computeCredentialFingerprint,
  MessengerAdapterError,
  type MessengerHttpTransport,
  type OutboundDeliveryResult,
} from "../channels/connector-types";
import { DiscordChannelAdapter } from "../channels/discord-adapter";
import { ConnectorRuntimeGate, ConnectorRuntimeGateError } from "../channels/runtime-gate";
import { SlackChannelAdapter } from "../channels/slack-adapter";
import { TelegramChannelAdapter } from "../channels/telegram-adapter";
import { WhatsAppChannelAdapter } from "../channels/whatsapp-adapter";
import {
  GMAIL_READ_DRAFT_SCOPES,
  GmailConnector,
  GmailConnectorError,
} from "../connectors/gmail-connector";
import { ImapSmtpConnector, ImapSmtpConnectorError } from "../connectors/imap-smtp-connector";
import {
  ConnectorOAuthFlowManager,
  defaultOAuthConnectorLabel,
  listConfiguredOAuthProviders,
  OAuthFlowError,
  type OAuthProviderKind,
  resolveEffectiveOAuthCredentials,
} from "../connectors/oauth-flow";
import { OutboundSendGate, OutboundSendGateError } from "../connectors/outbound-send-gate";
import {
  SocialConnector,
  SocialConnectorError,
  type SocialPlatformKind,
} from "../connectors/social-connectors";
import { isRemoteRequest } from "../security";
import type { ConnectorSecretVault } from "../security/connector-vault";
import { badRequest, notFound, ServiceError } from "../services/errors";
import { jsonBody } from "./validate";

export interface ConnectorsRoutesDeps {
  readonly db: DatabaseSync;
  readonly vault: ConnectorSecretVault;
  readonly store?: ConnectorStore;
  readonly runtimeGate?: ConnectorRuntimeGate;
  readonly supervisor?: ConnectorSupervisor;
  readonly oauthManager?: ConnectorOAuthFlowManager;
  readonly transport?: MessengerHttpTransport;
  readonly allowLoopbackForTests?: boolean;
  readonly env?: Record<string, string | undefined>;
  readonly log?: (message: string) => void;
}

const UpsertConnectorBodySchema = z
  .object({
    id: z
      .string()
      .min(1)
      .max(128)
      .regex(/^[a-zA-Z0-9._:-]{1,128}$/),
    kind: ExternalConnectorKindSchema,
    label: z.string().min(1).max(128),
    transportMode: ConnectorTransportModeSchema,
    accountLabel: z.string().max(256).optional(),
    scopes: z.array(z.string().max(160)).max(32).optional(),
    apiBaseUrl: z.string().url().optional(),
    allowlist: ChannelAllowlistRuleSchema.optional(),
    secrets: z.record(z.string(), z.unknown()).optional(),
  })
  .strict();

const OAuthStartBodySchema = z
  .object({
    kind: z.enum(["gmail", "x", "threads", "linkedin"]),
    label: z.string().min(1).max(128).optional(),
    clientId: z.string().min(4).max(256).optional(),
    clientSecret: z.string().min(1).max(256).optional(),
    mode: z.enum(["loopback", "paste_code"]).default("loopback"),
    includeSendScope: z.boolean().optional(),
    scopes: z.array(z.string().max(160)).max(32).optional(),
    authorizeUrl: z.string().url().optional(),
    tokenUrl: z.string().url().optional(),
    redirectUri: z.string().url().optional(),
  })
  .strict();

const OAuthCompleteBodySchema = z
  .object({
    state: z.string().min(8).max(256),
    code: z.string().min(1).max(1024).optional(),
    redirectUrl: z.string().url().optional(),
    accountLabel: z.string().max(256).optional(),
  })
  .strict();

const UpsertBotBindingBodySchema = z
  .object({
    mode: BotChannelBindingModeSchema,
    ownerOnlyChat: z.boolean().optional(),
    allowlist: ChannelAllowlistRuleInputSchema.optional(),
  })
  .strict();

const SendRequestBodySchema = z
  .object({
    botId: z.string().min(1).max(128),
    runId: z.string().min(1).max(128),
    actionId: z.string().min(1).max(128).default("send_message"),
    actionClass: z.enum(["send", "write_external"]).optional(),
    tainted: z.boolean().optional(),
    preview: OutboundSendPreviewInputSchema,
  })
  .strict();

const SendExecuteBodySchema = z
  .object({
    approvalId: z.string().min(1).max(128),
    botId: z.string().min(1).max(128),
    runId: z.string().min(1).max(128),
    actionId: z.string().min(1).max(128).optional(),
    actionClass: z.enum(["send", "write_external"]).optional(),
    policyEpoch: z.number().int().positive(),
    preview: OutboundSendPreviewInputSchema,
  })
  .strict();

function assertLocalHuman(c: Context, message: string): void {
  if (isRemoteRequest(c) || c.req.header("x-studio-actor-kind")?.trim().toLowerCase() === "bot") {
    throw new ServiceError(403, "local_confirmation_required", message);
  }
}

function summarizeFingerprint(secrets: Record<string, unknown> | undefined): string | null {
  if (!secrets) return null;
  for (const key of ["botToken", "accessToken", "password", "appToken"]) {
    const val = secrets[key];
    if (typeof val === "string" && val.length >= 6) {
      return computeCredentialFingerprint(val);
    }
  }
  return computeCredentialFingerprint(JSON.stringify(secrets));
}

function listMcpConnectorSummaries(db: DatabaseSync): Array<{
  readonly botId: string;
  readonly connectorId: string;
  readonly verifiedReadOnly: boolean;
  readonly hasVaultRef: boolean;
}> {
  const hasTable = Boolean(
    db
      .prepare(
        "SELECT 1 AS hit FROM sqlite_master WHERE type = 'table' AND name = 'bot_connections'",
      )
      .get(),
  );
  if (!hasTable) return [];
  const rows = db
    .prepare(
      "SELECT bot_id, connector_id, verified_read_only, vault_ref FROM bot_connections ORDER BY connector_id ASC",
    )
    .all() as unknown as Array<{
    readonly bot_id: string;
    readonly connector_id: string;
    readonly verified_read_only: number;
    readonly vault_ref: string | null;
  }>;
  return rows.map((row) => ({
    botId: row.bot_id,
    connectorId: row.connector_id,
    verifiedReadOnly: Number(row.verified_read_only) === 1,
    hasVaultRef: Boolean(row.vault_ref),
  }));
}

export function createConnectorsRoutes(deps: ConnectorsRoutesDeps) {
  const env = deps.env ?? process.env;
  const store = deps.store ?? new ConnectorStore(deps.db);
  const runtimeGate = deps.runtimeGate ?? new ConnectorRuntimeGate({ db: deps.db });
  const oauthManager =
    deps.oauthManager ?? new ConnectorOAuthFlowManager({ transport: deps.transport });
  const sendGate = new OutboundSendGate({
    db: deps.db,
    runtimeGate,
    connectorStore: store,
  });
  const draftFence = new ReadAndDraftFence({ db: deps.db });

  return new Hono()
    .onError((error, c) => {
      if (error instanceof ConnectorRuntimeGateError) {
        return c.json({ error: { code: error.code, message: error.message } }, error.status);
      }
      if (
        error instanceof ConnectorBindingPolicyError ||
        error instanceof OutboundSendGateError ||
        error instanceof OAuthFlowError ||
        error instanceof GmailConnectorError ||
        error instanceof ImapSmtpConnectorError ||
        error instanceof SocialConnectorError ||
        error instanceof MessengerAdapterError
      ) {
        return c.json({ error: { code: error.code, message: error.message } }, error.status);
      }
      if (error instanceof ServiceError) {
        return c.json({ error: { code: error.code, message: error.message } }, error.status as 400);
      }
      throw error;
    })
    .get("/", (c) => {
      assertLocalHuman(c, "Viewing unified connectors requires a local human session");
      const connectors = store.listConnectors().map((rec) => store.toPublicStatus(rec));
      return c.json({
        connectors,
        gate: runtimeGate.getState(),
        mcpConnectors: listMcpConnectorSummaries(deps.db),
        oauthConfiguredProviders: listConfiguredOAuthProviders(env),
      });
    })
    .post("/", jsonBody(UpsertConnectorBodySchema), async (c) => {
      assertLocalHuman(c, "Configuring a connector requires a local human session");
      const body = c.req.valid("json");
      let vaultRef: string | null = store.getConnector(body.id)?.vaultRef ?? null;
      let fingerprint =
        (store.getConnector(body.id)?.configNonsecret.credentialFingerprint as
          | string
          | undefined) ?? null;

      if (body.secrets && Object.keys(body.secrets).length > 0) {
        const sealed = await deps.vault.putJson(body.id, body.secrets);
        vaultRef = sealed.vaultRef;
        fingerprint = summarizeFingerprint(body.secrets) ?? sealed.fingerprint;
      }

      const record = store.upsertConnector({
        id: body.id,
        kind: body.kind,
        label: body.label,
        transportMode: body.transportMode,
        state: runtimeGate.isBlocked() ? "paused" : vaultRef ? "connected" : "disconnected",
        vaultRef,
        configNonsecret: {
          ...(body.apiBaseUrl ? { apiBaseUrl: body.apiBaseUrl } : {}),
          ...(body.accountLabel ? { accountLabel: body.accountLabel } : {}),
          ...(body.scopes ? { scopes: body.scopes } : {}),
          ...(fingerprint ? { credentialFingerprint: fingerprint } : {}),
        },
        allowlist: body.allowlist,
      });

      if (deps.supervisor) {
        await deps.supervisor.reconcile();
      }
      deps.log?.(`connectors: configured ${record.id} (${record.kind}/${record.transportMode})`);
      return c.json({ connector: store.toPublicStatus(record) }, 201);
    })
    .delete("/:id", async (c) => {
      assertLocalHuman(c, "Deleting a connector requires a local human session");
      const id = c.req.param("id");
      const existing = store.getConnector(id);
      if (!existing) {
        throw notFound(`Connector not found: ${id}`, "connector_not_found");
      }
      deps.supervisor?.stopRunner(id);
      if (existing.vaultRef) {
        await deps.vault.delete(existing.vaultRef);
      }
      store.deleteConnector(id);
      return c.json({ ok: true as const });
    })
    .post("/:id/test", async (c) => {
      assertLocalHuman(c, "Testing a connector requires a local human session");
      const id = c.req.param("id");
      const record = store.getConnector(id);
      if (!record?.vaultRef) {
        throw notFound(`Configured connector not found: ${id}`, "connector_not_found");
      }
      const secrets = await deps.vault.getJson<Record<string, unknown>>(record.vaultRef);
      if (!secrets) {
        throw notFound("Connector vault secret missing", "connector_secret_missing");
      }
      const apiBaseUrl =
        typeof record.configNonsecret.apiBaseUrl === "string"
          ? record.configNonsecret.apiBaseUrl
          : undefined;

      let result: {
        readonly ok: boolean;
        readonly accountLabel: string | null;
        readonly error?: string;
      };
      if (record.kind === "slack") {
        const adapter = new SlackChannelAdapter({
          botToken: String(secrets.botToken ?? ""),
          appToken: typeof secrets.appToken === "string" ? secrets.appToken : undefined,
          signingSecret:
            typeof secrets.signingSecret === "string" ? secrets.signingSecret : undefined,
          mode: record.transportMode === "socket" ? "socket" : "webhook",
          apiBaseUrl,
          transport: deps.transport,
        });
        result = await adapter.testConnection();
      } else if (record.kind === "telegram") {
        const adapter = new TelegramChannelAdapter({
          botToken: String(secrets.botToken ?? ""),
          webhookSecretToken:
            typeof secrets.webhookSecretToken === "string" ? secrets.webhookSecretToken : undefined,
          mode: record.transportMode === "polling" ? "polling" : "webhook",
          apiBaseUrl,
          transport: deps.transport,
        });
        result = await adapter.testConnection();
      } else if (record.kind === "discord") {
        const adapter = new DiscordChannelAdapter({
          botToken: String(secrets.botToken ?? ""),
          publicKeyHex: typeof secrets.publicKeyHex === "string" ? secrets.publicKeyHex : undefined,
          mode: record.transportMode === "socket" ? "socket" : "webhook",
          apiBaseUrl,
          transport: deps.transport,
        });
        result = await adapter.testConnection();
      } else if (record.kind === "whatsapp") {
        const adapter = new WhatsAppChannelAdapter({
          accessToken: String(secrets.accessToken ?? ""),
          phoneNumberId: String(secrets.phoneNumberId ?? ""),
          appSecret: String(secrets.appSecret ?? ""),
          apiBaseUrl,
          transport: deps.transport,
        });
        result = { ok: adapter.getPublicStatus().hasCredentials, accountLabel: "WhatsApp Cloud" };
      } else if (record.kind === "gmail") {
        const gmail = new GmailConnector({
          connectorId: record.id,
          accountEmail: String(record.configNonsecret.accountLabel ?? "me"),
          accessToken: String(secrets.accessToken ?? ""),
          apiBaseUrl,
          transport: deps.transport,
        });
        result = await gmail.testConnection();
      } else if (record.kind === "imap_smtp") {
        const imap = new ImapSmtpConnector({
          connectorId: record.id,
          email: String(record.configNonsecret.accountLabel ?? secrets.username ?? ""),
          username: String(secrets.username ?? ""),
          password: String(secrets.password ?? ""),
          imapHost: String(secrets.imapHost ?? record.configNonsecret.imapHost ?? ""),
          imapPort: Number(secrets.imapPort ?? record.configNonsecret.imapPort ?? 993),
          smtpHost: String(secrets.smtpHost ?? record.configNonsecret.smtpHost ?? ""),
          smtpPort: Number(secrets.smtpPort ?? record.configNonsecret.smtpPort ?? 465),
          allowLoopbackForTests: deps.allowLoopbackForTests,
          rejectUnauthorized: !deps.allowLoopbackForTests,
        });
        result = await imap.testConnection();
      } else {
        const social = new SocialConnector({
          connectorId: record.id,
          kind: record.kind as SocialPlatformKind,
          accountLabel: String(record.configNonsecret.accountLabel ?? record.label),
          accessToken: String(secrets.accessToken ?? ""),
          apiBaseUrl,
          transport: deps.transport,
        });
        result = await social.testConnection();
      }

      if (result.ok) {
        store.upsertConnector({
          id: record.id,
          kind: record.kind,
          label: record.label,
          transportMode: record.transportMode,
          state: runtimeGate.isBlocked() ? "paused" : "connected",
          vaultRef: record.vaultRef,
          configNonsecret: {
            ...record.configNonsecret,
            ...(result.accountLabel ? { accountLabel: result.accountLabel } : {}),
          },
          allowlist: record.allowlist,
          lastError: null,
        });
      } else {
        store.updateState(record.id, "error", { lastError: result.error ?? "test_failed" });
      }
      return c.json({
        ok: result.ok,
        accountLabel: result.accountLabel,
        error: result.error ?? null,
      });
    })
    .post("/:id/oauth/start", jsonBody(OAuthStartBodySchema), async (c) => {
      assertLocalHuman(c, "Starting OAuth flow requires a local human session");
      runtimeGate.assertAllowed("start connector OAuth flow");
      const id = c.req.param("id");
      const body = c.req.valid("json");
      const existing = store.getConnector(id);
      const kind = body.kind as OAuthProviderKind;
      const transportMode = kind === "gmail" ? "oauth_polling" : "oauth_rest";
      const effectiveLabel =
        body.label?.trim() || existing?.label || defaultOAuthConnectorLabel(kind);
      const creds = resolveEffectiveOAuthCredentials(
        kind,
        { clientId: body.clientId, clientSecret: body.clientSecret },
        env,
      );

      const started = await oauthManager.startPkceFlow({
        connectorId: id,
        kind,
        clientId: creds.clientId,
        clientSecret: creds.clientSecret,
        mode: body.mode,
        includeSendScope: body.includeSendScope,
        scopes: body.scopes,
        authorizeUrl: body.authorizeUrl,
        tokenUrl: body.tokenUrl,
        redirectUri: body.redirectUri,
        onLoopbackCompleted: async (cbRes) => {
          if (!cbRes.ok || !cbRes.tokens) {
            store.updateState(id, "error", { lastError: cbRes.error ?? "oauth_failed" });
            return;
          }
          const latest = store.getConnector(id);
          const sealed = await deps.vault.putJson(id, {
            clientId: creds.clientId,
            ...(creds.clientSecret ? { clientSecret: creds.clientSecret } : {}),
            ...cbRes.tokens,
          });
          store.upsertConnector({
            id,
            kind,
            label: body.label?.trim() || latest?.label || defaultOAuthConnectorLabel(kind),
            transportMode,
            state: runtimeGate.isBlocked() ? "paused" : "connected",
            vaultRef: sealed.vaultRef,
            configNonsecret: {
              ...(latest?.configNonsecret ?? {}),
              scopes: cbRes.tokens.scopes,
              credentialFingerprint: computeCredentialFingerprint(cbRes.tokens.accessToken),
            },
            allowlist: latest?.allowlist,
            lastError: null,
          });
          if (deps.supervisor) {
            await deps.supervisor.reconcile();
          }
          deps.log?.(`connectors: oauth loopback connected ${id} (${kind})`);
        },
      });

      if (!existing) {
        store.upsertConnector({
          id,
          kind,
          label: effectiveLabel,
          transportMode,
          state: "disconnected",
          vaultRef: null,
          configNonsecret: { scopes: started.scopes },
        });
      }

      return c.json(started, 201);
    })
    .post("/:id/oauth/complete", jsonBody(OAuthCompleteBodySchema), async (c) => {
      assertLocalHuman(c, "Completing OAuth flow requires a local human session");
      const id = c.req.param("id");
      const body = c.req.valid("json");
      const { session, tokens } = await oauthManager.completeFlow({
        state: body.state,
        code: body.code,
        redirectUrl: body.redirectUrl,
      });
      if (session.connectorId !== id) {
        throw badRequest(
          "OAuth state does not belong to this connector",
          "oauth_connector_mismatch",
        );
      }
      const existing = store.getConnector(id);
      const sealed = await deps.vault.putJson(id, {
        clientId: session.clientId,
        ...(session.clientSecret ? { clientSecret: session.clientSecret } : {}),
        ...tokens,
      });
      const updated = store.upsertConnector({
        id,
        kind: session.kind,
        label: existing?.label ?? defaultOAuthConnectorLabel(session.kind),
        transportMode: session.kind === "gmail" ? "oauth_polling" : "oauth_rest",
        state: runtimeGate.isBlocked() ? "paused" : "connected",
        vaultRef: sealed.vaultRef,
        configNonsecret: {
          ...(existing?.configNonsecret ?? {}),
          ...(body.accountLabel ? { accountLabel: body.accountLabel } : {}),
          scopes: tokens.scopes,
          credentialFingerprint: computeCredentialFingerprint(tokens.accessToken),
        },
        allowlist: existing?.allowlist,
        lastError: null,
      });
      return c.json({ connector: store.toPublicStatus(updated) });
    })
    .post("/:id/sync", async (c) => {
      assertLocalHuman(c, "Syncing a connector requires a local human session");
      runtimeGate.assertAllowed("sync connector");
      const id = c.req.param("id");
      const record = store.getConnector(id);
      if (!record?.vaultRef) {
        throw notFound(`Configured connector not found: ${id}`, "connector_not_found");
      }
      const secrets = await deps.vault.getJson<Record<string, unknown>>(record.vaultRef);
      if (!secrets) {
        throw notFound("Connector vault secret missing", "connector_secret_missing");
      }

      if (record.kind === "gmail") {
        const gmail = new GmailConnector({
          connectorId: record.id,
          accountEmail: String(record.configNonsecret.accountLabel ?? "owner@example.com"),
          accessToken: String(secrets.accessToken ?? ""),
          scopes: Array.isArray(record.configNonsecret.scopes)
            ? (record.configNonsecret.scopes as string[])
            : GMAIL_READ_DRAFT_SCOPES,
          apiBaseUrl:
            typeof record.configNonsecret.apiBaseUrl === "string"
              ? record.configNonsecret.apiBaseUrl
              : undefined,
          startHistoryId:
            typeof record.cursor.historyId === "string" ? record.cursor.historyId : undefined,
          transport: deps.transport,
          runtimeGate,
          draftFence,
        });
        const sync = await gmail.syncOnce();
        if (sync.nextHistoryId) {
          store.updateCursor(record.id, { ...record.cursor, historyId: sync.nextHistoryId });
        }
        store.recordInbound(record.id);
        return c.json({
          ok: true as const,
          fetchedCount: sync.messages.length,
          rejectedCount: sync.rejectedCount,
          nextHistoryId: sync.nextHistoryId,
          messages: sync.messages.map((m) => ({
            messageId: m.trigger.messageId,
            from: m.trigger.from,
            subject: m.trigger.subject,
            taint: m.trigger.taint,
            authorityCeiling: m.trigger.authorityCeiling,
            threadId: m.threadId,
          })),
        });
      }

      if (record.kind === "imap_smtp") {
        const imap = new ImapSmtpConnector(
          {
            connectorId: record.id,
            email: String(record.configNonsecret.accountLabel ?? secrets.username ?? ""),
            username: String(secrets.username ?? ""),
            password: String(secrets.password ?? ""),
            imapHost: String(secrets.imapHost ?? record.configNonsecret.imapHost ?? ""),
            imapPort: Number(secrets.imapPort ?? record.configNonsecret.imapPort ?? 993),
            smtpHost: String(secrets.smtpHost ?? record.configNonsecret.smtpHost ?? ""),
            smtpPort: Number(secrets.smtpPort ?? record.configNonsecret.smtpPort ?? 465),
            allowLoopbackForTests: deps.allowLoopbackForTests,
            rejectUnauthorized: !deps.allowLoopbackForTests,
            runtimeGate,
          },
          {
            uidValidity:
              typeof record.cursor.uidValidity === "number" ? record.cursor.uidValidity : undefined,
            nextUid: typeof record.cursor.nextUid === "number" ? record.cursor.nextUid : undefined,
          },
        );
        const sync = await imap.syncOnce();
        store.updateCursor(record.id, {
          ...record.cursor,
          uidValidity: sync.uidValidity,
          nextUid: sync.nextUid,
        });
        store.recordInbound(record.id);
        return c.json({
          ok: true as const,
          fetchedCount: sync.messages.length,
          rejectedCount: sync.rejectedCount,
          nextUid: sync.nextUid,
          messages: sync.messages.map((m) => ({
            uid: m.uid,
            messageId: m.trigger.messageId,
            from: m.trigger.from,
            subject: m.trigger.subject,
            taint: m.trigger.taint,
            authorityCeiling: m.trigger.authorityCeiling,
          })),
        });
      }

      throw badRequest(
        `Sync is not supported for connector kind ${record.kind}`,
        "sync_unsupported",
      );
    })
    .post("/:id/send-request", jsonBody(SendRequestBodySchema), (c) => {
      assertLocalHuman(c, "Requesting outbound send approval requires a local human session");
      const id = c.req.param("id");
      const body = c.req.valid("json");
      if (body.preview.connectorId !== id) {
        throw badRequest("preview.connectorId must match route :id", "connector_id_mismatch");
      }
      const requested = sendGate.requestApproval({
        botId: body.botId,
        runId: body.runId,
        actionId: body.actionId,
        actionClass: body.actionClass,
        tainted: body.tainted,
        preview: body.preview,
      });
      return c.json(requested, 201);
    })
    .post("/:id/send-execute", jsonBody(SendExecuteBodySchema), async (c) => {
      assertLocalHuman(c, "Executing outbound send requires a local human session");
      const id = c.req.param("id");
      const body = c.req.valid("json");
      if (body.preview.connectorId !== id) {
        throw badRequest("preview.connectorId must match route :id", "connector_id_mismatch");
      }
      const record = store.getConnector(id);
      if (!record?.vaultRef) {
        throw notFound(`Configured connector not found: ${id}`, "connector_not_found");
      }
      const secrets = await deps.vault.getJson<Record<string, unknown>>(record.vaultRef);
      if (!secrets) {
        throw notFound("Connector vault secret missing", "connector_secret_missing");
      }
      const apiBaseUrl =
        typeof record.configNonsecret.apiBaseUrl === "string"
          ? record.configNonsecret.apiBaseUrl
          : undefined;

      if (record.kind === "gmail") {
        const gmail = new GmailConnector({
          connectorId: record.id,
          accountEmail: String(record.configNonsecret.accountLabel ?? "owner@example.com"),
          accessToken: String(secrets.accessToken ?? ""),
          scopes: Array.isArray(record.configNonsecret.scopes)
            ? (record.configNonsecret.scopes as string[])
            : GMAIL_READ_DRAFT_SCOPES,
          apiBaseUrl,
          transport: deps.transport,
          runtimeGate,
          sendGate,
        });
        const sent = await gmail.sendApprovedEmail({
          approvalId: body.approvalId,
          botId: body.botId,
          runId: body.runId,
          actionId: body.actionId,
          policyEpoch: body.policyEpoch,
          preview: body.preview,
        });
        return c.json({ ok: true as const, ...sent });
      }

      if (record.kind === "imap_smtp") {
        const smtp = new ImapSmtpConnector({
          connectorId: record.id,
          email: String(record.configNonsecret.accountLabel ?? secrets.username ?? ""),
          username: String(secrets.username ?? ""),
          password: String(secrets.password ?? ""),
          imapHost: String(secrets.imapHost ?? record.configNonsecret.imapHost ?? ""),
          imapPort: Number(secrets.imapPort ?? record.configNonsecret.imapPort ?? 993),
          smtpHost: String(secrets.smtpHost ?? record.configNonsecret.smtpHost ?? ""),
          smtpPort: Number(secrets.smtpPort ?? record.configNonsecret.smtpPort ?? 465),
          allowLoopbackForTests: deps.allowLoopbackForTests,
          rejectUnauthorized: !deps.allowLoopbackForTests,
          runtimeGate,
          sendGate,
        });
        const sent = await smtp.sendApprovedEmail({
          approvalId: body.approvalId,
          botId: body.botId,
          runId: body.runId,
          actionId: body.actionId,
          policyEpoch: body.policyEpoch,
          preview: body.preview,
        });
        return c.json({ ok: true as const, ...sent });
      }

      if (record.kind === "x" || record.kind === "threads" || record.kind === "linkedin") {
        const social = new SocialConnector({
          connectorId: record.id,
          kind: record.kind,
          accountLabel: String(record.configNonsecret.accountLabel ?? record.label),
          accessToken: String(secrets.accessToken ?? ""),
          authorUrn: typeof secrets.authorUrn === "string" ? secrets.authorUrn : undefined,
          apiBaseUrl,
          transport: deps.transport,
          runtimeGate,
          sendGate,
        });
        const published = await social.publishApprovedPost({
          approvalId: body.approvalId,
          botId: body.botId,
          runId: body.runId,
          actionId: body.actionId,
          policyEpoch: body.policyEpoch,
          preview: body.preview,
        });
        return c.json({ ok: true as const, ...published });
      }

      const messengerSend = await sendGate.executeApprovedSend(
        {
          approvalId: body.approvalId,
          botId: body.botId,
          runId: body.runId,
          actionId: body.actionId,
          actionClass: body.actionClass ?? "send",
          policyEpoch: body.policyEpoch,
          preview: body.preview,
        },
        async (preview) => {
          const channelId = preview.recipientsOrTarget[0] ?? "";
          let adapterRes: OutboundDeliveryResult;
          if (record.kind === "slack") {
            adapterRes = await new SlackChannelAdapter({
              botToken: String(secrets.botToken ?? ""),
              appToken: typeof secrets.appToken === "string" ? secrets.appToken : undefined,
              signingSecret:
                typeof secrets.signingSecret === "string" ? secrets.signingSecret : undefined,
              mode: record.transportMode === "socket" ? "socket" : "webhook",
              apiBaseUrl,
              transport: deps.transport,
            }).sendMessage({ channelId, text: preview.bodyPreview, threadId: preview.threadId });
          } else if (record.kind === "telegram") {
            adapterRes = await new TelegramChannelAdapter({
              botToken: String(secrets.botToken ?? ""),
              webhookSecretToken:
                typeof secrets.webhookSecretToken === "string"
                  ? secrets.webhookSecretToken
                  : undefined,
              mode: record.transportMode === "polling" ? "polling" : "webhook",
              apiBaseUrl,
              transport: deps.transport,
            }).sendMessage({ channelId, text: preview.bodyPreview, threadId: preview.threadId });
          } else if (record.kind === "discord") {
            adapterRes = await new DiscordChannelAdapter({
              botToken: String(secrets.botToken ?? ""),
              publicKeyHex:
                typeof secrets.publicKeyHex === "string" ? secrets.publicKeyHex : undefined,
              mode: record.transportMode === "socket" ? "socket" : "webhook",
              apiBaseUrl,
              transport: deps.transport,
            }).sendMessage({ channelId, text: preview.bodyPreview, threadId: preview.threadId });
          } else {
            adapterRes = await new WhatsAppChannelAdapter({
              accessToken: String(secrets.accessToken ?? ""),
              phoneNumberId: String(secrets.phoneNumberId ?? ""),
              appSecret: String(secrets.appSecret ?? ""),
              apiBaseUrl,
              transport: deps.transport,
            }).sendMessage({ channelId, text: preview.bodyPreview, threadId: preview.threadId });
          }
          if (!adapterRes.ok) {
            throw new MessengerAdapterError(
              502,
              adapterRes.errorCode ?? "messenger_send_failed",
              adapterRes.errorMessage ?? "Messenger delivery failed",
            );
          }
          return { externalId: adapterRes.externalMessageId };
        },
      );
      return c.json({ ...messengerSend });
    })
    .get("/bots/:botId/bindings", (c) => {
      assertLocalHuman(c, "Viewing bot channel bindings requires a local human session");
      const botId = c.req.param("botId");
      return c.json({ bindings: store.listBindingsForBot(botId) });
    })
    .put("/bots/:botId/bindings/:connectorId", jsonBody(UpsertBotBindingBodySchema), (c) => {
      assertLocalHuman(c, "Updating bot channel bindings requires a local human session");
      const botId = c.req.param("botId");
      const connectorId = c.req.param("connectorId");
      const connector = store.getConnector(connectorId);
      if (!connector) {
        throw notFound(`Connector not found: ${connectorId}`, "connector_not_found");
      }
      const body = c.req.valid("json");
      const binding = store.upsertBotBinding({
        botId,
        connectorId,
        mode: body.mode,
        ownerOnlyChat: body.ownerOnlyChat,
        allowlist: body.allowlist,
      });
      return c.json({ binding });
    })
    .delete("/bots/:botId/bindings/:connectorId", (c) => {
      assertLocalHuman(c, "Removing bot channel binding requires a local human session");
      const botId = c.req.param("botId");
      const connectorId = c.req.param("connectorId");
      const removed = store.removeBotBinding(botId, connectorId);
      if (!removed) {
        throw notFound("Bot channel binding not found", "binding_not_found");
      }
      return c.json({ ok: true as const });
    });
}

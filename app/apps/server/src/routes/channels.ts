import { randomBytes, randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";
import { afActionKey } from "@codeden/contracts";
import { type Context, Hono } from "hono";
import { z } from "zod";
import type { ProjectionDb } from "../af/projection-db";
import { type AfInvokeFn, extractRunActions, resolveActionCall } from "../af/routes-table";
import type { AfdeskFlags } from "../afdesk-flags";
import { parseChannelCommand, tagInboundChannelMessage } from "../channels/command-gate";
import {
  ConfigureDiscordSchema,
  ConfigureSlackSchema,
  ConfigureTelegramSchema,
  ConfigureWhatsAppSchema,
  type ConnectorConfigByProvider,
  MessengerConnectorRegistry,
} from "../channels/connector-registry";
import type { ConnectorStore } from "../channels/connector-store";
import type { ConnectorSupervisor } from "../channels/connector-supervisor";
import {
  buildActionTicketCard,
  computeCredentialFingerprint,
  MessengerAdapterError,
  type MessengerProvider,
  MessengerProviderSchema,
  type OutboundChannelCard,
} from "../channels/connector-types";
import {
  type ChannelBoardCardView,
  type ChannelControlBridge,
  ChannelGateway,
} from "../channels/gateway";
import {
  getInboundEmailTriggerSummary,
  InboundEmailPayloadSchema,
  InboundEmailTriggerError,
  normalizeInboundEmailTrigger,
} from "../channels/inbound-email-trigger";
import {
  ChannelGatewayError,
  type ChannelPairingStore,
  ChannelProviderSchema,
  ChannelScopeSchema,
  type PairingCodeDeliverySink,
  toPublicPairedRecord,
} from "../channels/pairing-store";
import { ConnectorRuntimeGate, ConnectorRuntimeGateError } from "../channels/runtime-gate";
import {
  getDefaultWebhookIngressPublicStatus,
  type SignedWebhookIngress,
  WebhookIngressError,
  WebhookProviderSchema,
} from "../channels/webhook-ingress";
import { WhatsAppChannelAdapter } from "../channels/whatsapp-adapter";
import { isRemoteRequest } from "../security";
import type { ConnectorSecretVault } from "../security/connector-vault";
import { assertNoPlaintextSecrets } from "../security/secret-ingress-guard";
import { badRequest, conflict, notFound, ServiceError } from "../services/errors";
import { jsonBody } from "./validate";

export interface ChannelRoutesDeps {
  readonly pairingStore: ChannelPairingStore;
  readonly gateway?: ChannelGateway;
  readonly connectorRegistry?: MessengerConnectorRegistry;
  readonly connectorStore?: ConnectorStore;
  readonly connectorVault?: ConnectorSecretVault;
  readonly connectorSupervisor?: ConnectorSupervisor;
  readonly runtimeGate?: ConnectorRuntimeGate;
  readonly webhookIngress?: SignedWebhookIngress;
  readonly db?: DatabaseSync;
  readonly ticketSigningKey?: Buffer | string;
  readonly flags: Readonly<AfdeskFlags>;
  readonly getProjectionDb: () => ProjectionDb | null | undefined;
  readonly resolveProjectPath: (projectId: string) => Promise<string | undefined>;
  readonly af: AfInvokeFn;
  readonly deliverPairingCode?: PairingCodeDeliverySink;
  readonly log?: (message: string) => void;
}

const InboundPayloadSchema = z
  .object({
    provider: ChannelProviderSchema,
    channelId: z.string().min(1).max(160),
    senderId: z.string().min(1).max(160),
    messageId: z.string().min(1).max(160),
    text: z.string().max(16_384),
    receivedAt: z.string().optional(),
  })
  .strict();

const RequestPairingBody = z
  .object({
    provider: ChannelProviderSchema,
    senderId: z.string().min(1).max(160),
    displayName: z.string().min(1).max(128),
    requestedScopes: z.array(ChannelScopeSchema).min(1).max(8),
    allowedProjects: z.array(z.string().min(1).max(128)).min(1).max(32).optional(),
  })
  .strict();

const ConfirmPairingBody = z
  .object({
    pairingId: z.string().min(1).max(160),
    confirmationCode: z.string().min(1).max(64),
    confirmedHuman: z.literal(true),
    grantedScopes: z.array(ChannelScopeSchema).min(1).max(8).optional(),
    grantedProjects: z.array(z.string().min(1).max(128)).min(1).max(32).optional(),
    isOwner: z.boolean().optional(),
    ttlMs: z
      .number()
      .int()
      .min(60_000)
      .max(90 * 24 * 60 * 60_000)
      .optional(),
  })
  .strict();

const IssueTicketBody = z
  .object({
    project: z.string().min(1).max(128),
    run: z.string().min(1).max(128),
    actionKey: z.string().min(1).max(4_096),
    op: z.enum(["approve", "decide"]),
    recordId: z.string().min(1).max(160),
    provider: ChannelProviderSchema,
    channelId: z.string().min(1).max(160),
    choiceIndex: z.number().int().min(0).max(64).optional(),
    choiceKey: z.string().min(1).max(4_096).optional(),
    ttlMs: z
      .number()
      .int()
      .min(1_000)
      .max(30 * 60_000)
      .optional(),
  })
  .strict();

const OutboundCardButtonSchema = z
  .object({
    label: z.string().min(1).max(80),
    actionId: z.string().min(1).max(128),
    style: z.enum(["primary", "danger", "secondary"]).optional(),
  })
  .strict();

const OutboundCardSchema = z
  .object({
    title: z.string().min(1).max(150),
    body: z.string().min(1).max(3_000),
    project: z.string().min(1).max(128).optional(),
    run: z.string().min(1).max(128).optional(),
    riskLabel: z.string().min(1).max(64).optional(),
    expiresAt: z.string().min(1).max(64).optional(),
    buttons: z.array(OutboundCardButtonSchema).max(5).optional(),
  })
  .strict();

const ConnectorSendBody = z
  .object({
    channelId: z.string().min(1).max(160).optional(),
    text: z.string().min(1).max(4_096).optional(),
    ticketId: z.string().min(1).max(128).optional(),
    card: OutboundCardSchema.optional(),
    threadId: z.string().min(1).max(128).optional(),
    title: z.string().min(1).max(150).optional(),
    summary: z.string().min(1).max(1_000).optional(),
    riskLabel: z.string().min(1).max(64).optional(),
  })
  .strict();

const ConnectorTestBody = z
  .object({
    channelId: z.string().min(1).max(160),
    text: z.string().min(1).max(2_000).optional(),
    dryRun: z.boolean().optional(),
  })
  .strict();

const InboundTestBody = z
  .object({
    provider: ChannelProviderSchema,
    senderId: z.string().min(1).max(160),
    channelId: z.string().min(1).max(160),
    text: z.string().max(4_096),
  })
  .strict();

function assertLocalHumanSession(c: Context, message: string): void {
  if (isRemoteRequest(c) || c.req.header("x-studio-actor-kind")?.trim().toLowerCase() === "bot") {
    throw new ServiceError(403, "local_confirmation_required", message);
  }
}

function parseConnectorProviderParam(raw: string): MessengerProvider {
  const parsed = MessengerProviderSchema.safeParse(raw);
  if (!parsed.success) {
    throw badRequest(`Unsupported messenger provider: ${raw}`, "unsupported_messenger_provider");
  }
  return parsed.data;
}

function parseProviderConfiguration(
  provider: MessengerProvider,
  rawBody: unknown,
): ConnectorConfigByProvider {
  if (provider === "telegram") {
    const parsed = ConfigureTelegramSchema.safeParse(rawBody);
    if (!parsed.success) {
      throw badRequest("Invalid Telegram connector configuration", "invalid_connector_config");
    }
    return { provider: "telegram", config: parsed.data };
  }
  if (provider === "slack") {
    const parsed = ConfigureSlackSchema.safeParse(rawBody);
    if (!parsed.success) {
      throw badRequest("Invalid Slack connector configuration", "invalid_connector_config");
    }
    return { provider: "slack", config: parsed.data };
  }
  if (provider === "discord") {
    const parsed = ConfigureDiscordSchema.safeParse(rawBody);
    if (!parsed.success) {
      throw badRequest("Invalid Discord connector configuration", "invalid_connector_config");
    }
    return { provider: "discord", config: parsed.data };
  }
  const parsed = ConfigureWhatsAppSchema.safeParse(rawBody);
  if (!parsed.success) {
    throw badRequest("Invalid WhatsApp connector configuration", "invalid_connector_config");
  }
  return { provider: "whatsapp", config: parsed.data };
}

function createAfChannelBridge(deps: {
  getProjectionDb: () => ProjectionDb | null | undefined;
  resolveProjectPath: (projectId: string) => Promise<string | undefined>;
  af: AfInvokeFn;
}): ChannelControlBridge {
  return {
    async readBoardStatus(projectId) {
      const pdb = deps.getProjectionDb();
      if (!pdb?.isInitialized()) {
        return { cards: [] };
      }
      const snapshot = pdb.dumpSnapshot();
      const cards: ChannelBoardCardView[] = snapshot.cards
        .filter((card) => !projectId || card.project === projectId)
        .map((card) => {
          const runRecord = card.run ? pdb.getRun(card.project, card.run) : null;
          return {
            projectId: card.project,
            cardKey: card.key,
            cardState: card.card_state,
            runId: card.run,
            runDone: runRecord?.desired === "done",
          };
        });
      return { cards };
    },
    async startRequest(req) {
      const trimmedTask = req.task.trim();
      if (trimmedTask.length === 0 || trimmedTask.startsWith("-")) {
        throw badRequest("Channel task must not start with '-'", "invalid_channel_task");
      }
      const projectPath = await deps.resolveProjectPath(req.projectId);
      if (!projectPath) {
        throw notFound(`Project not found: ${req.projectId}`, "project_not_found");
      }
      const requestId = randomUUID();
      const origin = `channel:${req.provenance.provider}:${req.provenance.senderId}`;
      const res = await deps.af({
        argv: ["run", "--request-id", requestId, "--origin", origin, "--", trimmedTask],
        cwd: projectPath,
        kind: "write",
        human: false,
      });
      return {
        requestId,
        origin,
        accepted: res.code === 0 && !res.timedOut,
      };
    },
    async approveAction(req) {
      const projectPath = await deps.resolveProjectPath(req.project);
      if (!projectPath) {
        throw notFound(`Project not found: ${req.project}`, "project_not_found");
      }
      const pdb = deps.getProjectionDb();
      if (!pdb?.isInitialized() || !pdb.canReadProjectSnapshot(req.project)) {
        throw conflict("Action projection is not ready", "action_unavailable");
      }
      const runRecord = pdb.getRun(req.project, req.run);
      const actions = extractRunActions(runRecord);
      const index = actions.findIndex(
        (action) => action.op === req.op && afActionKey(action) === req.actionKey,
      );
      if (index < 0) {
        throw conflict("Action is not available in projection", "action_unavailable");
      }
      const resolvedCall = resolveActionCall(
        {
          project: req.project,
          run: req.run,
          index,
          op: req.op,
          action_key: req.actionKey,
          ...(req.choiceIndex !== undefined ? { choice: req.choiceIndex } : {}),
          ...(req.choiceKey !== undefined ? { choice_key: req.choiceKey } : {}),
        },
        actions,
      );
      const res = await deps.af({
        argv: resolvedCall.argv,
        ...(resolvedCall.stdin !== undefined ? { stdin: resolvedCall.stdin } : {}),
        cwd: projectPath,
        kind: "write",
        human: false,
      });
      return { ok: res.code === 0 && !res.timedOut, code: res.code };
    },
    async abortRun(req) {
      const projectPath = req.projectId ? await deps.resolveProjectPath(req.projectId) : undefined;
      if (!projectPath) {
        throw badRequest("projectId is required to abort a run", "missing_project");
      }
      const res = await deps.af({
        argv: ["abort", "--run", req.runId],
        cwd: projectPath,
        kind: "write",
        human: false,
      });
      return { ok: res.code === 0 && !res.timedOut, code: res.code };
    },
  };
}

function collectHeaders(raw: Headers): Record<string, string | undefined> {
  const out: Record<string, string | undefined> = {};
  raw.forEach((value, key) => {
    out[key.toLowerCase()] = value;
  });
  return out;
}

export function channelGatewayRoutes(deps: ChannelRoutesDeps) {
  const bridge = createAfChannelBridge({
    getProjectionDb: deps.getProjectionDb,
    resolveProjectPath: deps.resolveProjectPath,
    af: deps.af,
  });
  const gateway =
    deps.gateway ??
    new ChannelGateway({
      pairingStore: deps.pairingStore,
      bridge,
      flags: deps.flags,
      db: deps.db,
      ticketSigningKey: deps.db ? (deps.ticketSigningKey ?? randomBytes(32)) : undefined,
    });
  const registry = deps.connectorRegistry ?? new MessengerConnectorRegistry();
  const runtimeGate = deps.runtimeGate ?? new ConnectorRuntimeGate({ db: deps.db });
  const deliverCode: PairingCodeDeliverySink =
    deps.deliverPairingCode ??
    ((delivery) => {
      deps.log?.(
        `channels: pairing code issued for ${delivery.provider}:${delivery.senderId} (expires ${delivery.expiresAt})`,
      );
    });

  return new Hono()
    .onError((error, c) => {
      if (error instanceof ConnectorRuntimeGateError) {
        return c.json({ error: { code: error.code, message: error.message } }, error.status);
      }
      if (error instanceof ChannelGatewayError) {
        return c.json({ error: { code: error.code, message: error.message } }, error.status);
      }
      if (error instanceof MessengerAdapterError) {
        return c.json({ error: { code: error.code, message: error.message } }, error.status);
      }
      if (error instanceof InboundEmailTriggerError) {
        return c.json({ error: { code: error.code, message: error.message } }, error.status);
      }
      if (error instanceof ServiceError) {
        return c.json({ error: { code: error.code, message: error.message } }, error.status as 400);
      }
      throw error;
    })
    .get("/ingress", (c) => {
      assertLocalHumanSession(c, "Viewing channel ingress metadata requires a local human session");
      return c.json({
        webhookIngress: deps.webhookIngress
          ? deps.webhookIngress.getPublicStatus()
          : getDefaultWebhookIngressPublicStatus(),
        inboundEmail: getInboundEmailTriggerSummary(),
      });
    })
    .post("/inbound/email/preview", jsonBody(InboundEmailPayloadSchema), (c) => {
      assertLocalHumanSession(c, "Inbound email trigger preview requires a local human session");
      const normalized = normalizeInboundEmailTrigger(c.req.valid("json"));
      return c.json({ trigger: normalized });
    })
    .get("/connectors", (c) => {
      assertLocalHumanSession(c, "Listing messenger connectors requires a local human session");
      return c.json({
        connectors: registry.listStatuses(),
        recentEvents: registry.listRecentEvents(),
      });
    })
    .put("/connectors/:provider", async (c) => {
      assertLocalHumanSession(
        c,
        "Messenger connector configuration requires a local human session",
      );
      const provider = parseConnectorProviderParam(c.req.param("provider"));
      const rawBody = await c.req.json().catch(() => null);
      if (!rawBody || typeof rawBody !== "object" || Array.isArray(rawBody)) {
        throw badRequest("Expected a JSON object for connector configuration");
      }
      const validated = parseProviderConfiguration(provider, rawBody);
      const status = registry.configure(validated);
      if (deps.connectorStore && deps.connectorVault) {
        const connectorId = `messenger:${provider}`;
        const sealed = await deps.connectorVault.putJson(
          connectorId,
          validated.config as Record<string, unknown>,
        );
        const secretSeed =
          "botToken" in validated.config
            ? validated.config.botToken
            : "accessToken" in validated.config
              ? validated.config.accessToken
              : provider;
        const transportMode =
          status.mode === "socket" ? "socket" : status.mode === "polling" ? "polling" : "webhook";
        deps.connectorStore.upsertConnector({
          id: connectorId,
          kind: provider,
          label: provider,
          transportMode,
          state: runtimeGate.isBlocked() ? "paused" : "connected",
          vaultRef: sealed.vaultRef,
          configNonsecret: {
            ...("apiBaseUrl" in validated.config && validated.config.apiBaseUrl
              ? { apiBaseUrl: validated.config.apiBaseUrl }
              : {}),
            credentialFingerprint: computeCredentialFingerprint(secretSeed),
          },
        });
        await deps.connectorSupervisor?.reconcile();
      }
      deps.log?.(`channels: configured ${provider} connector (${status.mode})`);
      return c.json({ connector: status });
    })
    .delete("/connectors/:provider", async (c) => {
      assertLocalHumanSession(c, "Disconnecting a messenger connector requires a local human");
      const provider = parseConnectorProviderParam(c.req.param("provider"));
      registry.remove(provider);
      if (deps.connectorStore) {
        const connectorId = `messenger:${provider}`;
        deps.connectorSupervisor?.stopRunner(connectorId);
        const existing = deps.connectorStore.getConnector(connectorId);
        if (existing?.vaultRef && deps.connectorVault) {
          await deps.connectorVault.delete(existing.vaultRef);
        }
        deps.connectorStore.deleteConnector(connectorId);
      }
      deps.log?.(`channels: disconnected ${provider} connector`);
      return c.json({ ok: true as const, connector: registry.getStatus(provider) });
    })
    .post("/connectors/:provider/send", jsonBody(ConnectorSendBody), async (c) => {
      assertLocalHumanSession(c, "Outbound channel delivery requires a local human session");
      runtimeGate.assertAllowed("send outbound channel message");
      const provider = parseConnectorProviderParam(c.req.param("provider"));
      const body = c.req.valid("json");
      if (body.ticketId) {
        const ticket = gateway.actionTickets.get(body.ticketId);
        if (!ticket) {
          throw notFound("Action ticket not found", "action_ticket_not_found");
        }
        if (ticket.provider !== provider) {
          throw badRequest(
            `Ticket provider (${ticket.provider}) does not match connector (${provider})`,
            "ticket_provider_mismatch",
          );
        }
        const card = buildActionTicketCard(ticket, {
          ...(body.title ? { title: body.title } : {}),
          ...(body.summary ? { summary: body.summary } : {}),
          ...(body.riskLabel ? { riskLabel: body.riskLabel } : {}),
        });
        const delivery = await registry.sendMessage(provider, {
          channelId: body.channelId ?? ticket.channelId,
          card,
          ...(body.threadId ? { threadId: body.threadId } : {}),
        });
        return c.json({ delivery }, delivery.ok ? 200 : 502);
      }
      if (!body.channelId) {
        throw badRequest("channelId is required when ticketId is omitted", "missing_channel_id");
      }
      if (!body.text && !body.card) {
        throw badRequest("Provide text, card, or ticketId for outbound delivery", "empty_message");
      }
      const card: OutboundChannelCard | undefined = body.card
        ? {
            title: body.card.title,
            body: body.card.body,
            ...(body.card.project ? { project: body.card.project } : {}),
            ...(body.card.run ? { run: body.card.run } : {}),
            ...(body.card.riskLabel ? { riskLabel: body.card.riskLabel } : {}),
            ...(body.card.expiresAt ? { expiresAt: body.card.expiresAt } : {}),
            ...(body.card.buttons ? { buttons: body.card.buttons } : {}),
          }
        : undefined;
      const delivery = await registry.sendMessage(provider, {
        channelId: body.channelId,
        ...(body.text ? { text: body.text } : {}),
        ...(card ? { card } : {}),
        ...(body.threadId ? { threadId: body.threadId } : {}),
      });
      return c.json({ delivery }, delivery.ok ? 200 : 502);
    })
    .post("/connectors/:provider/test", jsonBody(ConnectorTestBody), async (c) => {
      assertLocalHumanSession(c, "Connector test delivery requires a local human session");
      const provider = parseConnectorProviderParam(c.req.param("provider"));
      const body = c.req.valid("json");
      const connector = registry.require(provider);
      const request = {
        channelId: body.channelId,
        card: {
          title: "AgentFlow Connectivity Check",
          body: body.text ?? `Test delivery via ${provider}`,
          riskLabel: "low",
        },
      };
      const formattedPayload = connector.formatOutboundPayload(request);
      if (body.dryRun !== false) {
        return c.json({
          ok: true as const,
          dryRun: true as const,
          provider,
          formattedPayload,
        });
      }
      const delivery = await registry.sendMessage(provider, request);
      return c.json(
        {
          ok: delivery.ok,
          dryRun: false as const,
          provider,
          formattedPayload,
          delivery,
        },
        delivery.ok ? 200 : 502,
      );
    })
    .get("/connectors/:provider/webhook", (c) => {
      const provider = parseConnectorProviderParam(c.req.param("provider"));
      if (provider !== "whatsapp") {
        return c.json(
          {
            error: {
              code: "method_not_allowed",
              message: `GET webhook verification is not supported for ${provider}`,
            },
          },
          405,
        );
      }
      const connector = registry.require(provider);
      if (!(connector instanceof WhatsAppChannelAdapter)) {
        throw new MessengerAdapterError(
          403,
          "connector_not_configured",
          "WhatsApp connector is not configured",
        );
      }
      const challenge = connector.verifySubscriptionChallenge({
        mode: c.req.query("hub.mode"),
        token: c.req.query("hub.verify_token"),
        challenge: c.req.query("hub.challenge"),
      });
      return c.text(challenge, 200);
    })
    .post("/connectors/:provider/webhook", async (c) => {
      runtimeGate.assertAllowed("process connector webhook");
      const provider = parseConnectorProviderParam(c.req.param("provider"));
      const rawBody = Buffer.from(await c.req.arrayBuffer());
      const headers = collectHeaders(c.req.raw.headers);
      const normalized = registry.normalizeSignedWebhook(provider, { headers, rawBody });
      if (normalized.kind === "challenge") {
        if (
          normalized.contentType === "text/plain" &&
          typeof normalized.responseBody === "string"
        ) {
          return c.text(normalized.responseBody, 200);
        }
        return c.json(normalized.responseBody, 200);
      }
      if (normalized.kind === "ignored") {
        return c.json({
          accepted: false as const,
          outcome: "ignored" as const,
          reason: normalized.reason,
          rawEventType: normalized.rawEventType,
        });
      }
      const explicitToken = headers["x-channel-token"];
      const gatewayResult = explicitToken
        ? await gateway.handleInbound({
            token: explicitToken,
            payload: normalized.payload,
            headers,
          })
        : await gateway.handleVerifiedConnectorInbound({
            verifiedProvider: provider,
            payload: normalized.payload,
          });
      return c.json({
        accepted: true as const,
        outcome: "routed" as const,
        rawEventType: normalized.rawEventType,
        replyTarget: normalized.replyTarget,
        gatewayResult,
      });
    })
    .get("/pairings", (c) =>
      c.json({
        pairings: deps.pairingStore.listPaired().map(toPublicPairedRecord),
        pending: deps.pairingStore.listPending(),
      }),
    )
    .post("/pairings/request", jsonBody(RequestPairingBody), (c) => {
      const pending = deps.pairingStore.requestPairing(c.req.valid("json"), deliverCode);
      return c.json({ pending }, 201);
    })
    .post("/pairings/confirm", jsonBody(ConfirmPairingBody), (c) => {
      assertLocalHumanSession(c, "Channel pairing must be confirmed by a local human");
      const body = c.req.valid("json");
      const approval = deps.pairingStore.issueLocalApprovalCapability(body.pairingId);
      const confirmed = deps.pairingStore.confirmPairingLocally({
        pairingId: body.pairingId,
        confirmationCode: body.confirmationCode,
        approval,
        grantedScopes: body.grantedScopes,
        grantedProjects: body.grantedProjects,
        isOwner: body.isOwner,
        ttlMs: body.ttlMs,
      });
      return c.json(
        {
          token: confirmed.token,
          record: toPublicPairedRecord(confirmed.record),
        },
        201,
      );
    })
    .delete("/pairings/:id", (c) => {
      assertLocalHumanSession(c, "Channel pairing revocation requires a local human session");
      const revoked = deps.pairingStore.revokeById(c.req.param("id"));
      if (!revoked) {
        throw notFound("Paired channel not found", "channel_pairing_not_found");
      }
      return c.json({ ok: true as const });
    })
    .get("/tickets", (c) => {
      assertLocalHumanSession(c, "Listing channel action tickets requires a local human session");
      return c.json({
        tickets: gateway.actionTickets.list(),
      });
    })
    .post("/tickets", jsonBody(IssueTicketBody), (c) => {
      assertLocalHumanSession(c, "Channel action tickets can only be issued locally by a human");
      const body = c.req.valid("json");
      assertNoPlaintextSecrets({ text: `${body.actionKey}\n${body.choiceKey ?? ""}` });
      const ticket = gateway.actionTickets.issue(body);
      return c.json({ ticket }, 201);
    })
    .delete("/tickets/:actionId", (c) => {
      assertLocalHumanSession(c, "Channel action ticket revocation requires a local human");
      const revoked = gateway.actionTickets.revoke(c.req.param("actionId"));
      if (!revoked) {
        throw notFound("Pending channel action ticket not found", "action_ticket_not_found");
      }
      return c.json({ ok: true as const });
    })
    .post("/inbound/test", jsonBody(InboundTestBody), (c) => {
      assertLocalHumanSession(c, "Inbound command simulation requires a local human session");
      const body = c.req.valid("json");
      const tagged = tagInboundChannelMessage({
        provider: body.provider,
        senderId: body.senderId,
        channelId: body.channelId,
        messageId: `sim_${randomUUID().slice(0, 12)}`,
        text: body.text,
      });
      assertNoPlaintextSecrets({ text: tagged.rawText });
      const parsed = parseChannelCommand(tagged.rawText);
      const activePairing = deps.pairingStore.findActiveBySender(body.provider, body.senderId);
      const hasRequiredScope =
        "requiredScope" in parsed
          ? Boolean(activePairing?.scopes.includes(parsed.requiredScope))
          : true;
      return c.json({
        taggedMessage: tagged,
        parsedCommand: parsed,
        senderPaired: activePairing !== null,
        pairedRecord: activePairing ? toPublicPairedRecord(activePairing) : null,
        wouldAllow: activePairing !== null && parsed.kind !== "rejected" && hasRequiredScope,
      });
    })
    .post("/inbound", jsonBody(InboundPayloadSchema), async (c) => {
      runtimeGate.assertAllowed("process inbound channel request");
      const headers = collectHeaders(c.req.raw.headers);
      const token = headers["x-channel-token"];
      const result = await gateway.handleHttpInbound({
        token,
        payload: c.req.valid("json"),
        headers,
      });
      return c.json(result);
    });
}

export function webhookIngressRoutes(
  ingress?: SignedWebhookIngress,
  runtimeGate?: ConnectorRuntimeGate,
) {
  return new Hono()
    .onError((error, c) => {
      if (error instanceof ConnectorRuntimeGateError) {
        return c.json({ error: { code: error.code, message: error.message } }, error.status);
      }
      if (error instanceof WebhookIngressError) {
        return c.json({ error: { code: error.code, message: error.message } }, error.status);
      }
      if (error instanceof ServiceError) {
        return c.json({ error: { code: error.code, message: error.message } }, error.status as 400);
      }
      throw error;
    })
    .get("/status", (c) => {
      assertLocalHumanSession(c, "Viewing webhook ingress status requires a local human session");
      return c.json({
        webhookIngress: ingress
          ? ingress.getPublicStatus()
          : getDefaultWebhookIngressPublicStatus(),
      });
    })
    .post("/:provider", async (c) => {
      runtimeGate?.assertAllowed("process webhook ingress");
      const parsedProvider = WebhookProviderSchema.safeParse(c.req.param("provider"));
      if (!parsedProvider.success) {
        throw badRequest("Unsupported webhook provider", "unsupported_webhook_provider");
      }
      if (!ingress) {
        throw new ServiceError(
          403,
          "webhook_provider_unconfigured",
          `Webhook provider is not configured: ${parsedProvider.data}`,
        );
      }
      const rawBody = Buffer.from(await c.req.arrayBuffer());
      const headers = collectHeaders(c.req.raw.headers);
      const result = await ingress.ingest({
        provider: parsedProvider.data,
        headers,
        rawBody,
      });
      return c.json(result, result.accepted ? 202 : 200);
    });
}

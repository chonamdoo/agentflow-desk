import { randomUUID } from "node:crypto";
import { afActionKey } from "@codeden/contracts";
import { Hono } from "hono";
import { z } from "zod";
import type { ProjectionDb } from "../af/projection-db";
import { type AfInvokeFn, extractRunActions, resolveActionCall } from "../af/routes-table";
import type { AfdeskFlags } from "../afdesk-flags";
import {
  type ChannelBoardCardView,
  type ChannelControlBridge,
  ChannelGateway,
} from "../channels/gateway";
import {
  ChannelGatewayError,
  type ChannelPairingStore,
  ChannelProviderSchema,
  ChannelScopeSchema,
  type PairingCodeDeliverySink,
  toPublicPairedRecord,
} from "../channels/pairing-store";
import {
  type SignedWebhookIngress,
  WebhookIngressError,
  WebhookProviderSchema,
} from "../channels/webhook-ingress";
import { isRemoteRequest } from "../security";
import { assertNoPlaintextSecrets } from "../security/secret-ingress-guard";
import { badRequest, conflict, notFound, ServiceError } from "../services/errors";
import { jsonBody } from "./validate";

export interface ChannelRoutesDeps {
  readonly pairingStore: ChannelPairingStore;
  readonly gateway?: ChannelGateway;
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
    });
  const deliverCode: PairingCodeDeliverySink =
    deps.deliverPairingCode ??
    ((delivery) => {
      deps.log?.(
        `channels: pairing code issued for ${delivery.provider}:${delivery.senderId} (expires ${delivery.expiresAt})`,
      );
    });

  return new Hono()
    .onError((error, c) => {
      if (error instanceof ChannelGatewayError) {
        return c.json({ error: { code: error.code, message: error.message } }, error.status);
      }
      throw error;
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
      if (
        isRemoteRequest(c) ||
        c.req.header("x-studio-actor-kind")?.trim().toLowerCase() === "bot"
      ) {
        throw new ServiceError(
          403,
          "local_confirmation_required",
          "Channel pairing must be confirmed by a local human",
        );
      }
      const body = c.req.valid("json");
      const approval = deps.pairingStore.issueLocalApprovalCapability(body.pairingId);
      const confirmed = deps.pairingStore.confirmPairingLocally({
        pairingId: body.pairingId,
        confirmationCode: body.confirmationCode,
        approval,
        grantedScopes: body.grantedScopes,
        grantedProjects: body.grantedProjects,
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
      if (
        isRemoteRequest(c) ||
        c.req.header("x-studio-actor-kind")?.trim().toLowerCase() === "bot"
      ) {
        throw new ServiceError(
          403,
          "local_confirmation_required",
          "Channel pairing revocation requires a local human session",
        );
      }
      const revoked = deps.pairingStore.revokeById(c.req.param("id"));
      if (!revoked) {
        throw notFound("Paired channel not found", "channel_pairing_not_found");
      }
      return c.json({ ok: true as const });
    })
    .post("/tickets", jsonBody(IssueTicketBody), (c) => {
      if (
        isRemoteRequest(c) ||
        c.req.header("x-studio-actor-kind")?.trim().toLowerCase() === "bot"
      ) {
        throw new ServiceError(
          403,
          "local_confirmation_required",
          "Channel action tickets can only be issued locally by a human",
        );
      }
      const body = c.req.valid("json");
      assertNoPlaintextSecrets({ text: `${body.actionKey}\n${body.choiceKey ?? ""}` });
      const ticket = gateway.actionTickets.issue(body);
      return c.json({ ticket }, 201);
    })
    .post("/inbound", jsonBody(InboundPayloadSchema), async (c) => {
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

export function webhookIngressRoutes(ingress?: SignedWebhookIngress) {
  return new Hono()
    .onError((error, c) => {
      if (error instanceof WebhookIngressError) {
        return c.json({ error: { code: error.code, message: error.message } }, error.status);
      }
      throw error;
    })
    .post("/:provider", async (c) => {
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

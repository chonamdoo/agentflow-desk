import { sign as cryptoSign, generateKeyPairSync } from "node:crypto";
import { describe, expect, it, vi } from "vitest";
import { resolveAfdeskFlags } from "../src/afdesk-flags";
import { MessengerConnectorRegistry } from "../src/channels/connector-registry";
import {
  createDefaultMessengerTransport,
  type MessengerHttpRequest,
  type MessengerHttpTransport,
  normalizeOutboundChannelText,
  sanitizeSecretError,
} from "../src/channels/connector-types";
import { DiscordChannelAdapter } from "../src/channels/discord-adapter";
import { ChannelGateway } from "../src/channels/gateway";
import { ChannelPairingStore, type PairingCodeDelivery } from "../src/channels/pairing-store";
import { SlackChannelAdapter, signSlackWebhookBody } from "../src/channels/slack-adapter";
import { TelegramChannelAdapter } from "../src/channels/telegram-adapter";
import { signWhatsAppWebhookBody, WhatsAppChannelAdapter } from "../src/channels/whatsapp-adapter";
import { channelGatewayRoutes } from "../src/routes/channels";

const FIXED_NOW_MS = Date.parse("2026-11-25T10:00:00.000Z");
const FIXED_NOW_SEC = Math.floor(FIXED_NOW_MS / 1_000);

const TG_BOT_TOKEN = "123456789:AABBccDDeeFFggHHiiJJkkLLmmNNooPPqqRR";
const TG_WEBHOOK_SECRET = "tg_webhook_secret_token_32_bytes_ok";
const SLACK_BOT_TOKEN = "xoxb-1234567890-abcdef1234567890abcdef";
const SLACK_SIGNING_SECRET = "slack_signing_secret_32_bytes_valid";
const DISCORD_BOT_TOKEN = "discord_bot_token_32_bytes_secret_ok";
const WA_ACCESS_TOKEN = "wa_permanent_token_32_bytes_valid_ok";
const WA_APP_SECRET = "wa_app_secret_32_bytes_signing_valid";
const WA_VERIFY_TOKEN = "wa_verify_token_1234";
const WA_PHONE_ID = "109876543210";

function createDiscordKeyPair() {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const spkiDer = publicKey.export({ format: "der", type: "spki" });
  const rawPublicKeyHex = spkiDer.subarray(spkiDer.length - 32).toString("hex");
  const signBody = (timestamp: string, body: string | Buffer) => {
    const raw = Buffer.isBuffer(body) ? body : Buffer.from(body, "utf8");
    return cryptoSign(
      null,
      Buffer.concat([Buffer.from(timestamp, "utf8"), raw]),
      privateKey,
    ).toString("hex");
  };
  return { rawPublicKeyHex, signBody };
}

function pairLocalSender(
  store: ChannelPairingStore,
  opts: {
    readonly provider: "telegram" | "slack" | "discord" | "whatsapp";
    readonly senderId: string;
    readonly displayName: string;
    readonly scopes: readonly ("board:read" | "request:start" | "action:approve" | "run:abort")[];
    readonly allowedProjects?: readonly string[];
  },
) {
  let delivered: PairingCodeDelivery | undefined;
  const req = store.requestPairing(
    {
      provider: opts.provider,
      senderId: opts.senderId,
      displayName: opts.displayName,
      requestedScopes: opts.scopes,
      ...(opts.allowedProjects ? { allowedProjects: opts.allowedProjects } : {}),
    },
    (d) => {
      delivered = d;
    },
  );
  if (!delivered) throw new Error("Missing pairing delivery");
  const approval = store.issueLocalApprovalCapability(req.pairingId);
  return store.confirmPairingLocally({
    pairingId: req.pairingId,
    confirmationCode: delivered.confirmationCode,
    approval,
  });
}

describe("Messenger Connectors (Telegram, Slack, Discord, WhatsApp)", () => {
  it("validates Telegram config, verifies secret token, normalizes messages/callbacks/polling, formats cards, and redacts tokens on error", async () => {
    expect(
      () =>
        new TelegramChannelAdapter({
          botToken: "not-a-token",
          webhookSecretToken: TG_WEBHOOK_SECRET,
        }),
    ).toThrowError(expect.objectContaining({ status: 400, code: "invalid_telegram_bot_token" }));

    expect(
      () =>
        new TelegramChannelAdapter({
          botToken: TG_BOT_TOKEN,
          mode: "webhook",
        }),
    ).toThrowError(
      expect.objectContaining({ status: 400, code: "missing_telegram_webhook_secret" }),
    );

    expect(
      () =>
        new TelegramChannelAdapter({
          botToken: TG_BOT_TOKEN,
          webhookSecretToken: TG_WEBHOOK_SECRET,
          apiBaseUrl: "http://127.0.0.1:8080",
        }),
    ).toThrowError(expect.objectContaining({ status: 400, code: "invalid_connector_endpoint" }));

    const sentRequests: MessengerHttpRequest[] = [];
    let failNext = false;
    const transport: MessengerHttpTransport = async (req) => {
      sentRequests.push(req);
      if (failNext) {
        failNext = false;
        throw new Error(`network failure contacting ${req.url}`);
      }
      if (req.url.endsWith("/getUpdates")) {
        return {
          status: 200,
          ok: true,
          bodyText: JSON.stringify({
            ok: true,
            result: [
              {
                update_id: 500,
                message: {
                  message_id: 10,
                  from: { id: 777, is_bot: false },
                  chat: { id: -100999 },
                  text: "/board proj-core",
                },
              },
              {
                update_id: 501,
                message: {
                  message_id: 11,
                  from: { id: 888, is_bot: true },
                  chat: { id: -100999 },
                  text: "/board",
                },
              },
            ],
          }),
        };
      }
      return {
        status: 200,
        ok: true,
        bodyText: JSON.stringify({ ok: true, result: { message_id: 4242 } }),
      };
    };

    const adapter = new TelegramChannelAdapter({
      botToken: TG_BOT_TOKEN,
      webhookSecretToken: TG_WEBHOOK_SECRET,
      transport,
      now: () => FIXED_NOW_MS,
    });

    const rawWebhook = Buffer.from(
      JSON.stringify({
        update_id: 100,
        callback_query: {
          id: "cb_1",
          from: { id: 777, is_bot: false },
          message: { chat: { id: -100999 } },
          data: "approve:act_abcdefgh1234",
        },
      }),
      "utf8",
    );

    expect(() =>
      adapter.normalizeInboundWebhook({
        headers: { "x-telegram-bot-api-secret-token": "wrong_secret_token_12345" },
        rawBody: rawWebhook,
      }),
    ).toThrowError(expect.objectContaining({ status: 401, code: "invalid_connector_signature" }));

    const normalized = adapter.normalizeInboundWebhook({
      headers: { "x-telegram-bot-api-secret-token": TG_WEBHOOK_SECRET },
      rawBody: rawWebhook,
    });
    expect(normalized.kind).toBe("message");
    if (normalized.kind === "message") {
      expect(normalized.payload.provider).toBe("telegram");
      expect(normalized.payload.senderId).toBe("777");
      expect(normalized.payload.channelId).toBe("tg_-100999");
      expect(normalized.payload.text).toBe("/approve act_abcdefgh1234");
      expect(normalized.callbackActionId).toBe("act_abcdefgh1234");
    }

    const poll = await adapter.pollOnce();
    expect(poll.updatesFetched).toBe(2);
    expect(poll.nextOffset).toBe(502);
    expect(poll.messages).toHaveLength(1);
    expect(poll.messages[0]?.payload.text).toBe("/board proj-core");

    const delivered = await adapter.sendActionTicketCard({
      actionId: "act_abcdefgh1234",
      recordId: "rec-1",
      provider: "telegram",
      channelId: "tg_-100999",
      project: "proj-core",
      run: "run-101",
      actionKey: "ak-1",
      op: "approve",
      createdAt: "2026-11-25T10:00:00.000Z",
      expiresAt: "2026-11-25T10:10:00.000Z",
      consumedAt: null,
    });
    expect(delivered.ok).toBe(true);
    expect(delivered.externalMessageId).toBe("4242");
    const lastSent = sentRequests[sentRequests.length - 1];
    expect(lastSent?.url).toBe(`https://api.telegram.org/bot${TG_BOT_TOKEN}/sendMessage`);
    const sentBody = JSON.parse(lastSent?.body ?? "{}") as {
      chat_id: string;
      reply_markup: { inline_keyboard: Array<Array<{ callback_data: string }>> };
    };
    expect(sentBody.chat_id).toBe("-100999");
    expect(sentBody.reply_markup.inline_keyboard[0]?.[0]?.callback_data).toBe(
      "approve:act_abcdefgh1234",
    );

    await expect(
      adapter.sendMessage({
        channelId: "tg_-100999",
        text: "Leaked key ghp_1234567890abcdefghij1234567890",
      }),
    ).rejects.toMatchObject({ code: "plaintext_secret_rejected" });

    failNext = true;
    const failed = await adapter.sendMessage({ channelId: "tg_-100999", text: "Ping" });
    expect(failed.ok).toBe(false);
    expect(failed.errorMessage).not.toContain(TG_BOT_TOKEN);
    expect(failed.errorMessage).toContain("[redacted]");
    expect(JSON.stringify(adapter.getPublicStatus())).not.toContain(TG_BOT_TOKEN);
    expect(JSON.stringify(adapter.getPublicStatus())).not.toContain(TG_WEBHOOK_SECRET);
  });

  it("verifies Slack HMAC-SHA256 v0 signatures, handles url_verification/events/block_actions/socket mode, and delivers Block Kit cards", async () => {
    const sentRequests: MessengerHttpRequest[] = [];
    const transport: MessengerHttpTransport = async (req) => {
      sentRequests.push(req);
      return {
        status: 200,
        ok: true,
        bodyText: JSON.stringify({ ok: true, ts: "1732528800.000100" }),
      };
    };

    const adapter = new SlackChannelAdapter({
      botToken: SLACK_BOT_TOKEN,
      signingSecret: SLACK_SIGNING_SECRET,
      transport,
      now: () => FIXED_NOW_MS,
    });

    const challengeBody = JSON.stringify({ type: "url_verification", challenge: "chal_999" });
    const challengeSig = signSlackWebhookBody({
      signingSecret: SLACK_SIGNING_SECRET,
      timestampSec: FIXED_NOW_SEC,
      rawBody: challengeBody,
    });

    expect(() =>
      adapter.normalizeInboundWebhook({
        headers: {
          "x-slack-request-timestamp": String(FIXED_NOW_SEC - 400),
          "x-slack-signature": challengeSig,
        },
        rawBody: Buffer.from(challengeBody, "utf8"),
      }),
    ).toThrowError(expect.objectContaining({ status: 401, code: "invalid_connector_signature" }));

    const challengeResult = adapter.normalizeInboundWebhook({
      headers: {
        "x-slack-request-timestamp": String(FIXED_NOW_SEC),
        "x-slack-signature": challengeSig,
      },
      rawBody: Buffer.from(challengeBody, "utf8"),
    });
    expect(challengeResult).toEqual({
      kind: "challenge",
      responseStatus: 200,
      responseBody: { challenge: "chal_999" },
    });

    const formRaw = new URLSearchParams({
      payload: JSON.stringify({
        type: "block_actions",
        trigger_id: "trig_1",
        user: { id: "U_OP_1" },
        channel: { id: "C_OPS" },
        actions: [{ action_id: "approve:act_slack12345", value: "/approve act_slack12345" }],
      }),
    }).toString();
    const formSig = signSlackWebhookBody({
      signingSecret: SLACK_SIGNING_SECRET,
      timestampSec: FIXED_NOW_SEC,
      rawBody: formRaw,
    });

    const interactiveResult = adapter.normalizeInboundWebhook({
      headers: {
        "content-type": "application/x-www-form-urlencoded",
        "x-slack-request-timestamp": String(FIXED_NOW_SEC),
        "x-slack-signature": formSig,
      },
      rawBody: Buffer.from(formRaw, "utf8"),
    });
    expect(interactiveResult.kind).toBe("message");
    if (interactiveResult.kind === "message") {
      expect(interactiveResult.payload.senderId).toBe("U_OP_1");
      expect(interactiveResult.payload.channelId).toBe("C_OPS");
      expect(interactiveResult.payload.text).toBe("/approve act_slack12345");
    }

    const socketEvent = adapter.normalizeSocketEnvelope({
      envelope_id: "env-123",
      payload: {
        type: "event_callback",
        event_id: "Ev01",
        event: {
          type: "app_mention",
          user: "U_OP_1",
          channel: "C_OPS",
          text: "<@U_BOT> /board proj-core",
          ts: "1732528800.001",
        },
      },
    });
    expect(socketEvent.envelopeId).toBe("env-123");
    expect(socketEvent.result.kind).toBe("message");
    if (socketEvent.result.kind === "message") {
      expect(socketEvent.result.payload.text).toBe("/board proj-core");
    }

    const delivery = await adapter.sendActionTicketCard({
      actionId: "act_slack12345",
      recordId: "rec-slack",
      provider: "slack",
      channelId: "C_OPS",
      project: "proj-core",
      run: "run-101",
      actionKey: "ak-slack",
      op: "decide",
      choiceIndex: 0,
      createdAt: "2026-11-25T10:00:00.000Z",
      expiresAt: "2026-11-25T10:10:00.000Z",
      consumedAt: null,
    });
    expect(delivery.ok).toBe(true);
    expect(delivery.externalMessageId).toBe("1732528800.000100");
    const body = JSON.parse(sentRequests[0]?.body ?? "{}") as { blocks: Array<{ type: string }> };
    expect(body.blocks.some((b) => b.type === "actions")).toBe(true);
    expect(JSON.stringify(adapter.getPublicStatus())).not.toContain(SLACK_BOT_TOKEN);
    expect(JSON.stringify(adapter.getPublicStatus())).not.toContain(SLACK_SIGNING_SECRET);
  });

  it("verifies Discord Ed25519 signatures, handles PING/slash/component/gateway frames, and delivers Embed cards", async () => {
    const { rawPublicKeyHex, signBody } = createDiscordKeyPair();
    const sentRequests: MessengerHttpRequest[] = [];
    const transport: MessengerHttpTransport = async (req) => {
      sentRequests.push(req);
      return {
        status: 200,
        ok: true,
        bodyText: JSON.stringify({ id: "9988776655" }),
      };
    };

    const adapter = new DiscordChannelAdapter({
      botToken: DISCORD_BOT_TOKEN,
      publicKeyHex: rawPublicKeyHex,
      transport,
      now: () => FIXED_NOW_MS,
    });

    const pingRaw = JSON.stringify({ type: 1 });
    const ts = String(FIXED_NOW_SEC);
    const validPingSig = signBody(ts, pingRaw);

    expect(() =>
      adapter.normalizeInboundWebhook({
        headers: {
          "x-signature-timestamp": ts,
          "x-signature-ed25519": "0".repeat(128),
        },
        rawBody: Buffer.from(pingRaw, "utf8"),
      }),
    ).toThrowError(expect.objectContaining({ status: 401, code: "invalid_connector_signature" }));

    expect(
      adapter.normalizeInboundWebhook({
        headers: {
          "x-signature-timestamp": ts,
          "x-signature-ed25519": validPingSig,
        },
        rawBody: Buffer.from(pingRaw, "utf8"),
      }),
    ).toEqual({
      kind: "challenge",
      responseStatus: 200,
      responseBody: { type: 1 },
    });

    const buttonRaw = JSON.stringify({
      type: 3,
      id: "int_77",
      channel_id: "555666777",
      member: { user: { id: "111222333" } },
      data: { custom_id: "approve:act_discord123" },
    });
    const buttonSig = signBody(ts, buttonRaw);
    const buttonRes = adapter.normalizeInboundWebhook({
      headers: {
        "x-signature-timestamp": ts,
        "x-signature-ed25519": buttonSig,
      },
      rawBody: Buffer.from(buttonRaw, "utf8"),
    });
    expect(buttonRes.kind).toBe("message");
    if (buttonRes.kind === "message") {
      expect(buttonRes.payload.senderId).toBe("111222333");
      expect(buttonRes.payload.text).toBe("/approve act_discord123");
    }

    const gwRes = adapter.normalizeGatewayDispatch({
      t: "MESSAGE_CREATE",
      d: {
        id: "m_90",
        channel_id: "555666777",
        content: "/board",
        author: { id: "111222333", bot: false },
      },
    });
    expect(gwRes.kind).toBe("message");

    const delivery = await adapter.sendActionTicketCard({
      actionId: "act_discord123",
      recordId: "rec-dc",
      provider: "discord",
      channelId: "555666777",
      project: "proj-core",
      run: "run-101",
      actionKey: "ak-dc",
      op: "approve",
      createdAt: "2026-11-25T10:00:00.000Z",
      expiresAt: "2026-11-25T10:10:00.000Z",
      consumedAt: null,
    });
    expect(delivery.ok).toBe(true);
    expect(delivery.externalMessageId).toBe("9988776655");
    expect(sentRequests[0]?.headers.authorization).toBe(`Bot ${DISCORD_BOT_TOKEN}`);
    const body = JSON.parse(sentRequests[0]?.body ?? "{}") as {
      embeds: unknown[];
      components: unknown[];
    };
    expect(body.embeds).toHaveLength(1);
    expect(body.components).toHaveLength(1);
  });

  it("verifies WhatsApp X-Hub-Signature-256 and challenge, normalizes text/interactive/statuses, and delivers Cloud API interactive cards", async () => {
    const sentRequests: MessengerHttpRequest[] = [];
    const transport: MessengerHttpTransport = async (req) => {
      sentRequests.push(req);
      return {
        status: 200,
        ok: true,
        bodyText: JSON.stringify({ messages: [{ id: "wamid.out_1" }] }),
      };
    };

    const adapter = new WhatsAppChannelAdapter({
      accessToken: WA_ACCESS_TOKEN,
      phoneNumberId: WA_PHONE_ID,
      appSecret: WA_APP_SECRET,
      verifyToken: WA_VERIFY_TOKEN,
      transport,
      now: () => FIXED_NOW_MS,
    });

    expect(
      adapter.verifySubscriptionChallenge({
        mode: "subscribe",
        token: WA_VERIFY_TOKEN,
        challenge: "123456",
      }),
    ).toBe("123456");

    expect(() =>
      adapter.verifySubscriptionChallenge({
        mode: "subscribe",
        token: "wrong_token",
        challenge: "123456",
      }),
    ).toThrowError(expect.objectContaining({ status: 403, code: "whatsapp_challenge_rejected" }));

    const interactiveWebhook = JSON.stringify({
      object: "whatsapp_business_account",
      entry: [
        {
          changes: [
            {
              value: {
                messages: [
                  {
                    from: "15551234567",
                    id: "wamid.HBgLMTU1NTEyMzQ1NjcVAg==",
                    type: "interactive",
                    interactive: {
                      type: "button_reply",
                      button_reply: { id: "approve:act_whatsapp99", title: "Approve Action" },
                    },
                  },
                ],
              },
            },
          ],
        },
      ],
    });
    const validSig = signWhatsAppWebhookBody({
      appSecret: WA_APP_SECRET,
      rawBody: interactiveWebhook,
    });

    expect(() =>
      adapter.normalizeInboundWebhook({
        headers: { "x-hub-signature-256": "sha256=deadbeef" },
        rawBody: Buffer.from(interactiveWebhook, "utf8"),
      }),
    ).toThrowError(expect.objectContaining({ status: 401, code: "invalid_connector_signature" }));

    const res = adapter.normalizeInboundWebhook({
      headers: { "x-hub-signature-256": validSig },
      rawBody: Buffer.from(interactiveWebhook, "utf8"),
    });
    expect(res.kind).toBe("message");
    if (res.kind === "message") {
      expect(res.payload.senderId).toBe("15551234567");
      expect(res.payload.text).toBe("/approve act_whatsapp99");
      expect(res.payload.messageId).toMatch(/^[A-Za-z0-9][A-Za-z0-9._@-]{0,127}$/);
    }

    const statusOnly = JSON.stringify({
      entry: [{ changes: [{ value: { statuses: [{ id: "wamid.1", status: "delivered" }] } }] }],
    });
    const statusRes = adapter.normalizeInboundWebhook({
      headers: {
        "x-hub-signature-256": signWhatsAppWebhookBody({
          appSecret: WA_APP_SECRET,
          rawBody: statusOnly,
        }),
      },
      rawBody: Buffer.from(statusOnly, "utf8"),
    });
    expect(statusRes.kind).toBe("ignored");

    const delivery = await adapter.sendActionTicketCard({
      actionId: "act_whatsapp99",
      recordId: "rec-wa",
      provider: "whatsapp",
      channelId: "15551234567",
      project: "proj-core",
      run: "run-101",
      actionKey: "ak-wa",
      op: "approve",
      createdAt: "2026-11-25T10:00:00.000Z",
      expiresAt: "2026-11-25T10:10:00.000Z",
      consumedAt: null,
    });
    expect(delivery.ok).toBe(true);
    expect(delivery.externalMessageId).toBe("wamid.out_1");
    expect(sentRequests[0]?.url).toBe(`https://graph.facebook.com/v21.0/${WA_PHONE_ID}/messages`);
    const body = JSON.parse(sentRequests[0]?.body ?? "{}") as { type: string };
    expect(body.type).toBe("interactive");
  });

  it("wires routes/channels.ts end-to-end with fail-closed auth, signed webhook routing through command gate, ticket lifecycle, and simulation", async () => {
    const store = new ChannelPairingStore({ now: () => FIXED_NOW_MS });
    const paired = pairLocalSender(store, {
      provider: "telegram",
      senderId: "777",
      displayName: "Ops Telegram",
      scopes: ["board:read", "action:approve"],
      allowedProjects: ["proj-core"],
    });
    const readOnlyPaired = pairLocalSender(store, {
      provider: "telegram",
      senderId: "778",
      displayName: "Reader Telegram",
      scopes: ["board:read"],
    });

    const approvedCalls: unknown[] = [];
    const gateway = new ChannelGateway({
      pairingStore: store,
      flags: resolveAfdeskFlags({}),
      now: () => FIXED_NOW_MS,
      bridge: {
        async readBoardStatus() {
          return {
            cards: [
              {
                projectId: "proj-core",
                cardKey: "c1",
                runId: "run-101",
                cardState: "WORKING",
                runDone: false,
              },
            ],
          };
        },
        async startRequest() {
          return { requestId: "req-1", origin: "channel:telegram:777", accepted: true };
        },
        async approveAction(req) {
          approvedCalls.push(req);
          return { ok: true, code: 0 };
        },
        async abortRun() {
          return { ok: true, code: 0 };
        },
      },
    });

    const sentRequests: MessengerHttpRequest[] = [];
    const registry = new MessengerConnectorRegistry({
      now: () => FIXED_NOW_MS,
      transport: async (req) => {
        sentRequests.push(req);
        return {
          status: 200,
          ok: true,
          bodyText: JSON.stringify({ ok: true, result: { message_id: 901 } }),
        };
      },
    });

    const app = channelGatewayRoutes({
      pairingStore: store,
      gateway,
      connectorRegistry: registry,
      flags: resolveAfdeskFlags({}),
      getProjectionDb: () => null,
      resolveProjectPath: async () => undefined,
      af: vi.fn(),
    });

    const localEnv = { incoming: { socket: { remoteAddress: "127.0.0.1" } } };
    const remoteEnv = { incoming: { socket: { remoteAddress: "203.0.113.5" } } };

    const remoteRejectRes = await app.request(
      "/connectors/telegram",
      {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          botToken: TG_BOT_TOKEN,
          webhookSecretToken: TG_WEBHOOK_SECRET,
        }),
      },
      remoteEnv,
    );
    expect(remoteRejectRes.status).toBe(403);

    const botRejectRes = await app.request(
      "/connectors/telegram",
      {
        method: "PUT",
        headers: {
          "content-type": "application/json",
          "x-studio-actor-kind": "bot",
        },
        body: JSON.stringify({
          botToken: TG_BOT_TOKEN,
          webhookSecretToken: TG_WEBHOOK_SECRET,
        }),
      },
      localEnv,
    );
    expect(botRejectRes.status).toBe(403);

    const configRes = await app.request(
      "/connectors/telegram",
      {
        method: "PUT",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          botToken: TG_BOT_TOKEN,
          webhookSecretToken: TG_WEBHOOK_SECRET,
        }),
      },
      localEnv,
    );
    expect(configRes.status).toBe(200);
    const configText = await configRes.text();
    expect(configText).not.toContain(TG_BOT_TOKEN);
    expect(configText).not.toContain(TG_WEBHOOK_SECRET);

    const listRemoteReject = await app.request("/connectors", undefined, remoteEnv);
    expect(listRemoteReject.status).toBe(403);
    const listBotReject = await app.request(
      "/connectors",
      { headers: { "x-studio-actor-kind": "bot" } },
      localEnv,
    );
    expect(listBotReject.status).toBe(403);

    const ticketsRemoteReject = await app.request("/tickets", undefined, remoteEnv);
    expect(ticketsRemoteReject.status).toBe(403);
    const ticketsBotReject = await app.request(
      "/tickets",
      { headers: { "x-studio-actor-kind": "bot" } },
      localEnv,
    );
    expect(ticketsBotReject.status).toBe(403);

    const nonWhatsAppGetWebhook = await app.request(
      "/connectors/telegram/webhook",
      undefined,
      remoteEnv,
    );
    expect(nonWhatsAppGetWebhook.status).toBe(405);

    const listRes = await app.request("/connectors", undefined, localEnv);
    expect(listRes.status).toBe(200);
    const listJson = (await listRes.json()) as {
      connectors: Array<{ provider: string; configured: boolean }>;
    };
    expect(listJson.connectors).toHaveLength(4);
    expect(listJson.connectors.find((c) => c.provider === "telegram")?.configured).toBe(true);

    const issueRes = await app.request(
      "/tickets",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          recordId: paired.record.id,
          provider: "telegram",
          channelId: "tg_-100999",
          project: "proj-core",
          run: "run-101",
          actionKey: "ak-route-1",
          op: "approve",
        }),
      },
      localEnv,
    );
    expect(issueRes.status).toBe(201);
    const issued = (await issueRes.json()) as { ticket: { actionId: string } };

    const ticketsListRes = await app.request("/tickets", undefined, localEnv);
    expect(ticketsListRes.status).toBe(200);
    const ticketsJson = (await ticketsListRes.json()) as { tickets: Array<{ actionId: string }> };
    expect(ticketsJson.tickets.map((t) => t.actionId)).toContain(issued.ticket.actionId);

    const sendCardRes = await app.request(
      "/connectors/telegram/send",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ ticketId: issued.ticket.actionId }),
      },
      localEnv,
    );
    expect(sendCardRes.status).toBe(200);
    expect(sentRequests).toHaveLength(1);

    const badSigRes = await app.request(
      "/connectors/telegram/webhook",
      {
        method: "POST",
        headers: {
          "content-type": "application/json",
          "x-telegram-bot-api-secret-token": "wrong_secret",
        },
        body: JSON.stringify({
          update_id: 1,
          message: {
            message_id: 1,
            from: { id: 777, is_bot: false },
            chat: { id: -100999 },
            text: `/approve ${issued.ticket.actionId}`,
          },
        }),
      },
      remoteEnv,
    );
    expect(badSigRes.status).toBe(401);

    const unpairedRes = await app.request(
      "/connectors/telegram/webhook",
      {
        method: "POST",
        headers: {
          "content-type": "application/json",
          "x-telegram-bot-api-secret-token": TG_WEBHOOK_SECRET,
        },
        body: JSON.stringify({
          update_id: 2,
          message: {
            message_id: 2,
            from: { id: 999999, is_bot: false },
            chat: { id: -100999 },
            text: "/board",
          },
        }),
      },
      remoteEnv,
    );
    expect(unpairedRes.status).toBe(401);

    const scopeDeniedRes = await app.request(
      "/connectors/telegram/webhook",
      {
        method: "POST",
        headers: {
          "content-type": "application/json",
          "x-telegram-bot-api-secret-token": TG_WEBHOOK_SECRET,
        },
        body: JSON.stringify({
          update_id: 3,
          message: {
            message_id: 3,
            from: { id: Number(readOnlyPaired.record.senderId), is_bot: false },
            chat: { id: -100999 },
            text: `/approve ${issued.ticket.actionId}`,
          },
        }),
      },
      remoteEnv,
    );
    expect(scopeDeniedRes.status).toBe(403);

    const okWebhookRes = await app.request(
      "/connectors/telegram/webhook",
      {
        method: "POST",
        headers: {
          "content-type": "application/json",
          "x-telegram-bot-api-secret-token": TG_WEBHOOK_SECRET,
        },
        body: JSON.stringify({
          update_id: 4,
          callback_query: {
            id: "cb_ok_1",
            from: { id: 777, is_bot: false },
            message: { chat: { id: -100999 } },
            data: `approve:${issued.ticket.actionId}`,
          },
        }),
      },
      remoteEnv,
    );
    expect(okWebhookRes.status).toBe(200);
    const okWebhookJson = (await okWebhookRes.json()) as {
      accepted: boolean;
      gatewayResult: { kind: string };
    };
    expect(okWebhookJson.accepted).toBe(true);
    expect(okWebhookJson.gatewayResult.kind).toBe("action_approve");
    expect(approvedCalls).toHaveLength(1);

    const replayTicketRes = await app.request(
      "/connectors/telegram/webhook",
      {
        method: "POST",
        headers: {
          "content-type": "application/json",
          "x-telegram-bot-api-secret-token": TG_WEBHOOK_SECRET,
        },
        body: JSON.stringify({
          update_id: 5,
          callback_query: {
            id: "cb_replay_2",
            from: { id: 777, is_bot: false },
            message: { chat: { id: -100999 } },
            data: `approve:${issued.ticket.actionId}`,
          },
        }),
      },
      remoteEnv,
    );
    expect(replayTicketRes.status).toBe(409);

    const simRes = await app.request(
      "/inbound/test",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          provider: "telegram",
          senderId: "777",
          channelId: "tg_-100999",
          text: "/shell cat /etc/passwd",
        }),
      },
      localEnv,
    );
    expect(simRes.status).toBe(200);
    const simJson = (await simRes.json()) as {
      parsedCommand: { kind: string; code: string };
      wouldAllow: boolean;
    };
    expect(simJson.parsedCommand.kind).toBe("rejected");
    expect(simJson.parsedCommand.code).toBe("command_not_allowed");
    expect(simJson.wouldAllow).toBe(false);

    const dryRunRes = await app.request(
      "/connectors/telegram/test",
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ channelId: "tg_-100999", dryRun: true }),
      },
      localEnv,
    );
    expect(dryRunRes.status).toBe(200);
    const dryRunJson = (await dryRunRes.json()) as { ok: boolean; dryRun: boolean };
    expect(dryRunJson.ok).toBe(true);
    expect(dryRunJson.dryRun).toBe(true);
  });

  it("enforces DNS-resolved SSRF checks, redirect: error, and bounded timeout in createDefaultMessengerTransport", async () => {
    const fetchSpy = vi.fn(async () => new Response('{"ok":true}', { status: 200 }));
    const blockedTransport = createDefaultMessengerTransport({
      resolveAll: async () => [{ address: "169.254.169.254", family: 4 }],
      fetchImpl: fetchSpy as unknown as typeof fetch,
      timeoutMs: 5_000,
    });

    await expect(
      blockedTransport({
        url: "https://rebind.example.com/sendMessage",
        method: "POST",
        headers: { "content-type": "application/json" },
        body: "{}",
      }),
    ).rejects.toMatchObject({ status: 403, code: "destination_blocked" });
    expect(fetchSpy).not.toHaveBeenCalled();

    const loopbackTransport = createDefaultMessengerTransport({
      resolveAll: async () => [{ address: "127.0.0.1", family: 4 }],
      fetchImpl: fetchSpy as unknown as typeof fetch,
    });
    await expect(
      loopbackTransport({
        url: "https://loopback.example.com/sendMessage",
        method: "POST",
        headers: {},
      }),
    ).rejects.toMatchObject({ status: 403, code: "destination_blocked" });
    expect(fetchSpy).not.toHaveBeenCalled();

    const allowedTransport = createDefaultMessengerTransport({
      resolveAll: async () => [{ address: "93.184.216.34", family: 4 }],
      fetchImpl: fetchSpy as unknown as typeof fetch,
      timeoutMs: 5_000,
    });
    const res = await allowedTransport({
      url: "https://api.telegram.org/bot12345/sendMessage",
      method: "POST",
      headers: { "content-type": "application/json" },
      body: "{}",
    });
    expect(res.ok).toBe(true);
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    const callInit = (fetchSpy.mock.calls[0] as unknown[] | undefined)?.[1] as
      | RequestInit
      | undefined;
    expect(callInit?.redirect).toBe("error");
    expect(callInit?.signal).toBeInstanceOf(AbortSignal);
  });

  it("masks stored secrets only at standalone token boundaries without corrupting emails, domains, or words while keeping structured secret masking", () => {
    const preserved = sanitizeSecretError(
      "Contact support@example.com or visit api.example.com for unsupported my_secret_value and top-secret-doc",
      ["support", "example", "secret"],
    );
    expect(preserved).toBe(
      "Contact support@example.com or visit api.example.com for unsupported my_secret_value and top-secret-doc",
    );

    const standalone = sanitizeSecretError(
      'Auth failed for secret123, query ?key=secret123&ok=1, json {"s":"support"}, end secret123.',
      ["secret123", "support"],
    );
    expect(standalone).toBe(
      'Auth failed for [redacted], query ?key=[redacted]&ok=1, json {"s":"[redacted]"}, end [redacted].',
    );

    const structured = sanitizeSecretError(
      `Upstream failed: https://api.telegram.org/bot${TG_BOT_TOKEN}/sendMessage with ghp_1234567890abcdefghij1234567890 and https://alice:pass1234@proxy.example.com`,
      [TG_BOT_TOKEN],
    );
    expect(structured).not.toContain(TG_BOT_TOKEN);
    expect(structured).not.toContain("ghp_1234567890abcdefghij1234567890");
    expect(structured).not.toContain("pass1234");
    expect(structured).toContain("/bot[redacted]/sendMessage");
    expect(structured).toContain("https://[redacted]@proxy.example.com");

    const shortBotSecret = "12345:short_tok";
    const proxyPass = "proxyPass99";
    const longToken = "tok_9f8e7d6c5b4a3210_secret";
    const highEntropyShort = "Ab3dE9fG";
    const hardened = sanitizeSecretError(
      `POST https://api.telegram.org/bot${shortBotSecret}/getMe via user:${proxyPass}@proxy.internal mailto:support@example.com file ${longToken}.json ${highEntropyShort}.expired`,
      [shortBotSecret, proxyPass, longToken, highEntropyShort, "support", "example"],
    );
    expect(hardened).not.toContain(shortBotSecret);
    expect(hardened).not.toContain(proxyPass);
    expect(hardened).not.toContain(longToken);
    expect(hardened).not.toContain(highEntropyShort);
    expect(hardened).toContain("/bot[redacted]/getMe");
    expect(hardened).toContain("user:[redacted]@proxy.internal");
    expect(hardened).toContain("mailto:support@example.com");
    expect(hardened).toContain("[redacted].json");
    expect(hardened).toContain("[redacted].expired");
  });

  it("suppresses trailing standalone NO_REPLY, allows mid-body mentions, and strips internal memos before empty thinking/thought blocks across channel adapters", async () => {
    expect(normalizeOutboundChannelText("NO_REPLY")).toEqual({
      action: "suppress",
      reason: "no_reply",
    });
    expect(
      normalizeOutboundChannelText("Checked logs, nothing actionable.\n  NO_REPLY  \n\n"),
    ).toEqual({
      action: "suppress",
      reason: "no_reply",
    });
    expect(normalizeOutboundChannelText("Use NO_REPLY when a turn should stay silent.")).toEqual({
      action: "deliver",
      text: "Use NO_REPLY when a turn should stay silent.",
    });
    expect(normalizeOutboundChannelText("Line 1\nNO_REPLY\nLine 3")).toEqual({
      action: "deliver",
      text: "Line 1\nNO_REPLY\nLine 3",
    });
    expect(
      normalizeOutboundChannelText(
        "Internal scratchpad memo that must not leak.\n<thinking></thinking>\nPublic reply for channel.",
      ),
    ).toEqual({
      action: "deliver",
      text: "Public reply for channel.",
    });
    expect(
      normalizeOutboundChannelText(
        "Internal planning note\n<thought>  \n</thought>\nFinal user answer.",
      ),
    ).toEqual({
      action: "deliver",
      text: "Final user answer.",
    });
    expect(
      normalizeOutboundChannelText("Internal memo\n<thinking></thinking>\nNO_REPLY\n"),
    ).toEqual({
      action: "suppress",
      reason: "no_reply",
    });
    expect(normalizeOutboundChannelText("Internal memo only\n<thinking>  </thinking>")).toEqual({
      action: "suppress",
      reason: "empty_after_sanitization",
    });
    expect(
      normalizeOutboundChannelText("Example inline tag: `<thinking></thinking>` stays visible."),
    ).toEqual({
      action: "deliver",
      text: "Example inline tag: `<thinking></thinking>` stays visible.",
    });

    const sentRequests: MessengerHttpRequest[] = [];
    const transport: MessengerHttpTransport = async (req) => {
      sentRequests.push(req);
      if (req.url.includes("telegram.org")) {
        return {
          status: 200,
          ok: true,
          bodyText: JSON.stringify({ ok: true, result: { message_id: 901 } }),
        };
      }
      if (req.url.includes("slack.com")) {
        return {
          status: 200,
          ok: true,
          bodyText: JSON.stringify({ ok: true, ts: "1732528800.000200" }),
        };
      }
      if (req.url.includes("discord.com")) {
        return {
          status: 200,
          ok: true,
          bodyText: JSON.stringify({ id: "disc_901" }),
        };
      }
      return {
        status: 200,
        ok: true,
        bodyText: JSON.stringify({ messages: [{ id: "wamid.901" }] }),
      };
    };

    const registry = new MessengerConnectorRegistry({ transport, now: () => FIXED_NOW_MS });
    registry.configure({
      provider: "telegram",
      config: { botToken: TG_BOT_TOKEN, webhookSecretToken: TG_WEBHOOK_SECRET },
    });
    registry.configure({
      provider: "slack",
      config: { botToken: SLACK_BOT_TOKEN, signingSecret: SLACK_SIGNING_SECRET },
    });
    registry.configure({
      provider: "discord",
      config: { botToken: DISCORD_BOT_TOKEN, mode: "socket" },
    });
    registry.configure({
      provider: "whatsapp",
      config: {
        accessToken: WA_ACCESS_TOKEN,
        phoneNumberId: WA_PHONE_ID,
        appSecret: WA_APP_SECRET,
      },
    });

    for (const [provider, channelId] of [
      ["telegram", "tg_-100999"],
      ["slack", "C_OPS"],
      ["discord", "1234567890"],
      ["whatsapp", "15551234567"],
    ] as const) {
      const suppressed = await registry.sendMessage(provider, {
        channelId,
        text: "Internal check complete.\nNO_REPLY\n",
      });
      expect(suppressed).toMatchObject({
        ok: true,
        provider,
        channelId,
        externalMessageId: null,
        status: 204,
        suppressed: true,
        suppressionReason: "no_reply",
      });
    }
    expect(sentRequests).toHaveLength(0);
    expect(registry.listRecentEvents()[0]?.outcome).toBe("ignored");

    await registry.sendMessage("slack", {
      channelId: "C_OPS",
      text: "Private memo before empty tag\n<thinking></thinking>\nDeploy succeeded.",
    });
    await registry.sendMessage("telegram", {
      channelId: "tg_-100999",
      text: "Mentioning NO_REPLY in the middle\nis allowed.",
    });
    expect(sentRequests).toHaveLength(2);
    const slackPayload = JSON.parse(sentRequests[0]?.body ?? "{}") as { text: string };
    expect(slackPayload.text).toBe("Deploy succeeded.");
    const tgPayload = JSON.parse(sentRequests[1]?.body ?? "{}") as { text: string };
    expect(tgPayload.text).toBe("Mentioning NO_REPLY in the middle\nis allowed.");

    expect(
      normalizeOutboundChannelText(
        "Header\n   ~~~\n<thinking>kept inside indented tilde fence</thinking>\n  ~~~~\n<thinking>stripped outside</thinking>\nVisible reply.",
      ),
    ).toEqual({
      action: "deliver",
      text: "Header\n   ~~~\n<thinking>kept inside indented tilde fence</thinking>\n  ~~~~\n\nVisible reply.",
    });

    expect(
      normalizeOutboundChannelText(
        "Unmatched `backtick\n\nInternal memo\n<thinking>secret</thinking>\n\nNext `span` and text.",
      ),
    ).toEqual({
      action: "deliver",
      text: "Unmatched `backtick\n\nInternal memo\n\n\nNext `span` and text.",
    });

    expect(
      normalizeOutboundChannelText(
        "Unmatched `tick <thinking>must strip</thinking> ``double span`` end",
      ),
    ).toEqual({
      action: "deliver",
      text: "Unmatched `tick  ``double span`` end",
    });

    const beforeCount = sentRequests.length;
    for (const [provider, channelId] of [
      ["telegram", "tg_-100999"],
      ["slack", "C_OPS"],
      ["discord", "1234567890"],
      ["whatsapp", "15551234567"],
    ] as const) {
      const nestedSuppressed = await registry.sendMessage(provider, {
        channelId,
        text: "<thi<thinking>inner</thinking>nking>secret</thinking>",
      });
      expect(nestedSuppressed).toMatchObject({
        ok: true,
        provider,
        channelId,
        status: 204,
        suppressed: true,
        suppressionReason: "empty_after_sanitization",
      });
    }
    expect(sentRequests).toHaveLength(beforeCount);
  });
});

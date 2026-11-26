import { generateKeyPairSync, verify } from "node:crypto";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { BotRealtimeEvent } from "@codeden/contracts";
import { afterEach, describe, expect, it, vi } from "vitest";
import { openDatabase } from "../src/db/client";
import { type ApnsHttpPost, ApnsSender } from "../src/push/apns-sender";
import { type FcmFetch, FcmSender } from "../src/push/fcm-sender";
import { PUSH_ENV, readPushConfig } from "../src/push/push-config";
import { createPushSenders, PushDispatcher } from "../src/push/push-dispatcher";
import { buildApprovalPush } from "../src/push/push-message";
import type { PushSender, PushSendOutcome } from "../src/push/push-sender";
import { PushTokenStore } from "../src/push/push-store";
import { createBotRealtimeBroadcaster } from "../src/realtime/bot-events";

const tempDirs: string[] = [];
afterEach(() => {
  for (const dir of tempDirs.splice(0)) rmSync(dir, { recursive: true, force: true });
});

function tempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "afdesk-push-"));
  tempDirs.push(dir);
  return dir;
}

describe("push message", () => {
  it("is exactly '{bot}: {kind} 승인 필요' and carries only a card id besides the text", () => {
    const push = buildApprovalPush({
      botName: "Finance Recon",
      actionClass: "financial",
      cardId: "apr:abc123",
    });
    expect(push).toEqual({ body: "Finance Recon: 돈 쓰기 승인 필요", cardId: "apr:abc123" });
    expect(
      buildApprovalPush({ botName: "Bot", actionClass: "destructive", cardId: "c" }).body,
    ).toBe("Bot: 되돌릴 수 없게 지우기 승인 필요");
    expect(
      buildApprovalPush({ botName: "Bot", actionClass: "something_new", cardId: "c" }).body,
    ).toBe("Bot: 작업 승인 필요");
  });

  it("strips control characters and caps a long bot name", () => {
    const body = buildApprovalPush({
      botName: `Fin\n\u0000ance ${"x".repeat(100)}`,
      actionClass: "send",
      cardId: "c",
    }).body;
    expect(body).not.toMatch(/\p{Cc}/u);
    expect(body.endsWith(": 보내기 승인 필요")).toBe(true);
    expect(body.length).toBeLessThan(40 + ": 보내기 승인 필요".length + 1);
  });
});

describe("push config", () => {
  it("is off unless every variable of a provider is present", () => {
    expect(readPushConfig({})).toEqual({});
    expect(
      readPushConfig({ [PUSH_ENV.apnsKeyPath]: "/k.p8", [PUSH_ENV.apnsKeyId]: "KID" }),
    ).toEqual({});
    expect(createPushSenders({})).toEqual([]);
    const full = readPushConfig({
      [PUSH_ENV.apnsKeyPath]: "/k.p8",
      [PUSH_ENV.apnsKeyId]: "KID",
      [PUSH_ENV.apnsTeamId]: "TEAM",
      [PUSH_ENV.apnsTopic]: "com.example.app",
      [PUSH_ENV.apnsEnv]: "sandbox",
      [PUSH_ENV.fcmServiceAccountPath]: "/sa.json",
    });
    expect(full.apns).toMatchObject({ keyPath: "/k.p8", sandbox: true });
    expect(full.fcm).toEqual({ serviceAccountPath: "/sa.json" });
    expect(createPushSenders(full).map((s) => s.platform)).toEqual(["apns", "fcm"]);
  });
});

class FakeSender implements PushSender {
  readonly sent: Array<{ token: string; body: string; cardId: string }> = [];
  constructor(
    readonly platform: "apns" | "fcm",
    private readonly outcome: PushSendOutcome = "sent",
  ) {}
  async send(token: string, push: { body: string; cardId: string }): Promise<PushSendOutcome> {
    this.sent.push({ token, ...push });
    return this.outcome;
  }
}

function approvalEvent(botId: string, actionClass = "financial") {
  return {
    type: "bot.approval_created",
    ts: "2026-11-26T00:00:00.000Z",
    payload: {
      approvalId: "apr_0123456789abcdef",
      botId,
      runId: "run-1",
      actionId: "pay.invoice",
      actionClass,
      reversible: false,
      tainted: false,
      policyEpoch: 7,
      expiresAt: "2026-11-26T00:05:00.000Z",
    },
  } as Extract<BotRealtimeEvent, { type: "bot.approval_created" }>;
}

function dispatcherCtx(live: string[], senders: PushSender[]) {
  const opened = openDatabase(":memory:");
  const now = Date.now();
  const insert = opened.client.prepare(
    `INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level,
       exec_tier, policy_epoch, state, created_at, updated_at, parent_bot_id, expires_at)
     VALUES (?, ?, ?, ?, 'ops', ?, 1, 1, 1, 'active', ?, ?, ?, ?)`,
  );
  insert.run(
    "bot-fin",
    "bot-fin",
    "Finance Recon",
    "specialist",
    "a".repeat(64),
    now,
    now,
    null,
    null,
  );
  insert.run(
    "bot-sub",
    "bot-sub",
    "Sub Worker",
    "ephemeral",
    "a".repeat(64),
    now,
    now,
    "bot-fin",
    now + 3_600_000,
  );
  const store = new PushTokenStore(opened.client);
  const dispatcher = new PushDispatcher({
    db: opened.client,
    store,
    senders,
    liveDeviceIds: () => new Set(live),
  });
  return { opened, store, dispatcher };
}

describe("PushDispatcher", () => {
  it("sends the fixed-format push to live devices only, with no amount, recipient or hash", async () => {
    const apns = new FakeSender("apns");
    const fcm = new FakeSender("fcm");
    const ctx = dispatcherCtx(["dev-ios", "dev-android"], [apns, fcm]);
    try {
      ctx.store.upsert({ deviceId: "dev-ios", platform: "apns", token: "ios-token-aaaaaaaa" });
      ctx.store.upsert({ deviceId: "dev-android", platform: "fcm", token: "and-token-bbbbbbbb" });
      ctx.store.upsert({ deviceId: "dev-revoked", platform: "apns", token: "old-token-cccccccc" });
      const sent = await ctx.dispatcher.notifyApproval(approvalEvent("bot-fin"));
      expect(sent).toBe(2);
      expect(apns.sent).toEqual([
        {
          token: "ios-token-aaaaaaaa",
          body: "Finance Recon: 돈 쓰기 승인 필요",
          cardId: "apr:apr_0123456789abcdef",
        },
      ]);
      expect(fcm.sent).toHaveLength(1);
      const serialized = JSON.stringify([...apns.sent, ...fcm.sent]);
      expect(serialized).not.toMatch(/420|Vendor|pay\.invoice|[0-9a-f]{40}/);
    } finally {
      ctx.opened.close();
    }
  });

  it("skips sub-agent bots and unknown bots", async () => {
    const apns = new FakeSender("apns");
    const ctx = dispatcherCtx(["dev-ios"], [apns]);
    try {
      ctx.store.upsert({ deviceId: "dev-ios", platform: "apns", token: "ios-token-aaaaaaaa" });
      expect(await ctx.dispatcher.notifyApproval(approvalEvent("bot-sub"))).toBe(0);
      expect(await ctx.dispatcher.notifyApproval(approvalEvent("bot-missing"))).toBe(0);
      expect(apns.sent).toEqual([]);
    } finally {
      ctx.opened.close();
    }
  });

  it("drops a token the provider reports as dead, and survives a provider that throws", async () => {
    const dead = new FakeSender("apns", "invalid_token");
    const ctx = dispatcherCtx(["dev-ios", "dev-android"], [dead]);
    try {
      ctx.store.upsert({ deviceId: "dev-ios", platform: "apns", token: "ios-token-aaaaaaaa" });
      await ctx.dispatcher.notifyApproval(approvalEvent("bot-fin"));
      expect(ctx.store.list()).toEqual([]);
      const throwing: PushSender = {
        platform: "apns",
        send: async () => {
          throw new Error("network down");
        },
      };
      const logs: string[] = [];
      const again = new PushDispatcher({
        db: ctx.opened.client,
        store: ctx.store,
        senders: [throwing],
        liveDeviceIds: () => new Set(["dev-ios"]),
        log: (m) => logs.push(m),
      });
      ctx.store.upsert({ deviceId: "dev-ios", platform: "apns", token: "ios-token-aaaaaaaa" });
      expect(await again.notifyApproval(approvalEvent("bot-fin"))).toBe(0);
      expect(logs).toEqual(["push apns send error: Error"]);
      expect(logs.join()).not.toContain("ios-token");
    } finally {
      ctx.opened.close();
    }
  });

  it("fires when a new approval is announced on the bot event stream, and not for other events", async () => {
    const apns = new FakeSender("apns");
    const ctx = dispatcherCtx(["dev-ios"], [apns]);
    try {
      ctx.store.upsert({ deviceId: "dev-ios", platform: "apns", token: "ios-token-aaaaaaaa" });
      const broadcaster = createBotRealtimeBroadcaster({ hub: { broadcastBotEvent: () => {} } });
      const detach = ctx.dispatcher.attach(broadcaster);
      broadcaster.emitBotStatusChanged({ botId: "bot-fin", state: "RUNNING" });
      broadcaster.emitApprovalCreated({
        approvalId: "apr_live_1",
        botId: "bot-fin",
        runId: "run-1",
        actionClass: "write_external",
        policyEpoch: 1,
        expiresAt: "2026-11-26T00:05:00.000Z",
      });
      await vi.waitFor(() => expect(apns.sent).toHaveLength(1));
      expect(apns.sent[0]?.body).toBe("Finance Recon: 바깥으로 쓰기 승인 필요");
      detach();
      broadcaster.emitApprovalCreated({
        approvalId: "apr_live_2",
        botId: "bot-fin",
        runId: "run-1",
        actionClass: "send",
        policyEpoch: 1,
        expiresAt: "2026-11-26T00:05:00.000Z",
      });
      await Promise.resolve();
      expect(apns.sent).toHaveLength(1);
    } finally {
      ctx.opened.close();
    }
  });

  it("reports which providers are enabled, none when push is not configured", () => {
    const ctx = dispatcherCtx([], []);
    try {
      expect(ctx.dispatcher.enabledPlatforms()).toEqual({ apns: false, fcm: false });
    } finally {
      ctx.opened.close();
    }
  });
});

describe("ApnsSender", () => {
  it("posts the alert to the device path with an ES256 provider token read from the configured key", async () => {
    const dir = tempDir();
    const { privateKey, publicKey } = generateKeyPairSync("ec", { namedCurve: "P-256" });
    const keyPath = join(dir, "AuthKey_TEST.p8");
    writeFileSync(keyPath, privateKey.export({ type: "pkcs8", format: "pem" }));
    const calls: Array<{
      origin: string;
      path: string;
      headers: Record<string, string>;
      body: string;
    }> = [];
    const post: ApnsHttpPost = async (origin, path, headers, body) => {
      calls.push({ origin, path, headers: { ...headers }, body });
      return { status: 200, body: "" };
    };
    const sender = new ApnsSender(
      {
        keyPath,
        keyId: "KEYID12345",
        teamId: "TEAMID1234",
        topic: "com.example.app",
        sandbox: false,
      },
      post,
      () => 1_764_000_000_000,
    );
    const outcome = await sender.send("abc123token", {
      body: "Bot: 돈 쓰기 승인 필요",
      cardId: "apr:1",
    });
    expect(outcome).toBe("sent");
    const call = calls[0];
    expect(call?.origin).toBe("https://api.push.apple.com");
    expect(call?.path).toBe("/3/device/abc123token");
    expect(call?.headers["apns-topic"]).toBe("com.example.app");
    expect(call?.headers["apns-push-type"]).toBe("alert");
    expect(JSON.parse(call?.body ?? "{}")).toEqual({
      aps: { alert: { body: "Bot: 돈 쓰기 승인 필요" }, sound: "default" },
      cardId: "apr:1",
    });
    const jwt = (call?.headers.authorization ?? "").replace(/^bearer /, "");
    const [header, claims, signature] = jwt.split(".");
    expect(JSON.parse(Buffer.from(header ?? "", "base64url").toString())).toEqual({
      alg: "ES256",
      typ: "JWT",
      kid: "KEYID12345",
    });
    expect(JSON.parse(Buffer.from(claims ?? "", "base64url").toString())).toEqual({
      iss: "TEAMID1234",
      iat: 1_764_000_000,
    });
    expect(
      verify(
        "sha256",
        Buffer.from(`${header}.${claims}`),
        { key: publicKey, dsaEncoding: "ieee-p1363" },
        Buffer.from(signature ?? "", "base64url"),
      ),
    ).toBe(true);
  });

  it("maps provider answers to outcomes and uses the sandbox host when asked", async () => {
    const dir = tempDir();
    const { privateKey } = generateKeyPairSync("ec", { namedCurve: "P-256" });
    const keyPath = join(dir, "k.p8");
    writeFileSync(keyPath, privateKey.export({ type: "pkcs8", format: "pem" }));
    const origins: string[] = [];
    const answers = [
      { status: 410, body: '{"reason":"Unregistered"}' },
      { status: 400, body: '{"reason":"BadDeviceToken"}' },
      { status: 500, body: "" },
    ];
    const sender = new ApnsSender(
      { keyPath, keyId: "K", teamId: "T", topic: "t", sandbox: true },
      async (origin) => {
        origins.push(origin);
        return answers.shift() ?? { status: 200, body: "" };
      },
    );
    const push = { body: "b", cardId: "c" };
    expect(await sender.send("t1", push)).toBe("invalid_token");
    expect(await sender.send("t2", push)).toBe("invalid_token");
    expect(await sender.send("t3", push)).toBe("failed");
    expect(origins[0]).toBe("https://api.sandbox.push.apple.com");
  });
});

describe("FcmSender", () => {
  it("exchanges a signed service-account assertion for a token, then sends the notification", async () => {
    const dir = tempDir();
    const { privateKey, publicKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });
    const saPath = join(dir, "sa.json");
    writeFileSync(
      saPath,
      JSON.stringify({
        client_email: "push@demo-project.iam.gserviceaccount.com",
        project_id: "demo-project",
        private_key: privateKey.export({ type: "pkcs8", format: "pem" }),
      }),
    );
    const requests: Array<{ url: string; init: RequestInit }> = [];
    const http: FcmFetch = async (url, init) => {
      requests.push({ url, init });
      if (url === "https://oauth2.googleapis.com/token") {
        return Response.json({ access_token: "ya29.synthetic", expires_in: 3600 });
      }
      return Response.json({ name: "projects/demo-project/messages/1" });
    };
    const sender = new FcmSender({ serviceAccountPath: saPath }, http, () => 1_764_000_000_000);
    expect(
      await sender.send("device-token-1", { body: "Bot: 보내기 승인 필요", cardId: "apr:9" }),
    ).toBe("sent");
    await sender.send("device-token-2", { body: "x", cardId: "apr:10" });

    expect(requests.filter((r) => r.url.includes("oauth2"))).toHaveLength(1);
    const form = new URLSearchParams(String(requests[0]?.init.body));
    expect(form.get("grant_type")).toBe("urn:ietf:params:oauth:grant-type:jwt-bearer");
    const [h, c, s] = (form.get("assertion") ?? "").split(".");
    expect(JSON.parse(Buffer.from(c ?? "", "base64url").toString())).toMatchObject({
      iss: "push@demo-project.iam.gserviceaccount.com",
      scope: "https://www.googleapis.com/auth/firebase.messaging",
    });
    expect(
      verify("RSA-SHA256", Buffer.from(`${h}.${c}`), publicKey, Buffer.from(s ?? "", "base64url")),
    ).toBe(true);

    const send = requests[1];
    expect(send?.url).toBe("https://fcm.googleapis.com/v1/projects/demo-project/messages:send");
    expect(new Headers(send?.init.headers).get("authorization")).toBe("Bearer ya29.synthetic");
    expect(JSON.parse(String(send?.init.body))).toEqual({
      message: {
        token: "device-token-1",
        notification: { body: "Bot: 보내기 승인 필요" },
        data: { cardId: "apr:9" },
        android: { priority: "HIGH" },
      },
    });
  });

  it("treats UNREGISTERED as a dead token and other errors as failures", async () => {
    const dir = tempDir();
    const { privateKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });
    const saPath = join(dir, "sa.json");
    writeFileSync(
      saPath,
      JSON.stringify({
        client_email: "p@demo-project.iam.gserviceaccount.com",
        project_id: "demo-project",
        private_key: privateKey.export({ type: "pkcs8", format: "pem" }),
      }),
    );
    const sends = [
      new Response('{"error":{"details":[{"errorCode":"UNREGISTERED"}]}}', { status: 404 }),
      new Response("{}", { status: 500 }),
    ];
    const sender = new FcmSender({ serviceAccountPath: saPath }, async (url) =>
      url.includes("oauth2")
        ? Response.json({ access_token: "t", expires_in: 3600 })
        : (sends.shift() ?? new Response("{}")),
    );
    const push = { body: "b", cardId: "c" };
    expect(await sender.send("a", push)).toBe("invalid_token");
    expect(await sender.send("b", push)).toBe("failed");
  });
});

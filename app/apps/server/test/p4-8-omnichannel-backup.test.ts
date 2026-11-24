import { createCipheriv, createHash, randomBytes, scrypt } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { afterEach, describe, expect, it } from "vitest";
import {
  applyPostRestoreSafetyState,
  BOT_RUNTIME_STATE_FILENAME,
  CODEDEN_SQLITE_FILENAME,
  createEncryptedBackup,
  DESK_SERVER_LOCK_FILENAME,
  DESK_SQLITE_FILENAME,
  ENCRYPTED_BACKUP_SCHEMA_ID,
  isAllowedBackupPath,
  isSafeEncryptedBackupRelPath,
  MIN_BACKUP_PASSPHRASE_LENGTH,
  restoreEncryptedBackup,
  SERVER_LOCK_FILENAME,
} from "../src/bots/backup/encrypted-backup";
import {
  BOT_RECIPE_V2_SCHEMA_ID,
  exportBotRecipeV2,
  importBotRecipeV2,
  isPublicHttpsSkillUrl,
  MAX_BOT_RECIPE_V2_BYTES,
} from "../src/bots/backup/recipe-v2";
import {
  ActionTicketSchema,
  ActionTicketStore,
  authorizeChannelAction,
  buildMessengerCallbackData,
  buildSecretFreePushNotification,
  detectOutboundSecretLeak,
  GENERAL_TICKET_TTL_SECONDS,
  HIGH_RISK_TICKET_TTL_SECONDS,
  type PushPayload,
  parseMessengerCallbackData,
} from "../src/bots/omnichannel/omnichannel-tickets";
import { openDatabase } from "../src/db/client";

type AssertExactKeys<T, Expected extends PropertyKey> =
  Exclude<keyof T, Expected> extends never
    ? Exclude<Expected, keyof T> extends never
      ? true
      : never
    : never;

const PUSH_PAYLOAD_KEYS_EXACT: AssertExactKeys<
  PushPayload,
  "botName" | "kind" | "count" | "cardId"
> = true;

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  for (const dir of tempDirs.splice(0).reverse()) {
    rmSync(dir, { recursive: true, force: true });
  }
});

async function buildCraftedEncryptedBundle(
  outPath: string,
  passphrase: string,
  manifestObj: {
    schema: 1;
    files: Array<{ relativePath: string; sizeBytes: number; sha256: string }>;
  },
  filePayloads: Buffer[],
): Promise<void> {
  const manifestBuf = Buffer.from(JSON.stringify(manifestObj), "utf8");
  const manifestLen = Buffer.alloc(4);
  manifestLen.writeUInt32BE(manifestBuf.length, 0);
  const plaintext = Buffer.concat([manifestLen, manifestBuf, ...filePayloads]);
  const bundleIdBuf = randomBytes(8);
  const bundleId = bundleIdBuf.toString("hex");
  const dek = randomBytes(32);
  const salt = randomBytes(16);
  const kek = await new Promise<Buffer>((res, rej) =>
    scrypt(passphrase, salt, 32, { N: 32_768, r: 8, p: 1, maxmem: 64 * 1024 * 1024 }, (err, k) =>
      err ? rej(err) : res(k),
    ),
  );
  const wrapIv = randomBytes(12);
  const wrapCipher = createCipheriv("aes-256-gcm", kek, wrapIv);
  wrapCipher.setAAD(Buffer.from(`agentflow.backup.wrap.passphrase/1:${bundleId}`, "utf8"));
  const wrapCt = Buffer.concat([wrapCipher.update(dek), wrapCipher.final()]);
  const wrapTag = wrapCipher.getAuthTag();
  const header = {
    schema: ENCRYPTED_BACKUP_SCHEMA_ID,
    bundleId,
    chunkSizeBytes: Math.max(2048, plaintext.length),
    chunkCount: 1,
    plaintextBytes: plaintext.length,
    manifestSha256: createHash("sha256").update(manifestBuf).digest("hex"),
    createdAt: "2026-11-24T00:00:00.000Z",
    vaultIncluded: false,
    kdf: { algorithm: "scrypt", saltHex: salt.toString("hex"), N: 32_768, r: 8, p: 1 },
    wrappedKeys: [
      {
        slot: "passphrase",
        ivHex: wrapIv.toString("hex"),
        tagHex: wrapTag.toString("hex"),
        ciphertextHex: wrapCt.toString("hex"),
      },
    ],
  };
  const headerBuf = Buffer.from(JSON.stringify(header), "utf8");
  const headerSha = createHash("sha256").update(headerBuf).digest();
  const headerLen = Buffer.alloc(4);
  headerLen.writeUInt32BE(headerBuf.length, 0);
  const nonce = Buffer.alloc(12);
  bundleIdBuf.copy(nonce, 0, 0, 8);
  nonce.writeUInt32BE(0, 8);
  const aad = Buffer.alloc(13 + 32);
  bundleIdBuf.copy(aad, 0, 0, 8);
  aad.writeUInt32BE(0, 8);
  aad.writeUInt8(1, 12);
  headerSha.copy(aad, 13);
  const cipher = createCipheriv("aes-256-gcm", dek, nonce);
  cipher.setAAD(aad);
  const ct = Buffer.concat([cipher.update(plaintext), cipher.final()]);
  const tag = cipher.getAuthTag();
  const frameHead = Buffer.alloc(9);
  frameHead.writeUInt32BE(0, 0);
  frameHead.writeUInt8(1, 4);
  frameHead.writeUInt32BE(ct.length, 5);
  writeFileSync(
    outPath,
    Buffer.concat([Buffer.from("AFBK01\n", "utf8"), headerLen, headerBuf, frameHead, tag, ct]),
  );
}

describe("P4-8 Omnichannel ActionTicket, Channel Tiers & Secret-Free Push", () => {
  it("enforces single-use CAS, authoritative risk TTL, channel/device/epoch/payload bindings, duplicate approval protection, and estop voiding", () => {
    let nowSec = 1_700_000_000;
    const store = new ActionTicketStore({
      signingKey: randomBytes(32),
      nowSec: () => nowSec,
    });
    const payloadHash = createHash("sha256").update("send-email-1").digest("hex");
    store.registerApproval({
      approvalId: "appr-1",
      cardId: "card-1",
      botId: "bot-ops",
      payloadSha256: payloadHash,
      policyEpoch: 3,
      riskClass: "send",
    });
    expect(() =>
      store.registerApproval({
        approvalId: "appr-1",
        cardId: "card-1",
        botId: "bot-ops",
        payloadSha256: payloadHash,
        policyEpoch: 3,
        riskClass: "send",
      }),
    ).toThrow(/already exists/);

    const ticket = store.issueTicket({
      approvalId: "appr-1",
      action: "approve",
      channel: "mobile",
      deviceBinding: "ios-device-01",
    });
    expect(ticket.exp - nowSec).toBe(GENERAL_TICKET_TTL_SECONDS);
    expect(store.getIssuedTicket(ticket.ticketId)).toEqual(ticket);

    const cb = buildMessengerCallbackData(ticket.ticketId);
    expect(Buffer.byteLength(cb, "utf8")).toBeLessThanOrEqual(64);
    expect(parseMessengerCallbackData(cb)).toBe(ticket.ticketId);

    expect(
      store.consumeTicket(ticket, {
        channel: "desktop",
        deviceBinding: "ios-device-01",
        paired: true,
      }).code,
    ).toBe("channel_mismatch");

    expect(
      store.consumeTicket(ticket, {
        channel: "mobile",
        deviceBinding: "ios-device-한글",
        paired: true,
      }).code,
    ).toBe("device_binding_mismatch");

    expect(
      store.consumeTicket(
        { ...ticket, payloadSha256: "f".repeat(64) },
        {
          channel: "mobile",
          deviceBinding: "ios-device-01",
          paired: true,
        },
      ).code,
    ).toBe("invalid_mac");

    expect(
      store.consumeTicket(ticket, {
        nowSec: nowSec + GENERAL_TICKET_TTL_SECONDS,
        channel: "mobile",
        deviceBinding: "ios-device-01",
        paired: true,
      }).code,
    ).toBe("ticket_expired");

    const results = Array.from({ length: 100 }, () =>
      store.consumeTicket(ticket, {
        channel: "mobile",
        deviceBinding: "ios-device-01",
        paired: true,
      }),
    );
    expect(results.filter((r) => r.ok)).toHaveLength(1);
    expect(results.filter((r) => r.code === "ticket_already_used")).toHaveLength(99);
    expect(store.getApproval("appr-1")?.status).toBe("consumed");

    const finHash = createHash("sha256").update("wire-transfer").digest("hex");
    store.registerApproval({
      approvalId: "appr-fin",
      cardId: "card-fin",
      botId: "bot-ops",
      payloadSha256: finHash,
      policyEpoch: 4,
      riskClass: "financial",
    });
    const finTicket = store.issueTicket({
      approvalId: "appr-fin",
      action: "approve",
      channel: "mobile",
      deviceBinding: "ios-device-01",
    });
    expect(finTicket.exp - nowSec).toBe(HIGH_RISK_TICKET_TTL_SECONDS);

    expect(store.bumpPolicyEpoch("bot-ops", 5)).toBe(1);
    expect(store.getBotPolicyEpoch("bot-ops")).toBe(5);
    expect(() =>
      store.registerApproval({
        approvalId: "appr-stale-reg",
        cardId: "card-stale",
        botId: "bot-ops",
        payloadSha256: finHash,
        policyEpoch: 4,
        riskClass: "read",
      }),
    ).toThrow(/behind bot current epoch/);

    expect(
      store.consumeTicket(finTicket, {
        channel: "mobile",
        deviceBinding: "ios-device-01",
        paired: true,
        biometricVerified: true,
      }).code,
    ).toBe("policy_epoch_mismatch");

    nowSec += 10;
    store.registerApproval({
      approvalId: "appr-estop",
      cardId: "card-estop",
      botId: "bot-ops",
      payloadSha256: finHash,
      policyEpoch: 5,
      riskClass: "destructive",
    });
    const estopTicket = store.issueTicket({
      approvalId: "appr-estop",
      action: "approve",
      channel: "desktop",
      deviceBinding: "local-host",
    });
    expect(store.voidAllPending()).toBe(1);
    expect(
      store.consumeTicket(estopTicket, {
        channel: "desktop",
        deviceBinding: "local-host",
        paired: true,
      }).code,
    ).toBe("policy_epoch_mismatch");

    const boundedStore = new ActionTicketStore({
      signingKey: randomBytes(32),
      nowSec: () => nowSec,
      maxTrackedApprovals: 2,
      maxTrackedBots: 2,
    });
    boundedStore.registerApproval({
      approvalId: "cap-1",
      cardId: "c1",
      botId: "b1",
      payloadSha256: finHash,
      policyEpoch: 1,
      riskClass: "read",
    });
    const cap1Ticket = boundedStore.issueTicket({
      approvalId: "cap-1",
      action: "approve",
      channel: "desktop",
      deviceBinding: "local",
    });
    const cap1Consumed = boundedStore.consumeTicket(cap1Ticket, {
      channel: "desktop",
      deviceBinding: "local",
      paired: true,
    });
    expect(cap1Consumed).toMatchObject({
      ok: true,
      code: "consumed",
      approvalId: "cap-1",
      cardId: "c1",
      botId: "b1",
      action: "approve",
    });

    boundedStore.registerApproval({
      approvalId: "cap-2",
      cardId: "c2",
      botId: "b1",
      payloadSha256: finHash,
      policyEpoch: 1,
      riskClass: "read",
    });
    expect(() =>
      boundedStore.registerApproval({
        approvalId: "cap-3",
        cardId: "c3",
        botId: "b1",
        payloadSha256: finHash,
        policyEpoch: 1,
        riskClass: "read",
      }),
    ).toThrow(/Approval store capacity/);

    boundedStore.bumpPolicyEpoch("b1", 2);
    expect(boundedStore.getApproval("cap-2")?.status).toBe("void");
    boundedStore.registerApproval({
      approvalId: "cap-3-after-epoch",
      cardId: "c3",
      botId: "b1",
      payloadSha256: finHash,
      policyEpoch: 2,
      riskClass: "read",
    });
    boundedStore.registerApproval({
      approvalId: "cap-4-higher-epoch",
      cardId: "c4",
      botId: "b1",
      payloadSha256: finHash,
      policyEpoch: 3,
      riskClass: "read",
    });
    expect(boundedStore.getApproval("cap-3-after-epoch")?.status).toBe("void");

    boundedStore.registerApproval({
      approvalId: "cap-b2",
      cardId: "c5",
      botId: "b2",
      payloadSha256: finHash,
      policyEpoch: 1,
      riskClass: "read",
    });
    expect(() =>
      boundedStore.registerApproval({
        approvalId: "cap-b3",
        cardId: "c6",
        botId: "b3",
        payloadSha256: finHash,
        policyEpoch: 1,
        riskClass: "read",
      }),
    ).toThrow(/Tracked bot epoch capacity/);

    expect(() =>
      boundedStore.registerApproval({
        approvalId: "cap-zero-epoch",
        cardId: "c0",
        botId: "b1",
        payloadSha256: finHash,
        policyEpoch: 0,
        riskClass: "read",
      }),
    ).toThrow(/policyEpoch must be an integer >= 1/);

    expect(
      ActionTicketSchema.safeParse({
        ...cap1Ticket,
        policyEpoch: 0,
      }).success,
    ).toBe(false);

    expect(
      () =>
        new ActionTicketStore({
          signingKey: randomBytes(32),
          maxTrackedApprovals: Number.NaN,
        }),
    ).toThrow(/positive safe integer/);

    const dbDir = makeTempDir("afdesk-ticket-sqlite-");
    const ticketDbPath = join(dbDir, "tickets.db");
    const sqliteSigningKey = randomBytes(32);
    const db1 = new DatabaseSync(ticketDbPath);
    try {
      const sqlStore1 = new ActionTicketStore({
        signingKey: sqliteSigningKey,
        nowSec: () => nowSec,
        db: db1,
      });
      sqlStore1.registerApproval({
        approvalId: "sql-appr-1",
        cardId: "sql-card-1",
        botId: "bot-sql",
        payloadSha256: finHash,
        policyEpoch: 2,
        riskClass: "reversible_l2",
      });
      const sqlTicket = sqlStore1.issueTicket({
        approvalId: "sql-appr-1",
        action: "approve",
        channel: "telegram",
        deviceBinding: "tg-chat-99",
      });
      expect(sqlStore1.getIssuedTicket(sqlTicket.ticketId)?.ticketId).toBe(sqlTicket.ticketId);

      const db2 = new DatabaseSync(ticketDbPath);
      try {
        db2.exec(
          "CREATE TABLE IF NOT EXISTS bots (bot_id TEXT PRIMARY KEY, policy_epoch INTEGER NOT NULL CHECK (policy_epoch >= 1));",
        );
        db2
          .prepare("INSERT OR REPLACE INTO bots (bot_id, policy_epoch) VALUES (?, ?)")
          .run("bot-sql", 2);

        const sqlStore2 = new ActionTicketStore({
          signingKey: sqliteSigningKey,
          nowSec: () => nowSec,
          db: db2,
        });
        expect(sqlStore2.getBotPolicyEpoch("bot-sql")).toBe(2);
        expect(sqlStore2.getApproval("sql-appr-1")?.status).toBe("pending");

        db2.exec("BEGIN IMMEDIATE");
        try {
          const firstConsume = sqlStore2.consumeTicket(sqlTicket, {
            channel: "telegram",
            deviceBinding: "tg-chat-99",
            paired: true,
          });
          expect(firstConsume).toMatchObject({
            ok: true,
            code: "consumed",
            approvalId: "sql-appr-1",
            action: "approve",
          });
          db2.exec("COMMIT");
        } catch (err) {
          db2.exec("ROLLBACK");
          throw err;
        }

        const sqlStore3 = new ActionTicketStore({
          signingKey: sqliteSigningKey,
          nowSec: () => nowSec,
          db: db2,
        });
        expect(
          sqlStore3.consumeTicket(sqlTicket, {
            channel: "telegram",
            deviceBinding: "tg-chat-99",
            paired: true,
          }).code,
        ).toBe("ticket_already_used");
        expect(sqlStore3.getApproval("sql-appr-1")?.status).toBe("consumed");

        sqlStore3.registerApproval({
          approvalId: "sql-appr-p4-sync",
          cardId: "sql-card-2",
          botId: "bot-sql",
          payloadSha256: finHash,
          policyEpoch: 2,
          riskClass: "reversible_l2",
        });
        const syncTicket = sqlStore3.issueTicket({
          approvalId: "sql-appr-p4-sync",
          action: "approve",
          channel: "desktop",
          deviceBinding: "local-host",
        });
        db2.prepare("UPDATE bots SET policy_epoch = 3 WHERE bot_id = ?").run("bot-sql");
        expect(sqlStore3.getBotPolicyEpoch("bot-sql")).toBe(3);
        expect(
          sqlStore3.consumeTicket(syncTicket, {
            channel: "desktop",
            deviceBinding: "local-host",
            paired: true,
          }).code,
        ).toBe("policy_epoch_mismatch");

        sqlStore3.bumpPolicyEpoch("bot-sql", 5);
        const coreBotEpoch = db2
          .prepare("SELECT policy_epoch FROM bots WHERE bot_id = ?")
          .get("bot-sql") as { policy_epoch: number };
        expect(coreBotEpoch.policy_epoch).toBe(3);
        expect(sqlStore3.getBotPolicyEpoch("bot-sql")).toBe(5);
      } finally {
        db2.close();
      }
    } finally {
      db1.close();
    }
  });

  it("enforces channel tier authorization matrix and unpaired guest classification", () => {
    expect(
      authorizeChannelAction({
        channel: "desktop",
        paired: true,
        action: "approve",
        riskClass: "financial",
      }).allowed,
    ).toBe(true);

    expect(
      authorizeChannelAction({
        channel: "mobile",
        paired: true,
        biometricVerified: true,
        action: "approve",
        riskClass: "financial",
      }).allowed,
    ).toBe(true);
    expect(
      authorizeChannelAction({
        channel: "mobile",
        paired: true,
        biometricVerified: true,
        action: "approve",
        riskClass: "raw_backup",
      }).allowed,
    ).toBe(false);
    expect(
      authorizeChannelAction({
        channel: "mobile",
        paired: true,
        biometricVerified: true,
        action: "approve",
        riskClass: "permission_change",
      }).allowed,
    ).toBe(false);
    expect(
      authorizeChannelAction({
        channel: "mobile",
        paired: true,
        biometricVerified: false,
        action: "approve",
        riskClass: "destructive",
      }),
    ).toMatchObject({ allowed: false, code: "biometric_required" });
    expect(
      authorizeChannelAction({
        channel: "mobile",
        paired: true,
        biometricVerified: false,
        action: "approve",
        riskClass: "send",
      }).allowed,
    ).toBe(true);

    for (const ch of ["telegram", "slack", "discord"] as const) {
      expect(
        authorizeChannelAction({
          channel: ch,
          paired: true,
          action: "approve",
          riskClass: "financial",
        }).allowed,
      ).toBe(false);
      expect(
        authorizeChannelAction({
          channel: ch,
          paired: true,
          action: "approve",
          riskClass: "credential_fill",
        }).allowed,
      ).toBe(false);
      expect(
        authorizeChannelAction({
          channel: ch,
          paired: true,
          action: "approve",
          riskClass: "af_delegate_tainted",
        }).allowed,
      ).toBe(false);
      expect(
        authorizeChannelAction({
          channel: ch,
          paired: true,
          action: "approve",
          riskClass: "reversible_l2",
        }).allowed,
      ).toBe(true);
      expect(
        authorizeChannelAction({
          channel: ch,
          paired: true,
          action: "deny",
          riskClass: "financial",
        }).allowed,
      ).toBe(true);
      expect(
        authorizeChannelAction({
          channel: ch,
          paired: true,
          action: "estop_engage",
          riskClass: "estop_engage",
        }).allowed,
      ).toBe(true);
      expect(
        authorizeChannelAction({
          channel: ch,
          paired: false,
          action: "approve",
          riskClass: "reversible_l2",
        }),
      ).toMatchObject({ allowed: false, trustLevel: "guest", code: "unpaired_guest_sender" });
    }

    const store = new ActionTicketStore({
      signingKey: randomBytes(32),
      nowSec: () => 1_700_000_000,
    });
    const h = createHash("sha256").update("pay").digest("hex");
    store.registerApproval({
      approvalId: "tg-fin",
      cardId: "card-tg",
      botId: "bot-pay",
      payloadSha256: h,
      policyEpoch: 1,
      riskClass: "financial",
    });
    const tgTicket = store.issueTicket({
      approvalId: "tg-fin",
      action: "approve",
      channel: "telegram",
      deviceBinding: "tg-user-99",
    });
    expect(
      store.consumeTicket(tgTicket, {
        channel: "telegram",
        deviceBinding: "tg-user-99",
        paired: true,
      }).code,
    ).toBe("channel_tier_denied");
  });

  it("enforces compile-time & runtime secret-free PushPayload and blocks secret leaks including Telegram/Discord/Google tokens", () => {
    expect(PUSH_PAYLOAD_KEYS_EXACT).toBe(true);
    const safe = buildSecretFreePushNotification({
      botName: "Chief of Staff",
      kind: "approval",
      count: 2,
      cardId: "card-42",
    });
    expect(safe.body).toBe("Chief of Staff: 작업 승인 필요 (2건)");

    expect(() =>
      buildSecretFreePushNotification({
        botName: "Chief of Staff",
        kind: "approval",
        cardId: "card-42",
        freeText: "$5000 to alice@example.com",
      } as unknown as PushPayload),
    ).toThrow(/Invalid push payload/);

    const fixtureSecret = "super-secret-invoice-token-9988";
    expect(() =>
      buildSecretFreePushNotification(
        { botName: `Bot ghp_${"A1b2C3d4E5f6G7h8I9j0K1l2"}`, kind: "approval", cardId: "c1" },
        [fixtureSecret],
      ),
    ).toThrow(/leak detector/);

    expect(detectOutboundSecretLeak("123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw")).toBe(
      "telegram_bot_token",
    );
    expect(detectOutboundSecretLeak("ya29.a0AfH6SMBx1234567890abcdef")).toBe("google_oauth_token");
    expect(detectOutboundSecretLeak("whsec_abcdef1234567890abcd")).toBe("webhook_secret");
    expect(
      detectOutboundSecretLeak(Buffer.from(fixtureSecret, "utf8").toString("base64"), [
        fixtureSecret,
      ]),
    ).toBe("forbidden_secret_base64");
  });
});

describe("P4-8 BotRecipeV2 Export/Import & Streaming Encrypted Backup", () => {
  it("sanitizes BotRecipeV2 on export, blocks leaked oauth/Telegram/private skill URLs, blocks ToxicSkills tree-hash mismatch, and forces L0 + paused on import", async () => {
    const skillSourceUrl = ["https:", "", "github.com/agentflow/skills-verified.git"].join("/");
    const privateSkillUrl = ["https:", "", "192.168.1.50/internal/skills.git"].join("/");
    const privateHookUrl = ["http:", "", "192.168.1.40:8080/internal-hook"].join("/");
    const validCommit = "a".repeat(40);
    const validTree = "b".repeat(64);
    const precheckSource = "echo /Users/alice/check.sh && echo ok";

    const baseSource = {
      name: "Media QA Bot",
      role: "Inspect frames from /Users/alice/media for alice@company.com on macbook-namdoo",
      category: "shorts" as const,
      soulTemplate: `Never leak ${privateHookUrl} or C:\\Users\\alice\\secret.txt`,
      capabilityRequests: [{ capability: "fs.read", reason: "Read render outputs" }],
      connectorRequirements: [{ connectorId: "youtube", access: "read" as const }],
      skills: [
        {
          skillId: "frame-qa",
          source: skillSourceUrl,
          gitCommit: validCommit,
          treeSha256: validTree,
        },
      ],
      routines: [
        {
          name: "Hourly QA",
          triggerKind: "cron",
          cron: "0 * * * *",
          instruction: "Check new clips",
          precheck: { source: precheckSource },
        },
      ],
      deliverableSpecs: [{ type: "contact_sheet", signoff: "required" as const }],
      vaultRefs: ["vault:yt-api-key"],
      oauthTokens: { youtube: "my-private-oauth-val-9988" },
      webhookUrls: [privateHookUrl],
      webhookSigningKeys: ["whsec_1234567890abcdef"],
      memoryNotes: [{ id: "n1", content: "private owner note" }],
      roomHistory: [{ msg: "private room chat" }],
      usageStats: { tokens: 99999 },
      approvalHistory: [{ id: "ap1" }],
      pairings: [{ deviceId: "iphone-1" }],
      autonomyLevel: 3,
      hostnames: ["macbook-namdoo"],
    };

    const exported = exportBotRecipeV2(baseSource);
    expect(exported.recipe.schema).toBe(BOT_RECIPE_V2_SCHEMA_ID);
    const rawExported = JSON.stringify(exported.recipe);
    expect(rawExported).not.toContain("/Users/alice");
    expect(rawExported).not.toContain("alice@company.com");
    expect(rawExported).not.toContain("192.168.1.40");
    expect(rawExported).not.toContain("macbook-namdoo");

    expect(() =>
      exportBotRecipeV2({
        ...baseSource,
        soulTemplate: "Accidentally pasted my-private-oauth-val-9988 into SOUL",
      }),
    ).toThrow(/Export blocked/);

    const publicWebhookUrl = ["https:", "", "hooks.example.com/services/T123/B456/secret"].join(
      "/",
    );
    expect(() =>
      exportBotRecipeV2({
        ...baseSource,
        webhookUrls: [publicWebhookUrl],
        soulTemplate: `Accidentally pasted ${publicWebhookUrl} into SOUL`,
      }),
    ).toThrow(/Export blocked: sanitized recipe contains secret/);

    expect(() =>
      exportBotRecipeV2({
        ...baseSource,
        soulTemplate: "tg 123456789:AAHdqTcvCH1vGWJxfSeofSAs0K5PALDsaw",
      }),
    ).toThrow(/telegram_bot_token/);

    expect(() =>
      exportBotRecipeV2({
        ...baseSource,
        skills: [
          {
            skillId: "priv",
            source: privateSkillUrl,
            gitCommit: validCommit,
            treeSha256: validTree,
          },
        ],
      }),
    ).toThrow(/private or invalid/);

    await expect(importBotRecipeV2({ ...exported.recipe, autonomyLevel: 3 })).rejects.toThrow(
      /import rejected/,
    );
    await expect(importBotRecipeV2("x".repeat(MAX_BOT_RECIPE_V2_BYTES + 1))).rejects.toThrow(
      /exceeds/,
    );
    await expect(
      importBotRecipeV2({
        ...exported.recipe,
        skills: [
          {
            skillId: "bad-branch",
            source: skillSourceUrl,
            gitCommit: "main",
            treeSha256: validTree,
          },
        ],
      }),
    ).rejects.toThrow(/import rejected/);
    await expect(
      importBotRecipeV2(exported.recipe, {
        verifySkillPin: () => ({
          actualCommit: validCommit,
          actualTreeSha256: "c".repeat(64),
        }),
      }),
    ).rejects.toThrow(/ToxicSkills/);

    const imported = await importBotRecipeV2(JSON.stringify(exported.recipe), {
      verifySkillPin: () => ({
        actualCommit: validCommit,
        actualTreeSha256: validTree,
      }),
    });
    expect(imported.autonomyLevel).toBe(0);
    expect(imported.defaultGuardMode).toBe("ask_every_time");
    expect(imported.connectedConnectors).toEqual([]);
    expect(imported.grantedCapabilities).toEqual([]);
    expect(imported.routines[0]?.status).toBe("paused");
    expect(imported.routines[0]?.precheckEnabled).toBe(false);
    expect(imported.codeExecutedOnImport).toBe(false);
  });

  it("streams multi-chunk AES-256-GCM backup/restore with SQLite VACUUM INTO snapshot, allowlist filtering, real desk.db post-restore sanitization, and 0-write fail-closed guarantees", async () => {
    const srcDir = makeTempDir("afdesk-enc-src-");
    const outDir = makeTempDir("afdesk-enc-out-");
    const afLedgerDir = join(srcDir, ".agent-flow");
    mkdirSync(afLedgerDir, { recursive: true });
    writeFileSync(join(afLedgerDir, "ledger.txt"), "AF_ONLY_LEDGER", "utf8");
    mkdirSync(join(srcDir, "vault"), { recursive: true });
    writeFileSync(join(srcDir, "vault", "secret.bin"), "EXCLUDED_BY_DEFAULT", "utf8");
    mkdirSync(join(srcDir, "bots", "chief", "workspace"), { recursive: true });
    mkdirSync(join(srcDir, "bots", "chief", "browser-profile"), { recursive: true });
    writeFileSync(
      join(srcDir, "bots", "chief", "browser-profile", "Cookies"),
      "CHROME_SESSION_COOKIE_SECRET",
      "utf8",
    );
    mkdirSync(join(srcDir, "Local Storage", "leveldb"), { recursive: true });
    writeFileSync(join(srcDir, "Local Storage", "leveldb", "000001.ldb"), "SESSION_DATA", "utf8");
    mkdirSync(join(srcDir, "deliverables", "network"), { recursive: true });
    writeFileSync(join(srcDir, "deliverables", "network", "diagram.png"), "PNG_OK", "utf8");
    mkdirSync(join(srcDir, "workspaces", "x", "trade-journal"), { recursive: true });
    writeFileSync(join(srcDir, "workspaces", "x", "trade-journal", "log.md"), "JOURNAL_OK", "utf8");

    const srcDeskDbPath = join(srcDir, DESK_SQLITE_FILENAME);
    const ticketSigningKey = randomBytes(32);
    const livePayloadSha = createHash("sha256").update("wire-100-usd").digest("hex");
    let preBackupTicket: ReturnType<ActionTicketStore["issueTicket"]>;
    const srcDb = new DatabaseSync(srcDeskDbPath);
    try {
      srcDb.exec("PRAGMA journal_mode = WAL;");
      srcDb.exec(`
        CREATE TABLE provider_bindings (
          binding_id TEXT PRIMARY KEY,
          harness TEXT NOT NULL,
          model TEXT NOT NULL,
          auth_mode TEXT NOT NULL
        );
        CREATE TABLE bots (
          bot_id TEXT PRIMARY KEY,
          slug TEXT NOT NULL UNIQUE,
          display_name TEXT NOT NULL,
          kind TEXT NOT NULL,
          role TEXT NOT NULL,
          soul_sha256 TEXT NOT NULL,
          binding_id TEXT NOT NULL REFERENCES provider_bindings(binding_id),
          policy_epoch INTEGER NOT NULL DEFAULT 1 CHECK (policy_epoch >= 1),
          state TEXT NOT NULL DEFAULT 'active',
          created_at INTEGER NOT NULL,
          updated_at INTEGER NOT NULL
        );
        CREATE TABLE bot_approvals (
          approval_id TEXT PRIMARY KEY,
          bot_id TEXT NOT NULL REFERENCES bots(bot_id),
          run_id TEXT NOT NULL,
          action_id TEXT NOT NULL,
          action_class TEXT NOT NULL,
          payload_sha256 TEXT NOT NULL,
          policy_epoch INTEGER NOT NULL CHECK (policy_epoch >= 1),
          status TEXT NOT NULL CHECK (status IN ('pending','approved','denied','consumed','expired','void')),
          created_at INTEGER NOT NULL,
          expires_at INTEGER NOT NULL,
          consumed_at INTEGER
        );
        CREATE TABLE p4_room_approvals (
          approval_id TEXT PRIMARY KEY,
          room_id TEXT NOT NULL,
          chain_id TEXT NOT NULL,
          bot_id TEXT NOT NULL,
          action_class TEXT NOT NULL,
          payload_sha256 TEXT NOT NULL,
          policy_epoch INTEGER NOT NULL CHECK (policy_epoch >= 1),
          status TEXT NOT NULL CHECK (status IN ('approved', 'consumed', 'void')),
          created_at INTEGER NOT NULL,
          expires_at INTEGER NOT NULL,
          consumed_at INTEGER
        );
        CREATE TABLE af_delegation_approvals (
          approval_id TEXT PRIMARY KEY,
          bot_id TEXT NOT NULL,
          repo_id TEXT NOT NULL,
          task_sha256 TEXT NOT NULL,
          expires_at INTEGER,
          consumed_at INTEGER
        );
        CREATE TABLE trigger_routine_state (
          routine_id TEXT PRIMARY KEY,
          last_precheck_sha256 TEXT,
          consecutive_precheck_failures INTEGER NOT NULL DEFAULT 0,
          state TEXT NOT NULL CHECK (state IN ('enabled', 'paused', 'needs_you'))
        );
        CREATE TABLE bot_runs (
          run_id TEXT PRIMARY KEY,
          bot_id TEXT NOT NULL,
          state TEXT NOT NULL CHECK (state IN (
            'QUEUED','PRECHECK','QUIET_SKIP','RUNNING','WAITING_APPROVAL','WAITING_HUMAN_WALL',
            'WAITING_DELEGATION','VERIFYING','AWAITING_SIGNOFF','DONE','NEEDS_YOU','FAILED',
            'CANCELLED','ESTOPPED'
          ))
        );
        CREATE TABLE bot_run_steps (
          step_id TEXT PRIMARY KEY,
          run_id TEXT NOT NULL REFERENCES bot_runs(run_id),
          state TEXT NOT NULL CHECK (state IN (
            'planned','gated','executing','succeeded','failed','uncertain','skipped','blocked_wall'
          ))
        );
        CREATE TABLE vault_uses (
          use_id TEXT PRIMARY KEY,
          bot_id TEXT NOT NULL,
          status TEXT NOT NULL
        );
        CREATE TABLE bot_guards (
          bot_id TEXT NOT NULL REFERENCES bots(bot_id),
          guard TEXT NOT NULL,
          mode TEXT NOT NULL CHECK (mode IN ('ask_every_time','daily_allowance','deny')),
          daily_cap INTEGER,
          per_action_cap_minor INTEGER,
          tz TEXT NOT NULL,
          PRIMARY KEY (bot_id, guard)
        );
        CREATE TABLE bot_guard_ledger (
          bot_id TEXT NOT NULL REFERENCES bots(bot_id),
          guard TEXT NOT NULL,
          day_key TEXT NOT NULL,
          used INTEGER NOT NULL DEFAULT 0 CHECK (used >= 0),
          PRIMARY KEY (bot_id, guard, day_key)
        );
        CREATE TABLE af_delegations (
          delegation_id TEXT PRIMARY KEY,
          request_id TEXT NOT NULL UNIQUE,
          bot_id TEXT NOT NULL,
          run_id TEXT NOT NULL,
          step_id TEXT NOT NULL,
          repo_id TEXT NOT NULL,
          task_sha256 TEXT NOT NULL,
          repeat_failed_task_key TEXT NOT NULL,
          taint INTEGER NOT NULL CHECK (taint IN (0, 1)),
          af_run_id TEXT,
          status TEXT NOT NULL
        );
        CREATE TABLE p4_rooms (
          room_id TEXT PRIMARY KEY,
          name TEXT NOT NULL,
          mode TEXT NOT NULL,
          coordinator_bot_id TEXT,
          state TEXT NOT NULL CHECK (state IN ('IDLE', 'ROUTING', 'TURN_ACTIVE', 'AWAITING_OWNER', 'HALTED_LOOP', 'HALTED_BUDGET', 'ESTOPPED')),
          turn_owner TEXT,
          turn_seq INTEGER NOT NULL,
          turn_deadline INTEGER,
          policy_epoch INTEGER NOT NULL CHECK (policy_epoch >= 1),
          max_hops INTEGER NOT NULL,
          chain_token_budget INTEGER NOT NULL,
          active_chain_id TEXT,
          active_turn_body TEXT,
          active_turn_envelope_xml TEXT,
          pending_bot_id TEXT,
          pending_from_bot_id TEXT,
          pending_delivery_body TEXT,
          pending_delivery_envelope_xml TEXT,
          pending_is_lease_retry INTEGER NOT NULL,
          pending_pipeline_targets_json TEXT NOT NULL,
          pending_pipeline_index INTEGER NOT NULL,
          standup_next_index INTEGER NOT NULL,
          lease_retry_bot_id TEXT,
          lease_retry_count INTEGER NOT NULL,
          interrupt_requested INTEGER NOT NULL,
          ingress_queue_json TEXT NOT NULL,
          recent_route_timestamps_json TEXT NOT NULL
        );
        CREATE TABLE p4_room_chains (
          chain_id TEXT PRIMARY KEY,
          room_id TEXT NOT NULL,
          status TEXT NOT NULL CHECK (status IN ('open', 'closed', 'halted'))
        );
        CREATE TABLE desk_flags (
          key TEXT PRIMARY KEY,
          value TEXT NOT NULL,
          updated_at INTEGER NOT NULL
        );
      `);
      srcDb
        .prepare(
          "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode) VALUES (?, ?, ?, ?)",
        )
        .run("pb-1", "claude-code", "claude-sonnet-4-6", "host_cli_login");
      srcDb
        .prepare(
          `INSERT INTO bots
           (bot_id, slug, display_name, kind, role, soul_sha256, binding_id, policy_epoch, state, created_at, updated_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          "chief",
          "chief",
          "Chief of Staff",
          "primary",
          "ops",
          "a".repeat(64),
          "pb-1",
          7,
          "active",
          1000,
          1000,
        );
      srcDb
        .prepare(
          `INSERT INTO bots
           (bot_id, slug, display_name, kind, role, soul_sha256, binding_id, policy_epoch, state, created_at, updated_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          "constructor",
          "constructor",
          "Proto Test Bot",
          "specialist",
          "ops",
          "b".repeat(64),
          "pb-1",
          2,
          "active",
          1000,
          1000,
        );
      srcDb
        .prepare(
          `INSERT INTO bot_approvals
           (approval_id, bot_id, run_id, action_id, action_class, payload_sha256, policy_epoch, status, created_at, expires_at, consumed_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          "ba-pending",
          "chief",
          "r1",
          "a1",
          "send",
          livePayloadSha,
          7,
          "pending",
          1000,
          2000,
          null,
        );
      srcDb
        .prepare(
          `INSERT INTO bot_approvals
           (approval_id, bot_id, run_id, action_id, action_class, payload_sha256, policy_epoch, status, created_at, expires_at, consumed_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          "ba-approved",
          "chief",
          "r1",
          "a2",
          "send",
          livePayloadSha,
          7,
          "approved",
          1000,
          2000,
          null,
        );
      srcDb
        .prepare(
          `INSERT INTO bot_approvals
           (approval_id, bot_id, run_id, action_id, action_class, payload_sha256, policy_epoch, status, created_at, expires_at, consumed_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          "ba-consumed",
          "chief",
          "r0",
          "a0",
          "send",
          livePayloadSha,
          6,
          "consumed",
          1000,
          2000,
          1500,
        );
      srcDb
        .prepare(
          `INSERT INTO p4_room_approvals
           (approval_id, room_id, chain_id, bot_id, action_class, payload_sha256, policy_epoch, status, created_at, expires_at, consumed_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          "ra-approved",
          "rm1",
          "ch1",
          "chief",
          "bot_contact",
          livePayloadSha,
          7,
          "approved",
          1000,
          2000,
          null,
        );
      srcDb
        .prepare(
          `INSERT INTO af_delegation_approvals
           (approval_id, bot_id, repo_id, task_sha256, expires_at, consumed_at)
           VALUES (?, ?, ?, ?, ?, ?)`,
        )
        .run("da-open", "chief", "repo-1", livePayloadSha, 2000, null);
      srcDb
        .prepare(
          `INSERT INTO af_delegation_approvals
           (approval_id, bot_id, repo_id, task_sha256, expires_at, consumed_at)
           VALUES (?, ?, ?, ?, ?, ?)`,
        )
        .run("da-used", "chief", "repo-1", livePayloadSha, 2000, 1500);
      srcDb
        .prepare(
          "INSERT INTO trigger_routine_state (routine_id, last_precheck_sha256, consecutive_precheck_failures, state) VALUES (?, ?, ?, ?)",
        )
        .run("rt-1", null, 0, "enabled");
      srcDb
        .prepare("INSERT INTO bot_runs (run_id, bot_id, state) VALUES (?, ?, ?)")
        .run("run-active", "chief", "RUNNING");
      srcDb
        .prepare("INSERT INTO bot_runs (run_id, bot_id, state) VALUES (?, ?, ?)")
        .run("run-done", "chief", "DONE");
      srcDb
        .prepare("INSERT INTO bot_run_steps (step_id, run_id, state) VALUES (?, ?, ?)")
        .run("step-exec", "run-active", "executing");
      srcDb
        .prepare("INSERT INTO vault_uses (use_id, bot_id, status) VALUES (?, ?, ?)")
        .run("vu-1", "chief", "pending");
      srcDb
        .prepare("INSERT INTO vault_uses (use_id, bot_id, status) VALUES (?, ?, ?)")
        .run("vu-2", "chief", "claimed");
      srcDb
        .prepare("INSERT INTO vault_uses (use_id, bot_id, status) VALUES (?, ?, ?)")
        .run("vu-3", "chief", "committed");
      srcDb
        .prepare(
          "INSERT INTO bot_guards (bot_id, guard, mode, daily_cap, per_action_cap_minor, tz) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .run("chief", "send:email", "daily_allowance", 10, null, "UTC");
      srcDb
        .prepare("INSERT INTO bot_guard_ledger (bot_id, guard, day_key, used) VALUES (?, ?, ?, ?)")
        .run("chief", "send:email", "2026-11-24", 2);
      srcDb
        .prepare(
          `INSERT INTO af_delegations
           (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          "del-running",
          "req-1",
          "chief",
          "r1",
          "s1",
          "repo-1",
          livePayloadSha,
          "k1",
          0,
          "af-1",
          "RUNNING",
        );
      srcDb
        .prepare(
          `INSERT INTO af_delegations
           (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          "del-done",
          "req-2",
          "chief",
          "r0",
          "s0",
          "repo-1",
          livePayloadSha,
          "k0",
          0,
          "af-0",
          "DONE_VERIFIED",
        );
      srcDb
        .prepare(
          `INSERT INTO p4_rooms (
             room_id, name, mode, coordinator_bot_id, state, turn_owner, turn_seq, turn_deadline,
             policy_epoch, max_hops, chain_token_budget, active_chain_id, active_turn_body,
             active_turn_envelope_xml, pending_bot_id, pending_from_bot_id, pending_delivery_body,
             pending_delivery_envelope_xml, pending_is_lease_retry, pending_pipeline_targets_json,
             pending_pipeline_index, standup_next_index, lease_retry_bot_id, lease_retry_count,
             interrupt_requested, ingress_queue_json, recent_route_timestamps_json
           ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          "rm-1",
          "Ops Room",
          "coordinator",
          "chief",
          "TURN_ACTIVE",
          "chief",
          3,
          99999,
          4,
          6,
          10000,
          "ch-open",
          "turn-body",
          "<env/>",
          "chief",
          "chief",
          "pending-body",
          "<env/>",
          0,
          '["chief"]',
          1,
          0,
          null,
          0,
          0,
          '[{"msg":"queued"}]',
          "[]",
        );
      srcDb
        .prepare("INSERT INTO p4_room_chains (chain_id, room_id, status) VALUES (?, ?, ?)")
        .run("ch-open", "rm-1", "open");
      srcDb
        .prepare("INSERT INTO desk_flags (key, value, updated_at) VALUES (?, ?, ?)")
        .run("estop", "0", 1000);

      const srcTicketStore = new ActionTicketStore({
        signingKey: ticketSigningKey,
        nowSec: () => 1_760_000_000,
        db: srcDb,
      });
      srcTicketStore.registerApproval({
        approvalId: "ta-pending",
        cardId: "card-live",
        botId: "chief",
        payloadSha256: livePayloadSha,
        policyEpoch: 7,
        riskClass: "financial",
      });
      preBackupTicket = srcTicketStore.issueTicket({
        approvalId: "ta-pending",
        action: "approve",
        channel: "desktop",
        deviceBinding: "local-host",
      });

      writeFileSync(
        join(srcDir, "bots", "chief", "workspace", "v1..2.md"),
        `# Report\n${"R".repeat(3000)}`,
        "utf8",
      );
      writeFileSync(
        join(srcDir, BOT_RUNTIME_STATE_FILENAME),
        JSON.stringify({
          bots: [{ botId: "chief", policyEpoch: 7 }],
          approvals: [{ approvalId: "ap-1", status: "pending" }],
          tickets: [{ ticketId: "tk-1", status: "pending" }],
          vaultUses: [
            { useId: "vu-1", status: "pending" },
            { useId: "vu-2", status: "claimed" },
            { useId: "vu-3", status: "committed" },
          ],
          routines: [{ routineId: "rt-1", status: "active" }],
        }),
        "utf8",
      );

      await expect(
        createEncryptedBackup({
          sourceDir: srcDir,
          outputFilePath: join(outDir, "short-pass.afbk"),
          passphrase: "short-11-ch",
        }),
      ).rejects.toThrow(new RegExp(`at least ${MIN_BACKUP_PASSPHRASE_LENGTH} characters`));

      const bundlePath = join(outDir, "backup.afbk");
      const keychainKey = randomBytes(32);
      const created = await createEncryptedBackup({
        sourceDir: srcDir,
        outputFilePath: bundlePath,
        passphrase: "correct-horse-battery-staple",
        keychainKey,
        chunkSizeBytes: 2048,
      });

      expect(isPublicHttpsSkillUrl(["https:", "", "0.1.2.3/s.git"].join("/"))).toBe(false);
      expect(isPublicHttpsSkillUrl(["https:", "", "198.18.0.1/s.git"].join("/"))).toBe(false);
      expect(isPublicHttpsSkillUrl(["https:", "", "[::7f00:1]/s.git"].join("/"))).toBe(false);
      expect(isSafeEncryptedBackupRelPath(".Agent-Flow/runs.jsonl")).toBe(false);
      expect(isSafeEncryptedBackupRelPath(".GIT/config")).toBe(false);
      expect(isAllowedBackupPath("desk.db-wal", false)).toBe(false);
      expect(isAllowedBackupPath("desk.db-shm", false)).toBe(false);
      expect(isAllowedBackupPath("bots/chief/browser-profile/Cookies", false)).toBe(false);
      expect(isAllowedBackupPath("vault/secret.bin", false)).toBe(false);
      expect(isAllowedBackupPath("vault/secret.bin", true)).toBe(true);

      expect(created.header.kdf.N).toBe(32_768);
      expect(created.header.chunkCount).toBeGreaterThanOrEqual(3);
      expect(created.header.vaultIncluded).toBe(false);
      expect(created.excludedPaths).toContain(".agent-flow");
      expect(created.excludedPaths).toContain("vault");
      expect(created.excludedPaths).toContain("bots/chief/browser-profile");
      expect(created.manifest.files.map((f) => f.relativePath)).toEqual([
        BOT_RUNTIME_STATE_FILENAME,
        "bots/chief/workspace/v1..2.md",
        "deliverables/network/diagram.png",
        DESK_SQLITE_FILENAME,
        "workspaces/x/trade-journal/log.md",
      ]);

      const targetBadEpoch = makeTempDir("afdesk-enc-bad-epoch-");
      await expect(
        restoreEncryptedBackup({
          bundleFilePath: bundlePath,
          targetDir: targetBadEpoch,
          passphrase: "correct-horse-battery-staple",
          livePolicyEpochs: { chief: Number.NaN },
        }),
      ).rejects.toThrow(/Invalid livePolicyEpochs/);
      expect(readdirSync(targetBadEpoch)).toEqual([]);

      const restoreOkDir = makeTempDir("afdesk-enc-restore-ok-");
      const restored = await restoreEncryptedBackup({
        bundleFilePath: bundlePath,
        targetDir: restoreOkDir,
        passphrase: "correct-horse-battery-staple",
        livePolicyEpochs: { chief: 12 },
        liveEstopActive: true,
      });
      expect(restored.restoredFileCount).toBe(5);
      expect(restored.sqliteSanitization).toMatchObject({
        sanitizedDeskDb: true,
        bumpedBotEpochs: { chief: 13, constructor: 3 },
        bumpedRoomEpochs: { "rm-1": 5 },
        voidedApprovals: 5,
        voidedTickets: 1,
        uncertainVaultUses: 2,
        pausedRoutines: 1,
        estoppedRuns: 1,
        uncertainRunSteps: 1,
        cancelledDelegations: 1,
        estoppedRooms: 1,
        haltedRoomChains: 1,
      });
      expect(restored.sqliteSanitization?.saturatedGuardLedgers).toBeGreaterThanOrEqual(3);
      expect(existsSync(join(restoreOkDir, "vault", "secret.bin"))).toBe(false);
      expect(existsSync(join(restoreOkDir, ".agent-flow"))).toBe(false);
      expect(existsSync(join(restoreOkDir, "bots", "chief", "browser-profile", "Cookies"))).toBe(
        false,
      );
      expect(existsSync(join(restoreOkDir, "desk.db-wal"))).toBe(false);
      expect(
        readFileSync(join(restoreOkDir, "deliverables", "network", "diagram.png"), "utf8"),
      ).toBe("PNG_OK");
      expect(
        readFileSync(join(restoreOkDir, "workspaces", "x", "trade-journal", "log.md"), "utf8"),
      ).toBe("JOURNAL_OK");

      const restoredDb = new DatabaseSync(join(restoreOkDir, DESK_SQLITE_FILENAME));
      try {
        const botRows = restoredDb
          .prepare("SELECT bot_id, policy_epoch FROM bots ORDER BY bot_id")
          .all() as Array<{ bot_id: string; policy_epoch: number }>;
        expect(botRows).toEqual([
          { bot_id: "chief", policy_epoch: 13 },
          { bot_id: "constructor", policy_epoch: 3 },
        ]);

        const approvalStatuses = restoredDb
          .prepare("SELECT approval_id, status FROM bot_approvals ORDER BY approval_id")
          .all() as Array<{ approval_id: string; status: string }>;
        expect(approvalStatuses).toEqual([
          { approval_id: "ba-approved", status: "void" },
          { approval_id: "ba-consumed", status: "consumed" },
          { approval_id: "ba-pending", status: "void" },
        ]);

        const roomApproval = restoredDb
          .prepare("SELECT approval_id, status FROM p4_room_approvals")
          .all() as Array<{ approval_id: string; status: string }>;
        expect(roomApproval).toEqual([{ approval_id: "ra-approved", status: "void" }]);

        const delegApprovals = restoredDb
          .prepare("SELECT approval_id, consumed_at FROM af_delegation_approvals")
          .all() as Array<{ approval_id: string; consumed_at: number | null }>;
        expect(delegApprovals).toEqual([{ approval_id: "da-used", consumed_at: 1500 }]);

        const triggerRoutine = restoredDb
          .prepare("SELECT routine_id, state FROM trigger_routine_state")
          .all() as Array<{ routine_id: string; state: string }>;
        expect(triggerRoutine).toEqual([{ routine_id: "rt-1", state: "paused" }]);

        const runs = restoredDb
          .prepare("SELECT run_id, state FROM bot_runs ORDER BY run_id")
          .all() as Array<{ run_id: string; state: string }>;
        expect(runs).toEqual([
          { run_id: "run-active", state: "ESTOPPED" },
          { run_id: "run-done", state: "DONE" },
        ]);

        const steps = restoredDb
          .prepare("SELECT step_id, state FROM bot_run_steps")
          .all() as Array<{ step_id: string; state: string }>;
        expect(steps).toEqual([{ step_id: "step-exec", state: "uncertain" }]);

        const vaultUseStatuses = restoredDb
          .prepare("SELECT use_id, status FROM vault_uses ORDER BY use_id")
          .all() as Array<{ use_id: string; status: string }>;
        expect(vaultUseStatuses).toEqual([
          { use_id: "vu-1", status: "uncertain" },
          { use_id: "vu-2", status: "uncertain" },
          { use_id: "vu-3", status: "committed" },
        ]);

        const flagRow = restoredDb
          .prepare("SELECT value FROM desk_flags WHERE key = 'post_restore_sanitized'")
          .get() as { value: string };
        expect(flagRow.value).toBe("1");

        const estopRow = restoredDb
          .prepare("SELECT value FROM desk_flags WHERE key = 'estop'")
          .get() as { value: string };
        expect(estopRow.value).toBe("1");

        const delegRows = restoredDb
          .prepare("SELECT delegation_id, status FROM af_delegations ORDER BY delegation_id")
          .all() as Array<{ delegation_id: string; status: string }>;
        expect(delegRows).toEqual([
          { delegation_id: "del-done", status: "DONE_VERIFIED" },
          { delegation_id: "del-running", status: "CANCELLED" },
        ]);

        const roomRow = restoredDb
          .prepare(
            "SELECT state, policy_epoch, pending_bot_id, active_chain_id, ingress_queue_json FROM p4_rooms WHERE room_id = 'rm-1'",
          )
          .get() as {
          state: string;
          policy_epoch: number;
          pending_bot_id: string | null;
          active_chain_id: string | null;
          ingress_queue_json: string;
        };
        expect(roomRow).toEqual({
          state: "ESTOPPED",
          policy_epoch: 5,
          pending_bot_id: null,
          active_chain_id: null,
          ingress_queue_json: "[]",
        });

        const chainRow = restoredDb
          .prepare("SELECT status FROM p4_room_chains WHERE chain_id = 'ch-open'")
          .get() as { status: string };
        expect(chainRow.status).toBe("halted");

        const ledgerRow = restoredDb
          .prepare(
            "SELECT used FROM bot_guard_ledger WHERE bot_id = 'chief' AND guard = 'send:email' AND day_key = '2026-11-24'",
          )
          .get() as { used: number };
        expect(ledgerRow.used).toBeGreaterThanOrEqual(10);

        const restoredTicketStore = new ActionTicketStore({
          signingKey: ticketSigningKey,
          nowSec: () => 1_760_000_010,
          db: restoredDb,
        });
        expect(restoredTicketStore.getBotPolicyEpoch("chief")).toBe(13);
        expect(restoredTicketStore.getApproval("ta-pending")?.status).toBe("void");
        expect(
          restoredTicketStore.consumeTicket(preBackupTicket, {
            channel: "desktop",
            deviceBinding: "local-host",
            paired: true,
          }).code,
        ).toBe("policy_epoch_mismatch");
      } finally {
        restoredDb.close();
      }

      const restoredStateOnDisk = JSON.parse(
        readFileSync(join(restoreOkDir, BOT_RUNTIME_STATE_FILENAME), "utf8"),
      );
      expect(restoredStateOnDisk).toEqual({
        bots: [{ botId: "chief", policyEpoch: 13 }],
        approvals: [{ approvalId: "ap-1", status: "void" }],
        tickets: [{ ticketId: "tk-1", status: "void" }],
        vaultUses: [
          { useId: "vu-1", status: "uncertain" },
          { useId: "vu-2", status: "uncertain" },
          { useId: "vu-3", status: "committed" },
        ],
        routines: [{ routineId: "rt-1", status: "paused" }],
      });

      const fallbackKeychainDir = makeTempDir("afdesk-enc-fallback-");
      const restoredViaFallback = await restoreEncryptedBackup({
        bundleFilePath: bundlePath,
        targetDir: fallbackKeychainDir,
        passphrase: "wrong-passphrase-value",
        keychainKey,
      });
      expect(restoredViaFallback.restoredFileCount).toBe(5);

      const foreignFileDir = makeTempDir("afdesk-enc-foreign-");
      writeFileSync(join(foreignFileDir, "precious.txt"), "DO_NOT_DELETE", "utf8");
      await expect(
        restoreEncryptedBackup({
          bundleFilePath: bundlePath,
          targetDir: foreignFileDir,
          passphrase: "correct-horse-battery-staple",
        }),
      ).rejects.toThrow(/non-empty/);
      expect(readFileSync(join(foreignFileDir, "precious.txt"), "utf8")).toBe("DO_NOT_DELETE");

      const raw = readFileSync(bundlePath);
      const headerLen = raw.readUInt32BE(7);
      const chunksOffset = 7 + 4 + headerLen;

      const bitFlippedPath = join(outDir, "flipped.afbk");
      const flipped = Buffer.from(raw);
      flipped[flipped.length - 1] = (flipped[flipped.length - 1] ?? 0) ^ 0x01;
      writeFileSync(bitFlippedPath, flipped);
      const targetBitFlip = makeTempDir("afdesk-enc-fail-bit-");
      await expect(
        restoreEncryptedBackup({
          bundleFilePath: bitFlippedPath,
          targetDir: targetBitFlip,
          passphrase: "correct-horse-battery-staple",
        }),
      ).rejects.toThrow(/authentication failed/);
      expect(readdirSync(targetBitFlip)).toEqual([]);

      const headerMutatedObj = JSON.parse(raw.subarray(11, 11 + headerLen).toString("utf8"));
      headerMutatedObj.vaultIncluded = true;
      const mutatedHdrBuf = Buffer.from(JSON.stringify(headerMutatedObj), "utf8");
      const mutatedHdrLen = Buffer.alloc(4);
      mutatedHdrLen.writeUInt32BE(mutatedHdrBuf.length, 0);
      const headerMutatedPath = join(outDir, "hdr-vault-tamper.afbk");
      writeFileSync(
        headerMutatedPath,
        Buffer.concat([
          raw.subarray(0, 7),
          mutatedHdrLen,
          mutatedHdrBuf,
          raw.subarray(chunksOffset),
        ]),
      );
      const targetHdrAuth = makeTempDir("afdesk-enc-fail-hdrauth-");
      await expect(
        restoreEncryptedBackup({
          bundleFilePath: headerMutatedPath,
          targetDir: targetHdrAuth,
          passphrase: "correct-horse-battery-staple",
        }),
      ).rejects.toThrow(/authentication failed/);
      expect(readdirSync(targetHdrAuth)).toEqual([]);

      const dosHdrObj = JSON.parse(raw.subarray(11, 11 + headerLen).toString("utf8"));
      dosHdrObj.kdf.p = 999;
      const dosHdrBuf = Buffer.from(JSON.stringify(dosHdrObj), "utf8");
      const dosHdrLen = Buffer.alloc(4);
      dosHdrLen.writeUInt32BE(dosHdrBuf.length, 0);
      const dosPath = join(outDir, "kdf-dos.afbk");
      writeFileSync(
        dosPath,
        Buffer.concat([raw.subarray(0, 7), dosHdrLen, dosHdrBuf, raw.subarray(chunksOffset)]),
      );
      const targetDos = makeTempDir("afdesk-enc-fail-dos-");
      await expect(
        restoreEncryptedBackup({
          bundleFilePath: dosPath,
          targetDir: targetDos,
          passphrase: "correct-horse-battery-staple",
        }),
      ).rejects.toThrow(/Invalid encrypted backup header/);
      expect(readdirSync(targetDos)).toEqual([]);

      const chunk0CtLen = raw.readUInt32BE(chunksOffset + 5);
      const chunk0Total = 9 + 16 + chunk0CtLen;
      const chunk1Start = chunksOffset + chunk0Total;
      const chunk1CtLen = raw.readUInt32BE(chunk1Start + 5);
      const chunk1Total = 9 + 16 + chunk1CtLen;
      const swappedPath = join(outDir, "swapped.afbk");
      writeFileSync(
        swappedPath,
        Buffer.concat([
          raw.subarray(0, chunksOffset),
          raw.subarray(chunk1Start, chunk1Start + chunk1Total),
          raw.subarray(chunksOffset, chunk1Start),
          raw.subarray(chunk1Start + chunk1Total),
        ]),
      );
      const targetSwap = makeTempDir("afdesk-enc-fail-swap-");
      await expect(
        restoreEncryptedBackup({
          bundleFilePath: swappedPath,
          targetDir: targetSwap,
          passphrase: "correct-horse-battery-staple",
        }),
      ).rejects.toThrow(/reorder/);
      expect(readdirSync(targetSwap)).toEqual([]);

      const truncatedPath = join(outDir, "truncated.afbk");
      writeFileSync(truncatedPath, raw.subarray(0, raw.length - 32));
      const targetTrunc = makeTempDir("afdesk-enc-fail-trunc-");
      await expect(
        restoreEncryptedBackup({
          bundleFilePath: truncatedPath,
          targetDir: targetTrunc,
          passphrase: "correct-horse-battery-staple",
        }),
      ).rejects.toThrow(/Truncated/);
      expect(readdirSync(targetTrunc)).toEqual([]);

      const fileA = Buffer.from("good-first-file", "utf8");
      const fileB = Buffer.from("bad-second-file", "utf8");
      const badSecondFilePath = join(outDir, "bad-second-sha.afbk");
      await buildCraftedEncryptedBundle(
        badSecondFilePath,
        "passphrase-1234",
        {
          schema: 1,
          files: [
            {
              relativePath: "bots/a.txt",
              sizeBytes: fileA.length,
              sha256: createHash("sha256").update(fileA).digest("hex"),
            },
            {
              relativePath: "bots/b.txt",
              sizeBytes: fileB.length,
              sha256: "0".repeat(64),
            },
          ],
        },
        [fileA, fileB],
      );
      const targetBadSecond = makeTempDir("afdesk-enc-fail-second-");
      await expect(
        restoreEncryptedBackup({
          bundleFilePath: badSecondFilePath,
          targetDir: targetBadSecond,
          passphrase: "passphrase-1234",
        }),
      ).rejects.toThrow(/File SHA-256 mismatch/);
      expect(readdirSync(targetBadSecond)).toEqual([]);

      const conflictPath = join(outDir, "dir-conflict.afbk");
      await buildCraftedEncryptedBundle(
        conflictPath,
        "passphrase-1234",
        {
          schema: 1,
          files: [
            {
              relativePath: "bots/a",
              sizeBytes: fileA.length,
              sha256: createHash("sha256").update(fileA).digest("hex"),
            },
            {
              relativePath: "bots/a/b.txt",
              sizeBytes: fileB.length,
              sha256: createHash("sha256").update(fileB).digest("hex"),
            },
          ],
        },
        [fileA, fileB],
      );
      const targetConflict = makeTempDir("afdesk-enc-fail-conflict-");
      await expect(
        restoreEncryptedBackup({
          bundleFilePath: conflictPath,
          targetDir: targetConflict,
          passphrase: "passphrase-1234",
        }),
      ).rejects.toThrow(/path conflict/);
      expect(readdirSync(targetConflict)).toEqual([]);

      const caseCollisionPath = join(outDir, "case-collision.afbk");
      await buildCraftedEncryptedBundle(
        caseCollisionPath,
        "passphrase-1234",
        {
          schema: 1,
          files: [
            {
              relativePath: "bots/A.txt",
              sizeBytes: fileA.length,
              sha256: createHash("sha256").update(fileA).digest("hex"),
            },
            {
              relativePath: "bots/a.txt",
              sizeBytes: fileB.length,
              sha256: createHash("sha256").update(fileB).digest("hex"),
            },
          ],
        },
        [fileA, fileB],
      );
      const targetCollision = makeTempDir("afdesk-enc-fail-case-");
      await expect(
        restoreEncryptedBackup({
          bundleFilePath: caseCollisionPath,
          targetDir: targetCollision,
          passphrase: "passphrase-1234",
        }),
      ).rejects.toThrow(/collision/);
      expect(readdirSync(targetCollision)).toEqual([]);

      const corruptDeskDbPayload = Buffer.from("NOT_A_VALID_SQLITE_FILE_PAYLOAD", "utf8");
      const corruptDbPath = join(outDir, "corrupt-desk-db.afbk");
      await buildCraftedEncryptedBundle(
        corruptDbPath,
        "passphrase-1234",
        {
          schema: 1,
          files: [
            {
              relativePath: "bots/a.txt",
              sizeBytes: fileA.length,
              sha256: createHash("sha256").update(fileA).digest("hex"),
            },
            {
              relativePath: DESK_SQLITE_FILENAME,
              sizeBytes: corruptDeskDbPayload.length,
              sha256: createHash("sha256").update(corruptDeskDbPayload).digest("hex"),
            },
          ],
        },
        [fileA, corruptDeskDbPayload],
      );
      const targetCorruptDb = makeTempDir("afdesk-enc-fail-corruptdb-");
      await expect(
        restoreEncryptedBackup({
          bundleFilePath: corruptDbPath,
          targetDir: targetCorruptDb,
          passphrase: "passphrase-1234",
        }),
      ).rejects.toThrow(/not a valid SQLite database/);
      expect(readdirSync(targetCorruptDb)).toEqual([]);

      const malformedSchemaDir = makeTempDir("afdesk-enc-malformed-schema-");
      const malformedSchemaDbPath = join(malformedSchemaDir, "bad.db");
      const badSchemaDb = new DatabaseSync(malformedSchemaDbPath);
      badSchemaDb.exec("CREATE TABLE bots (bot_id TEXT PRIMARY KEY);");
      badSchemaDb.close();
      const malformedSchemaPayload = readFileSync(malformedSchemaDbPath);
      const malformedSchemaBundle = join(outDir, "malformed-schema.afbk");
      await buildCraftedEncryptedBundle(
        malformedSchemaBundle,
        "passphrase-1234",
        {
          schema: 1,
          files: [
            {
              relativePath: DESK_SQLITE_FILENAME,
              sizeBytes: malformedSchemaPayload.length,
              sha256: createHash("sha256").update(malformedSchemaPayload).digest("hex"),
            },
          ],
        },
        [malformedSchemaPayload],
      );
      const targetMalformedSchema = makeTempDir("afdesk-enc-fail-schema-");
      await expect(
        restoreEncryptedBackup({
          bundleFilePath: malformedSchemaBundle,
          targetDir: targetMalformedSchema,
          passphrase: "passphrase-1234",
        }),
      ).rejects.toThrow(/missing required column policy_epoch/);
      expect(readdirSync(targetMalformedSchema)).toEqual([]);

      const corruptPagesPayload = Buffer.from(malformedSchemaPayload);
      corruptPagesPayload.fill(0xff, 100, Math.min(corruptPagesPayload.length, 4096));
      const corruptPagesBundle = join(outDir, "corrupt-pages.afbk");
      await buildCraftedEncryptedBundle(
        corruptPagesBundle,
        "passphrase-1234",
        {
          schema: 1,
          files: [
            {
              relativePath: DESK_SQLITE_FILENAME,
              sizeBytes: corruptPagesPayload.length,
              sha256: createHash("sha256").update(corruptPagesPayload).digest("hex"),
            },
          ],
        },
        [corruptPagesPayload],
      );
      const targetCorruptPages = makeTempDir("afdesk-enc-fail-pages-");
      await expect(
        restoreEncryptedBackup({
          bundleFilePath: corruptPagesBundle,
          targetDir: targetCorruptPages,
          passphrase: "passphrase-1234",
        }),
      ).rejects.toThrow();
      expect(readdirSync(targetCorruptPages)).toEqual([]);

      const cookieBundlePath = join(outDir, "disallowed-cookie.afbk");
      await buildCraftedEncryptedBundle(
        cookieBundlePath,
        "passphrase-1234",
        {
          schema: 1,
          files: [
            {
              relativePath: "bots/chief/browser-profile/Cookies",
              sizeBytes: fileA.length,
              sha256: createHash("sha256").update(fileA).digest("hex"),
            },
          ],
        },
        [fileA],
      );
      const targetDisallowed = makeTempDir("afdesk-enc-fail-cookie-");
      await expect(
        restoreEncryptedBackup({
          bundleFilePath: cookieBundlePath,
          targetDir: targetDisallowed,
          passphrase: "passphrase-1234",
        }),
      ).rejects.toThrow(/Disallowed path/);
      expect(readdirSync(targetDisallowed)).toEqual([]);

      const standaloneSafety = applyPostRestoreSafetyState(
        {
          bots: [{ botId: "b1", policyEpoch: 2 }],
          approvals: [],
          tickets: [],
          vaultUses: [],
          routines: [{ routineId: "r1", status: "active" }],
        },
        { b1: 10 },
      );
      expect(standaloneSafety.bots[0]?.policyEpoch).toBe(11);
      expect(standaloneSafety.routines[0]?.status).toBe("paused");
      expect(readFileSync(join(afLedgerDir, "ledger.txt"), "utf8")).toBe("AF_ONLY_LEDGER");
    } finally {
      srcDb.close();
    }
  });

  it("backs up live codeden.db via online VACUUM INTO, enforces Unicode code-point passphrase length, acquires desk.server.lock, and sanitizes codeden.db + owner_install_approvals on restore", async () => {
    const srcHome = makeTempDir("afdesk-codeden-src-");
    const outDir = makeTempDir("afdesk-codeden-out-");
    const restoreDir = makeTempDir("afdesk-codeden-restore-");
    const codedenPath = join(srcHome, CODEDEN_SQLITE_FILENAME);
    const liveDb = openDatabase(codedenPath);
    try {
      const nowMs = Date.UTC(2026, 10, 24, 16, 0, 0);
      liveDb.client
        .prepare(
          `INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, binding_id, policy_epoch, state, created_at, updated_at)
           VALUES (?, ?, ?, 'primary', 'Chief', ?, 1, 1, NULL, 2, 'active', ?, ?)`,
        )
        .run("bot_prod_1", "prod-chief", "Prod Chief", "a".repeat(64), nowMs, nowMs);
      liveDb.client
        .prepare(
          `INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at)
           VALUES ('apr_prod_1', 'bot_prod_1', 'run_1', 'act_1', 'send', 0, 0, ?, 2, 'approved', ?, ?)`,
        )
        .run("b".repeat(64), nowMs, nowMs + 60_000);
      liveDb.client
        .prepare(
          `INSERT INTO p45_install_intents (intent_id, owner_id, format, importer_version, bundle_sha256, preview_sha256, loss_report_json, findings_json, has_blockers, state, expires_at, created_at, updated_at)
           VALUES ('int_prod_1', 'owner_1', 'builtin', 1, ?, ?, '{}', '[]', 0, 'previewed', ?, ?, ?)`,
        )
        .run("c".repeat(64), "d".repeat(64), nowMs + 60_000, nowMs, nowMs);
      liveDb.client
        .prepare(
          `INSERT INTO owner_install_approvals (approval_id, owner_id, intent_id, payload_sha256, policy_epoch, status, created_at, expires_at)
           VALUES ('oia_prod_1', 'owner_1', 'int_prod_1', ?, 1, 'approved', ?, ?)`,
        )
        .run("c".repeat(64), nowMs, nowMs + 60_000);

      expect(isAllowedBackupPath(CODEDEN_SQLITE_FILENAME, false)).toBe(true);

      const elevenEmoji = "🔑".repeat(11);
      expect(elevenEmoji.length).toBe(22);
      expect([...elevenEmoji].length).toBe(11);
      await expect(
        createEncryptedBackup({
          sourceDir: srcHome,
          outputFilePath: join(outDir, "short-emoji.afbk"),
          passphrase: elevenEmoji,
        }),
      ).rejects.toThrow(/at least 12 characters/);

      const twelveEmoji = "🔑".repeat(12);
      const bundlePath = join(outDir, "codeden-live.afbk");
      const created = await createEncryptedBackup({
        sourceDir: srcHome,
        outputFilePath: bundlePath,
        passphrase: twelveEmoji,
      });
      expect(created.manifest.files.map((f) => f.relativePath)).toContain(CODEDEN_SQLITE_FILENAME);

      liveDb.client.prepare("UPDATE bots SET policy_epoch = 7 WHERE bot_id = 'bot_prod_1'").run();
      liveDb.client
        .prepare(
          "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', ?)",
        )
        .run(nowMs + 500);

      const serverJsonPath = join(srcHome, SERVER_LOCK_FILENAME);
      writeFileSync(serverJsonPath, JSON.stringify({ pid: process.pid, port: 4310 }));
      await expect(
        restoreEncryptedBackup({
          bundleFilePath: bundlePath,
          targetDir: restoreDir,
          passphrase: twelveEmoji,
          liveHomeDir: srcHome,
        }),
      ).rejects.toThrow(/server\.json present/i);
      rmSync(serverJsonPath);

      const lockPath = join(srcHome, DESK_SERVER_LOCK_FILENAME);
      writeFileSync(lockPath, "held-by-server\n");
      await expect(
        restoreEncryptedBackup({
          bundleFilePath: bundlePath,
          targetDir: restoreDir,
          passphrase: twelveEmoji,
          liveHomeDir: srcHome,
        }),
      ).rejects.toThrow(/exclusive server lock/i);
      rmSync(lockPath);

      liveDb.close();
      expect(existsSync(join(srcHome, DESK_SQLITE_FILENAME))).toBe(false);

      const restored = await restoreEncryptedBackup({
        bundleFilePath: bundlePath,
        targetDir: restoreDir,
        passphrase: twelveEmoji,
        liveHomeDir: srcHome,
      });
      expect(existsSync(join(srcHome, DESK_SQLITE_FILENAME))).toBe(false);
      expect(restored.sqliteSanitization?.sanitizedDeskDb).toBe(true);
      expect(restored.sqliteSanitization?.bumpedBotEpochs.bot_prod_1).toBe(8);
      expect(existsSync(lockPath)).toBe(false);

      const restoredDb = new DatabaseSync(join(restoreDir, CODEDEN_SQLITE_FILENAME), {
        readOnly: true,
      });
      try {
        const botRow = restoredDb
          .prepare("SELECT policy_epoch FROM bots WHERE bot_id = 'bot_prod_1'")
          .get() as { policy_epoch: number };
        expect(botRow.policy_epoch).toBe(8);
        const aprRow = restoredDb
          .prepare("SELECT status FROM bot_approvals WHERE approval_id = 'apr_prod_1'")
          .get() as { status: string };
        expect(aprRow.status).toBe("void");
        const oiaRow = restoredDb
          .prepare("SELECT status FROM owner_install_approvals WHERE approval_id = 'oia_prod_1'")
          .get() as { status: string };
        expect(oiaRow.status).toBe("void");
        const estopRow = restoredDb
          .prepare("SELECT value FROM desk_flags WHERE key = 'estop'")
          .get() as { value: string };
        expect(estopRow.value).toBe("1");
      } finally {
        restoredDb.close();
      }
    } finally {
      liveDb.close();
    }
  });
});

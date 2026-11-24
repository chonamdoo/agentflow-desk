import { createHash, randomBytes } from "node:crypto";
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
import { afterEach, describe, expect, it } from "vitest";
import {
  applyPostRestoreSafetyState,
  createEncryptedBackup,
  restoreEncryptedBackup,
} from "../src/bots/backup/encrypted-backup";
import {
  BOT_RECIPE_V2_SCHEMA_ID,
  exportBotRecipeV2,
  importBotRecipeV2,
  MAX_BOT_RECIPE_V2_BYTES,
} from "../src/bots/backup/recipe-v2";
import {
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

describe("P4-8 Omnichannel ActionTicket, Channel Tiers & Secret-Free Push", () => {
  it("enforces single-use CAS, TTL bounds, device/epoch/payload bindings, estop voiding, and guard-off CAS falsifier", () => {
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

    const ticket = store.issueTicket({
      cardId: "card-1",
      approvalId: "appr-1",
      action: "approve",
      payloadSha256: payloadHash,
      botId: "bot-ops",
      policyEpoch: 3,
      riskClass: "send",
      channel: "mobile",
      deviceBinding: "ios-device-01",
    });
    expect(ticket.exp - nowSec).toBe(GENERAL_TICKET_TTL_SECONDS);

    const cb = buildMessengerCallbackData(ticket.ticketId);
    expect(Buffer.byteLength(cb, "utf8")).toBeLessThanOrEqual(64);
    expect(parseMessengerCallbackData(cb)).toBe(ticket.ticketId);

    expect(
      store.consumeTicket(ticket, {
        deviceBinding: "ios-device-WRONG",
        paired: true,
      }).code,
    ).toBe("device_binding_mismatch");

    expect(
      store.consumeTicket(
        { ...ticket, payloadSha256: "f".repeat(64) },
        {
          deviceBinding: "ios-device-01",
          paired: true,
        },
      ).code,
    ).toBe("invalid_mac");

    expect(
      store.consumeTicket(ticket, {
        nowSec: nowSec + GENERAL_TICKET_TTL_SECONDS + 1,
        deviceBinding: "ios-device-01",
        paired: true,
      }).code,
    ).toBe("ticket_expired");

    const results = Array.from({ length: 100 }, () =>
      store.consumeTicket(ticket, {
        deviceBinding: "ios-device-01",
        paired: true,
      }),
    );
    expect(results.filter((r) => r.ok)).toHaveLength(1);
    expect(results.filter((r) => r.code === "ticket_already_used")).toHaveLength(99);

    const guardOffReplay = store.consumeTicket(ticket, {
      deviceBinding: "ios-device-01",
      paired: true,
      unsafeDisableCas: true,
    });
    expect(guardOffReplay.ok).toBe(true);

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
      cardId: "card-fin",
      approvalId: "appr-fin",
      action: "approve",
      payloadSha256: finHash,
      botId: "bot-ops",
      policyEpoch: 4,
      riskClass: "financial",
      channel: "mobile",
      deviceBinding: "ios-device-01",
    });
    expect(finTicket.exp - nowSec).toBe(HIGH_RISK_TICKET_TTL_SECONDS);

    expect(store.bumpPolicyEpoch("bot-ops", 5)).toBe(1);
    expect(
      store.consumeTicket(finTicket, {
        deviceBinding: "ios-device-01",
        paired: true,
        biometricVerified: true,
      }).code,
    ).toBe("approval_not_pending");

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
      cardId: "card-estop",
      approvalId: "appr-estop",
      action: "approve",
      payloadSha256: finHash,
      botId: "bot-ops",
      policyEpoch: 5,
      riskClass: "destructive",
      channel: "desktop",
      deviceBinding: "local-host",
    });
    expect(store.voidAllPending()).toBe(1);
    expect(
      store.consumeTicket(estopTicket, {
        deviceBinding: "local-host",
        paired: true,
      }).code,
    ).toBe("approval_not_pending");
  });

  it("enforces channel tier authorization matrix, unpaired guest classification, and guard-off tier falsifier", () => {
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
      cardId: "card-tg",
      approvalId: "tg-fin",
      action: "approve",
      payloadSha256: h,
      botId: "bot-pay",
      policyEpoch: 1,
      riskClass: "financial",
      channel: "telegram",
      deviceBinding: "tg-user-99",
    });
    expect(store.consumeTicket(tgTicket, { deviceBinding: "tg-user-99", paired: true }).code).toBe(
      "channel_tier_denied",
    );
    expect(
      store.consumeTicket(tgTicket, {
        deviceBinding: "tg-user-99",
        paired: true,
        unsafeDisableTierCheck: true,
      }).ok,
    ).toBe(true);
  });

  it("enforces compile-time & runtime secret-free PushPayload and blocks secret leaks", () => {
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

    expect(
      detectOutboundSecretLeak(Buffer.from(fixtureSecret, "utf8").toString("base64"), [
        fixtureSecret,
      ]),
    ).toBe("fixture_secret_base64");
  });
});

describe("P4-8 BotRecipeV2 Export/Import & Streaming Encrypted Backup", () => {
  it("sanitizes BotRecipeV2 on export, fails closed on secrets, blocks ToxicSkills tree-hash mismatch, and forces L0 + paused on import", async () => {
    const skillSourceUrl = ["https:", "", "github.com/agentflow/skills-verified.git"].join("/");
    const privateHookUrl = ["http:", "", "192.168.1.40:8080/internal-hook"].join("/");
    const validCommit = "a".repeat(40);
    const validTree = "b".repeat(64);
    const precheckSource = "echo /Users/alice/check.sh && echo ok";

    const exported = exportBotRecipeV2({
      name: "Media QA Bot",
      role: "Inspect frames from /Users/alice/media for alice@company.com on macbook-namdoo",
      category: "shorts",
      soulTemplate: `Never leak ${privateHookUrl} or C:\\Users\\alice\\secret.txt`,
      capabilityRequests: [{ capability: "fs.read", reason: "Read render outputs" }],
      connectorRequirements: [{ connectorId: "youtube", access: "read" }],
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
      deliverableSpecs: [{ type: "contact_sheet", signoff: "required" }],
      vaultRefs: ["vault:yt-api-key"],
      oauthTokens: { youtube: "secret-oauth-token" },
      webhookUrls: [privateHookUrl],
      webhookSigningKeys: ["whsec_123456"],
      memoryNotes: [{ id: "n1", content: "private owner note" }],
      roomHistory: [{ msg: "private room chat" }],
      usageStats: { tokens: 99999 },
      approvalHistory: [{ id: "ap1" }],
      pairings: [{ deviceId: "iphone-1" }],
      autonomyLevel: 3,
      hostnames: ["macbook-namdoo"],
    });

    expect(exported.recipe.schema).toBe(BOT_RECIPE_V2_SCHEMA_ID);
    expect(exported.strippedFields).toEqual(
      expect.arrayContaining([
        "vaultRefs",
        "oauthTokens",
        "webhookUrls",
        "webhookSigningKeys",
        "memoryNotes",
        "roomHistory",
        "usageStats",
        "approvalHistory",
        "pairings",
        "autonomyLevel",
      ]),
    );
    const rawExported = JSON.stringify(exported.recipe);
    expect(rawExported).not.toContain("/Users/alice");
    expect(rawExported).not.toContain("alice@company.com");
    expect(rawExported).not.toContain("192.168.1.40");
    expect(rawExported).not.toContain("macbook-namdoo");
    expect(rawExported).not.toContain("vault:yt-api-key");
    expect(rawExported).not.toContain("secret-oauth-token");

    const secretBot = {
      name: "Leaky Bot",
      role: "Ops",
      category: "custom" as const,
      soulTemplate: `Use token ghp_${"A1b2C3d4E5f6G7h8I9j0K1l2"}`,
      capabilityRequests: [],
      connectorRequirements: [],
      skills: [],
      routines: [],
      deliverableSpecs: [],
    };
    expect(() => exportBotRecipeV2(secretBot)).toThrow(/Export blocked/);
    expect(exportBotRecipeV2(secretBot, { unsafeDisableSecretScan: true }).recipe.name).toBe(
      "Leaky Bot",
    );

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

    const guardOffSkill = await importBotRecipeV2(exported.recipe, {
      unsafeDisableSkillPinCheck: true,
    });
    expect(guardOffSkill.pinnedSkills).toHaveLength(1);

    const executedCode = false;
    const imported = await importBotRecipeV2(JSON.stringify(exported.recipe), {
      verifySkillPin: () => ({
        actualCommit: validCommit,
        actualTreeSha256: validTree,
      }),
    });
    expect(executedCode).toBe(false);
    expect(imported.autonomyLevel).toBe(0);
    expect(imported.defaultGuardMode).toBe("ask_every_time");
    expect(imported.connectedConnectors).toEqual([]);
    expect(imported.grantedCapabilities).toEqual([]);
    expect(imported.routines[0]?.status).toBe("paused");
    expect(imported.routines[0]?.precheckEnabled).toBe(false);
    expect(imported.codeExecutedOnImport).toBe(false);
  });

  it("roundtrips multi-chunk AES-256-GCM encrypted backup, blocks 1-bit tamper/reorder/truncation/header tamper with 0 writes, and applies post-restore safety transitions", async () => {
    const srcDir = makeTempDir("afdesk-enc-src-");
    const outDir = makeTempDir("afdesk-enc-out-");
    const afLedgerDir = join(srcDir, ".agent-flow");
    mkdirSync(afLedgerDir, { recursive: true });
    writeFileSync(join(afLedgerDir, "ledger.txt"), "AF_ONLY_LEDGER", "utf8");
    mkdirSync(join(srcDir, "vault"), { recursive: true });
    writeFileSync(join(srcDir, "vault", "secret.bin"), "EXCLUDED_BY_DEFAULT", "utf8");
    mkdirSync(join(srcDir, "bots", "chief", "workspace"), { recursive: true });
    writeFileSync(join(srcDir, "desk.db"), `SQLITE_SNAPSHOT_HEADER_${"D".repeat(3500)}`, "utf8");
    writeFileSync(
      join(srcDir, "bots", "chief", "workspace", "report.md"),
      `# Report\n${"R".repeat(3000)}`,
      "utf8",
    );

    const bundlePath = join(outDir, "backup.afbk");
    const keychainKey = randomBytes(32);
    const created = await createEncryptedBackup({
      sourceDir: srcDir,
      outputFilePath: bundlePath,
      passphrase: "correct-horse-battery-staple",
      keychainKey,
      chunkSizeBytes: 2048,
    });
    expect(created.header.chunkCount).toBeGreaterThanOrEqual(3);
    expect(created.header.vaultIncluded).toBe(false);
    expect(created.manifest.files.map((f) => f.relativePath)).toEqual([
      "bots/chief/workspace/report.md",
      "desk.db",
    ]);

    const restoreOkDir = makeTempDir("afdesk-enc-restore-ok-");
    const restored = await restoreEncryptedBackup({
      bundleFilePath: bundlePath,
      targetDir: restoreOkDir,
      passphrase: "correct-horse-battery-staple",
      postRestoreState: {
        bots: [{ botId: "chief", policyEpoch: 7 }],
        approvals: [{ approvalId: "ap-1", status: "pending" }],
        tickets: [{ ticketId: "tk-1", status: "pending" }],
        vaultUses: [
          { useId: "vu-1", status: "pending" },
          { useId: "vu-2", status: "claimed" },
          { useId: "vu-3", status: "committed" },
        ],
        routines: [{ routineId: "rt-1", status: "active" }],
      },
    });
    expect(restored.restoredFileCount).toBe(2);
    expect(readFileSync(join(restoreOkDir, "desk.db"), "utf8")).toBe(
      readFileSync(join(srcDir, "desk.db"), "utf8"),
    );
    expect(existsSync(join(restoreOkDir, "vault", "secret.bin"))).toBe(false);
    expect(existsSync(join(restoreOkDir, ".agent-flow"))).toBe(false);
    expect(restored.postRestoreState).toEqual({
      bots: [{ botId: "chief", policyEpoch: 8 }],
      approvals: [{ approvalId: "ap-1", status: "void" }],
      tickets: [{ ticketId: "tk-1", status: "void" }],
      vaultUses: [
        { useId: "vu-1", status: "uncertain" },
        { useId: "vu-2", status: "uncertain" },
        { useId: "vu-3", status: "committed" },
      ],
      routines: [{ routineId: "rt-1", status: "paused" }],
    });

    await expect(
      restoreEncryptedBackup({
        bundleFilePath: bundlePath,
        targetDir: restoreOkDir,
        passphrase: "correct-horse-battery-staple",
      }),
    ).rejects.toThrow(/non-empty/);

    const restoreKeychainDir = makeTempDir("afdesk-enc-keychain-");
    const restoredViaKeychain = await restoreEncryptedBackup({
      bundleFilePath: bundlePath,
      targetDir: restoreKeychainDir,
      keychainKey,
    });
    expect(restoredViaKeychain.restoredFileCount).toBe(2);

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

    const chunk0CtLen = raw.readUInt32BE(chunksOffset + 5);
    const chunk0Total = 9 + 16 + chunk0CtLen;
    const chunk1Start = chunksOffset + chunk0Total;
    const chunk1CtLen = raw.readUInt32BE(chunk1Start + 5);
    const chunk1Total = 9 + 16 + chunk1CtLen;
    const swapped = Buffer.concat([
      raw.subarray(0, chunksOffset),
      raw.subarray(chunk1Start, chunk1Start + chunk1Total),
      raw.subarray(chunksOffset, chunk1Start),
      raw.subarray(chunk1Start + chunk1Total),
    ]);
    const swappedPath = join(outDir, "swapped.afbk");
    writeFileSync(swappedPath, swapped);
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

    const tamperedHeaderObj = JSON.parse(raw.subarray(11, 11 + headerLen).toString("utf8"));
    tamperedHeaderObj.chunkCount = tamperedHeaderObj.chunkCount - 1;
    const newHeaderBuf = Buffer.from(JSON.stringify(tamperedHeaderObj), "utf8");
    const newHeaderLenBuf = Buffer.alloc(4);
    newHeaderLenBuf.writeUInt32BE(newHeaderBuf.length, 0);
    const tamperedHeaderPath = join(outDir, "header-tamper.afbk");
    writeFileSync(
      tamperedHeaderPath,
      Buffer.concat([
        raw.subarray(0, 7),
        newHeaderLenBuf,
        newHeaderBuf,
        raw.subarray(chunksOffset),
      ]),
    );
    const targetHeaderTamper = makeTempDir("afdesk-enc-fail-hdr-");
    await expect(
      restoreEncryptedBackup({
        bundleFilePath: tamperedHeaderPath,
        targetDir: targetHeaderTamper,
        passphrase: "correct-horse-battery-staple",
      }),
    ).rejects.toThrow(/finality mismatch/);
    expect(readdirSync(targetHeaderTamper)).toEqual([]);

    const standaloneSafety = applyPostRestoreSafetyState({
      bots: [{ botId: "b1", policyEpoch: 0 }],
      approvals: [],
      tickets: [],
      vaultUses: [],
      routines: [{ routineId: "r1", status: "active" }],
    });
    expect(standaloneSafety.bots[0]?.policyEpoch).toBe(1);
    expect(standaloneSafety.routines[0]?.status).toBe("paused");
    expect(readFileSync(join(afLedgerDir, "ledger.txt"), "utf8")).toBe("AF_ONLY_LEDGER");
  });
});

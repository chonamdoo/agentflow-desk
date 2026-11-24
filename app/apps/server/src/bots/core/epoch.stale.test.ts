import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { decide } from "../policy/policy-engine";
import {
  BASE_REGISTERED_TOOLS,
  makeAction,
  PAYLOAD_HASH_A,
  SOUL_HASH,
  WORKSPACE_GLOB,
  WORKSPACE_REPORTS_GLOB,
} from "../policy/test-fixtures";
import { BotStore, BotStoreError, DEFAULT_EPHEMERAL_TTL_MS } from "./bot-store";

function createStore(dbPath = ":memory:", now = () => 1_700_000_000_000): BotStore {
  const store = new BotStore(dbPath, { now });
  store.upsertProviderBinding({
    bindingId: "bind_cli",
    harness: "claude-code",
    model: "claude-sonnet-4-6",
    authMode: "host_cli_login",
    vaultRef: null,
    endpoint: null,
  });
  return store;
}

describe("P4-1 epoch.stale, estop persistence, and ephemeral hierarchy propagation", () => {
  it("voids open approvals and denies stale queued actions on permission updates and estop", () => {
    const dir = mkdtempSync(join(tmpdir(), "afdesk-p4-estop-"));
    const dbPath = join(dir, "desk.db");
    let nowMs = 1_700_000_000_000;
    const store = createStore(dbPath, () => nowMs);
    try {
      const { bot } = store.createBot({
        botId: "bot_epoch",
        slug: "epoch-bot",
        displayName: "Epoch Bot",
        kind: "primary",
        role: "Ops",
        soulSha256: SOUL_HASH,
        autonomyLevel: 2,
        bindingId: "bind_cli",
        guards: [
          {
            guard: "send:email",
            mode: "daily_allowance",
            dailyCap: 5,
            perActionCapMinor: null,
            tz: "UTC",
          },
        ],
      });

      const apr = store.createApprovalRequest({
        botId: bot.botId,
        runId: "run_1",
        actionId: "act_1",
        actionClass: "send",
        payloadSha256: PAYLOAD_HASH_A,
        ttlSec: 300,
      });
      store.approveRequest(apr.approvalId, { approvedBy: "owner", channel: "desktop", nowMs });

      nowMs += 1_000;
      const updated = store.updatePermissions(bot.botId, {
        guards: [
          {
            guard: "send:email",
            mode: "ask_every_time",
            dailyCap: null,
            perActionCapMinor: null,
            tz: "UTC",
          },
        ],
      });
      expect(updated.policyEpoch).toBe(2);
      expect(store.getApproval(apr.approvalId)?.status).toBe("void");

      const snap = store.buildPolicySnapshot(bot.botId, {
        chainAuthorityCeiling: 3,
        registeredTools: BASE_REGISTERED_TOOLS,
        knownRecipients: ["alice@example.com"],
      });
      expect(decide(makeAction("send", { botId: bot.botId, policyEpoch: 1 }), snap)).toEqual({
        kind: "deny",
        rule: "stale_policy_epoch",
      });
      expect(decide(makeAction("send", { botId: bot.botId, policyEpoch: 2 }), snap).kind).toBe(
        "ask",
      );

      const apr2 = store.createApprovalRequest({
        botId: bot.botId,
        runId: "run_2",
        actionId: "act_2",
        actionClass: "send",
        payloadSha256: PAYLOAD_HASH_A,
        ttlSec: 300,
      });
      store.approveRequest(apr2.approvalId, { approvedBy: "owner", channel: "desktop", nowMs });

      const estopRes = store.triggerEstop(nowMs + 500);
      expect(estopRes.voidedApprovals).toBe(1);
      expect(store.isEstopActive()).toBe(true);
      expect(store.getBot(bot.botId)?.policyEpoch).toBe(3);
      expect(store.getBot(bot.botId)?.state).toBe("estopped");
      expect(store.getApproval(apr2.approvalId)?.status).toBe("void");

      store.close();
      const reopened = new BotStore(dbPath, { now: () => nowMs + 1000 });
      try {
        expect(reopened.isEstopActive()).toBe(true);
        const estopSnap = reopened.buildPolicySnapshot(bot.botId, {
          chainAuthorityCeiling: 3,
          registeredTools: BASE_REGISTERED_TOOLS,
        });
        expect(
          decide(makeAction("read_local", { botId: bot.botId, policyEpoch: 3 }), estopSnap),
        ).toEqual({ kind: "deny", rule: "estop_active" });

        expect(() =>
          reopened.clearEstop({ clearedBy: "owner", channel: "telegram" as never }),
        ).toThrow();

        reopened.clearEstop({ clearedBy: "owner", channel: "mobile_biometric" });
        expect(reopened.isEstopActive()).toBe(false);
        expect(reopened.getBot(bot.botId)?.state).toBe("paused");
      } finally {
        reopened.close();
      }
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("H2: enforces ephemeral level/scope/guard/TTL subset on create & update and propagates parent restriction/archival", () => {
    const nowMs = 1_700_000_000_000;
    const store = createStore(":memory:", () => nowMs);
    const { bot: parent } = store.createBot({
      botId: "bot_parent",
      slug: "parent-bot",
      displayName: "Parent",
      kind: "primary",
      role: "Chief",
      soulSha256: SOUL_HASH,
      autonomyLevel: 2,
      bindingId: "bind_cli",
      capabilities: [
        { capability: "fs.write", scopeJson: JSON.stringify({ glob: WORKSPACE_REPORTS_GLOB }) },
      ],
      guards: [
        {
          guard: "send:email",
          mode: "ask_every_time",
          dailyCap: null,
          perActionCapMinor: 500,
          tz: "UTC",
        },
      ],
    });

    expect(() =>
      store.createBot({
        slug: "eph-bad-ttl",
        displayName: "Eph TTL",
        kind: "ephemeral",
        role: "Tmp",
        soulSha256: SOUL_HASH,
        autonomyLevel: 1,
        bindingId: "bind_cli",
        parentBotId: parent.botId,
        expiresAt: nowMs + DEFAULT_EPHEMERAL_TTL_MS + 1,
      }),
    ).toThrow(BotStoreError);

    expect(() =>
      store.createBot({
        slug: "eph-bad-level",
        displayName: "Eph Level",
        kind: "ephemeral",
        role: "Tmp",
        soulSha256: SOUL_HASH,
        autonomyLevel: 3,
        bindingId: "bind_cli",
        parentBotId: parent.botId,
      }),
    ).toThrow(/ephemeral_level_exceeds_parent|exceeds parent/i);

    expect(() =>
      store.createBot({
        slug: "eph-bad-scope",
        displayName: "Eph Scope",
        kind: "ephemeral",
        role: "Tmp",
        soulSha256: SOUL_HASH,
        autonomyLevel: 1,
        bindingId: "bind_cli",
        parentBotId: parent.botId,
        capabilities: [
          { capability: "fs.write", scopeJson: JSON.stringify({ glob: WORKSPACE_GLOB }) },
        ],
      }),
    ).toThrow(/not a subset of parent scope/);

    expect(() =>
      store.createBot({
        slug: "eph-bad-guard",
        displayName: "Eph Guard",
        kind: "ephemeral",
        role: "Tmp",
        soulSha256: SOUL_HASH,
        autonomyLevel: 1,
        bindingId: "bind_cli",
        parentBotId: parent.botId,
        guards: [
          {
            guard: "send:email",
            mode: "daily_allowance",
            dailyCap: 3,
            perActionCapMinor: 500,
            tz: "UTC",
          },
        ],
      }),
    ).toThrow(/weaker than parent/);

    const { bot: child } = store.createBot({
      botId: "bot_child",
      slug: "eph-ok",
      displayName: "Eph OK",
      kind: "ephemeral",
      role: "Tmp",
      soulSha256: SOUL_HASH,
      autonomyLevel: 2,
      bindingId: "bind_cli",
      parentBotId: parent.botId,
      capabilities: [
        { capability: "fs.write", scopeJson: JSON.stringify({ glob: "workspace/reports/q1.md" }) },
      ],
      guards: [
        {
          guard: "send:email",
          mode: "ask_every_time",
          dailyCap: null,
          perActionCapMinor: 300,
          tz: "UTC",
        },
      ],
    });

    expect(() => store.updatePermissions(child.botId, { autonomyLevel: 3 })).toThrow(
      /exceeds parent/,
    );

    const childApr = store.createApprovalRequest({
      botId: child.botId,
      runId: "r_c",
      actionId: "a_c",
      actionClass: "send",
      payloadSha256: PAYLOAD_HASH_A,
      ttlSec: 300,
    });
    store.approveRequest(childApr.approvalId, { approvedBy: "owner", channel: "desktop", nowMs });

    store.updatePermissions(parent.botId, { autonomyLevel: 1 });
    expect(store.getBot(child.botId)?.state).toBe("archived");
    expect(store.getApproval(childApr.approvalId)?.status).toBe("void");

    const { bot: child2 } = store.createBot({
      botId: "bot_child2",
      slug: "eph-ok-2",
      displayName: "Eph OK 2",
      kind: "ephemeral",
      role: "Tmp 2",
      soulSha256: SOUL_HASH,
      autonomyLevel: 1,
      bindingId: "bind_cli",
      parentBotId: parent.botId,
      guards: [
        {
          guard: "send:email",
          mode: "deny",
          dailyCap: null,
          perActionCapMinor: 100,
          tz: "UTC",
        },
      ],
    });
    store.archiveBot(parent.botId);
    expect(store.getBot(child2.botId)?.state).toBe("archived");
    store.close();
  });
});

import { describe, expect, it } from "vitest";
import { BotStore } from "../src/bots/core/bot-store";
import {
  BASE_REGISTERED_TOOLS,
  makeAction,
  PAYLOAD_HASH_A,
  SOUL_HASH,
  WORKSPACE_REPORTS_GLOB,
} from "../src/bots/policy/test-fixtures";

describe("P4-1 Bot Core & Policy Engine end-to-end integration", () => {
  it("runs authorizeAction -> approval -> single-use CAS -> permission epoch void -> estop end-to-end", () => {
    const nowMs = Date.UTC(2026, 10, 24, 12, 0, 0);
    const store = new BotStore(":memory:", { now: () => nowMs });
    store.upsertProviderBinding({
      bindingId: "bind_cli",
      harness: "claude-code",
      model: "claude-sonnet-4-6",
      authMode: "host_cli_login",
      vaultRef: null,
      endpoint: null,
    });
    const { bot } = store.createBot({
      botId: "bot_e2e",
      slug: "e2e-bot",
      displayName: "E2E Bot",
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
          mode: "daily_allowance",
          dailyCap: 1,
          perActionCapMinor: null,
          tz: "UTC",
        },
      ],
    });

    const extra = {
      chainAuthorityCeiling: 3 as const,
      knownRecipients: ["alice@example.com"],
      registeredTools: BASE_REGISTERED_TOOLS,
    };

    const writeOk = store.authorizeAction(
      makeAction("write_scoped", {
        botId: bot.botId,
        policyEpoch: bot.policyEpoch,
        target: { kind: "path", value: "workspace/reports/weekly.md" },
      }),
      extra,
    );
    expect(writeOk.decision.kind).toBe("allow");

    const send1 = store.authorizeAction(
      makeAction("send", { botId: bot.botId, policyEpoch: bot.policyEpoch }),
      extra,
    );
    expect(send1.decision.kind).toBe("allow");
    expect(send1.guardConsumed).toBe(true);

    const send2 = store.authorizeAction(
      makeAction("send", { botId: bot.botId, policyEpoch: bot.policyEpoch }),
      extra,
    );
    expect(send2.decision.kind).toBe("ask");

    const finReq = store.createApprovalRequest({
      botId: bot.botId,
      runId: "run_e2e",
      actionId: "act_fin",
      actionClass: "financial",
      reversible: false,
      tainted: false,
      payloadSha256: PAYLOAD_HASH_A,
      ttlSec: 300,
    });
    store.approveRequest(finReq.approvalId, {
      approvedBy: "owner",
      channel: "mobile",
      paired: true,
      biometricVerified: true,
    });
    expect(
      store.consumeApproval({
        approvalId: finReq.approvalId,
        botId: bot.botId,
        payloadSha256: PAYLOAD_HASH_A,
        policyEpoch: bot.policyEpoch,
      }).consumed,
    ).toBe(true);
    expect(
      store.consumeApproval({
        approvalId: finReq.approvalId,
        botId: bot.botId,
        payloadSha256: PAYLOAD_HASH_A,
        policyEpoch: bot.policyEpoch,
      }).consumed,
    ).toBe(false);

    store.triggerEstop();
    const afterEstop = store.authorizeAction(
      makeAction("read_local", { botId: bot.botId, policyEpoch: bot.policyEpoch + 1 }),
      extra,
    );
    expect(afterEstop.decision).toEqual({ kind: "deny", rule: "estop_active" });
    store.close();
  });
});

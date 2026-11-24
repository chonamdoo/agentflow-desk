import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { BotStore } from "../src/bots/core/bot-store";
import {
  BASE_REGISTERED_TOOLS,
  makeAction,
  PAYLOAD_HASH_A,
  SOUL_HASH,
  WORKSPACE_REPORTS_GLOB,
} from "../src/bots/policy/test-fixtures";
import { openDatabase } from "../src/db/client";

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
        runId: "run_e2e",
        actionClass: "financial",
        payloadSha256: PAYLOAD_HASH_A,
        policyEpoch: bot.policyEpoch,
      }).consumed,
    ).toBe(true);
    expect(
      store.consumeApproval({
        approvalId: finReq.approvalId,
        botId: bot.botId,
        runId: "run_e2e",
        actionClass: "financial",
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

  it("supports Drizzle-migrated DB with nullable bindingId, deliverable_signoff/resume_run classes, and M-03 runId/actionClass CAS binding", () => {
    const nowMs = Date.UTC(2026, 10, 24, 15, 0, 0);
    const opened = openDatabase(":memory:");
    try {
      expect(opened.client.prepare("PRAGMA foreign_key_check").all()).toEqual([]);

      const store = new BotStore(opened.client, { now: () => nowMs, skipSchemaInit: true });
      const { bot } = store.createBot({
        botId: "bot_unbound_l0",
        slug: "unbound-l0",
        displayName: "Unbound L0 Bot",
        kind: "primary",
        role: "Starter",
        soulSha256: SOUL_HASH,
        autonomyLevel: 0,
        bindingId: null,
      });
      const rawRow = opened.client
        .prepare("SELECT binding_id FROM bots WHERE bot_id = ?")
        .get(bot.botId) as { binding_id: string | null };
      expect(rawRow.binding_id).toBeNull();
      expect(bot.bindingId).toBeNull();
      expect(store.getBot(bot.botId)?.bindingId).toBeNull();

      const signoffReq = store.createApprovalRequest({
        botId: bot.botId,
        runId: "run_signoff_1",
        actionId: "act_signoff",
        actionClass: "deliverable_signoff",
        reversible: true,
        tainted: false,
        payloadSha256: PAYLOAD_HASH_A,
        ttlSec: 300,
      });
      expect(() =>
        store.approveRequest(signoffReq.approvalId, {
          approvedBy: "tg_user",
          channel: "telegram",
          paired: true,
        }),
      ).toThrow(/cannot approve/);
      expect(() =>
        store.approveRequest(signoffReq.approvalId, {
          approvedBy: "owner",
          channel: "mobile",
          paired: true,
          biometricVerified: false,
        }),
      ).toThrow(/biometric/);
      store.approveRequest(signoffReq.approvalId, { approvedBy: "owner", channel: "desktop" });

      expect(
        store.consumeApproval({
          approvalId: signoffReq.approvalId,
          botId: bot.botId,
          runId: "run_wrong",
          actionClass: "deliverable_signoff",
          payloadSha256: PAYLOAD_HASH_A,
          policyEpoch: bot.policyEpoch,
        }),
      ).toEqual({ consumed: false, reason: "not_consumable" });

      expect(
        store.consumeApproval({
          approvalId: signoffReq.approvalId,
          botId: bot.botId,
          runId: "run_signoff_1",
          actionClass: "resume_run",
          payloadSha256: PAYLOAD_HASH_A,
          policyEpoch: bot.policyEpoch,
        }),
      ).toEqual({ consumed: false, reason: "not_consumable" });

      expect(
        store.consumeApproval({
          approvalId: signoffReq.approvalId,
          botId: bot.botId,
          runId: "run_signoff_1",
          actionClass: "deliverable_signoff",
          payloadSha256: PAYLOAD_HASH_A,
          policyEpoch: bot.policyEpoch,
        }),
      ).toMatchObject({
        consumed: true,
        approval: {
          approvalId: signoffReq.approvalId,
          actionClass: "deliverable_signoff",
          status: "consumed",
        },
      });

      const resumeReq = store.createApprovalRequest({
        botId: bot.botId,
        runId: "run_resume_1",
        actionId: "act_resume",
        actionClass: "resume_run",
        payloadSha256: PAYLOAD_HASH_A,
        ttlSec: 300,
      });
      store.approveRequest(resumeReq.approvalId, { approvedBy: "owner", channel: "desktop" });
      expect(
        store.consumeApproval({
          approvalId: resumeReq.approvalId,
          botId: bot.botId,
          runId: "run_resume_1",
          actionClass: "resume_run",
          payloadSha256: PAYLOAD_HASH_A,
          policyEpoch: bot.policyEpoch,
        }),
      ).toMatchObject({
        consumed: true,
        approval: {
          approvalId: resumeReq.approvalId,
          actionClass: "resume_run",
          status: "consumed",
        },
      });

      expect(opened.client.prepare("PRAGMA foreign_key_check").all()).toEqual([]);
    } finally {
      opened.close();
    }
  });

  it("supports inline bot-schema nullable bindingId and re-opens populated Drizzle DB cleanly without table rebuilds", () => {
    const inlineStore = new BotStore(":memory:");
    try {
      const { bot } = inlineStore.createBot({
        botId: "bot_inline_unbound",
        slug: "inline-unbound",
        displayName: "Inline Unbound",
        kind: "primary",
        role: "Starter",
        soulSha256: SOUL_HASH,
        autonomyLevel: 0,
        bindingId: null,
      });
      expect(bot.bindingId).toBeNull();
      expect(inlineStore.getBot(bot.botId)?.bindingId).toBeNull();
    } finally {
      inlineStore.close();
    }

    const migrationSql = readFileSync(
      resolve(import.meta.dirname, "../drizzle/20261124185815_p4_p45_bot_platform/migration.sql"),
      "utf8",
    );
    expect(migrationSql).not.toMatch(/DROP TABLE/i);
    expect(migrationSql).not.toMatch(/PRAGMA foreign_keys=OFF/i);

    const dir = mkdtempSync(join(tmpdir(), "afdesk-drizzle-reopen-"));
    try {
      const dbPath = join(dir, "codeden.db");
      const nowMs = Date.UTC(2026, 10, 24, 16, 0, 0);
      const first = openDatabase(dbPath);
      try {
        first.client
          .prepare(
            `INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, binding_id, policy_epoch, state, created_at, updated_at)
             VALUES ('bot_mig_1', 'mig-chief', 'Mig Chief', 'primary', 'Chief', ?, 0, 1, NULL, 1, 'active', ?, ?)`,
          )
          .run(SOUL_HASH, nowMs, nowMs);
        first.client
          .prepare(
            `INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at)
             VALUES ('run_mig_1', 'bot_mig_1', 'custom', 'chain_mig_1', 'owner', 1, 0, 1, 'QUEUED', 10000, ?, ?)`,
          )
          .run(nowMs, nowMs);
        first.client
          .prepare(
            `INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at)
             VALUES ('apr_mig_1', 'bot_mig_1', 'run_mig_1', 'act_1', 'resume_run', 0, 1, ?, 1, 'pending', ?, ?)`,
          )
          .run(PAYLOAD_HASH_A, nowMs, nowMs + 60_000);
        expect(first.client.prepare("PRAGMA foreign_key_check").all()).toEqual([]);
      } finally {
        first.close();
      }

      const reopened = openDatabase(dbPath);
      try {
        expect(reopened.client.prepare("PRAGMA foreign_key_check").all()).toEqual([]);
        const count = reopened.client
          .prepare("SELECT COUNT(*) AS cnt FROM bot_approvals WHERE approval_id = 'apr_mig_1'")
          .get() as { cnt: number };
        expect(count.cnt).toBe(1);
      } finally {
        reopened.close();
      }
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});

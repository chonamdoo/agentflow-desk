import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Worker } from "node:worker_threads";
import { describe, expect, it } from "vitest";
import { PAYLOAD_HASH_A, PAYLOAD_HASH_B, SOUL_HASH } from "../policy/test-fixtures";
import { BotStore, type BotStoreTestFaults } from "./bot-store";

function createStore(
  dbPath = ":memory:",
  now = () => 1_700_000_000_000,
  faults?: BotStoreTestFaults,
): BotStore {
  const store = new BotStore(dbPath, { now, testFaults: faults });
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

const CAS_WORKER_SCRIPT = `
const { DatabaseSync } = require("node:sqlite");
const { parentPort, workerData } = require("node:worker_threads");

const { dbPath, approvalId, botId, payloadSha256, policyEpoch, nowMs, attempts, barrierBuf, workerCount } = workerData;
const barrier = new Int32Array(barrierBuf);
const db = new DatabaseSync(dbPath);
db.exec("PRAGMA busy_timeout = 5000;");
db.exec("PRAGMA foreign_keys = ON;");

const arrived = Atomics.add(barrier, 0, 1) + 1;
if (arrived === workerCount) {
  Atomics.store(barrier, 1, 1);
  Atomics.notify(barrier, 1, workerCount);
} else {
  while (Atomics.load(barrier, 1) === 0) {
    Atomics.wait(barrier, 1, 0, 50);
  }
}

let wins = 0;
const stmt = db.prepare(
  "UPDATE bot_approvals SET status = 'consumed', consumed_at = ? WHERE approval_id = ? AND bot_id = ? AND status = 'approved' AND consumed_at IS NULL AND payload_sha256 = ? AND policy_epoch = ? AND expires_at > ?"
);
for (let i = 0; i < attempts; i += 1) {
  db.exec("BEGIN IMMEDIATE;");
  try {
    const res = stmt.run(nowMs, approvalId, botId, payloadSha256, policyEpoch, nowMs);
    db.exec("COMMIT;");
    if (Number(res.changes) === 1) wins += 1;
  } catch (err) {
    if (db.isTransaction) db.exec("ROLLBACK;");
    throw err;
  }
}
db.close();
parentPort.postMessage(wins);
`;

describe("P4-1 approval.cas", () => {
  it("allows exactly 1 of 120 concurrent multi-connection worker_threads CAS consumes on a WAL file DB", async () => {
    const dir = mkdtempSync(join(tmpdir(), "afdesk-p4-cas-"));
    const dbPath = join(dir, "desk.db");
    const nowMs = 1_700_000_000_000;
    const store = createStore(dbPath, () => nowMs);
    try {
      const { bot } = store.createBot({
        botId: "bot_cas",
        slug: "cas-bot",
        displayName: "CAS Bot",
        kind: "primary",
        role: "Chief",
        soulSha256: SOUL_HASH,
        bindingId: "bind_cli",
      });
      const req = store.createApprovalRequest({
        botId: bot.botId,
        runId: "run_1",
        actionId: "act_1",
        actionClass: "financial",
        payloadSha256: PAYLOAD_HASH_A,
        ttlSec: 300,
      });
      const approved = store.approveRequest(req.approvalId, {
        approvedBy: "owner",
        channel: "desktop",
        nowMs,
      });
      expect(approved?.status).toBe("approved");

      const workerCount = 8;
      const attempts = 15;
      const barrierBuf = new SharedArrayBuffer(8);
      const workers = Array.from(
        { length: workerCount },
        () =>
          new Promise<number>((resolve, reject) => {
            const w = new Worker(CAS_WORKER_SCRIPT, {
              eval: true,
              workerData: {
                dbPath,
                approvalId: req.approvalId,
                botId: bot.botId,
                payloadSha256: PAYLOAD_HASH_A,
                policyEpoch: bot.policyEpoch,
                nowMs,
                attempts,
                barrierBuf,
                workerCount,
              },
            });
            w.once("message", (wins) => resolve(Number(wins)));
            w.once("error", reject);
          }),
      );
      const winCounts = await Promise.all(workers);
      const totalWins = winCounts.reduce((acc, n) => acc + n, 0);
      expect(totalWins).toBe(1);

      const finalRow = store.getApproval(req.approvalId);
      expect(finalRow?.status).toBe("consumed");
      expect(finalRow?.consumedAt).toBe(nowMs);
    } finally {
      store.close();
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("rejects payload hash, epoch, expiry, TTL cap, and E.3 channel violations, and expires stale approvals", () => {
    const nowMs = 1_700_000_000_000;
    const store = createStore(":memory:", () => nowMs);
    const { bot } = store.createBot({
      botId: "bot_cas2",
      slug: "cas-bot-2",
      displayName: "CAS Bot 2",
      kind: "primary",
      role: "Chief",
      soulSha256: SOUL_HASH,
      bindingId: "bind_cli",
    });

    expect(() =>
      store.createApprovalRequest({
        botId: bot.botId,
        runId: "run_1",
        actionId: "act_ttl_bad",
        actionClass: "financial",
        payloadSha256: PAYLOAD_HASH_A,
        ttlSec: 301,
      }),
    ).toThrow(/ttlSec/);

    expect(() =>
      store.createApprovalRequest({
        botId: bot.botId,
        runId: "run_1",
        actionId: "act_ttl_gen_bad",
        actionClass: "send",
        payloadSha256: PAYLOAD_HASH_A,
        ttlSec: 601,
      }),
    ).toThrow(/ttlSec/);

    const finReq = store.createApprovalRequest({
      botId: bot.botId,
      runId: "run_1",
      actionId: "act_fin",
      actionClass: "financial",
      payloadSha256: PAYLOAD_HASH_A,
      ttlSec: 300,
    });

    expect(() =>
      store.approveRequest(finReq.approvalId, {
        approvedBy: "tg_user",
        channel: "telegram",
        nowMs,
      }),
    ).toThrow(/cannot approve 'financial'/);

    expect(() =>
      store.approveRequest(finReq.approvalId, {
        approvedBy: "owner",
        channel: "mobile",
        biometricVerified: false,
        nowMs,
      }),
    ).toThrow(/requires biometric verification/);

    const mobileApproved = store.approveRequest(finReq.approvalId, {
      approvedBy: "owner",
      channel: "mobile",
      biometricVerified: true,
      nowMs,
    });
    expect(mobileApproved?.status).toBe("approved");

    expect(
      store.consumeApproval({
        approvalId: finReq.approvalId,
        botId: bot.botId,
        payloadSha256: PAYLOAD_HASH_B,
        policyEpoch: bot.policyEpoch,
        nowMs,
      }),
    ).toEqual({ consumed: false, reason: "not_consumable" });

    expect(
      store.consumeApproval({
        approvalId: finReq.approvalId,
        botId: bot.botId,
        payloadSha256: PAYLOAD_HASH_A,
        policyEpoch: bot.policyEpoch + 1,
        nowMs,
      }),
    ).toEqual({ consumed: false, reason: "epoch_mismatch" });

    expect(
      store.consumeApproval({
        approvalId: finReq.approvalId,
        botId: bot.botId,
        payloadSha256: PAYLOAD_HASH_A,
        policyEpoch: bot.policyEpoch,
        nowMs: nowMs + 301_000,
      }),
    ).toEqual({ consumed: false, reason: "not_consumable" });

    const expiredCount = store.expireStaleApprovals(nowMs + 301_000);
    expect(expiredCount).toBe(1);
    expect(store.getApproval(finReq.approvalId)?.status).toBe("expired");
    store.close();
  });

  it("guard-off probes: disabling single-use CAS or epoch check provably breaks approval invariants", () => {
    const assertSingleUse = (faults?: BotStoreTestFaults) => {
      const nowMs = 1_700_000_000_000;
      const store = createStore(":memory:", () => nowMs, faults);
      try {
        const { bot } = store.createBot({
          botId: "bot_f",
          slug: "fault-bot",
          displayName: "Fault",
          kind: "primary",
          role: "Chief",
          soulSha256: SOUL_HASH,
          bindingId: "bind_cli",
        });
        const req = store.createApprovalRequest({
          botId: bot.botId,
          runId: "r",
          actionId: "a",
          actionClass: "send",
          payloadSha256: PAYLOAD_HASH_A,
          ttlSec: 300,
        });
        store.approveRequest(req.approvalId, { approvedBy: "owner", channel: "desktop", nowMs });
        const first = store.consumeApproval({
          approvalId: req.approvalId,
          botId: bot.botId,
          payloadSha256: PAYLOAD_HASH_A,
          policyEpoch: bot.policyEpoch,
          nowMs,
        });
        const second = store.consumeApproval({
          approvalId: req.approvalId,
          botId: bot.botId,
          payloadSha256: PAYLOAD_HASH_A,
          policyEpoch: bot.policyEpoch,
          nowMs,
        });
        if (!first.consumed || second.consumed) {
          throw new Error("single-use approval invariant violated");
        }
      } finally {
        store.close();
      }
    };
    expect(() => assertSingleUse()).not.toThrow();
    expect(() => assertSingleUse({ disableApprovalSingleUseCheck: true })).toThrow(
      /single-use approval invariant violated/,
    );

    const assertEpochCheck = (faults?: BotStoreTestFaults) => {
      const nowMs = 1_700_000_000_000;
      const store = createStore(":memory:", () => nowMs, faults);
      try {
        const { bot } = store.createBot({
          botId: "bot_f2",
          slug: "fault-bot-2",
          displayName: "Fault 2",
          kind: "primary",
          role: "Chief",
          soulSha256: SOUL_HASH,
          bindingId: "bind_cli",
        });
        const req = store.createApprovalRequest({
          botId: bot.botId,
          runId: "r",
          actionId: "a",
          actionClass: "send",
          payloadSha256: PAYLOAD_HASH_A,
          ttlSec: 300,
        });
        store.approveRequest(req.approvalId, { approvedBy: "owner", channel: "desktop", nowMs });
        const res = store.consumeApproval({
          approvalId: req.approvalId,
          botId: bot.botId,
          payloadSha256: PAYLOAD_HASH_A,
          policyEpoch: bot.policyEpoch + 99,
          nowMs,
        });
        if (res.consumed) throw new Error("approval epoch invariant violated");
      } finally {
        store.close();
      }
    };
    expect(() => assertEpochCheck()).not.toThrow();
    expect(() => assertEpochCheck({ disableApprovalCasEpochCheck: true })).toThrow(
      /approval epoch invariant violated/,
    );
  });
});

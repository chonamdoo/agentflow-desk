import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { Worker } from "node:worker_threads";
import { describe, expect, it } from "vitest";
import { PAYLOAD_HASH_A, PAYLOAD_HASH_B, SOUL_HASH } from "../policy/test-fixtures";
import { BotStore } from "./bot-store";
import { type BotVitestFaults, withBotTestFaults } from "./vitest-fault-harness";

const CORE_DIR = dirname(fileURLToPath(import.meta.url));
const BOT_STORE_MODULE = join(CORE_DIR, "bot-store.ts");
const FAULT_HARNESS_MODULE = join(CORE_DIR, "vitest-fault-harness.ts");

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

const PROD_CAS_WORKER_SCRIPT = `
import { parentPort, workerData } from "node:worker_threads";
import { BotStore } from ${JSON.stringify(BOT_STORE_MODULE)};
import { withBotTestFaults } from ${JSON.stringify(FAULT_HARNESS_MODULE)};

const { dbPath, approvalId, botId, runId, actionClass, payloadSha256, policyEpoch, nowMs, attempts, barrierBuf, workerCount, faults } = workerData;
const barrier = new Int32Array(barrierBuf);
const store = new BotStore(dbPath, { now: () => nowMs });

const arrived = Atomics.add(barrier, 0, 1) + 1;
if (arrived === workerCount) {
  Atomics.store(barrier, 1, 1);
  Atomics.notify(barrier, 1, workerCount);
} else {
  while (Atomics.load(barrier, 1) === 0) {
    Atomics.wait(barrier, 1, 0, 50);
  }
}

const runLoop = () => {
  let wins = 0;
  for (let i = 0; i < attempts; i += 1) {
    const res = store.consumeApproval({ approvalId, botId, runId, actionClass, payloadSha256, policyEpoch });
    if (res.consumed) wins += 1;
  }
  return wins;
};
const wins = faults ? withBotTestFaults(faults, runLoop) : runLoop();
store.close();
parentPort!.postMessage(wins);
`;

async function runConcurrentCasRace(faults?: BotVitestFaults): Promise<number> {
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
      reversible: false,
      tainted: false,
      payloadSha256: PAYLOAD_HASH_A,
      ttlSec: 300,
    });
    const approved = store.approveRequest(req.approvalId, {
      approvedBy: "owner",
      channel: "desktop",
    });
    expect(approved?.status).toBe("approved");

    const workerCount = 8;
    const attempts = 15;
    const barrierBuf = new SharedArrayBuffer(8);
    const workers = Array.from(
      { length: workerCount },
      () =>
        new Promise<number>((resolve, reject) => {
          const w = new Worker(PROD_CAS_WORKER_SCRIPT, {
            eval: true,
            execArgv: ["--import", "tsx"],
            workerData: {
              dbPath,
              approvalId: req.approvalId,
              botId: bot.botId,
              runId: "run_1",
              actionClass: "financial",
              payloadSha256: PAYLOAD_HASH_A,
              policyEpoch: bot.policyEpoch,
              nowMs,
              attempts,
              barrierBuf,
              workerCount,
              faults,
            },
          });
          w.once("message", (wins) => resolve(Number(wins)));
          w.once("error", reject);
        }),
    );
    const winCounts = await Promise.all(workers);
    return winCounts.reduce((acc, n) => acc + n, 0);
  } finally {
    store.close();
    rmSync(dir, { recursive: true, force: true });
  }
}

describe("P4-1 approval.cas", () => {
  it("H-A: production BotStore.consumeApproval allows exactly 1 of 120 concurrent worker_threads calls (and guard-off fails)", async () => {
    const strictWins = await runConcurrentCasRace();
    expect(strictWins).toBe(1);

    const faultWins = await runConcurrentCasRace({ disableApprovalSingleUseCheck: true });
    expect(faultWins).toBeGreaterThan(1);
  });

  it("F-15 & M-b & H-B: enforces TTL caps, strict E.3 channel/mobile/MFA/paired allowlist, server-clock expiry, and hash/epoch checks", () => {
    let nowMs = 1_700_000_000_000;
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

    const irrevSendReq = store.createApprovalRequest({
      botId: bot.botId,
      runId: "run_1",
      actionId: "act_send",
      actionClass: "send",
      reversible: false,
      tainted: false,
      payloadSha256: PAYLOAD_HASH_A,
      ttlSec: 300,
    });
    expect(() =>
      store.approveRequest(irrevSendReq.approvalId, {
        approvedBy: "tg_user",
        channel: "telegram",
        paired: true,
      }),
    ).toThrow(/cannot approve 'send'/);

    const taintedWriteReq = store.createApprovalRequest({
      botId: bot.botId,
      runId: "run_1",
      actionId: "act_write_tainted",
      actionClass: "write_scoped",
      reversible: true,
      tainted: true,
      payloadSha256: PAYLOAD_HASH_A,
      ttlSec: 300,
    });
    expect(() =>
      store.approveRequest(taintedWriteReq.approvalId, {
        approvedBy: "slack_user",
        channel: "slack",
        paired: true,
      }),
    ).toThrow(/cannot approve 'write_scoped'/);

    const cleanRevWriteReq = store.createApprovalRequest({
      botId: bot.botId,
      runId: "run_1",
      actionId: "act_write_clean",
      actionClass: "write_scoped",
      reversible: true,
      tainted: false,
      payloadSha256: PAYLOAD_HASH_A,
      ttlSec: 300,
    });
    expect(() =>
      store.approveRequest(cleanRevWriteReq.approvalId, {
        approvedBy: "guest",
        channel: "telegram",
      }),
    ).toThrow(/Unpaired sender/);
    expect(() =>
      store.approveRequest(cleanRevWriteReq.approvalId, {
        approvedBy: "guest",
        channel: "telegram",
        paired: false,
      }),
    ).toThrow(/Unpaired sender/);
    expect(
      store.approveRequest(cleanRevWriteReq.approvalId, {
        approvedBy: "tg_user",
        channel: "telegram",
        paired: true,
      })?.status,
    ).toBe("approved");

    const credFillReq = store.createApprovalRequest({
      botId: bot.botId,
      runId: "run_1",
      actionId: "act_cred",
      actionClass: "credential_fill",
      reversible: true,
      tainted: false,
      payloadSha256: PAYLOAD_HASH_A,
      ttlSec: 300,
    });
    expect(() =>
      store.approveRequest(credFillReq.approvalId, {
        approvedBy: "owner",
        channel: "mobile",
        biometricVerified: true,
      }),
    ).toThrow(/Unpaired sender/);
    expect(() =>
      store.approveRequest(credFillReq.approvalId, {
        approvedBy: "owner",
        channel: "mobile",
        paired: true,
        biometricVerified: false,
      }),
    ).toThrow(/requires biometric verification/);
    expect(
      store.approveRequest(credFillReq.approvalId, {
        approvedBy: "owner",
        channel: "mobile",
        paired: true,
        biometricVerified: true,
      })?.status,
    ).toBe("approved");

    const botContactReq = store.createApprovalRequest({
      botId: bot.botId,
      runId: "run_1",
      actionId: "act_bc",
      actionClass: "bot_contact",
      reversible: true,
      tainted: false,
      payloadSha256: PAYLOAD_HASH_A,
      ttlSec: 300,
    });
    expect(() =>
      store.approveRequest(botContactReq.approvalId, {
        approvedBy: "owner",
        channel: "mobile",
        paired: true,
        biometricVerified: false,
      }),
    ).toThrow(/requires biometric verification/);

    const finReq = store.createApprovalRequest({
      botId: bot.botId,
      runId: "run_1",
      actionId: "act_fin",
      actionClass: "financial",
      reversible: false,
      tainted: false,
      payloadSha256: PAYLOAD_HASH_A,
      ttlSec: 300,
    });
    expect(() =>
      store.approveRequest(finReq.approvalId, {
        approvedBy: "owner",
        channel: "mobile",
        paired: true,
        biometricVerified: false,
      }),
    ).toThrow(/requires biometric verification/);
    expect(
      store.approveRequest(finReq.approvalId, {
        approvedBy: "owner",
        channel: "mobile",
        paired: true,
        biometricVerified: true,
      })?.status,
    ).toBe("approved");

    expect(
      store.consumeApproval({
        approvalId: finReq.approvalId,
        botId: bot.botId,
        runId: "run_1",
        actionClass: "financial",
        payloadSha256: PAYLOAD_HASH_B,
        policyEpoch: bot.policyEpoch,
      }),
    ).toEqual({ consumed: false, reason: "not_consumable" });

    expect(
      store.consumeApproval({
        approvalId: finReq.approvalId,
        botId: bot.botId,
        runId: "run_wrong",
        actionClass: "financial",
        payloadSha256: PAYLOAD_HASH_A,
        policyEpoch: bot.policyEpoch,
      }),
    ).toEqual({ consumed: false, reason: "not_consumable" });

    expect(
      store.consumeApproval({
        approvalId: finReq.approvalId,
        botId: bot.botId,
        runId: "run_1",
        actionClass: "send",
        payloadSha256: PAYLOAD_HASH_A,
        policyEpoch: bot.policyEpoch,
      }),
    ).toEqual({ consumed: false, reason: "not_consumable" });

    expect(
      store.consumeApproval({
        approvalId: finReq.approvalId,
        botId: bot.botId,
        runId: "run_1",
        actionClass: "financial",
        payloadSha256: PAYLOAD_HASH_A,
        policyEpoch: bot.policyEpoch + 1,
      }),
    ).toEqual({ consumed: false, reason: "epoch_mismatch" });

    nowMs += 301_000;
    expect(
      store.consumeApproval({
        approvalId: finReq.approvalId,
        botId: bot.botId,
        runId: "run_1",
        actionClass: "financial",
        payloadSha256: PAYLOAD_HASH_A,
        policyEpoch: bot.policyEpoch,
      }),
    ).toEqual({ consumed: false, reason: "not_consumable" });

    expect(store.expireStaleApprovals()).toBeGreaterThanOrEqual(1);
    expect(store.getApproval(finReq.approvalId)?.status).toBe("expired");
    store.close();
  });

  it("guard-off probe: disabling epoch check via VITEST harness provably breaks approval epoch invariant", () => {
    const assertEpochCheck = (faults?: BotVitestFaults) => {
      const nowMs = 1_700_000_000_000;
      const store = createStore(":memory:", () => nowMs);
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
        store.approveRequest(req.approvalId, { approvedBy: "owner", channel: "desktop" });
        const consume = () =>
          store.consumeApproval({
            approvalId: req.approvalId,
            botId: bot.botId,
            runId: "r",
            actionClass: "send",
            payloadSha256: PAYLOAD_HASH_A,
            policyEpoch: bot.policyEpoch + 99,
          });
        const res = faults ? withBotTestFaults(faults, consume) : consume();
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

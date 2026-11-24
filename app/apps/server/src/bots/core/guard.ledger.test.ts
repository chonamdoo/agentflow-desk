import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Worker } from "node:worker_threads";
import { describe, expect, it } from "vitest";
import { BASE_REGISTERED_TOOLS, makeAction, SOUL_HASH } from "../policy/test-fixtures";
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

const LEDGER_WORKER_SCRIPT = `
const { DatabaseSync } = require("node:sqlite");
const { parentPort, workerData } = require("node:worker_threads");

const { dbPath, botId, guard, dayKey, cap, attempts, barrierBuf, workerCount } = workerData;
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

let consumed = 0;
const ins = db.prepare(
  "INSERT OR IGNORE INTO bot_guard_ledger (bot_id, guard, day_key, used) VALUES (?, ?, ?, 0)"
);
const upd = db.prepare(
  "UPDATE bot_guard_ledger SET used = used + 1 WHERE bot_id = ? AND guard = ? AND day_key = ? AND used < ?"
);
for (let i = 0; i < attempts; i += 1) {
  db.exec("BEGIN IMMEDIATE;");
  try {
    ins.run(botId, guard, dayKey);
    const res = upd.run(botId, guard, dayKey, cap);
    db.exec("COMMIT;");
    if (Number(res.changes) === 1) consumed += 1;
  } catch (err) {
    if (db.isTransaction) db.exec("ROLLBACK;");
    throw err;
  }
}
db.close();
parentPort.postMessage(consumed);
`;

describe("P4-1 guard.ledger & atomic authorizeAction", () => {
  it("enforces exact cap under 80 concurrent multi-connection worker_threads updates with 0 overshoot", async () => {
    const dir = mkdtempSync(join(tmpdir(), "afdesk-p4-ledger-"));
    const dbPath = join(dir, "desk.db");
    const nowMs = Date.UTC(2026, 10, 24, 10, 0, 0);
    const store = createStore(dbPath, () => nowMs);
    try {
      const { bot } = store.createBot({
        botId: "bot_ledger",
        slug: "ledger-bot",
        displayName: "Ledger Bot",
        kind: "primary",
        role: "Comms",
        soulSha256: SOUL_HASH,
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

      const workerCount = 8;
      const attempts = 10;
      const barrierBuf = new SharedArrayBuffer(8);
      const workers = Array.from(
        { length: workerCount },
        () =>
          new Promise<number>((resolve, reject) => {
            const w = new Worker(LEDGER_WORKER_SCRIPT, {
              eval: true,
              workerData: {
                dbPath,
                botId: bot.botId,
                guard: "send:email",
                dayKey: "2026-11-24",
                cap: 5,
                attempts,
                barrierBuf,
                workerCount,
              },
            });
            w.once("message", (n) => resolve(Number(n)));
            w.once("error", reject);
          }),
      );
      const totals = await Promise.all(workers);
      expect(totals.reduce((a, b) => a + b, 0)).toBe(5);

      const extra = store.consumeGuardAllowance(bot.botId, "send:email", nowMs);
      expect(extra.consumed).toBe(false);
      expect(extra.used).toBe(5);
      expect(extra.remaining).toBe(0);
    } finally {
      store.close();
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("H1: atomically decides and deducts allowance in authorizeAction, resets by guard tz midnight, and blocks estop/archived", () => {
    let nowMs = Date.UTC(2026, 10, 24, 14, 59, 0);
    const store = createStore(":memory:", () => nowMs);
    const { bot } = store.createBot({
      botId: "bot_auth",
      slug: "auth-bot",
      displayName: "Auth Bot",
      kind: "primary",
      role: "Comms",
      soulSha256: SOUL_HASH,
      autonomyLevel: 2,
      bindingId: "bind_cli",
      guards: [
        {
          guard: "send:email",
          mode: "daily_allowance",
          dailyCap: 2,
          perActionCapMinor: null,
          tz: "Asia/Seoul",
        },
      ],
    });

    const extra = {
      chainAuthorityCeiling: 3 as const,
      knownRecipients: ["alice@example.com"],
      registeredTools: BASE_REGISTERED_TOOLS,
    };
    const act = makeAction("send", { botId: bot.botId, policyEpoch: bot.policyEpoch });

    const r1 = store.authorizeAction(act, extra);
    expect(r1.decision.kind).toBe("allow");
    expect(r1.guardConsumed).toBe(true);

    const r2 = store.authorizeAction(act, extra);
    expect(r2.decision.kind).toBe("allow");
    expect(r2.guardConsumed).toBe(true);

    const r3 = store.authorizeAction(act, extra);
    expect(r3.decision.kind).toBe("ask");
    expect(r3.guardConsumed).toBe(false);

    nowMs = Date.UTC(2026, 10, 24, 15, 1, 0);
    const nextSeoulDay = store.authorizeAction(act, extra);
    expect(nextSeoulDay.decision.kind).toBe("allow");
    expect(nextSeoulDay.guardConsumed).toBe(true);

    store.triggerEstop(nowMs);
    const underEstop = store.consumeGuardAllowance(bot.botId, "send:email", nowMs);
    expect(underEstop.consumed).toBe(false);

    store.clearEstop({ clearedBy: "owner", channel: "desktop", nowMs });
    store.archiveBot(bot.botId, nowMs);
    const underArchive = store.consumeGuardAllowance(bot.botId, "send:email", nowMs);
    expect(underArchive.consumed).toBe(false);
    store.close();
  });

  it("guard-off probe: disabling atomic cap check provably violates dailyCap", () => {
    const assertDailyCap = (faults?: BotStoreTestFaults) => {
      const nowMs = Date.UTC(2026, 10, 24, 10, 0, 0);
      const store = createStore(":memory:", () => nowMs, faults);
      try {
        const { bot } = store.createBot({
          botId: "bot_cap_f",
          slug: "cap-fault",
          displayName: "Cap Fault",
          kind: "primary",
          role: "Comms",
          soulSha256: SOUL_HASH,
          bindingId: "bind_cli",
          guards: [
            {
              guard: "send:email",
              mode: "daily_allowance",
              dailyCap: 2,
              perActionCapMinor: null,
              tz: "UTC",
            },
          ],
        });
        let count = 0;
        for (let i = 0; i < 5; i += 1) {
          if (store.consumeGuardAllowance(bot.botId, "send:email", nowMs).consumed) count += 1;
        }
        if (count !== 2) throw new Error(`dailyCap violated: consumed ${count}`);
      } finally {
        store.close();
      }
    };
    expect(() => assertDailyCap()).not.toThrow();
    expect(() => assertDailyCap({ disableGuardAtomicCapCheck: true })).toThrow(/dailyCap violated/);
  });
});

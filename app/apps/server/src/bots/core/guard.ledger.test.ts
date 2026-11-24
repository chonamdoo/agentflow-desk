import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { Worker } from "node:worker_threads";
import { describe, expect, it } from "vitest";
import { BASE_REGISTERED_TOOLS, makeAction, SOUL_HASH } from "../policy/test-fixtures";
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

const PROD_AUTHORIZE_WORKER_SCRIPT = `
import { parentPort, workerData } from "node:worker_threads";
import { BotStore } from ${JSON.stringify(BOT_STORE_MODULE)};
import { withBotTestFaults } from ${JSON.stringify(FAULT_HARNESS_MODULE)};

const { dbPath, action, extra, nowMs, attempts, barrierBuf, workerCount, faults } = workerData;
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
  let allowed = 0;
  for (let i = 0; i < attempts; i += 1) {
    const res = store.authorizeAction(action, extra);
    if (res.decision.kind === "allow" && res.guardConsumed) allowed += 1;
  }
  return allowed;
};
const allowed = faults ? withBotTestFaults(faults, runLoop) : runLoop();
store.close();
parentPort!.postMessage(allowed);
`;

async function runConcurrentAuthorizeRace(faults?: BotVitestFaults): Promise<number> {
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
    const action = makeAction("send", { botId: bot.botId, policyEpoch: bot.policyEpoch });
    const extra = {
      chainAuthorityCeiling: 3 as const,
      knownRecipients: ["alice@example.com"],
      registeredTools: BASE_REGISTERED_TOOLS,
    };

    const workerCount = 8;
    const attempts = 10;
    const barrierBuf = new SharedArrayBuffer(8);
    const workers = Array.from(
      { length: workerCount },
      () =>
        new Promise<number>((resolve, reject) => {
          const w = new Worker(PROD_AUTHORIZE_WORKER_SCRIPT, {
            eval: true,
            execArgv: ["--import", "tsx"],
            workerData: {
              dbPath,
              action,
              extra,
              nowMs,
              attempts,
              barrierBuf,
              workerCount,
              faults,
            },
          });
          w.once("message", (n) => resolve(Number(n)));
          w.once("error", reject);
        }),
    );
    const totals = await Promise.all(workers);
    return totals.reduce((a, b) => a + b, 0);
  } finally {
    store.close();
    rmSync(dir, { recursive: true, force: true });
  }
}

describe("P4-1 guard.ledger & atomic authorizeAction", () => {
  it("H-A: production BotStore.authorizeAction enforces exact cap=5 under 80 concurrent worker_threads calls (and guard-off fails)", async () => {
    const strictAllowed = await runConcurrentAuthorizeRace();
    expect(strictAllowed).toBe(5);

    const faultAllowed = await runConcurrentAuthorizeRace({
      disableAuthorizeAtomicTx: true,
      disableGuardAtomicCapCheck: true,
    });
    expect(faultAllowed).toBeGreaterThan(5);
  });

  it("guard-off probe: disabling SQL used < cap check via VITEST harness violates dailyCap", () => {
    const nowMs = Date.UTC(2026, 10, 24, 10, 0, 0);
    const runCapCheck = (faults?: BotVitestFaults) => {
      const store = createStore(":memory:", () => nowMs);
      try {
        const { bot } = store.createBot({
          botId: "bot_cap_probe",
          slug: "cap-probe",
          displayName: "Cap Probe",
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
        const runLoop = () => {
          let count = 0;
          for (let i = 0; i < 5; i += 1) {
            if (store.consumeGuardAllowance(bot.botId, "send:email").consumed) count += 1;
          }
          return count;
        };
        return faults ? withBotTestFaults(faults, runLoop) : runLoop();
      } finally {
        store.close();
      }
    };
    expect(runCapCheck()).toBe(2);
    expect(runCapCheck({ disableGuardAtomicCapCheck: true })).toBe(5);
  });

  it("H1 & M-c: resets by guard tz midnight, blocks estop/archived, and atomically shares parent dailyCap with ephemeral children", () => {
    let nowMs = Date.UTC(2026, 10, 24, 14, 59, 0);
    const store = createStore(":memory:", () => nowMs);
    const { bot: parent } = store.createBot({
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

    const { bot: child } = store.createBot({
      botId: "bot_auth_child",
      slug: "auth-child",
      displayName: "Auth Child",
      kind: "ephemeral",
      role: "Comms Sub",
      soulSha256: SOUL_HASH,
      autonomyLevel: 2,
      bindingId: "bind_cli",
      parentBotId: parent.botId,
      guards: [
        {
          guard: "send:email",
          mode: "daily_allowance",
          dailyCap: 1,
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

    const childAct = makeAction("send", { botId: child.botId, policyEpoch: child.policyEpoch });
    const parentAct = makeAction("send", { botId: parent.botId, policyEpoch: parent.policyEpoch });

    expect(store.authorizeAction(childAct, extra).guardConsumed).toBe(true);
    expect(store.consumeGuardAllowance(child.botId, "send:email").consumed).toBe(false);
    expect(store.authorizeAction(parentAct, extra).guardConsumed).toBe(true);
    expect(store.authorizeAction(parentAct, extra).decision.kind).toBe("ask");

    nowMs = Date.UTC(2026, 10, 24, 15, 1, 0);
    const nextSeoulDay = store.authorizeAction(parentAct, extra);
    expect(nextSeoulDay.decision.kind).toBe("allow");
    expect(nextSeoulDay.guardConsumed).toBe(true);

    store.triggerEstop();
    expect(store.consumeGuardAllowance(parent.botId, "send:email").consumed).toBe(false);

    store.clearEstop({ clearedBy: "owner", channel: "desktop" });
    store.archiveBot(parent.botId);
    expect(store.consumeGuardAllowance(parent.botId, "send:email").consumed).toBe(false);
    store.close();
  });

  it("HIGH-3 (F-31): rolls back child self-deduction via SAVEPOINT when parent cap is already exhausted (and guard-off leaks)", () => {
    const nowMs = Date.UTC(2026, 10, 24, 10, 0, 0);
    const runDualDeductScenario = (faults?: BotVitestFaults) => {
      const store = createStore(":memory:", () => nowMs);
      try {
        const { bot: parent } = store.createBot({
          botId: "bot_p_rb",
          slug: "parent-rb",
          displayName: "Parent RB",
          kind: "primary",
          role: "Comms",
          soulSha256: SOUL_HASH,
          autonomyLevel: 2,
          bindingId: "bind_cli",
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
        const { bot: child } = store.createBot({
          botId: "bot_c_rb",
          slug: "child-rb",
          displayName: "Child RB",
          kind: "ephemeral",
          role: "Sub",
          soulSha256: SOUL_HASH,
          autonomyLevel: 2,
          bindingId: "bind_cli",
          parentBotId: parent.botId,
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
        expect(store.consumeGuardAllowance(parent.botId, "send:email").consumed).toBe(true);
        const childAttempt = faults
          ? withBotTestFaults(faults, () => store.consumeGuardAllowance(child.botId, "send:email"))
          : store.consumeGuardAllowance(child.botId, "send:email");
        expect(childAttempt.consumed).toBe(false);
        const childRow = store.db
          .prepare(
            "SELECT used FROM bot_guard_ledger WHERE bot_id = ? AND guard = 'send:email' AND day_key = '2026-11-24'",
          )
          .get(child.botId) as { used: number } | undefined;
        return childRow?.used ?? 0;
      } finally {
        store.close();
      }
    };

    expect(runDualDeductScenario()).toBe(0);
    expect(runDualDeductScenario({ disableEphemeralDualDeductAtomicRollback: true })).toBe(1);
  });
});

import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import fsPromises from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BotStore } from "../src/bots/core/bot-store";
import { openDatabase } from "../src/db/client";
import { qaAttempts, qaNodes, qaRequests } from "../src/db/schema-qa";
import { adoptRestoredHost, HostAdoptError } from "../src/host";
import { RemoteAccessStore } from "../src/network/store";
import { ensureHome } from "../src/paths";
import { acquireDeskServerLock } from "../src/server";

function sha256File(filePath: string): string {
  return createHash("sha256").update(readFileSync(filePath)).digest("hex");
}

function seedHomeForAdopt(homeDir: string) {
  const paths = ensureHome(homeDir);
  const oldInstallToken = "old-install-token-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
  writeFileSync(paths.token, `${oldInstallToken}\n`, { mode: 0o600 });

  const oldRunnerToken = "old-runner-token-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
  mkdirSync(paths.runnerDir, { recursive: true });
  writeFileSync(
    paths.runnerLock,
    `${JSON.stringify(
      {
        pid: 999_999,
        port: 4999,
        token: oldRunnerToken,
        version: "0.7.8",
        protocolVersion: 1,
        runnerId: "old-runner-id",
        startedAt: "2026-11-26T00:00:00.000Z",
        providers: [],
      },
      null,
      2,
    )}\n`,
    { mode: 0o600 },
  );

  const remoteStore = new RemoteAccessStore(paths.remoteAccess);
  remoteStore.createSession({
    label: "Desktop Attach",
    address: "127.0.0.1",
    scope: "desktop:attach",
    boundHost: "127.0.0.1:4327",
  });
  remoteStore.createSession({
    label: "iPhone",
    address: "100.64.0.2",
    scope: "mobile:standard",
    boundHost: "vm.tail.ts.net",
  });
  remoteStore.createSession({
    label: "QA Mac",
    address: "100.64.0.3",
    scope: "qa:node",
    boundHost: "vm.tail.ts.net",
  });

  const database = openDatabase(paths.db);
  const botStore = new BotStore(database.client);
  const { bot } = botStore.createBot({
    slug: "adopt-bot",
    displayName: "Adopt Bot",
    kind: "specialist",
    role: "qa-assistant",
    soulSha256: "f".repeat(64),
  });
  database.client.prepare("UPDATE bots SET policy_epoch = 7 WHERE bot_id = ?").run(bot.botId);
  database.client
    .prepare(
      `INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', ?)
       ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at`,
    )
    .run(Date.now());
  database.client
    .prepare(
      `INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop_epoch', '5', ?)
       ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at`,
    )
    .run(Date.now());

  const nowIso = "2026-11-26T00:00:00.000Z";
  const payloadSha = "a".repeat(64);
  const commitSha = "b".repeat(40);

  database.db
    .insert(qaRequests)
    .values([
      {
        requestId: "qa-req-draft",
        projectId: "proj-1",
        afRun: "run-1",
        cardKey: "card:1",
        commitSha,
        suiteId: "p0-smoke",
        suiteVersion: "v1",
        requiredPlatformsJson: JSON.stringify(["android"]),
        payloadSha256: payloadSha,
        state: "draft",
        createdAt: nowIso,
        updatedAt: nowIso,
      },
      {
        requestId: "qa-req-running",
        projectId: "proj-1",
        afRun: "run-2",
        cardKey: "card:2",
        commitSha,
        suiteId: "p0-smoke",
        suiteVersion: "v1",
        requiredPlatformsJson: JSON.stringify(["android", "ios"]),
        payloadSha256: payloadSha,
        state: "approved",
        approvedBy: "desktop_owner:local",
        approvedAt: nowIso,
        createdAt: nowIso,
        updatedAt: nowIso,
      },
      {
        requestId: "qa-req-finished",
        projectId: "proj-1",
        afRun: "run-3",
        cardKey: "card:3",
        commitSha,
        suiteId: "p0-smoke",
        suiteVersion: "v1",
        requiredPlatformsJson: JSON.stringify(["android"]),
        payloadSha256: payloadSha,
        state: "approved",
        approvedBy: "desktop_owner:local",
        approvedAt: nowIso,
        createdAt: nowIso,
        updatedAt: nowIso,
      },
    ])
    .run();

  database.db
    .insert(qaAttempts)
    .values([
      {
        requestId: "qa-req-running",
        platform: "android",
        attempt: 1,
        cause: "initial",
        state: "running",
        leaseId: "lease-active-1",
        leasedByNodeId: "node-1",
        leaseGrantedAt: nowIso,
        leaseExpiresMonoMs: 123456,
        createdAt: nowIso,
        updatedAt: nowIso,
      },
      {
        requestId: "qa-req-running",
        platform: "ios",
        attempt: 1,
        cause: "initial",
        state: "leased",
        leaseId: "lease-active-2",
        leasedByNodeId: "node-1",
        leaseGrantedAt: nowIso,
        leaseExpiresMonoMs: 123456,
        createdAt: nowIso,
        updatedAt: nowIso,
      },
      {
        requestId: "qa-req-finished",
        platform: "android",
        attempt: 1,
        cause: "initial",
        state: "reported",
        verdict: "PASS",
        createdAt: nowIso,
        updatedAt: nowIso,
      },
    ])
    .run();

  database.db
    .insert(qaNodes)
    .values({
      nodeId: "node-1",
      sessionId: "sess-qa-node",
      label: "QA Mac",
      platformsJson: JSON.stringify(["android", "ios"]),
      projectIdsJson: JSON.stringify(["proj-1"]),
      state: "active",
      createdAt: nowIso,
      updatedAt: nowIso,
    })
    .run();

  database.close();

  return { paths, botId: bot.botId, oldInstallToken, oldRunnerToken };
}

describe("CD-3 host adopt sanitization (§7.4)", () => {
  const tempDirs: string[] = [];

  afterEach(() => {
    vi.restoreAllMocks();
    for (const dir of tempDirs.splice(0)) {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  function mkDir(prefix = "host-adopt-"): string {
    const dir = mkdtempSync(join(tmpdir(), prefix));
    tempDirs.push(dir);
    return dir;
  }

  it("refuses adopt when desk.server.lock is held by a running server", async () => {
    const dir = mkDir();
    const homeDir = join(dir, "home");
    seedHomeForAdopt(homeDir);
    const lock = await acquireDeskServerLock(homeDir);
    try {
      await expect(
        adoptRestoredHost({
          homeDir,
          globalHold: { mode: "pause", drained: true },
        }),
      ).rejects.toThrow(/lock/i);
    } finally {
      await lock.release();
    }
  });

  it("refuses adopt when global hold is missing, not pause, or not drained", async () => {
    const dir = mkDir();
    const homeDir = join(dir, "home");
    seedHomeForAdopt(homeDir);

    for (const invalidHold of [
      null,
      undefined,
      { mode: "pause", drained: false },
      { mode: "cancel", drained: true },
      { mode: "pause" },
    ]) {
      await expect(
        adoptRestoredHost({
          homeDir,
          globalHold: invalidHold as { mode?: string; drained?: boolean } | null | undefined,
        }),
      ).rejects.toThrow(HostAdoptError);
    }
  });

  it("leaves mode in adopting and original DB untouched on ENOSPC during staging, and retry succeeds idempotently", async () => {
    const dir = mkDir();
    const homeDir = join(dir, "home");
    const modeFile = join(dir, "mode");
    writeFileSync(modeFile, "adopting\n", "utf8");
    const { paths, botId, oldInstallToken, oldRunnerToken } = seedHomeForAdopt(homeDir);
    const originalDbHash = sha256File(paths.db);

    const enospc = Object.assign(new Error("ENOSPC: no space left on device"), { code: "ENOSPC" });
    await expect(
      adoptRestoredHost({
        homeDir,
        globalHold: { mode: "pause", drained: true },
        modeFile,
        onBeforeStageCommit: () => {
          throw enospc;
        },
      }),
    ).rejects.toThrow(/ENOSPC/);

    expect(readFileSync(modeFile, "utf8").trim()).toBe("adopting");
    expect(sha256File(paths.db)).toBe(originalDbHash);
    expect(readFileSync(paths.token, "utf8").trim()).toBe(oldInstallToken);

    const result = await adoptRestoredHost({
      homeDir,
      globalHold: { mode: "pause", drained: true },
      modeFile,
      minPolicyEpochs: { [botId]: 12 },
      minEstopActive: true,
      minEstopEpoch: 9,
    });
    expect(result.ok).toBe(true);
    expect(readFileSync(modeFile, "utf8").trim()).toBe("boot-hold");

    const newInstallToken = readFileSync(paths.token, "utf8").trim();
    expect(newInstallToken).not.toBe(oldInstallToken);
    expect(newInstallToken.length).toBeGreaterThanOrEqual(32);

    const runnerLock = JSON.parse(readFileSync(paths.runnerLock, "utf8")) as { token: string };
    expect(runnerLock.token).not.toBe(oldRunnerToken);
    expect(runnerLock.token.length).toBeGreaterThanOrEqual(32);

    const remoteAfter = new RemoteAccessStore(paths.remoteAccess);
    expect(remoteAfter.liveSessions()).toEqual([]);

    const verifyDb = new DatabaseSync(paths.db, { readOnly: true });
    try {
      const botRow = verifyDb
        .prepare("SELECT policy_epoch FROM bots WHERE bot_id = ?")
        .get(botId) as { policy_epoch: number };
      expect(botRow.policy_epoch).toBeGreaterThan(12);

      const estopRow = verifyDb
        .prepare("SELECT value FROM desk_flags WHERE key = 'estop'")
        .get() as { value: string };
      expect(estopRow.value).toBe("1");

      const estopEpochRow = verifyDb
        .prepare("SELECT value FROM desk_flags WHERE key = 'estop_epoch'")
        .get() as { value: string };
      expect(Number(estopEpochRow.value)).toBeGreaterThan(9);

      const runningAttempt = verifyDb
        .prepare(
          "SELECT state, verdict, lease_id, leased_by_node_id FROM qa_attempts WHERE request_id = 'qa-req-running' AND platform = 'android' AND attempt = 1",
        )
        .get() as {
        state: string;
        verdict: string | null;
        lease_id: string | null;
        leased_by_node_id: string | null;
      };
      expect(runningAttempt).toEqual({
        state: "unknown",
        verdict: "unknown",
        lease_id: null,
        leased_by_node_id: null,
      });

      const leasedAttempt = verifyDb
        .prepare(
          "SELECT state, verdict, lease_id FROM qa_attempts WHERE request_id = 'qa-req-running' AND platform = 'ios' AND attempt = 1",
        )
        .get() as { state: string; verdict: string | null; lease_id: string | null };
      expect(leasedAttempt).toEqual({
        state: "unknown",
        verdict: "unknown",
        lease_id: null,
      });

      const finishedAttempt = verifyDb
        .prepare(
          "SELECT state, verdict FROM qa_attempts WHERE request_id = 'qa-req-finished' AND platform = 'android' AND attempt = 1",
        )
        .get() as { state: string; verdict: string | null };
      expect(finishedAttempt).toEqual({ state: "reported", verdict: "PASS" });

      const draftReq = verifyDb
        .prepare("SELECT state, approved_by FROM qa_requests WHERE request_id = 'qa-req-draft'")
        .get() as { state: string; approved_by: string | null };
      expect(draftReq).toEqual({ state: "closed", approved_by: null });

      const runningReq = verifyDb
        .prepare("SELECT state FROM qa_requests WHERE request_id = 'qa-req-running'")
        .get() as { state: string };
      expect(runningReq.state).toBe("closed");

      const nodeRow = verifyDb
        .prepare("SELECT state FROM qa_nodes WHERE node_id = 'node-1'")
        .get() as { state: string };
      expect(nodeRow.state).toBe("revoked");
    } finally {
      verifyDb.close();
    }

    writeFileSync(modeFile, "adopting\n", "utf8");
    const retryResult = await adoptRestoredHost({
      homeDir,
      globalHold: { mode: "pause", drained: true },
      modeFile,
    });
    expect(retryResult.ok).toBe(true);
    expect(readFileSync(modeFile, "utf8").trim()).toBe("boot-hold");
  });

  it("sanitizes bot-runtime-state.json via applyPostRestoreSafetyState and never decreases policy_epoch or estop", async () => {
    const dir = mkDir();
    const homeDir = join(dir, "home");
    const { paths, botId } = seedHomeForAdopt(homeDir);
    const runtimeStatePath = join(homeDir, "bot-runtime-state.json");
    writeFileSync(
      runtimeStatePath,
      JSON.stringify({
        bots: [{ botId, policyEpoch: 4 }],
        approvals: [{ approvalId: "app-1", status: "pending" }],
        tickets: [{ ticketId: "tkt-1", status: "pending" }],
        vaultUses: [{ useId: "vu-1", status: "claimed" }],
        routines: [{ routineId: "rt-1", status: "active" }],
      }),
      "utf8",
    );

    const res = await adoptRestoredHost({
      homeDir,
      globalHold: { mode: "pause", drained: true },
      minPolicyEpochs: { [botId]: 15 },
      minEstopActive: false,
      minEstopEpoch: 2,
    });
    expect(res.ok).toBe(true);

    const sanitizedRuntime = JSON.parse(readFileSync(runtimeStatePath, "utf8")) as {
      bots: Array<{ botId: string; policyEpoch: number }>;
      approvals: Array<{ approvalId: string; status: string }>;
      tickets: Array<{ ticketId: string; status: string }>;
      vaultUses: Array<{ useId: string; status: string }>;
      routines: Array<{ routineId: string; status: string }>;
    };
    expect(sanitizedRuntime.bots[0]?.policyEpoch).toBe(16);
    expect(sanitizedRuntime.approvals[0]?.status).toBe("void");
    expect(sanitizedRuntime.tickets[0]?.status).toBe("void");
    expect(sanitizedRuntime.vaultUses[0]?.status).toBe("uncertain");
    expect(sanitizedRuntime.routines[0]?.status).toBe("paused");

    const verifyDb = new DatabaseSync(paths.db, { readOnly: true });
    try {
      const estopRow = verifyDb
        .prepare("SELECT value FROM desk_flags WHERE key = 'estop'")
        .get() as { value: string };
      expect(estopRow.value).toBe("1");
      const epochRow = verifyDb
        .prepare("SELECT value FROM desk_flags WHERE key = 'estop_epoch'")
        .get() as { value: string };
      expect(Number(epochRow.value)).toBeGreaterThanOrEqual(6);
    } finally {
      verifyDb.close();
    }
  });

  it("succeeds when restored home contains stale server.json without an active desk.server.lock and cleans it up", async () => {
    const dir = mkDir();
    const homeDir = join(dir, "home");
    const modeFile = join(dir, "mode");
    writeFileSync(modeFile, "adopting\n", "utf8");
    const { paths } = seedHomeForAdopt(homeDir);
    writeFileSync(
      paths.serverLock,
      JSON.stringify({
        pid: process.pid,
        port: 4317,
        version: "0.7.8",
        startedAt: "2026-11-26T00:00:00.000Z",
      }),
      { mode: 0o600 },
    );

    const res = await adoptRestoredHost({
      homeDir,
      globalHold: { mode: "pause", drained: true },
      modeFile,
    });
    expect(res.ok).toBe(true);
    expect(readFileSync(modeFile, "utf8").trim()).toBe("boot-hold");
    expect(existsSync(paths.serverLock)).toBe(false);
  });

  it("releases desk.server.lock if staging directory creation fails so a retry succeeds", async () => {
    const dir = mkDir();
    const homeDir = join(dir, "home");
    const modeFile = join(dir, "mode");
    writeFileSync(modeFile, "adopting\n", "utf8");
    seedHomeForAdopt(homeDir);

    const enospc = Object.assign(new Error("ENOSPC: no space left on device"), { code: "ENOSPC" });
    const spy = vi.spyOn(fsPromises, "mkdtemp").mockRejectedValueOnce(enospc);

    await expect(
      adoptRestoredHost({
        homeDir,
        globalHold: { mode: "pause", drained: true },
        modeFile,
      }),
    ).rejects.toThrow(/ENOSPC/);
    expect(spy).toHaveBeenCalledTimes(1);
    expect(existsSync(join(homeDir, "desk.server.lock"))).toBe(false);

    const retryRes = await adoptRestoredHost({
      homeDir,
      globalHold: { mode: "pause", drained: true },
      modeFile,
    });
    expect(retryRes.ok).toBe(true);
    expect(readFileSync(modeFile, "utf8").trim()).toBe("boot-hold");
  });
});

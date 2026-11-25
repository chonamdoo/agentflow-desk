import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { DatabaseSync } from "node:sqlite";
import { afterEach, describe, expect, it } from "vitest";
import {
  archiveAndPruneBotEvents,
  BOT_EVENTS_ARCHIVE_SCHEMA,
  BotEventsRetentionError,
  BotEventsRetentionManager,
  MS_PER_DAY,
  verifyBotEventsArchive,
} from "../../src/bots/core/bot-events-retention";
import { BotStore } from "../../src/bots/core/bot-store";
import { withBotTestFaults } from "../../src/bots/core/vitest-fault-harness";
import { BotRunEventLog, GENESIS_EVENT_SHA256 } from "../../src/bots/runtime/event-log";
import { openDatabase } from "../../src/db/client";

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

const SOUL_SHA = "a".repeat(64);
const ARTIFACT_SHA = "b".repeat(64);
const SEALED_SHA = "c".repeat(64);

function createMigratedBotFixture(baseMs: number) {
  const opened = openDatabase(":memory:");
  const db = opened.client;
  const botStore = new BotStore(db, { now: () => baseMs, skipSchemaInit: true });
  botStore.upsertProviderBinding({
    bindingId: "bind-ret-1",
    harness: "claude-code",
    model: "claude-sonnet-4-6",
    authMode: "host_cli_login",
    vaultRef: null,
    endpoint: null,
  });
  botStore.createBot({
    botId: "bot-ret-1",
    slug: "ret-bot",
    displayName: "Retention Bot",
    kind: "primary",
    role: "Ops",
    soulSha256: SOUL_SHA,
    bindingId: "bind-ret-1",
  });
  const eventLog = new BotRunEventLog(db, { now: () => baseMs, skipSchemaInit: true });
  return { opened, db, botStore, eventLog };
}

function seedRun(
  db: DatabaseSync,
  eventLog: BotRunEventLog,
  input: {
    readonly runId: string;
    readonly state: string;
    readonly atMs: number;
    readonly eventCount?: number;
    readonly eventType?: string;
    readonly eventPayload?: Record<string, unknown>;
  },
): void {
  const isTerminal = ["QUIET_SKIP", "DONE", "FAILED", "CANCELLED", "ESTOPPED"].includes(
    input.state,
  );
  db.prepare(
    `INSERT INTO bot_runs (
      run_id, bot_id, domain, parent_run_id, chain_id, routine_id, studio_id,
      root_principal, taint, authority_ceiling, policy_epoch, state,
      consecutive_failures, token_budget, tokens_used, last_event_seq,
      last_event_sha256, created_at, updated_at, finished_at
    ) VALUES (?, 'bot-ret-1', 'research', NULL, ?, NULL, NULL, 'owner', 0, 2, 1, ?, 0, 10000, 100, 0, ?, ?, ?, ?)`,
  ).run(
    input.runId,
    `chain-${input.runId}`,
    input.state,
    GENESIS_EVENT_SHA256,
    input.atMs,
    input.atMs,
    isTerminal ? input.atMs : null,
  );
  const count = input.eventCount ?? 2;
  for (let i = 0; i < count; i += 1) {
    eventLog.append(
      input.runId,
      input.eventType ?? (i === 0 ? "bot.run.started" : "bot.run.completed"),
      input.eventPayload ?? { step: i + 1 },
      input.atMs + i,
    );
  }
}

function seedDeliverable(
  db: DatabaseSync,
  input: {
    readonly deliverableId: string;
    readonly runId: string;
    readonly receiptState: "DRAFT" | "VALIDATED" | "INVALID" | "SIGNED_OFF" | "SEALED";
    readonly sealedAt?: number | null;
    readonly sealedSha256?: string | null;
  },
): void {
  const isSealed = input.receiptState === "SEALED";
  db.prepare(
    `INSERT INTO bot_deliverables (
      deliverable_id, run_id, bot_id, step_id, issuer, type, artifact_sha256,
      bytes, vault_ref, receipt_state, required, validators_json, validators_sha256,
      signoff_required, signoff_approval_id, external_effect_ref, superseded_by,
      sealed_sha256, sealed_at
    ) VALUES (?, ?, 'bot-ret-1', NULL, 'bot', 'research_report', ?, 128, 'vault:deliv', ?, 1, NULL, NULL, 0, NULL, NULL, NULL, ?, ?)`,
  ).run(
    input.deliverableId,
    input.runId,
    ARTIFACT_SHA,
    input.receiptState,
    input.sealedSha256 !== undefined ? input.sealedSha256 : isSealed ? SEALED_SHA : null,
    input.sealedAt !== undefined ? input.sealedAt : isSealed ? 1_700_000_000_000 : null,
  );
}

describe("F-29 bot_run_events archival retention policy", () => {
  it("exports expired terminal runs to gzipped NDJSON with SHA-256 manifest, verifies hash chains, and atomically deletes archived rows", () => {
    const nowMs = Date.parse("2026-11-25T12:00:00.000Z");
    const archiveDir = makeTempDir("afdesk-f29-archive-");
    const { opened, db, eventLog } = createMigratedBotFixture(nowMs);
    try {
      seedRun(db, eventLog, {
        runId: "run-expired-done",
        state: "DONE",
        atMs: nowMs - 45 * MS_PER_DAY,
        eventCount: 3,
      });
      seedDeliverable(db, {
        deliverableId: "del-sealed-1",
        runId: "run-expired-done",
        receiptState: "SEALED",
      });
      seedRun(db, eventLog, {
        runId: "run-fresh-done",
        state: "DONE",
        atMs: nowMs - 5 * MS_PER_DAY,
        eventCount: 2,
      });

      const manager = new BotEventsRetentionManager(db, {
        retentionDays: 30,
        maxRows: 1000,
        archiveDir,
        compress: true,
        nowMs: () => nowMs,
      });
      const result = manager.run();

      expect(result.archivedRows).toBe(3);
      expect(result.deletedRows).toBe(3);
      expect(result.remainingRows).toBe(2);
      expect(result.archivedRunIds).toEqual(["run-expired-done"]);
      expect(result.archivePath).toMatch(/\.ndjson\.gz$/);
      expect(result.manifestPath).toMatch(/\.manifest\.json$/);
      expect(result.manifest?.schema).toBe(BOT_EVENTS_ARCHIVE_SCHEMA);
      expect(result.manifest?.compression).toBe("gzip");
      expect(result.manifest?.runChains).toHaveLength(1);
      expect(result.manifest?.runChains[0]?.eventCount).toBe(3);

      const verified = manager.verifyArchive(result.archivePath ?? "", result.manifestPath ?? "");
      expect(verified.valid).toBe(true);
      expect(verified.verifiedRows).toBe(3);
      expect(verified.verifiedRuns).toBe(1);

      expect(eventLog.list("run-expired-done")).toHaveLength(0);
      expect(eventLog.verifyChain("run-fresh-done").valid).toBe(true);
      expect(eventLog.list("run-fresh-done")).toHaveLength(2);

      const secondRun = manager.run();
      expect(secondRun.archivedRows).toBe(0);
      expect(secondRun.deletedRows).toBe(0);
      expect(secondRun.archivePath).toBeNull();
      expect(readdirSync(archiveDir)).toHaveLength(2);
    } finally {
      opened.close();
    }
  });

  it("supports uncompressed NDJSON archives and enforces maxRows cap while keeping newest eligible runs", () => {
    const nowMs = Date.parse("2026-11-25T12:00:00.000Z");
    const archiveDir = makeTempDir("afdesk-f29-maxrows-");
    const { opened, db, eventLog } = createMigratedBotFixture(nowMs);
    try {
      seedRun(db, eventLog, {
        runId: "run-oldest",
        state: "DONE",
        atMs: nowMs - 10 * MS_PER_DAY,
        eventCount: 4,
      });
      seedRun(db, eventLog, {
        runId: "run-middle",
        state: "FAILED",
        atMs: nowMs - 5 * MS_PER_DAY,
        eventCount: 4,
      });
      seedRun(db, eventLog, {
        runId: "run-newest",
        state: "DONE",
        atMs: nowMs - 1 * MS_PER_DAY,
        eventCount: 4,
      });

      const result = archiveAndPruneBotEvents(db, {
        retentionDays: 365,
        maxRows: 5,
        archiveDir,
        compress: false,
        nowMs: () => nowMs,
      });

      expect(result.archivedRunIds).toEqual(["run-middle", "run-oldest"]);
      expect(result.archivedRows).toBe(8);
      expect(result.deletedRows).toBe(8);
      expect(result.remainingRows).toBe(4);
      expect(result.manifest?.compression).toBe("none");
      expect(result.archivePath).toMatch(/\.ndjson$/);

      const verified = verifyBotEventsArchive(result.archivePath ?? "", result.manifestPath ?? "");
      expect(verified.valid).toBe(true);
      expect(verified.verifiedRows).toBe(8);
      expect(verified.verifiedRuns).toBe(2);
      expect(eventLog.list("run-newest")).toHaveLength(4);
    } finally {
      opened.close();
    }
  });

  it("preserves active/running runs, runs with executing/uncertain steps, unsealed deliverables, and active E-Stop epoch events even with maxRows=0", () => {
    const nowMs = Date.parse("2026-11-25T12:00:00.000Z");
    const archiveDir = makeTempDir("afdesk-f29-preserve-");
    const { opened, db, eventLog } = createMigratedBotFixture(nowMs);
    try {
      const oldMs = nowMs - 90 * MS_PER_DAY;
      const estopStartedMs = nowMs - 2 * MS_PER_DAY;

      db.prepare(
        "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', ?)",
      ).run(estopStartedMs);
      db.prepare(
        "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop_epoch', '4', ?)",
      ).run(estopStartedMs);

      seedRun(db, eventLog, { runId: "run-running", state: "RUNNING", atMs: oldMs, eventCount: 2 });
      seedRun(db, eventLog, {
        runId: "run-needs-you",
        state: "NEEDS_YOU",
        atMs: oldMs,
        eventCount: 2,
      });
      seedRun(db, eventLog, {
        runId: "run-uncertain-step",
        state: "DONE",
        atMs: oldMs,
        eventCount: 2,
      });
      db.prepare(
        `INSERT INTO bot_run_steps (step_id, run_id, seq, kind, action_class, side_effect, state)
         VALUES ('step-unc-1', 'run-uncertain-step', 1, 'tool', 'send', 1, 'uncertain')`,
      ).run();

      seedRun(db, eventLog, {
        runId: "run-unsealed-deliv",
        state: "DONE",
        atMs: oldMs,
        eventCount: 2,
      });
      seedDeliverable(db, {
        deliverableId: "del-unsealed-1",
        runId: "run-unsealed-deliv",
        receiptState: "SIGNED_OFF",
      });

      seedRun(db, eventLog, {
        runId: "run-estopped",
        state: "ESTOPPED",
        atMs: oldMs,
        eventCount: 2,
      });
      seedRun(db, eventLog, {
        runId: "run-estop-epoch-tag",
        state: "FAILED",
        atMs: oldMs,
        eventCount: 2,
        eventType: "bot.run.aborted",
        eventPayload: { estopEpoch: 4 },
      });
      seedRun(db, eventLog, {
        runId: "run-eligible-old-done",
        state: "DONE",
        atMs: oldMs,
        eventCount: 2,
      });
      seedDeliverable(db, {
        deliverableId: "del-sealed-ok",
        runId: "run-eligible-old-done",
        receiptState: "SEALED",
      });

      const res = archiveAndPruneBotEvents(db, {
        retentionDays: 1,
        maxRows: 0,
        archiveDir,
        nowMs: () => nowMs,
      });

      expect(res.archivedRunIds).toEqual(["run-eligible-old-done"]);
      expect(res.deletedRows).toBe(2);
      expect(res.preserved.activeRunIds).toEqual([
        "run-needs-you",
        "run-running",
        "run-uncertain-step",
      ]);
      expect(res.preserved.unsealedDeliverableRunIds).toEqual(["run-unsealed-deliv"]);
      expect(res.preserved.estopProtectedRunIds).toEqual(["run-estop-epoch-tag", "run-estopped"]);
      expect(eventLog.list("run-running")).toHaveLength(2);
      expect(eventLog.list("run-needs-you")).toHaveLength(2);
      expect(eventLog.list("run-uncertain-step")).toHaveLength(2);
      expect(eventLog.list("run-unsealed-deliv")).toHaveLength(2);
      expect(eventLog.list("run-estopped")).toHaveLength(2);
      expect(eventLog.list("run-estop-epoch-tag")).toHaveLength(2);

      db.prepare(
        "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop', '0', ?)",
      ).run(nowMs);
      const afterClear = archiveAndPruneBotEvents(db, {
        retentionDays: 1,
        maxRows: 0,
        archiveDir,
        nowMs: () => nowMs,
      });
      expect(afterClear.archivedRunIds).toEqual(["run-estop-epoch-tag", "run-estopped"]);
      expect(afterClear.deletedRows).toBe(4);
    } finally {
      opened.close();
    }
  });

  it("fails closed when desk_flags.estop is corrupt and detects tampered archives via SHA-256 verification", () => {
    const nowMs = Date.parse("2026-11-25T12:00:00.000Z");
    const archiveDir = makeTempDir("afdesk-f29-tamper-");
    const { opened, db, eventLog } = createMigratedBotFixture(nowMs);
    try {
      seedRun(db, eventLog, {
        runId: "run-corrupt-estop-check",
        state: "DONE",
        atMs: nowMs - 60 * MS_PER_DAY,
        eventCount: 2,
      });
      db.prepare(
        "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop', 'corrupt_val', ?)",
      ).run(nowMs);

      const blocked = archiveAndPruneBotEvents(db, {
        retentionDays: 1,
        maxRows: 0,
        archiveDir,
        nowMs: () => nowMs,
      });
      expect(blocked.archivedRows).toBe(0);
      expect(blocked.preserved.estopProtectedRunIds).toEqual(["run-corrupt-estop-check"]);

      db.prepare(
        "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop', '0', ?)",
      ).run(nowMs);
      const ok = archiveAndPruneBotEvents(db, {
        retentionDays: 1,
        maxRows: 0,
        archiveDir,
        nowMs: () => nowMs,
      });
      expect(ok.archivePath).toBeTruthy();
      expect(ok.manifestPath).toBeTruthy();

      const raw = readFileSync(ok.archivePath ?? "");
      const mutated = Buffer.from(raw);
      mutated[mutated.length - 1] = (mutated[mutated.length - 1] ?? 0) ^ 0xff;
      writeFileSync(ok.archivePath ?? "", mutated);

      const tamperedCheck = verifyBotEventsArchive(ok.archivePath ?? "", ok.manifestPath ?? "");
      expect(tamperedCheck.valid).toBe(false);
      expect(tamperedCheck.reason).toMatch(/SHA-256/i);
    } finally {
      opened.close();
    }
  });

  it("disable-to-fail: proves active-run, unsealed-deliverable, E-Stop, and pre-delete SHA-256 verification guards are real", () => {
    const nowMs = Date.parse("2026-11-25T12:00:00.000Z");
    const oldMs = nowMs - 60 * MS_PER_DAY;

    {
      const archiveDir = makeTempDir("afdesk-f29-d2f-active-");
      const { opened, db, eventLog } = createMigratedBotFixture(nowMs);
      try {
        seedRun(db, eventLog, { runId: "run-active", state: "RUNNING", atMs: oldMs });
        const guarded = archiveAndPruneBotEvents(db, {
          retentionDays: 1,
          maxRows: 0,
          archiveDir,
          nowMs: () => nowMs,
        });
        expect(guarded.deletedRows).toBe(0);

        const unguarded = withBotTestFaults({ disableRetentionActiveRunGuard: true }, () =>
          archiveAndPruneBotEvents(db, {
            retentionDays: 1,
            maxRows: 0,
            archiveDir,
            nowMs: () => nowMs,
          }),
        );
        expect(unguarded.deletedRows).toBe(2);
      } finally {
        opened.close();
      }
    }

    {
      const archiveDir = makeTempDir("afdesk-f29-d2f-deliv-");
      const { opened, db, eventLog } = createMigratedBotFixture(nowMs);
      try {
        seedRun(db, eventLog, { runId: "run-draft", state: "DONE", atMs: oldMs });
        seedDeliverable(db, {
          deliverableId: "del-draft",
          runId: "run-draft",
          receiptState: "DRAFT",
        });
        const guarded = archiveAndPruneBotEvents(db, {
          retentionDays: 1,
          maxRows: 0,
          archiveDir,
          nowMs: () => nowMs,
        });
        expect(guarded.deletedRows).toBe(0);

        const unguarded = withBotTestFaults(
          { disableRetentionUnsealedDeliverableGuard: true },
          () =>
            archiveAndPruneBotEvents(db, {
              retentionDays: 1,
              maxRows: 0,
              archiveDir,
              nowMs: () => nowMs,
            }),
        );
        expect(unguarded.deletedRows).toBe(2);
      } finally {
        opened.close();
      }
    }

    {
      const archiveDir = makeTempDir("afdesk-f29-d2f-estop-");
      const { opened, db, eventLog } = createMigratedBotFixture(nowMs);
      try {
        db.prepare(
          "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', ?)",
        ).run(nowMs);
        seedRun(db, eventLog, { runId: "run-est", state: "ESTOPPED", atMs: oldMs });
        const guarded = archiveAndPruneBotEvents(db, {
          retentionDays: 1,
          maxRows: 0,
          archiveDir,
          nowMs: () => nowMs,
        });
        expect(guarded.deletedRows).toBe(0);

        const unguarded = withBotTestFaults({ disableRetentionEstopGuard: true }, () =>
          archiveAndPruneBotEvents(db, {
            retentionDays: 1,
            maxRows: 0,
            archiveDir,
            nowMs: () => nowMs,
          }),
        );
        expect(unguarded.deletedRows).toBe(2);
      } finally {
        opened.close();
      }
    }

    {
      const archiveDir = makeTempDir("afdesk-f29-d2f-verify-");
      const { opened, db, eventLog } = createMigratedBotFixture(nowMs);
      try {
        seedRun(db, eventLog, { runId: "run-verify-guard", state: "DONE", atMs: oldMs });
        expect(() =>
          withBotTestFaults(
            {
              onBeforeRetentionArchiveVerify: ({ archivePath }) => {
                writeFileSync(archivePath, Buffer.from("corrupted-bytes", "utf8"));
              },
            },
            () =>
              archiveAndPruneBotEvents(db, {
                retentionDays: 1,
                maxRows: 0,
                archiveDir,
                nowMs: () => nowMs,
              }),
          ),
        ).toThrowError(BotEventsRetentionError);
        expect(eventLog.list("run-verify-guard")).toHaveLength(2);

        const unguarded = withBotTestFaults(
          {
            disableRetentionArchiveVerifyBeforeDelete: true,
            onBeforeRetentionArchiveVerify: ({ archivePath }) => {
              writeFileSync(archivePath, Buffer.from("corrupted-bytes", "utf8"));
            },
          },
          () =>
            archiveAndPruneBotEvents(db, {
              retentionDays: 1,
              maxRows: 0,
              archiveDir,
              nowMs: () => nowMs,
            }),
        );
        expect(unguarded.deletedRows).toBe(2);
        expect(eventLog.list("run-verify-guard")).toHaveLength(0);
      } finally {
        opened.close();
      }
    }
  });

  it("rejects invalid retention policy options fail-fast", () => {
    const archiveDir = makeTempDir("afdesk-f29-invalid-");
    const { opened, db } = createMigratedBotFixture(1_700_000_000_000);
    try {
      expect(() => archiveAndPruneBotEvents(db, { retentionDays: 0, archiveDir })).toThrowError(
        expect.objectContaining({ code: "invalid_retention_policy" }),
      );
      expect(() =>
        archiveAndPruneBotEvents(db, { retentionDays: 7, maxRows: -1, archiveDir }),
      ).toThrowError(expect.objectContaining({ code: "invalid_retention_policy" }));
      expect(() =>
        archiveAndPruneBotEvents(db, { retentionDays: 7, maxRows: 10, archiveDir: "   " }),
      ).toThrowError(expect.objectContaining({ code: "invalid_retention_policy" }));
    } finally {
      opened.close();
    }
  });
});

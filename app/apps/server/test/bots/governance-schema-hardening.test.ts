import { randomBytes } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import {
  ActionTicketSchema as ContractsActionTicketSchema,
  AfRunReceiptPayloadSchema as ContractsAfRunReceiptPayloadSchema,
  ApprovalChannelSchema as ContractsApprovalChannelSchema,
  computeAfRunCompositeSha256 as contractsComputeAfRunCompositeSha256,
} from "@codeden/contracts/bots";
import { afterEach, describe, expect, it } from "vitest";
import {
  computeAfRunCompositeSha256 as delegationComputeAfRunCompositeSha256,
  SqliteAfDelegationStore,
} from "../../src/bots/af-delegation/af-delegation";
import { SqliteEstopStore } from "../../src/bots/box/harness-gate";
import { MediaSlotLedger } from "../../src/bots/content/media-slot-ledger";
import { BotStore } from "../../src/bots/core/bot-store";
import { BotSchemaBootstrapError } from "../../src/bots/core/ddl-bootstrap";
import { withBotTestFaults } from "../../src/bots/core/vitest-fault-harness";
import { ReadAndDraftFence } from "../../src/bots/draft-fence/read-and-draft-fence";
import { BotMemoryStore } from "../../src/bots/memory/memory-notes";
import {
  ActionTicketChannelSchema,
  ActionTicketStore,
  ActionTicketSchema as OmnichannelActionTicketSchema,
} from "../../src/bots/omnichannel/omnichannel-tickets";
import { PageStore } from "../../src/bots/pages/page-store";
import { PlaybookStore } from "../../src/bots/playbooks/playbook-store";
import {
  AfRunReceiptPayloadSchema as ReceiptAfRunReceiptPayloadSchema,
  computeAfRunCompositeSha256 as receiptComputeAfRunCompositeSha256,
} from "../../src/bots/receipts/receipt-validators";
import { RoomRouter } from "../../src/bots/rooms/room-router";
import { SqliteTriggerDedupStore } from "../../src/bots/routines/trigger-pipeline";
import { BotRunEventLog } from "../../src/bots/runtime/event-log";
import { BotRunRuntime } from "../../src/bots/runtime/run-fsm";
import { ScenarioStore } from "../../src/bots/scenarios/scenario-store";
import { SkillCatalogStore } from "../../src/bots/scenarios/skill-catalog-store";
import { OccurrenceOutbox } from "../../src/bots/watches/occurrence-outbox";
import { HandoffDispatch } from "../../src/bots/workflows/handoff-dispatch";
import { WorkflowStore } from "../../src/bots/workflows/workflow-store";
import { WorktreeStore } from "../../src/bots/worktrees/worktree-store";
import {
  CHANNEL_ACTION_TICKET_BOT_ID,
  ChannelActionTicketStore,
} from "../../src/channels/action-tickets";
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

describe("Wave 2C Governance & Schema Hardening (F-15, F-04, F-16)", () => {
  it("F-15: backs ChannelActionTicketStore with canonical SQLite action_tickets, single-use CAS, expiry, tamper checks, and shared E-Stop voiding", () => {
    const opened = openDatabase(":memory:");
    const db = opened.client;
    const signingKey = randomBytes(32);
    let nowMs = Date.parse("2026-11-25T10:00:00.000Z");

    try {
      const storeA = new ChannelActionTicketStore({
        db,
        signingKey,
        now: () => nowMs,
      });
      const storeB = new ChannelActionTicketStore({
        db,
        signingKey,
        now: () => nowMs,
      });

      const issued = storeA.issue({
        recordId: "pair-1",
        provider: "telegram",
        channelId: "chat-42",
        project: "proj-alpha",
        run: "run-01",
        actionKey: "act-key-1",
        op: "decide",
        choiceIndex: 1,
        ttlMs: 30_000,
      });

      const dbRow = db
        .prepare("SELECT ticket_id, bot_id, status FROM action_tickets WHERE ticket_id = ?")
        .get(issued.actionId) as { ticket_id: string; bot_id: string; status: string } | undefined;
      expect(dbRow).toEqual({
        ticket_id: issued.actionId,
        bot_id: CHANNEL_ACTION_TICKET_BOT_ID,
        status: "pending",
      });

      expect(storeB.get(issued.actionId)).toEqual(issued);
      expect(storeB.list()).toHaveLength(1);

      const consumed = storeB.consume(issued.actionId, {
        recordId: "pair-1",
        provider: "telegram",
        channelId: "chat-42",
        allowedProjects: ["proj-alpha"],
      });
      expect(consumed.consumedAt).toBe(new Date(nowMs).toISOString());

      for (let i = 0; i < 10; i += 1) {
        expect(() =>
          storeA.consume(issued.actionId, {
            recordId: "pair-1",
            provider: "telegram",
            channelId: "chat-42",
          }),
        ).toThrowError(
          expect.objectContaining({ status: 409, code: "action_ticket_already_used" }),
        );
      }

      const expTicket = storeA.issue({
        recordId: "pair-1",
        provider: "slack",
        channelId: "C123",
        project: "proj-alpha",
        run: "run-02",
        actionKey: "act-key-2",
        op: "approve",
        ttlMs: 10_000,
      });
      nowMs += 15_000;
      expect(() =>
        storeB.consume(expTicket.actionId, {
          recordId: "pair-1",
          provider: "slack",
          channelId: "C123",
        }),
      ).toThrowError(expect.objectContaining({ status: 409, code: "action_ticket_expired" }));

      const voidTarget = storeA.issue({
        recordId: "pair-1",
        provider: "discord",
        channelId: "D99",
        project: "proj-alpha",
        run: "run-03",
        actionKey: "act-key-3",
        op: "approve",
      });
      const botTicketStore = new ActionTicketStore({
        db,
        signingKey,
        nowSec: () => Math.floor(nowMs / 1000),
      });
      botTicketStore.voidAllPending();
      expect(storeA.get(voidTarget.actionId)).toBeUndefined();
      expect(() =>
        storeA.consume(voidTarget.actionId, {
          recordId: "pair-1",
          provider: "discord",
          channelId: "D99",
        }),
      ).toThrowError(expect.objectContaining({ status: 409, code: "action_ticket_voided" }));

      const tamperTicket = storeA.issue({
        recordId: "pair-1",
        provider: "telegram",
        channelId: "chat-42",
        project: "proj-alpha",
        run: "run-04",
        actionKey: "act-key-4",
        op: "approve",
      });
      db.prepare("UPDATE action_tickets SET mac = ? WHERE ticket_id = ?").run(
        "f".repeat(64),
        tamperTicket.actionId,
      );
      expect(() =>
        storeA.consume(tamperTicket.actionId, {
          recordId: "pair-1",
          provider: "telegram",
          channelId: "chat-42",
        }),
      ).toThrowError(
        expect.objectContaining({ status: 403, code: "action_ticket_integrity_failed" }),
      );

      const d2fTicket = storeA.issue({
        recordId: "pair-1",
        provider: "telegram",
        channelId: "chat-42",
        project: "proj-alpha",
        run: "run-05",
        actionKey: "act-key-5",
        op: "approve",
        ttlMs: 5_000,
      });
      nowMs += 10_000;
      const bypassedExp = withBotTestFaults({ disableChannelTicketExpiryCheck: true }, () =>
        storeA.consume(d2fTicket.actionId, {
          recordId: "pair-1",
          provider: "telegram",
          channelId: "chat-42",
        }),
      );
      expect(bypassedExp.actionId).toBe(d2fTicket.actionId);

      const replayed = withBotTestFaults(
        { disableChannelTicketSingleUseCas: true, disableChannelTicketExpiryCheck: true },
        () =>
          storeA.consume(d2fTicket.actionId, {
            recordId: "pair-1",
            provider: "telegram",
            channelId: "chat-42",
          }),
      );
      expect(replayed.actionId).toBe(d2fTicket.actionId);
    } finally {
      opened.close();
    }
  });

  it("F-15: keeps clean in-memory fallback when no SQLite DB is provided", () => {
    let nowMs = Date.parse("2026-11-25T10:00:00.000Z");
    const memStore = new ChannelActionTicketStore(() => nowMs);
    const t1 = memStore.issue({
      recordId: "rec-mem",
      provider: "telegram",
      channelId: "ch-1",
      project: "proj-1",
      run: "run-1",
      actionKey: "ak-1",
      op: "approve",
      ttlMs: 10_000,
    });
    expect(memStore.get(t1.actionId)).toEqual(t1);
    expect(memStore.voidAllPending()).toBe(1);
    expect(memStore.get(t1.actionId)).toBeUndefined();
    nowMs += 1_000;
  });

  it("F-04: fails closed on unmigrated DB outside VITEST and runs zero CREATE TABLE statements on Drizzle-migrated DB", () => {
    const homeDir = makeTempDir("afdesk-f04-home-");
    const signingKey = randomBytes(32);
    const prevVitest = process.env.VITEST;

    const bareDb = new DatabaseSync(":memory:");
    const migrated = openDatabase(":memory:");
    const execLog: string[] = [];
    const origExec = migrated.client.exec.bind(migrated.client);
    migrated.client.exec = ((sqlText: string) => {
      execLog.push(sqlText);
      return origExec(sqlText);
    }) as typeof migrated.client.exec;

    const factories: Array<{
      readonly name: string;
      readonly create: (db: DatabaseSync) => unknown;
    }> = [
      { name: "BotStore", create: (db) => new BotStore(db) },
      { name: "SqliteEstopStore", create: (db) => new SqliteEstopStore(db) },
      { name: "SqliteAfDelegationStore", create: (db) => new SqliteAfDelegationStore(db) },
      { name: "OccurrenceOutbox", create: (db) => new OccurrenceOutbox(db) },
      {
        name: "BotRunRuntime",
        create: (db) =>
          new BotRunRuntime(db, {
            vault: { get: () => null },
            approvalConsumer: { consume: () => ({ consumed: false, reason: "test" }) },
          }),
      },
      { name: "BotRunEventLog", create: (db) => new BotRunEventLog(db) },
      { name: "WorkflowStore", create: (db) => new WorkflowStore(db) },
      { name: "HandoffDispatch", create: (db) => new HandoffDispatch(db) },
      { name: "MediaSlotLedger", create: (db) => new MediaSlotLedger({ db }) },
      { name: "PlaybookStore", create: (db) => new PlaybookStore(db) },
      { name: "SqliteTriggerDedupStore", create: (db) => new SqliteTriggerDedupStore(db) },
      { name: "ActionTicketStore", create: (db) => new ActionTicketStore({ db, signingKey }) },
      {
        name: "ChannelActionTicketStore",
        create: (db) => new ChannelActionTicketStore({ db, signingKey }),
      },
      { name: "WorktreeStore", create: (db) => new WorktreeStore(db) },
      { name: "ScenarioStore", create: (db) => new ScenarioStore(db) },
      { name: "SkillCatalogStore", create: (db) => new SkillCatalogStore(db) },
      { name: "RoomRouter", create: (db) => new RoomRouter({ db }) },
      { name: "BotMemoryStore", create: (db) => new BotMemoryStore({ db }) },
      { name: "PageStore", create: (db) => new PageStore(db, homeDir) },
      { name: "ReadAndDraftFence", create: (db) => new ReadAndDraftFence({ db }) },
    ];

    try {
      delete process.env.VITEST;

      for (const factory of factories) {
        expect(() => factory.create(bareDb), `${factory.name} must fail closed`).toThrowError(
          BotSchemaBootstrapError,
        );
      }

      const createdTables = bareDb
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .all() as Array<{ name: string }>;
      expect(createdTables).toHaveLength(0);

      for (const factory of factories) {
        expect(
          () => factory.create(migrated.client),
          `${factory.name} on migrated DB`,
        ).not.toThrow();
      }
      const createTableStatements = execLog.filter((sqlText) => /CREATE\s+TABLE/i.test(sqlText));
      expect(createTableStatements).toEqual([]);
    } finally {
      if (prevVitest === undefined) {
        delete process.env.VITEST;
      } else {
        process.env.VITEST = prevVitest;
      }
      bareDb.close();
      migrated.close();
    }
  });

  it("F-16: deduplicates ActionTicketSchema and AfRunReceiptPayloadSchema to @codeden/contracts/bots single source of truth", () => {
    expect(OmnichannelActionTicketSchema).toBe(ContractsActionTicketSchema);
    expect(ActionTicketChannelSchema).toBe(ContractsApprovalChannelSchema);
    expect(ReceiptAfRunReceiptPayloadSchema).toBe(ContractsAfRunReceiptPayloadSchema);
    expect(receiptComputeAfRunCompositeSha256).toBe(contractsComputeAfRunCompositeSha256);

    const parts = {
      afRunId: "af-run-f16",
      headCommitSha: "a".repeat(40),
      runDoneEventSha256: "b".repeat(64),
      scopeExecOutputSha256: "c".repeat(64),
    };
    expect(delegationComputeAfRunCompositeSha256(parts)).toBe(
      contractsComputeAfRunCompositeSha256(parts),
    );
  });
});

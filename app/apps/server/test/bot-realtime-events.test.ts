import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { EventEnvelope, isBotEnvelope, UiServerMessage } from "@codeden/contracts";
import type { WSContext } from "hono/ws";
import { afterEach, describe, expect, it } from "vitest";
import { openDatabase } from "../src/db/client";
import { EventStore } from "../src/events/store";
import { createBotRealtimeBroadcaster } from "../src/realtime/bot-events";
import { WsHub } from "../src/realtime/hub";
import type { RunnersStatus } from "../src/runner/hub";

const SHA_A = "a".repeat(64);
const SHA_B = "b".repeat(64);
const FIXED_TS = "2026-11-25T12:30:00.000Z";

const tempDirs: string[] = [];

function createTempDir(): string {
  const dir = mkdtempSync(join(tmpdir(), "afdesk-bot-ws-"));
  tempDirs.push(dir);
  return dir;
}

function emptyRunnersStatus(): RunnersStatus {
  return {
    runner: {
      state: "disabled",
      runnerId: null,
      version: null,
      providers: [],
      lastError: null,
    },
    runners: [],
  };
}

function createFakeWs(opts: { readyState?: number; bufferedAmount?: number } = {}) {
  const sent: string[] = [];
  const ws = {
    readyState: opts.readyState ?? 1,
    raw: { bufferedAmount: opts.bufferedAmount ?? 0 },
    send(data: string) {
      sent.push(data);
    },
    close() {
      ws.readyState = 3;
    },
  };
  return {
    ws: ws as unknown as WSContext,
    sent,
    messages(): UiServerMessage[] {
      return sent.map((raw) => UiServerMessage.parse(JSON.parse(raw)));
    },
  };
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) rmSync(dir, { recursive: true, force: true });
  }
});

describe("Bot Platform WS realtime broadcasting", () => {
  it("broadcasts all 8 typed bot WS events to connected clients and persists them for replay", () => {
    const dir = createTempDir();
    const database = openDatabase(join(dir, "desk.db"));
    const store = new EventStore(database.db);
    const hub = new WsHub(store, database.db, emptyRunnersStatus, { flushMs: 5 });
    const broadcaster = createBotRealtimeBroadcaster({
      hub,
      store,
      now: () => FIXED_TS,
    });

    const clientA = createFakeWs();
    const handlersA = hub.handlers();
    handlersA.onOpen?.(new Event("open"), clientA.ws);

    try {
      broadcaster.emitBotUpdated({
        botId: "bot-1",
        slug: "alpha-bot",
        displayName: "Alpha Bot",
        state: "active",
        policyEpoch: 1,
        action: "created",
      });
      broadcaster.emitBotStatusChanged({
        botId: "bot-1",
        runId: "run-1",
        previousState: "QUEUED",
        state: "RUNNING",
        computerState: "bot_control",
      });
      broadcaster.emitApprovalCreated({
        approvalId: "appr-1",
        botId: "bot-1",
        runId: "run-1",
        actionClass: "send",
        policyEpoch: 1,
        expiresAt: FIXED_TS,
      });
      broadcaster.emitApprovalResolved({
        approvalId: "appr-1",
        botId: "bot-1",
        runId: "run-1",
        status: "approved",
        channel: "desktop",
        resolvedBy: "owner",
      });
      broadcaster.emitEstopChanged({
        active: true,
        estopEpoch: 1,
        channel: "desktop",
        reason: "Operator triggered E-Stop",
      });
      broadcaster.emitDeliverableSealed({
        deliverableId: "deliv-1",
        botId: "bot-1",
        runId: "run-1",
        type: "research_report",
        artifactSha256: SHA_A,
        sealedSha256: SHA_B,
        sealedAt: FIXED_TS,
      });
      broadcaster.emitWorkflowUpdated({
        workflowId: "wf-1",
        botId: "bot-1",
        runId: "run-1",
        state: "completed",
        updatedAt: FIXED_TS,
      });
      broadcaster.emitPageUpdated({
        pageId: "page-1",
        botId: "bot-1",
        title: "Daily Brief",
        visibility: "private",
        action: "published",
        bundleSha256: SHA_A,
        updatedAt: FIXED_TS,
      });

      const botMessages = clientA
        .messages()
        .filter(
          (m): m is Extract<UiServerMessage, { type: "bot_event" }> => m.type === "bot_event",
        );

      expect(botMessages.map((m) => m.event.type)).toEqual([
        "bot.updated",
        "bot.status_changed",
        "bot.approval_created",
        "bot.approval_resolved",
        "bot.estop_changed",
        "bot.deliverable_sealed",
        "bot.workflow_updated",
        "bot.page_updated",
      ]);
      expect(botMessages.every((m) => m.event.ts === FIXED_TS)).toBe(true);

      const clientB = createFakeWs();
      const handlersB = hub.handlers();
      handlersB.onOpen?.(new Event("open"), clientB.ws);
      handlersB.onMessage?.(
        {
          data: JSON.stringify({ type: "subscribe", fromSeq: 0, agentEvents: false }),
        } as MessageEvent,
        clientB.ws,
      );

      const replayed = clientB
        .messages()
        .filter((m): m is Extract<UiServerMessage, { type: "events" }> => m.type === "events")
        .flatMap((m) => m.events)
        .map((raw) => EventEnvelope.parse(raw));

      expect(replayed).toHaveLength(8);
      expect(replayed.every((env) => isBotEnvelope(env))).toBe(true);
      expect(replayed.map((env) => env.type)).toEqual([
        "bot.updated",
        "bot.status_changed",
        "bot.approval_created",
        "bot.approval_resolved",
        "bot.estop_changed",
        "bot.deliverable_sealed",
        "bot.workflow_updated",
        "bot.page_updated",
      ]);
    } finally {
      hub.close();
      database.close();
    }
  });

  it("supports ephemeral-only broadcast without writing to EventStore", () => {
    const dir = createTempDir();
    const database = openDatabase(join(dir, "desk.db"));
    const store = new EventStore(database.db);
    const hub = new WsHub(store, database.db, emptyRunnersStatus, { flushMs: 5 });
    const broadcaster = createBotRealtimeBroadcaster({
      hub,
      store,
      persist: false,
      now: () => FIXED_TS,
    });

    const client = createFakeWs();
    hub.handlers().onOpen?.(new Event("open"), client.ws);

    try {
      broadcaster.emitEstopChanged({ active: false, estopEpoch: 2, channel: "desktop" });
      expect(store.headSeq()).toBe(0);
      const botMessages = client.messages().filter((m) => m.type === "bot_event");
      expect(botMessages).toHaveLength(1);
    } finally {
      hub.close();
      database.close();
    }
  });

  it("fails closed on invalid payloads or secret fields without persisting or broadcasting", () => {
    const dir = createTempDir();
    const database = openDatabase(join(dir, "desk.db"));
    const store = new EventStore(database.db);
    const hub = new WsHub(store, database.db, emptyRunnersStatus, { flushMs: 5 });
    const broadcaster = createBotRealtimeBroadcaster({ hub, store, now: () => FIXED_TS });

    const client = createFakeWs();
    hub.handlers().onOpen?.(new Event("open"), client.ws);

    try {
      expect(() =>
        broadcaster.emitBotUpdated({
          botId: "bot-1",
          secret: "plaintext-secret",
        } as unknown as Parameters<typeof broadcaster.emitBotUpdated>[0]),
      ).toThrow();
      expect(() =>
        broadcaster.emitDeliverableSealed({
          deliverableId: "d-1",
          botId: "bot-1",
          runId: "run-1",
          type: "pdf",
          artifactSha256: "bad",
          sealedSha256: SHA_B,
          sealedAt: FIXED_TS,
        }),
      ).toThrow();
      expect(store.headSeq()).toBe(0);
      expect(client.messages().filter((m) => m.type === "bot_event")).toHaveLength(0);
    } finally {
      hub.close();
      database.close();
    }
  });

  it("skips backpressured and closed sockets while delivering to healthy sockets", () => {
    const dir = createTempDir();
    const database = openDatabase(join(dir, "desk.db"));
    const store = new EventStore(database.db);
    const hub = new WsHub(store, database.db, emptyRunnersStatus, { flushMs: 5 });
    const broadcaster = createBotRealtimeBroadcaster({ hub, now: () => FIXED_TS });

    const healthy = createFakeWs();
    const slow = createFakeWs({ bufferedAmount: 8 * 1024 * 1024 });
    const closed = createFakeWs({ readyState: 3 });

    hub.handlers().onOpen?.(new Event("open"), healthy.ws);
    hub.handlers().onOpen?.(new Event("open"), slow.ws);
    hub.handlers().onOpen?.(new Event("open"), closed.ws);

    try {
      broadcaster.emitEstopChanged({ active: true, estopEpoch: 4, channel: "system" });
      expect(healthy.messages().filter((m) => m.type === "bot_event")).toHaveLength(1);
      expect(slow.messages().filter((m) => m.type === "bot_event")).toHaveLength(0);
      expect(closed.messages().filter((m) => m.type === "bot_event")).toHaveLength(0);
    } finally {
      hub.close();
      database.close();
    }
  });
});

import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";
import { BotStore } from "../../src/bots/core/bot-store";
import { P45RunDriver } from "../../src/bots/p45-wiring/run-driver";
import {
  computeWebhookHmacHex,
  SqliteTriggerDedupStore,
  TriggerPipeline,
  type TriggerSource,
} from "../../src/bots/routines/trigger-pipeline";
import { SubscriptionManager, subscriptionStep } from "../../src/bots/subscriptions";
import {
  computeOccurrenceId,
  isRoutineActiveForOutboxDispatch,
  OccurrenceOutbox,
} from "../../src/bots/watches/occurrence-outbox";
import { openDatabase } from "../../src/db/client";

function sha256Hex(value: string): string {
  return createHash("sha256").update(value, "utf8").digest("hex");
}

describe("Unified Subscription + AbortSignal Pipeline & Dedup Invariance", () => {
  it("evaluates the canonical subscriptionStep FSM deterministically across all states and events", () => {
    expect(subscriptionStep({ state: "open", event: "push" })).toEqual({
      nextState: "open",
      action: "deliver",
      reason: "open",
    });
    expect(subscriptionStep({ state: "open", event: "abort" })).toEqual({
      nextState: "closing",
      action: "close_now",
      reason: "aborted",
    });
    expect(subscriptionStep({ state: "open", event: "handler_settled" })).toEqual({
      nextState: "closed",
      action: "noop",
      reason: "handler_settled",
    });
    expect(subscriptionStep({ state: "closing", event: "push" })).toEqual({
      nextState: "closing",
      action: "drop_aborted",
      reason: "closing_aborted",
    });
    expect(subscriptionStep({ state: "closing", event: "abort" })).toEqual({
      nextState: "closing",
      action: "noop",
      reason: "already_closing",
    });
    expect(subscriptionStep({ state: "closing", event: "handler_settled" })).toEqual({
      nextState: "closed",
      action: "noop",
      reason: "handler_settled",
    });
    expect(subscriptionStep({ state: "closed", event: "push" })).toEqual({
      nextState: "closed",
      action: "drop_closed",
      reason: "closed",
    });
    expect(subscriptionStep({ state: "closed", event: "abort" })).toEqual({
      nextState: "closed",
      action: "noop",
      reason: "already_closed",
    });
    expect(() => subscriptionStep({ state: "closed", event: "handler_settled" })).toThrow();
  });

  it("unifies all 7 trigger sources, wires AbortSignal to precheck, drops pre-outbox aborts, and preserves L6 dedup & L7 committed outbox", async () => {
    const opened = openDatabase(":memory:");
    const db = opened.client;
    try {
      const nowMs = 2_000_000;
      const botStore = new BotStore(db);
      const bot = botStore.createBot({
        botId: "bot-sub-1",
        slug: "sub-bot",
        displayName: "Sub Bot",
        kind: "specialist",
        role: "research",
        soulSha256: sha256Hex("soul-sub"),
        autonomyLevel: 2,
        execTier: 1,
      }).bot;

      const dedupStore = new SqliteTriggerDedupStore(db);
      const outbox = new OccurrenceOutbox(db);

      let abortDuringPrecheck: (() => void) | null = null;
      const observedSignals: Array<boolean> = [];

      const pipeline = new TriggerPipeline({
        now: () => nowMs,
        store: dedupStore,
        outbox,
        precheck: async (_routine, _env, signal) => {
          observedSignals.push(Boolean(signal));
          if (abortDuringPrecheck) {
            abortDuringPrecheck();
            abortDuringPrecheck = null;
          }
          return { ok: true, stdoutSha256: sha256Hex("changed") };
        },
      });

      const sources: readonly TriggerSource[] = [
        "schedule",
        "watch",
        "webhook",
        "channel",
        "email",
        "mcp_event",
        "manual",
      ];

      const subs = new SubscriptionManager(pipeline);

      for (const source of sources) {
        const routineId = `rt-${source}`;
        pipeline.registerRoutine({
          routineId,
          botId: bot.botId,
          instruction: `Handle ${source}`,
          authorityCeiling: 2,
          webhookSecret: "sec-123456",
          hasPrecheck: source === "watch",
          state: "enabled",
        });

        const sub = subs.open({
          subscriptionId: `sub-${source}`,
          botId: bot.botId,
          routineId,
          source,
        });

        const dedupKey = `key-${source}-1`;
        const payloadText = `payload-${source}`;
        const sig =
          source === "webhook"
            ? computeWebhookHmacHex("sec-123456", payloadText, nowMs, dedupKey)
            : undefined;

        const firstPush = await sub.push({
          triggerId: `trig-${source}-1`,
          dedupKey,
          timestampMs: nowMs,
          payloadText,
          hmacSignatureHex: sig,
          dmarcAligned: source === "email",
          pairedOwner: source === "channel",
          mcpSessionVerified: source === "mcp_event",
        });

        expect(firstPush.delivered).toBe(true);
        if (firstPush.delivered) {
          expect(firstPush.outcome.accepted).toBe(true);
        }

        const dupPush = await sub.push({
          triggerId: `trig-${source}-2`,
          dedupKey,
          timestampMs: nowMs,
          payloadText,
          hmacSignatureHex: sig,
          dmarcAligned: source === "email",
          pairedOwner: source === "channel",
          mcpSessionVerified: source === "mcp_event",
        });
        expect(dupPush.delivered).toBe(true);
        if (dupPush.delivered) {
          expect(dupPush.outcome.accepted).toBe(false);
          if (!dupPush.outcome.accepted) {
            expect(dupPush.outcome.code).toBe("deduped");
          }
        }
      }

      expect(observedSignals).toEqual([true]);

      const expectedOccId = computeOccurrenceId({
        botId: bot.botId,
        routineId: "rt-schedule",
        routineRev: 1,
        source: "schedule",
        externalOccurrenceKey: "trig-schedule-1:key-schedule-1",
      });
      const storedOcc = db
        .prepare("SELECT occurrence_id FROM bot_occurrences WHERE occurrence_id = ?")
        .get(expectedOccId) as { occurrence_id?: string } | undefined;
      expect(storedOcc?.occurrence_id).toBe(expectedOccId);
      expect(dedupStore.hasActiveDedupKey("rt-schedule:k:key-schedule-1", nowMs)).toBe(true);

      const watchSub = subs.get("sub-watch");
      expect(watchSub).toBeDefined();
      if (!watchSub) return;
      abortDuringPrecheck = () => {
        subs.abortRoutine("rt-watch", "routine_paused");
      };
      const beforeAbortOccCount = outbox.countOccurrences(bot.botId);
      const abortedPush = await watchSub.push({
        triggerId: "trig-watch-aborted",
        dedupKey: "key-watch-aborted",
        payloadText: "new-watch-payload",
      });
      expect(abortedPush.delivered).toBe(true);
      if (abortedPush.delivered) {
        expect(abortedPush.outcome.accepted).toBe(false);
        if (!abortedPush.outcome.accepted) {
          expect(abortedPush.outcome.code).toBe("subscription_aborted");
        }
      }
      expect(outbox.countOccurrences(bot.botId)).toBe(beforeAbortOccCount);
      expect(dedupStore.getRoutineState("rt-watch")?.consecutivePrecheckFailures).toBe(0);
      expect(watchSub.getState()).toBe("closed");

      const lateAfterClose = await watchSub.push({
        triggerId: "trig-watch-late",
        dedupKey: "key-watch-late",
      });
      expect(lateAfterClose).toEqual({
        delivered: false,
        action: "drop_closed",
        reason: "closed",
      });

      const preCommittedOcc = db
        .prepare("SELECT occurrence_id FROM bot_occurrences WHERE routine_id = 'rt-schedule'")
        .get() as { occurrence_id: string };
      expect(preCommittedOcc).toBeDefined();

      pipeline.setRoutineState("rt-schedule", "paused");
      const driver = new P45RunDriver({
        db,
        clock: { nowMs: () => nowMs + 100 },
      });

      for (let i = 0; i < sources.length; i += 1) {
        await driver.drainOnce();
      }

      const scheduleOccRow = db
        .prepare("SELECT state FROM bot_occurrences WHERE occurrence_id = ?")
        .get(preCommittedOcc.occurrence_id) as { state: string };
      expect(scheduleOccRow.state).toBe("failed");

      const scheduleDeliveryRow = db
        .prepare("SELECT state, attempts FROM bot_outbox_deliveries WHERE occurrence_id = ?")
        .get(preCommittedOcc.occurrence_id) as { state: string; attempts: number };
      expect(scheduleDeliveryRow.state).toBe("failed");
      expect(scheduleDeliveryRow.attempts).toBe(1);

      expect(isRoutineActiveForOutboxDispatch(db, bot.botId, "rt-missing-999")).toBe(false);

      const subDelete = subs.open({
        subscriptionId: "sub-delete-check",
        botId: bot.botId,
        routineId: "rt-manual",
        source: "manual",
      });
      const pipelineWithSubs = new TriggerPipeline({
        now: () => nowMs,
        store: dedupStore,
        outbox,
        subscriptions: subs,
      });
      pipelineWithSubs.registerRoutine({
        routineId: "rt-manual",
        botId: bot.botId,
        instruction: "Manual",
        authorityCeiling: 2,
        state: "enabled",
      });
      expect(subDelete.getState()).toBe("open");
      pipelineWithSubs.setRoutineState("rt-manual", "paused");
      expect(["closing", "closed"]).toContain(subDelete.getState());
      expect(subDelete.getSignal().aborted).toBe(true);

      const subDelete2 = subs.open({
        subscriptionId: "sub-delete-check-2",
        botId: bot.botId,
        routineId: "rt-manual-2",
        source: "manual",
      });
      pipelineWithSubs.registerRoutine({
        routineId: "rt-manual-2",
        botId: bot.botId,
        instruction: "Manual 2",
        authorityCeiling: 2,
        state: "enabled",
      });
      expect(pipelineWithSubs.deleteRoutine("rt-manual-2")).toBe(true);
      expect(subDelete2.getSignal().aborted).toBe(true);
      expect(isRoutineActiveForOutboxDispatch(db, bot.botId, "rt-manual-2")).toBe(false);
    } finally {
      opened.close();
    }
  });
});
